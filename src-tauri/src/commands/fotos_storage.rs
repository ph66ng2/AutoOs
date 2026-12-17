//! Fotos das OS no Supabase Storage (bucket privado `equipamento-imagens`).
//!
//! O banco guarda só o caminho `equipamento-imagens/<empresa>/<equipamento>/<arquivo>` e os
//! metadados. Nenhuma chave do Supabase fica neste computador: o app confere sessão, empresa e
//! equipamento, grava no PostgreSQL o SHA-256 de um tíquete aleatório (5 min, uso único, amarrado
//! à operação e aos caminhos; migration 0075) e entrega o tíquete à Edge Function
//! `fotos-equipamento`, a única com a chave de serviço.
//!
//! Retrocompatibilidade: `storage_path` com data URI (fotos antigas) continua valendo e é
//! exibido como antes. Se o Storage não responder ao gravar, a foto nova fica como data URI,
//! exatamente como era antes desta mudança, e pode ser migrada depois por `migrar_fotos_storage`.

use crate::commands::types::EquipamentoImagemRow;
use base64::Engine;
use rand::RngCore;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tracing::{info, warn};

pub const PREFIXO_BUCKET: &str = "equipamento-imagens/";
const NOME_FUNCAO: &str = "fotos-equipamento";
const TEMPO_LIMITE: Duration = Duration::from_secs(20);
/// Mesmo limite do bucket (migration 0075) e de `MAX_IMAGE_BYTES`.
pub const MAX_BYTES_FOTO: usize = 3 * 1024 * 1024;
const LIMITE_CACHE_BYTES: usize = 48 * 1024 * 1024;

pub fn eh_data_uri(valor: &str) -> bool {
    valor
        .get(..5)
        .is_some_and(|inicio| inicio.eq_ignore_ascii_case("data:"))
}

pub fn eh_caminho_storage(valor: &str) -> bool {
    valor.starts_with(PREFIXO_BUCKET)
}

pub fn hash_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn tipo_pela_assinatura(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else {
        None
    }
}

fn extensao(tipo: &str) -> &'static str {
    if tipo == "image/png" {
        "png"
    } else {
        "jpg"
    }
}

