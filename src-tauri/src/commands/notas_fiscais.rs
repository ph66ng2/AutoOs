//! Notas fiscais anexadas pelo financeiro (migration 0076; ver docs/NOTAS_FISCAIS.md).
//!
//! Quem vê: a mesma regra de quem vê faturamento no app (`VIEW_EXPENSES`: Finanças, faturado do
//! cliente, valor do estoque). Quem anexa e apaga: quem tem `VIEW_EXPENSES` **e**
//! `FINANCIAL_ACTIONS` (os modelos Financeiro e Administrador; o Técnico tem só
//! `FINANCIAL_ACTIONS` e não passa). Nenhuma permissão nova: chave nova quebraria a lista de
//! perfis de versões antigas do app.
//!
//! Empresa sempre pela sessão; arquivos só no armazenamento (`notas_fiscais_storage`), nunca
//! no banco. Se o armazenamento falhar, nada é gravado no banco.

use base64::Engine;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{FromRow, PgPool};
use tracing::{info, warn};

use super::auth::{
    empresa_da_sessao, profile_has_permission, record_security_event,
    require_active_session_company_id, require_permission, require_permission_para_leitura,
    SecurityProfileSummary, PERMISSION_FINANCIAL_ACTIONS, PERMISSION_VIEW_EXPENSES,
};
use super::notas_fiscais_storage::{
    armazenamento_do_ambiente, caminho_novo, caminho_valido, hash_hex, pasta_nova,
    ArmazenamentoNotas, MIME_PDF, MIME_XML,
};
use super::notas_fiscais_xml::{chave_acesso_valida, ler_xml_nota, DadosXmlNota, MAX_BYTES_ARQUIVO};

pub const POR_PAGINA: i64 = 10;
const MSG_SEM_PERMISSAO: &str =
    "Só os perfis com Consultar despesas e Ações financeiras (Financeiro e Administrador) anexam ou apagam notas fiscais.";

// ─── Permissões ─────────────────────────────────────────────────────────────

pub fn pode_ver_notas(perfil: &SecurityProfileSummary) -> bool {
    profile_has_permission(perfil, PERMISSION_VIEW_EXPENSES)
}

pub fn pode_gerenciar_notas(perfil: &SecurityProfileSummary) -> bool {
    pode_ver_notas(perfil) && profile_has_permission(perfil, PERMISSION_FINANCIAL_ACTIONS)
}

/// Anexar e apagar. `require_permission` confere sessão e audita a recusa de FINANCIAL_ACTIONS;
/// a recusa por falta de VIEW_EXPENSES (ex.: Técnico) é auditada aqui.
async fn exigir_gerencia() -> Result<SecurityProfileSummary, String> {
    let perfil = require_permission(PERMISSION_FINANCIAL_ACTIONS)?;
    if !pode_gerenciar_notas(&perfil) {
        record_security_event(
            "PERMISSION_DENIED",
            Some(&perfil),
            "permission=FINANCIAL_ACTIONS+VIEW_EXPENSES (notas fiscais)",
            false,
        )
        .await;
        return Err(MSG_SEM_PERMISSAO.into());
    }
    Ok(perfil)
}

// ─── Tipos ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArquivoNota {
    pub id: i32,
    pub tipo: String,
    pub nome_original: String,
    pub tamanho_bytes: i32,
}

#[derive(Debug, Serialize, FromRow)]
pub struct NotaFiscalRow {
    pub id: i32,
    pub equipamento_id: Option<i32>,
    pub equipamento_resumo: Option<String>,
    pub cliente_id: Option<i32>,
    pub cliente_nome: Option<String>,
    pub tipo_documento: String,
    pub numero: Option<String>,
    pub serie: Option<String>,
    pub chave_acesso: Option<String>,
    pub valor_total: Option<f64>,
    pub data_emissao: Option<String>,
    pub emitente_nome: Option<String>,
    pub emitente_documento: Option<String>,
    pub observacao: Option<String>,
    pub criado_por_nome: Option<String>,
    pub criado_em: Option<String>,
    pub atualizado_em: Option<String>,
    pub arquivos: Json<Vec<ArquivoNota>>,
}