pub fn data_uri(tipo: &str, bytes: &[u8]) -> String {
    format!(
        "data:{tipo};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

/// Data URI de foto → (tipo pelo conteúdo, bytes). Só JPEG/PNG de até 3 MB.
pub fn decodificar_data_uri(valor: &str) -> Result<(&'static str, Vec<u8>), String> {
    if !eh_data_uri(valor) {
        return Err("Foto não é uma data URI.".into());
    }
    let (cabecalho, conteudo) = valor[5..].split_once(',').ok_or("Data URI sem conteúdo.")?;
    if !cabecalho
        .split(';')
        .skip(1)
        .any(|parte| parte.trim().eq_ignore_ascii_case("base64"))
    {
        return Err("Data URI sem base64.".into());
    }
    let limpo: String = conteudo.split_whitespace().collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(limpo)
        .map_err(|_| "Data URI com base64 inválido.".to_string())?;
    if bytes.is_empty() || bytes.len() > MAX_BYTES_FOTO {
        return Err("Foto vazia ou maior que 3 MB.".into());
    }
    let tipo = tipo_pela_assinatura(&bytes).ok_or("Foto não é JPEG nem PNG.")?;
    Ok((tipo, bytes))
}

/// Caminho de uma foto nova: aleatório, nunca reaproveitado (o conteúdo de um caminho não muda).
pub fn caminho_novo(empresa_id: i32, equipamento_id: i32, tipo: &str) -> String {
    format!(
        "{PREFIXO_BUCKET}{empresa_id}/{equipamento_id}/{}.{}",
        uuid::Uuid::new_v4().simple(),
        extensao(tipo)
    )
}

/// Caminho de uma foto antiga migrada: determinístico (id + início do SHA-256 do conteúdo), para
/// que repetir a migração regrave o mesmo objeto em vez de criar outro.
#[allow(dead_code)] // usado pelo bin migrar_fotos_storage
pub fn caminho_legado(
    empresa_id: i32,
    equipamento_id: i32,
    imagem_id: i32,
    bytes: &[u8],
    tipo: &str,
) -> String {
    format!(
        "{PREFIXO_BUCKET}{empresa_id}/{equipamento_id}/legado-{imagem_id}-{}.{}",
        &hash_hex(bytes)[..16],
        extensao(tipo)
    )
}

/// Mesma regra de `public.autoos_caminho_foto_valido` (migration 0075).
pub fn caminho_valido(caminho: &str, empresa_id: i32, equipamento_id: i32) -> bool {
    let pasta = format!("{PREFIXO_BUCKET}{empresa_id}/{equipamento_id}/");
    let Some(arquivo) = caminho.strip_prefix(&pasta) else {
        return false;
    };
    let Some((nome, ext)) = arquivo.rsplit_once('.') else {
        return false;
    };
    matches!(ext, "jpg" | "png")
        && (1..=80).contains(&nome.len())
        && nome
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Converte somente URLs públicas do mesmo projeto e da pasta exata desta foto.
/// URLs antigas de outro projeto permanecem intactas para não alterar seu fallback.
fn caminho_de_url_publica(
    valor: &str,
    base_projeto: &str,
    empresa_id: i32,
    equipamento_id: i32,
) -> Option<String> {
    let url = reqwest::Url::parse(valor).ok()?;
    let base = reqwest::Url::parse(base_projeto).ok()?;
    if url.origin() != base.origin() || url.query().is_some() || url.fragment().is_some() {
        return None;
    }
    let caminho = url.path().strip_prefix("/storage/v1/object/public/")?;
    let caminho = caminho.strip_prefix("equipamento-imagens/")?;
    let normalizado = format!("{PREFIXO_BUCKET}{caminho}");
    caminho_valido(&normalizado, empresa_id, equipamento_id).then_some(normalizado)
}

// ─── Cache em memória (caminho → data URI) ─────────────────────────────────
// O conteúdo de um caminho nunca muda, então reabrir a OS não baixa de novo.

#[derive(Default)]
struct CacheFotos {
    itens: HashMap<String, Arc<str>>,
    bytes: usize,
}

static CACHE: LazyLock<Mutex<CacheFotos>> = LazyLock::new(Default::default);

fn do_cache(caminho: &str) -> Option<Arc<str>> {
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .itens
        .get(caminho)
        .cloned()
}

fn guardar_no_cache(caminho: &str, uri: Arc<str>) {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.bytes + uri.len() > LIMITE_CACHE_BYTES {
        cache.itens.clear();
        cache.bytes = 0;
    }
    cache.bytes += uri.len();
    if let Some(anterior) = cache.itens.insert(caminho.to_string(), uri) {
        cache.bytes = cache.bytes.saturating_sub(anterior.len());
    }
}

fn tirar_do_cache(caminho: &str) {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(anterior) = cache.itens.remove(caminho) {
        cache.bytes = cache.bytes.saturating_sub(anterior.len());
    }
}

// ─── Cliente da Edge Function ──────────────────────────────────────────────

#[derive(Clone)]
pub struct ClienteFotos {
    base: String,
    endpoint: String,
    http: reqwest::Client,
}

impl ClienteFotos {
    pub fn para_projeto(url_projeto: &str) -> Result<Self, String> {
        let base = url_projeto.trim().trim_end_matches('/').to_string();
        let aceita = base.starts_with("https://")
            || base.starts_with("http://127.0.0.1:")
            || base.starts_with("http://localhost:");
        if !aceita || base.contains('?') || base.contains('#') || base.contains('@') {
            return Err("URL do projeto Supabase inválida.".into());
        }
        let http = reqwest::Client::builder()
            .timeout(TEMPO_LIMITE)
            .build()
            .map_err(|_| "Não foi possível iniciar o cliente de fotos.".to_string())?;
        Ok(Self {
            endpoint: format!("{base}/functions/v1/{NOME_FUNCAO}"),
            base,
            http,
        })
    }

    /// `AUTOOS_SUPABASE_URL` (testes/homologação) ou o projeto da conexão Supavisor em uso.
    /// `None` fora do Supabase (PostgreSQL local): as fotos seguem como data URI.
    pub fn do_ambiente() -> Option<Self> {
        let url = std::env::var("AUTOOS_SUPABASE_URL")
            .ok()
            .filter(|valor| !valor.trim().is_empty())
            .or_else(crate::db::url_projeto_supabase)?;
        match Self::para_projeto(&url) {
            Ok(cliente) => Some(cliente),
            Err(erro) => {
                warn!("FOTO_STORAGE_SEM_PROJETO: {erro}");
                None
            }
        }
    }

    async fn emitir_tiquete(
        &self,
        pool: &PgPool,
        empresa_id: i32,
        equipamento_id: i32,
        operacao: &str,
        caminhos: &[String],
    ) -> Result<String, String> {
        let mut bruto = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut bruto);
        let tiquete = hex::encode(bruto);
        sqlx::query("SELECT public.autoos_fotos_emitir_tiquete($1, $2, $3, $4, $5)")
            .bind(hash_hex(tiquete.as_bytes()))
            .bind(empresa_id)
            .bind(equipamento_id)
            .bind(operacao)
            .bind(caminhos)
            .execute(pool)
            .await
            .map_err(|erro| {
                warn!(equipamento_id, operacao, %erro, "FOTO_TIQUETE_FALHOU");
                "Não foi possível autorizar o acesso às fotos.".to_string()
            })?;
        Ok(tiquete)
    }

    async fn chamar(
        &self,
        acao: &str,
        tiquete: &str,
        conteudo: Option<(&'static str, Vec<u8>)>,
    ) -> Result<Value, String> {
        let pedido = self
            .http
            .post(format!("{}?acao={acao}", self.endpoint))
            .header("x-autoos-tiquete", tiquete);
        let pedido = match conteudo {
            Some((tipo, bytes)) => pedido.header("content-type", tipo).body(bytes),
            None => pedido.header("content-type", "application/json").body("{}"),
        };
        let resposta = pedido
            .send()
            .await
            .map_err(|_| "Storage de fotos indisponível.".to_string())?;
        let status = resposta.status();
        if !status.is_success() {
            warn!(%status, acao, "FOTO_STORAGE_RECUSOU");
            return Err(format!("Storage de fotos recusou o pedido ({status})."));
        }
        resposta
            .json()
            .await
            .map_err(|_| "Resposta inválida do Storage de fotos.".to_string())
    }

    pub async fn gravar(
        &self,
        pool: &PgPool,
        empresa_id: i32,
        equipamento_id: i32,
        caminho: &str,
        tipo: &'static str,
        bytes: Vec<u8>,
    ) -> Result<(), String> {
        let tiquete = self
            .emitir_tiquete(
                pool,
                empresa_id,
                equipamento_id,
                "GRAVAR",
                &[caminho.to_string()],
            )
            .await?;
        let resposta = self.chamar("gravar", &tiquete, Some((tipo, bytes))).await?;
        if resposta.get("caminho").and_then(Value::as_str) != Some(caminho) {
            return Err("Storage de fotos não confirmou a gravação.".into());
        }
        Ok(())
    }

    pub async fn urls_assinadas(
        &self,
        pool: &PgPool,
        empresa_id: i32,
        equipamento_id: i32,
        caminhos: &[String],
    ) -> Result<HashMap<String, String>, String> {
        let tiquete = self
            .emitir_tiquete(pool, empresa_id, equipamento_id, "LER", caminhos)
            .await?;
        let resposta = self.chamar("ler", &tiquete, None).await?;
        let urls = resposta
            .get("urls")
            .and_then(Value::as_object)
            .ok_or("Resposta inválida do Storage de fotos.")?;
        Ok(urls
            .iter()
            .filter(|(caminho, _)| caminhos.contains(caminho))
            .filter_map(|(caminho, url)| url.as_str().map(|url| (caminho.clone(), url.to_string())))
            .collect())
    }

    /// Baixa por URL assinada; só aceita URL do próprio projeto.
    pub async fn baixar(&self, url: &str) -> Result<Vec<u8>, String> {
        if !url.starts_with(&format!("{}/", self.base)) {
            return Err("Link de foto fora do projeto.".into());
        }
        let resposta = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|_| "Foto indisponível no Storage.".to_string())?;
        if !resposta.status().is_success() {
            return Err(format!(
                "Storage devolveu {} para a foto.",
                resposta.status()
            ));
        }
        let bytes = resposta
            .bytes()
            .await
            .map_err(|_| "Foto indisponível no Storage.".to_string())?;
        if bytes.len() > MAX_BYTES_FOTO {
            return Err("Foto do Storage maior que o limite.".into());
        }
        Ok(bytes.to_vec())
    }

    #[allow(dead_code)] // usado pelo bin migrar_fotos_storage
    pub async fn baixar_caminho(
        &self,
        pool: &PgPool,
        empresa_id: i32,
        equipamento_id: i32,
        caminho: &str,
    ) -> Result<Vec<u8>, String> {
        let urls = self
            .urls_assinadas(pool, empresa_id, equipamento_id, &[caminho.to_string()])
            .await?;
        let url = urls.get(caminho).ok_or("Storage não assinou a foto.")?;
        self.baixar(url).await
    }

    /// Apaga do bucket. O banco só libera caminhos que nenhuma foto referencia mais.
    pub async fn apagar(
        &self,
        pool: &PgPool,
        empresa_id: i32,
        equipamento_id: i32,
        caminhos: &[String],
    ) -> Result<(), String> {
        if caminhos.is_empty() {
            return Ok(());
        }
        let tiquete = self
            .emitir_tiquete(pool, empresa_id, equipamento_id, "APAGAR", caminhos)
            .await?;
        self.chamar("apagar", &tiquete, None).await.map(|_| ())
    }
}

// ─── Uso pelos comandos ────────────────────────────────────────────────────

/// Foto pronta para o INSERT: caminho no bucket (enviada) ou o valor recebido (mantida).
#[derive(Debug, PartialEq, Eq)]
pub struct FotoPreparada {
    pub storage_path: String,
    pub tamanho_bytes: Option<i32>,
    pub enviada: bool,
}

impl FotoPreparada {
    fn mantida(storage_path: String) -> Self {
        Self {
            storage_path,
            tamanho_bytes: None,
            enviada: false,
        }
    }
}

/// Decide o que gravar em `storage_path` para uma foto vinda da tela ou do celular.
///
/// - Valor idêntico a uma foto já gravada no equipamento (`existentes`, SHA-256 do texto):
///   fica como está. Salvar uma OS com fotos antigas não as migra sozinho.
/// - Caminho do bucket: só se for da pasta desta empresa e deste equipamento.
/// - Data URI nova: vai para o Storage; sem Storage ou com falha, fica como data URI (como antes).
pub async fn preparar_para_gravar(
    cliente: Option<&ClienteFotos>,
    pool: &PgPool,
    empresa_id: i32,
    equipamento_id: i32,
    storage_path: String,
    existentes: &HashSet<String>,
) -> Result<FotoPreparada, String> {
    if existentes.contains(&hash_hex(storage_path.as_bytes())) {
        return Ok(FotoPreparada::mantida(storage_path));
    }
    if eh_caminho_storage(&storage_path) {
        if caminho_valido(&storage_path, empresa_id, equipamento_id) {
            return Ok(FotoPreparada::mantida(storage_path));
        }
        return Err("Foto inválida para este equipamento.".into());
    }
    if !eh_data_uri(&storage_path) {
        return Err("Formato de foto não suportado.".into());
    }
    let Some(cliente) = cliente else {
        return Ok(FotoPreparada::mantida(storage_path));
    };
    let (tipo, bytes) = match decodificar_data_uri(&storage_path) {
        Ok(foto) => foto,
        Err(erro) => {
            warn!(
                equipamento_id,
                "FOTO_STORAGE_NAO_ENVIADA: {erro}; foto mantida no banco"
            );
            return Ok(FotoPreparada::mantida(storage_path));
        }
    };
    let caminho = caminho_novo(empresa_id, equipamento_id, tipo);
    let tamanho_bytes = i32::try_from(bytes.len()).ok();
    match cliente
        .gravar(pool, empresa_id, equipamento_id, &caminho, tipo, bytes)
        .await
    {
        Ok(()) => {
            guardar_no_cache(&caminho, Arc::from(storage_path));
            Ok(FotoPreparada {
                storage_path: caminho,
                tamanho_bytes,
                enviada: true,
            })
        }
        Err(erro) => {
            warn!(
                equipamento_id,
                "FOTO_STORAGE_GRAVACAO_FALHOU: {erro}; foto mantida no banco"
            );
            Ok(FotoPreparada::mantida(storage_path))
        }
    }
}

/// Apaga do bucket, sem bloquear quem chamou, os caminhos que saíram do banco.
pub fn apagar_em_segundo_plano(
    pool: PgPool,
    empresa_id: i32,
    equipamento_id: i32,
    caminhos: Vec<String>,
) {
    let caminhos: Vec<String> = caminhos
        .into_iter()
        .filter(|caminho| caminho_valido(caminho, empresa_id, equipamento_id))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if caminhos.is_empty() {
        return;
    }
    for caminho in &caminhos {
        tirar_do_cache(caminho);
    }
    let Some(cliente) = ClienteFotos::do_ambiente() else {
        return;
    };
    tokio::spawn(async move {
        if let Err(erro) = cliente
            .apagar(&pool, empresa_id, equipamento_id, &caminhos)
            .await
        {
            warn!(equipamento_id, "FOTO_STORAGE_LIMPEZA_FALHOU: {erro}");
        }
    });
}

/// Preenche `url_exibicao` das fotos que estão no Storage (cache, senão URL assinada + download).
/// Falha de rede não derruba a lista: a foto fica sem `url_exibicao`.
pub async fn preencher_exibicao(
    pool: &PgPool,
    empresa_id: i32,
    imagens: &mut [EquipamentoImagemRow],
) {
    preencher_exibicao_com(None, pool, empresa_id, imagens).await;
}

/// `cliente` explícito (testes); `None` usa o projeto do ambiente, só se faltar algo no cache.
pub async fn preencher_exibicao_com(
    cliente: Option<&ClienteFotos>,
    pool: &PgPool,
    empresa_id: i32,
    imagens: &mut [EquipamentoImagemRow],
) {
    let ambiente;
    let cliente = match cliente {
        Some(cliente) => Some(cliente),
        None => {
            ambiente = ClienteFotos::do_ambiente();
            ambiente.as_ref()
        }
    };
    if let Some(cliente) = cliente {
        for imagem in imagens.iter_mut() {
            if !eh_caminho_storage(&imagem.storage_path) {
                if let Some(caminho) = caminho_de_url_publica(
                    &imagem.storage_path,
                    &cliente.base,
                    empresa_id,
                    imagem.equipamento_id,
                ) {
                    imagem.storage_path = caminho;
                }
            }
        }
    }
    let mut faltando: HashMap<i32, HashSet<String>> = HashMap::new();
    for imagem in imagens.iter_mut() {
        if !eh_caminho_storage(&imagem.storage_path) {
            continue;
        }
        if let Some(uri) = do_cache(&imagem.storage_path) {
            imagem.url_exibicao = Some(uri.to_string());
        } else if caminho_valido(&imagem.storage_path, empresa_id, imagem.equipamento_id) {
            faltando
                .entry(imagem.equipamento_id)
                .or_default()
                .insert(imagem.storage_path.clone());
        }
    }
    if faltando.is_empty() {
        return;
    }
    let Some(cliente) = cliente else {
        warn!("FOTO_STORAGE_SEM_PROJETO: fotos do Storage sem exibição");
        return;
    };
    let baixadas = baixar_para_exibicao(cliente, pool, empresa_id, faltando).await;
    for imagem in imagens.iter_mut() {
        if imagem.url_exibicao.is_none() {
            if let Some(uri) = baixadas.get(&imagem.storage_path) {
                imagem.url_exibicao = Some(uri.to_string());
            }
        }
    }
}

async fn baixar_para_exibicao(
    cliente: &ClienteFotos,
    pool: &PgPool,
    empresa_id: i32,
    faltando: HashMap<i32, HashSet<String>>,
) -> HashMap<String, Arc<str>> {
    let mut baixadas = HashMap::new();
    for (equipamento_id, caminhos) in faltando {
        let caminhos: Vec<String> = caminhos.into_iter().collect();
        let urls = match cliente
            .urls_assinadas(pool, empresa_id, equipamento_id, &caminhos)
            .await
        {
            Ok(urls) => urls,
            Err(erro) => {
                warn!(equipamento_id, "FOTO_STORAGE_LEITURA_FALHOU: {erro}");
                continue;
            }
        };
        let mut tarefas = tokio::task::JoinSet::new();
        for (caminho, url) in urls {
            let cliente = cliente.clone();
            tarefas.spawn(async move { (caminho, cliente.baixar(&url).await) });
        }
        while let Some(resultado) = tarefas.join_next().await {
            let Ok((caminho, resultado)) = resultado else {
                continue;
            };
            let uri = resultado.and_then(|bytes| {
                tipo_pela_assinatura(&bytes)
                    .map(|tipo| data_uri(tipo, &bytes))
                    .ok_or_else(|| "conteúdo não é JPEG nem PNG".to_string())
            });
            match uri {
                Ok(uri) => {
                    let uri: Arc<str> = Arc::from(uri);
                    guardar_no_cache(&caminho, uri.clone());
                    baixadas.insert(caminho, uri);
                }
                Err(erro) => warn!(equipamento_id, "FOTO_STORAGE_DOWNLOAD_FALHOU: {erro}"),
            }
        }
    }
    baixadas
}

// ─── Migração das fotos antigas (só sob comando: bin `migrar_fotos_storage`) ─

#[allow(dead_code)] // usado pelo bin migrar_fotos_storage
#[derive(Debug, Default, serde::Serialize)]
pub struct RelatorioMigracaoFotos {
    pub executar: bool,
    pub encontradas: usize,
    pub migradas: usize,
    /// Linha que deixou de ser data URI (ou mudou) entre a leitura e o UPDATE.
    pub alteradas_no_meio: usize,
    /// Modo simulação: o que seria feito, sem enviar nada.
    pub planejadas: Vec<String>,
    pub erros: Vec<String>,
}

#[allow(dead_code)] // usado pelo bin migrar_fotos_storage
const FOTOS_DATA_URI: &str = "SELECT i.id, i.equipamento_id, e.empresa_id
     FROM equipamento_imagens i
     JOIN equipamentos e ON e.id = i.equipamento_id
     WHERE i.storage_path ILIKE 'data:%'
       AND e.empresa_id IS NOT NULL
       AND (i.empresa_id IS NULL OR i.empresa_id = e.empresa_id)
     ORDER BY i.id
     LIMIT $1";

/// Troca o data URI pelo caminho só se a linha ainda tiver exatamente o conteúdo lido.
#[allow(dead_code)] // usado pelo bin migrar_fotos_storage
const TROCAR_DATA_URI: &str = "UPDATE equipamento_imagens
     SET storage_path = $1, tamanho_bytes = $2
     WHERE id = $3
       AND encode(sha256(convert_to(storage_path, 'UTF8')), 'hex') = $4";

/// Sobe cada foto em data URI para o Storage, baixa de volta e compara o SHA-256; só então
/// troca a linha (compare-and-swap pelo hash do texto antigo). Idempotente: linhas já migradas
/// não são mais data URI, e o caminho determinístico faz uma repetição regravar o mesmo objeto.
/// Nada é apagado: o texto antigo só é substituído depois da verificação.
#[allow(dead_code)] // usado pelo bin migrar_fotos_storage
pub async fn migrar_fotos_data_uri(
    pool: &PgPool,
    cliente: &ClienteFotos,
    executar: bool,
    limite: i64,
) -> Result<RelatorioMigracaoFotos, String> {
    let fotos: Vec<(i32, i32, i32)> = sqlx::query_as(FOTOS_DATA_URI)
        .bind(limite)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("Não foi possível listar as fotos antigas: {e}"))?;
    let mut relatorio = RelatorioMigracaoFotos {
        executar,
        encontradas: fotos.len(),
        ..Default::default()
    };

    for (imagem_id, equipamento_id, empresa_id) in fotos {
        let atual: Option<String> =
            sqlx::query_scalar("SELECT storage_path FROM equipamento_imagens WHERE id = $1")
                .bind(imagem_id)
                .fetch_optional(pool)
                .await
                .map_err(|e| format!("Não foi possível ler a foto {imagem_id}: {e}"))?;
        let Some(atual) = atual.filter(|valor| eh_data_uri(valor)) else {
            relatorio.alteradas_no_meio += 1;
            continue;
        };
        let (tipo, bytes) = match decodificar_data_uri(&atual) {
            Ok(foto) => foto,
            Err(erro) => {
                relatorio.erros.push(format!("foto {imagem_id}: {erro}"));
                continue;
            }
        };
        let caminho = caminho_legado(empresa_id, equipamento_id, imagem_id, &bytes, tipo);
        if !executar {
            relatorio.planejadas.push(format!(
                "foto {imagem_id} (OS {equipamento_id}) → {caminho} ({} bytes)",
                bytes.len()
            ));
            continue;
        }

        let esperado = hash_hex(&bytes);
        let tamanho = i32::try_from(bytes.len()).unwrap_or(i32::MAX);
        if let Err(erro) = cliente
            .gravar(pool, empresa_id, equipamento_id, &caminho, tipo, bytes)
            .await
        {
            relatorio
                .erros
                .push(format!("foto {imagem_id}: envio: {erro}"));
            continue;
        }
        match cliente
            .baixar_caminho(pool, empresa_id, equipamento_id, &caminho)
            .await
        {
            Ok(devolvido) if hash_hex(&devolvido) == esperado => {}
            Ok(_) => {
                relatorio.erros.push(format!(
                    "foto {imagem_id}: conteúdo no Storage diferente do banco"
                ));
                continue;
            }
            Err(erro) => {
                relatorio
                    .erros
                    .push(format!("foto {imagem_id}: verificação: {erro}"));
                continue;
            }
        }

        let trocadas = sqlx::query(TROCAR_DATA_URI)
            .bind(&caminho)
            .bind(tamanho)
            .bind(imagem_id)
            .bind(hash_hex(atual.as_bytes()))
            .execute(pool)
            .await
            .map_err(|e| format!("Não foi possível atualizar a foto {imagem_id}: {e}"))?
            .rows_affected();
        if trocadas == 1 {
            relatorio.migradas += 1;
            info!(imagem_id, equipamento_id, "FOTO_MIGRADA_PARA_STORAGE");
        } else {
            relatorio.alteradas_no_meio += 1;
        }
    }
    Ok(relatorio)
}

#[cfg(test)]
#[path = "fotos_storage_tests.rs"]
mod tests;