#[derive(Debug, Serialize)]
pub struct PaginaNotasFiscais {
    pub itens: Vec<NotaFiscalRow>,
    pub total: i64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct FiltroNotasFiscais {
    pub busca: Option<String>,
    /// AAAA-MM-DD, inclusivo (data de emissão; sem ela, a data do anexo).
    pub de: Option<String>,
    pub ate: Option<String>,
    pub equipamento_id: Option<i32>,
    pub cliente_id: Option<i32>,
    pub pagina: Option<i64>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct ArquivoNotaInput {
    pub nome: String,
    pub conteudo_base64: String,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct NovaNotaFiscalInput {
    pub equipamento_id: Option<i32>,
    pub cliente_id: Option<i32>,
    pub tipo_documento: Option<String>,
    pub numero: Option<String>,
    pub serie: Option<String>,
    pub chave_acesso: Option<String>,
    pub valor_total: Option<f64>,
    pub data_emissao: Option<String>,
    pub emitente_nome: Option<String>,
    pub emitente_documento: Option<String>,
    pub observacao: Option<String>,
    pub arquivos: Vec<ArquivoNotaInput>,
}

#[derive(Debug, Serialize)]
pub struct ConteudoArquivoNota {
    pub nome: String,
    pub mime_type: String,
    pub conteudo_base64: String,
}

// ─── Validação (pura) ───────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct ArquivoValidado {
    pub tipo: &'static str,
    pub mime: &'static str,
    pub nome_original: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct NotaValidada {
    pub equipamento_id: Option<i32>,
    pub cliente_id: Option<i32>,
    pub tipo_documento: String,
    pub numero: String,
    pub serie: Option<String>,
    pub chave_acesso: Option<String>,
    pub valor_total: Option<f64>,
    pub data_emissao: Option<String>,
    pub emitente_nome: Option<String>,
    pub emitente_documento: Option<String>,
    pub observacao: Option<String>,
}

fn opcional(valor: Option<String>) -> Option<String> {
    valor
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn so_digitos(valor: &str) -> String {
    valor.chars().filter(char::is_ascii_digit).collect()
}

fn nome_seguro(nome: &str) -> String {
    let folha = nome.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let limpo: String = folha
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    if limpo.is_empty() {
        "nota".into()
    } else {
        limpo
    }
}

fn parece_xml(bytes: &[u8]) -> bool {
    let sem_bom = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    sem_bom
        .iter()
        .find(|b| !b.is_ascii_whitespace())
        .is_some_and(|b| *b == b'<')
}

/// Um arquivo recebido da tela → tipo pelo conteúdo (a extensão só precisa concordar).
pub fn validar_arquivo(entrada: &ArquivoNotaInput) -> Result<ArquivoValidado, String> {
    let nome = nome_seguro(&entrada.nome);
    let limpo: String = entrada.conteudo_base64.split_whitespace().collect();
    if limpo.len() > MAX_BYTES_ARQUIVO / 3 * 4 + 8 {
        return Err(format!("{nome}: arquivo maior que 10 MB."));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(limpo)
        .map_err(|_| format!("{nome}: conteúdo inválido."))?;
    if bytes.is_empty() {
        return Err(format!("{nome}: arquivo vazio."));
    }
    if bytes.len() > MAX_BYTES_ARQUIVO {
        return Err(format!("{nome}: arquivo maior que 10 MB."));
    }
    let extensao = nome
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    let (tipo, mime) = if bytes.starts_with(b"%PDF-") {
        ("PDF", MIME_PDF)
    } else if parece_xml(&bytes) {
        ("XML", MIME_XML)
    } else {
        return Err(format!("{nome}: envie um PDF ou um XML."));
    };
    let esperado = if tipo == "PDF" { "pdf" } else { "xml" };
    if extensao != esperado {
        return Err(format!(
            "{nome}: o conteúdo é {tipo}, mas a extensão não é .{esperado}."
        ));
    }
    Ok(ArquivoValidado {
        tipo,
        mime,
        nome_original: nome,
        bytes,
    })
}

pub fn validar_arquivos(entradas: &[ArquivoNotaInput]) -> Result<Vec<ArquivoValidado>, String> {
    if entradas.is_empty() {
        return Err("Anexe o PDF ou o XML da nota.".into());
    }
    if entradas.len() > 2 {
        return Err("Uma nota tem no máximo dois arquivos: o PDF e o XML.".into());
    }
    let arquivos = entradas
        .iter()
        .map(validar_arquivo)
        .collect::<Result<Vec<_>, _>>()?;
    if arquivos.len() == 2 && arquivos[0].tipo == arquivos[1].tipo {
        return Err("Uma nota tem no máximo um PDF e um XML.".into());
    }
    Ok(arquivos)
}

pub fn validar_nota(entrada: &NovaNotaFiscalInput) -> Result<NotaValidada, String> {
    let tipo_documento = opcional(entrada.tipo_documento.clone())
        .map(|t| t.to_ascii_uppercase())
        .unwrap_or_else(|| "OUTRO".into());
    if !matches!(tipo_documento.as_str(), "NFE" | "NFSE" | "OUTRO") {
        return Err("Tipo de documento inválido.".into());
    }
    let numero = opcional(entrada.numero.clone()).ok_or("Informe o número da nota.")?;
    if numero.chars().count() > 20 {
        return Err("Número da nota com mais de 20 caracteres.".into());
    }
    let serie = opcional(entrada.serie.clone());
    if serie.as_ref().is_some_and(|s| s.chars().count() > 5) {
        return Err("Série com mais de 5 caracteres.".into());
    }
    let chave_acesso = opcional(entrada.chave_acesso.clone()).map(|c| so_digitos(&c));
    if let Some(chave) = &chave_acesso {
        if !chave_acesso_valida(chave) {
            return Err(
                "Chave de acesso inválida: são 44 dígitos e o dígito verificador não confere."
                    .into(),
            );
        }
    }
    let valor_total = match entrada.valor_total {
        Some(v) if !v.is_finite() || !(0.0..1e12).contains(&v) => {
            return Err("Valor total inválido.".into())
        }
        Some(v) => Some((v * 100.0).round() / 100.0),
        None => None,
    };
    let data_emissao = opcional(entrada.data_emissao.clone());
    if let Some(data) = &data_emissao {
        NaiveDate::parse_from_str(data, "%Y-%m-%d")
            .map_err(|_| "Data de emissão inválida.".to_string())?;
    }
    let emitente_nome = opcional(entrada.emitente_nome.clone());
    if emitente_nome.as_ref().is_some_and(|n| n.chars().count() > 200) {
        return Err("Nome do emitente com mais de 200 caracteres.".into());
    }
    let emitente_documento = opcional(entrada.emitente_documento.clone()).map(|d| so_digitos(&d));
    if emitente_documento
        .as_ref()
        .is_some_and(|d| d.len() != 11 && d.len() != 14)
    {
        return Err("CNPJ ou CPF do emitente inválido.".into());
    }
    let observacao = opcional(entrada.observacao.clone());
    if observacao.as_ref().is_some_and(|o| o.chars().count() > 500) {
        return Err("Observação com mais de 500 caracteres.".into());
    }
    Ok(NotaValidada {
        equipamento_id: entrada.equipamento_id,
        cliente_id: entrada.cliente_id,
        tipo_documento,
        numero,
        serie,
        chave_acesso,
        valor_total,
        data_emissao,
        emitente_nome,
        emitente_documento: emitente_documento.filter(|d| !d.is_empty()),
        observacao,
    })
}

// ─── Núcleo (genérico no provedor, para os testes) ──────────────────────────

const SELECT_NOTAS: &str = "
    SELECT n.id, n.equipamento_id,
           CASE WHEN e.id IS NULL THEN NULL
                ELSE concat_ws(' ', 'OS #' || e.id, NULLIF(btrim(concat_ws(' ', e.marca, e.modelo)), ''))
           END AS equipamento_resumo,
           n.cliente_id,
           COALESCE(NULLIF(btrim(c.nome), ''), NULLIF(btrim(c.razao_social), ''), c.nome_fantasia) AS cliente_nome,
           n.tipo_documento, n.numero, n.serie, n.chave_acesso,
           n.valor_total::float8 AS valor_total,
           to_char(n.data_emissao, 'YYYY-MM-DD') AS data_emissao,
           n.emitente_nome, n.emitente_documento, n.observacao, n.criado_por_nome,
           to_char(n.criado_em AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS criado_em,
           to_char(n.atualizado_em AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS atualizado_em,
           COALESCE((
               SELECT json_agg(json_build_object('id', a.id, 'tipo', a.tipo,
                          'nome_original', a.nome_original, 'tamanho_bytes', a.tamanho_bytes)
                      ORDER BY a.tipo)
               FROM notas_fiscais_arquivos a
               WHERE a.nota_fiscal_id = n.id AND a.empresa_id = n.empresa_id
           ), '[]'::json) AS arquivos,
           count(*) OVER () AS total
    FROM notas_fiscais n
    LEFT JOIN equipamentos e ON e.id = n.equipamento_id AND e.empresa_id = n.empresa_id
    LEFT JOIN clientes c ON c.id = n.cliente_id AND c.empresa_id = n.empresa_id
    WHERE n.empresa_id = $1
      AND ($2::int IS NULL OR n.equipamento_id = $2)
      AND ($3::int IS NULL OR n.cliente_id = $3)
      AND ($4::date IS NULL OR COALESCE(n.data_emissao, n.criado_em::date) >= $4)
      AND ($5::date IS NULL OR COALESCE(n.data_emissao, n.criado_em::date) <= $5)
      AND ($6::text IS NULL
           OR n.numero ILIKE $6 OR n.chave_acesso LIKE $6 OR n.emitente_nome ILIKE $6
           OR n.emitente_documento LIKE $6 OR n.observacao ILIKE $6
           OR c.nome ILIKE $6 OR c.razao_social ILIKE $6 OR c.nome_fantasia ILIKE $6
           OR ($7::int IS NOT NULL AND n.equipamento_id = $7))
    ORDER BY COALESCE(n.data_emissao, n.criado_em::date) DESC, n.id DESC
    LIMIT $8 OFFSET $9";

#[derive(FromRow)]
struct LinhaComTotal {
    #[sqlx(flatten)]
    nota: NotaFiscalRow,
    total: i64,
}

fn data_do_filtro(valor: &Option<String>) -> Result<Option<NaiveDate>, String> {
    opcional(valor.clone())
        .map(|d| {
            NaiveDate::parse_from_str(&d, "%Y-%m-%d").map_err(|_| "Período inválido.".to_string())
        })
        .transpose()
}

pub async fn listar_com(
    pool: &PgPool,
    empresa_id: i32,
    filtro: &FiltroNotasFiscais,
) -> Result<PaginaNotasFiscais, String> {
    let busca = opcional(filtro.busca.clone());
    let os = busca.as_deref().and_then(|b| {
        b.trim_start_matches('#')
            .trim_start_matches("OS")
            .trim()
            .parse::<i32>()
            .ok()
    });
    let padrao = busca.map(|b| {
        let escapado = b.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        format!("%{escapado}%")
    });
    let pagina = filtro.pagina.unwrap_or(1).max(1);
    let linhas: Vec<LinhaComTotal> = sqlx::query_as(SELECT_NOTAS)
        .bind(empresa_id)
        .bind(filtro.equipamento_id)
        .bind(filtro.cliente_id)
        .bind(data_do_filtro(&filtro.de)?)
        .bind(data_do_filtro(&filtro.ate)?)
        .bind(padrao)
        .bind(os)
        .bind(POR_PAGINA)
        .bind((pagina - 1) * POR_PAGINA)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("Não foi possível listar as notas fiscais: {e}"))?;
    let total = linhas.first().map(|l| l.total).unwrap_or(0);
    Ok(PaginaNotasFiscais {
        itens: linhas.into_iter().map(|l| l.nota).collect(),
        total,
    })
}

/// Confere que OS e cliente são da empresa da sessão. Com OS e sem cliente, usa o cliente da OS.
pub async fn resolver_vinculos(
    pool: &PgPool,
    empresa_id: i32,
    nota: &mut NotaValidada,
) -> Result<(), String> {
    if let Some(equipamento_id) = nota.equipamento_id {
        let cliente_da_os: Option<Option<i32>> = sqlx::query_scalar(
            "SELECT e.cliente_id FROM equipamentos e
             WHERE e.id = $1 AND e.empresa_id = $2",
        )
        .bind(equipamento_id)
        .bind(empresa_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| format!("Não foi possível conferir a OS: {e}"))?;
        let Some(cliente_da_os) = cliente_da_os else {
            return Err("OS não encontrada nesta empresa.".into());
        };
        if nota.cliente_id.is_none() {
            nota.cliente_id = cliente_da_os;
        }
    }
    if let Some(cliente_id) = nota.cliente_id {
        let existe: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM clientes WHERE id = $1 AND empresa_id = $2)",
        )
        .bind(cliente_id)
        .bind(empresa_id)
        .fetch_one(pool)
        .await
        .map_err(|e| format!("Não foi possível conferir o cliente: {e}"))?;
        if !existe {
            return Err("Cliente não encontrado nesta empresa.".into());
        }
    }
    if let Some(chave) = &nota.chave_acesso {
        let ja: Option<String> = sqlx::query_scalar(
            "SELECT numero FROM notas_fiscais WHERE empresa_id = $1 AND chave_acesso = $2",
        )
        .bind(empresa_id)
        .bind(chave)
        .fetch_optional(pool)
        .await
        .map_err(|e| format!("Não foi possível conferir a chave de acesso: {e}"))?;
        if let Some(numero) = ja {
            return Err(format!("Esta nota já está anexada (NF {numero})."));
        }
    }
    Ok(())
}

async fn desfazer_envio<A: ArmazenamentoNotas>(armazenamento: &A, caminhos: &[String]) {
    if caminhos.is_empty() {
        return;
    }
    if let Err(erro) = armazenamento.apagar(caminhos).await {
        warn!(quantidade = caminhos.len(), "NOTA_FISCAL_STORAGE_LIMPEZA_FALHOU: {erro}");
    }
}

fn erro_ao_gravar(erro: sqlx::Error) -> String {
    let texto = erro.to_string();
    if texto.contains("ux_notas_fiscais_chave") {
        "Esta nota já está anexada (mesma chave de acesso).".into()
    } else if texto.contains("fk_notas_fiscais_") {
        "A OS ou o cliente não pertence a esta empresa.".into()
    } else {
        format!("Não foi possível salvar a nota: {texto}")
    }
}

/// Envia os arquivos e só então grava a nota. Falha no envio ou no banco: apaga o que subiu
/// e devolve o erro, sem linha no banco.
pub async fn anexar_com<A: ArmazenamentoNotas>(
    armazenamento: &A,
    pool: &PgPool,
    empresa_id: i32,
    autor: Option<&SecurityProfileSummary>,
    nota: &NotaValidada,
    arquivos: Vec<ArquivoValidado>,
) -> Result<i32, String> {
    let pasta = pasta_nova();
    let mut enviados: Vec<(ArquivoValidado, String, String, i32)> = Vec::new();
    let mut caminhos: Vec<String> = Vec::new();
    for arquivo in arquivos {
        let caminho = caminho_novo(empresa_id, &pasta, arquivo.mime);
        debug_assert!(caminho_valido(&caminho, empresa_id));
        let sha = hash_hex(&arquivo.bytes);
        let tamanho = i32::try_from(arquivo.bytes.len()).unwrap_or(i32::MAX);
        if let Err(erro) = armazenamento
            .gravar(&caminho, arquivo.mime, arquivo.bytes.clone())
            .await
        {
            warn!(empresa_id, "NOTA_FISCAL_STORAGE_GRAVACAO_FALHOU: {erro}");
            desfazer_envio(armazenamento, &caminhos).await;
            return Err(format!(
                "Não foi possível guardar {}: {erro} Nada foi salvo.",
                arquivo.nome_original
            ));
        }
        caminhos.push(caminho.clone());
        enviados.push((arquivo, caminho, sha, tamanho));
    }

    let resultado: Result<i32, sqlx::Error> = async {
        let mut tx = pool.begin().await?;
        let id: i32 = sqlx::query_scalar(
            "INSERT INTO notas_fiscais (empresa_id, pasta, equipamento_id, cliente_id,
                 tipo_documento, numero, serie, chave_acesso, valor_total, data_emissao,
                 emitente_nome, emitente_documento, observacao, criado_por_profile_id,
                 criado_por_nome)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::numeric(14,2), $10::date, $11, $12,
                 $13, $14, $15)
             RETURNING id",
        )
        .bind(empresa_id)
        .bind(&pasta)
        .bind(nota.equipamento_id)
        .bind(nota.cliente_id)
        .bind(&nota.tipo_documento)
        .bind(&nota.numero)
        .bind(&nota.serie)
        .bind(&nota.chave_acesso)
        .bind(nota.valor_total)
        .bind(&nota.data_emissao)
        .bind(&nota.emitente_nome)
        .bind(&nota.emitente_documento)
        .bind(&nota.observacao)
        .bind(autor.map(|p| p.id))
        .bind(autor.map(|p| p.nome.clone()))
        .fetch_one(&mut *tx)
        .await?;
        for (arquivo, caminho, sha, tamanho) in &enviados {
            sqlx::query(
                "INSERT INTO notas_fiscais_arquivos (empresa_id, nota_fiscal_id, tipo,
                     storage_path, nome_original, mime_type, tamanho_bytes, sha256)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(empresa_id)
            .bind(id)
            .bind(arquivo.tipo)
            .bind(caminho)
            .bind(&arquivo.nome_original)
            .bind(arquivo.mime)
            .bind(tamanho)
            .bind(sha)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(id)
    }
    .await;

    match resultado {
        Ok(id) => Ok(id),
        Err(erro) => {
            warn!(empresa_id, %erro, "NOTA_FISCAL_BANCO_FALHOU");
            desfazer_envio(armazenamento, &caminhos).await;
            Err(erro_ao_gravar(erro))
        }
    }
}

#[derive(Debug)]
pub struct NotaExcluida {
    pub numero: Option<String>,
    pub chave_acesso: Option<String>,
    pub caminhos: Vec<String>,
}

/// Apaga a nota do banco e depois os arquivos do armazenamento. Se a limpeza do armazenamento
/// falhar, a nota já saiu (o arquivo sem dono fica só no bucket privado e vai para o log).
pub async fn excluir_com<A: ArmazenamentoNotas>(
    armazenamento: &A,
    pool: &PgPool,
    empresa_id: i32,
    nota_id: i32,
) -> Result<NotaExcluida, String> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("Não foi possível apagar a nota: {e}"))?;
    let caminhos: Vec<String> = sqlx::query_scalar(
        "SELECT a.storage_path FROM notas_fiscais_arquivos a
         JOIN notas_fiscais n ON n.id = a.nota_fiscal_id AND n.empresa_id = a.empresa_id
         WHERE n.id = $1 AND n.empresa_id = $2
         FOR UPDATE",
    )
    .bind(nota_id)
    .bind(empresa_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| format!("Não foi possível apagar a nota: {e}"))?;
    let apagada: Option<(Option<String>, Option<String>)> = sqlx::query_as(
        "DELETE FROM notas_fiscais WHERE id = $1 AND empresa_id = $2
         RETURNING numero, chave_acesso",
    )
    .bind(nota_id)
    .bind(empresa_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| format!("Não foi possível apagar a nota: {e}"))?;
    let Some((numero, chave_acesso)) = apagada else {
        return Err("Nota fiscal não encontrada (talvez já tenha sido apagada).".into());
    };
    tx.commit()
        .await
        .map_err(|e| format!("Não foi possível apagar a nota: {e}"))?;
    let caminhos: Vec<String> = caminhos
        .into_iter()
        .filter(|c| caminho_valido(c, empresa_id))
        .collect();
    desfazer_envio(armazenamento, &caminhos).await;
    Ok(NotaExcluida {
        numero,
        chave_acesso,
        caminhos,
    })
}

/// Lê um arquivo da nota e confere o SHA-256 gravado no anexo.
pub async fn ler_arquivo_com<A: ArmazenamentoNotas>(
    armazenamento: &A,
    pool: &PgPool,
    empresa_id: i32,
    arquivo_id: i32,
) -> Result<(String, String, Vec<u8>), String> {
    let linha: Option<(String, String, String, String)> = sqlx::query_as(
        "SELECT storage_path, nome_original, mime_type, sha256
         FROM notas_fiscais_arquivos WHERE id = $1 AND empresa_id = $2",
    )
    .bind(arquivo_id)
    .bind(empresa_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("Não foi possível abrir o arquivo: {e}"))?;
    let (caminho, nome, mime, sha) =
        linha.ok_or("Arquivo da nota não encontrado nesta empresa.")?;
    if !caminho_valido(&caminho, empresa_id) {
        return Err("Arquivo da nota com caminho inválido.".into());
    }
    let bytes = armazenamento.ler(&caminho).await?;
    if hash_hex(&bytes) != sha {
        warn!(arquivo_id, "NOTA_FISCAL_ARQUIVO_DIVERGENTE");
        return Err("O arquivo no armazenamento não confere com o anexado.".into());
    }
    Ok((nome, mime, bytes))
}

// ─── Comandos ───────────────────────────────────────────────────────────────

async fn pool() -> Result<PgPool, String> {
    crate::db::get_pool().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn listar_notas_fiscais(
    filtro: FiltroNotasFiscais,
    segundo_plano: Option<bool>,
) -> Result<PaginaNotasFiscais, String> {
    require_permission_para_leitura(PERMISSION_VIEW_EXPENSES, segundo_plano)?;
    let pool = pool().await?;
    let empresa_id = empresa_da_sessao(&pool, segundo_plano).await?;
    listar_com(&pool, empresa_id, &filtro).await
}

/// Pré-leitura do XML na tela de anexar. `Err` vira aviso; o cadastro segue à mão.
#[tauri::command]
pub async fn ler_xml_nota_fiscal(conteudo_base64: String) -> Result<DadosXmlNota, String> {
    exigir_gerencia().await?;
    let arquivo = validar_arquivo(&ArquivoNotaInput {
        nome: "nota.xml".into(),
        conteudo_base64,
    })?;
    tokio::task::spawn_blocking(move || ler_xml_nota(&arquivo.bytes))
        .await
        .map_err(|_| "Não foi possível ler o XML.".to_string())?
}

#[tauri::command]
pub async fn anexar_nota_fiscal(input: NovaNotaFiscalInput) -> Result<i32, String> {
    let perfil = exigir_gerencia().await?;
    let pool = pool().await?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let mut nota = validar_nota(&input)?;
    let arquivos = validar_arquivos(&input.arquivos)?;
    resolver_vinculos(&pool, empresa_id, &mut nota).await?;
    let armazenamento = armazenamento_do_ambiente(pool.clone(), empresa_id)?;
    let tipos = arquivos.iter().map(|a| a.tipo).collect::<Vec<_>>().join("+");
    let id = anexar_com(&armazenamento, &pool, empresa_id, Some(&perfil), &nota, arquivos).await?;
    info!(nota_id = id, empresa_id, "NOTA_FISCAL_ANEXADA");
    record_security_event(
        "NOTA_FISCAL_ANEXADA",
        Some(&perfil),
        format!(
            "nota_id={id}; numero={}; equipamento_id={}; cliente_id={}; arquivos={tipos}",
            nota.numero,
            nota.equipamento_id.map(|v| v.to_string()).unwrap_or_default(),
            nota.cliente_id.map(|v| v.to_string()).unwrap_or_default(),
        ),
        true,
    )
    .await;
    Ok(id)
}

#[tauri::command]
pub async fn excluir_nota_fiscal(id: i32) -> Result<(), String> {
    let perfil = exigir_gerencia().await?;
    let pool = pool().await?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let armazenamento = armazenamento_do_ambiente(pool.clone(), empresa_id);
    let excluida = match &armazenamento {
        Ok(armazenamento) => excluir_com(armazenamento, &pool, empresa_id, id).await?,
        // Sem provedor nesta conexão a nota ainda sai do banco; o arquivo fica no bucket e o
        // log registra o caminho para limpeza.
        Err(_) => {
            let excluida = excluir_com(&SemArmazenamento, &pool, empresa_id, id).await?;
            warn!(caminhos = ?excluida.caminhos, "NOTA_FISCAL_STORAGE_LIMPEZA_PENDENTE");
            excluida
        }
    };
    record_security_event(
        "NOTA_FISCAL_EXCLUIDA",
        Some(&perfil),
        format!(
            "nota_id={id}; numero={}; chave={}; arquivos={}",
            excluida.numero.unwrap_or_default(),
            excluida.chave_acesso.unwrap_or_default(),
            excluida.caminhos.len()
        ),
        true,
    )
    .await;
    Ok(())
}

/// Conteúdo para a prévia na tela (PDF). Só para quem vê notas.
#[tauri::command]
pub async fn abrir_arquivo_nota_fiscal(arquivo_id: i32) -> Result<ConteudoArquivoNota, String> {
    require_permission(PERMISSION_VIEW_EXPENSES)?;
    let pool = pool().await?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let armazenamento = armazenamento_do_ambiente(pool.clone(), empresa_id)?;
    let (nome, mime_type, bytes) = ler_arquivo_com(&armazenamento, &pool, empresa_id, arquivo_id).await?;
    Ok(ConteudoArquivoNota {
        nome,
        mime_type,
        conteudo_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
    })
}

/// Salva o arquivo em Documentos/AutoOS/NotasFiscais e mostra no gerenciador de arquivos.
#[tauri::command]
pub async fn baixar_arquivo_nota_fiscal(arquivo_id: i32) -> Result<String, String> {
    require_permission(PERMISSION_VIEW_EXPENSES)?;
    let pool = pool().await?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let armazenamento = armazenamento_do_ambiente(pool.clone(), empresa_id)?;
    let (nome, mime, bytes) = ler_arquivo_com(&armazenamento, &pool, empresa_id, arquivo_id).await?;
    let extensao = if mime == MIME_PDF { "pdf" } else { "xml" };
    let base = nome
        .rsplit_once('.')
        .map(|(base, _)| base.to_string())
        .unwrap_or(nome);
    let caminho = tokio::task::spawn_blocking(move || {
        super::util::salvar_arquivo_nota_fiscal(&format!("{base}.{extensao}"), extensao, &bytes)
    })
    .await
    .map_err(|_| "Não foi possível salvar o arquivo.".to_string())??;
    Ok(caminho.to_string_lossy().into_owned())
}

/// Provedor ausente: só para a exclusão seguir quando a conexão não é o Supabase.
struct SemArmazenamento;

impl ArmazenamentoNotas for SemArmazenamento {
    async fn gravar(&self, _: &str, _: &'static str, _: Vec<u8>) -> Result<(), String> {
        Err("Armazenamento de notas indisponível.".into())
    }
    async fn ler(&self, _: &str) -> Result<Vec<u8>, String> {
        Err("Armazenamento de notas indisponível.".into())
    }
    async fn apagar(&self, _: &[String]) -> Result<(), String> {
        Err("Armazenamento de notas indisponível.".into())
    }
}

#[cfg(test)]
#[path = "notas_fiscais_tests.rs"]
mod tests;
