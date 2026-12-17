//! Onde ficam os arquivos das notas fiscais (PDF e XML).
//!
//! Comandos e telas só conhecem [`ArmazenamentoNotas`]: gravar, ler e apagar por caminho
//! (`notas-fiscais/<empresa>/<pasta>/<arquivo>`). Trocar o Supabase Storage por outro provedor
//! (ex.: Cloudflare R2) é escrever outra implementação e devolvê-la em
//! [`armazenamento_do_ambiente`]; nenhuma tela nem comando muda.
//!
//! - `ArmazenamentoSupabase`: bucket privado `notas-fiscais`, sem chave do Supabase neste
//!   computador. O app grava no banco o SHA-256 de um tíquete aleatório (5 minutos, uso único,
//!   preso à empresa, à operação e aos caminhos; migration 0076) e a Edge Function
//!   `notas-fiscais`, a única com a chave de serviço, faz a operação.
//! - `ArmazenamentoEmMemoria`: testes.
//!
//! Diferente das fotos, não há plano B no banco: se o provedor falhar, a operação falha.

use rand::RngCore;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
#[cfg(test)]
use std::collections::HashMap;
use std::future::Future;
#[cfg(test)]
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::warn;

use super::notas_fiscais_xml::MAX_BYTES_ARQUIVO;

pub const PREFIXO_BUCKET: &str = "notas-fiscais/";
const NOME_FUNCAO: &str = "notas-fiscais";
const TEMPO_LIMITE: Duration = Duration::from_secs(60);

pub const MIME_PDF: &str = "application/pdf";
pub const MIME_XML: &str = "application/xml";

/// Provedor de armazenamento dos arquivos de nota. Os caminhos já chegam validados.
pub trait ArmazenamentoNotas: Send + Sync {
    fn gravar(
        &self,
        caminho: &str,
        mime: &'static str,
        bytes: Vec<u8>,
    ) -> impl Future<Output = Result<(), String>> + Send;

    fn ler(&self, caminho: &str) -> impl Future<Output = Result<Vec<u8>, String>> + Send;

    /// Apaga do provedor. Caminhos que ainda constam no banco não são apagados.
    fn apagar(&self, caminhos: &[String]) -> impl Future<Output = Result<(), String>> + Send;
}

pub fn hash_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Pasta nova de uma nota (UUID sem hífens).
pub fn pasta_nova() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Caminho novo de um arquivo, sempre aleatório (o conteúdo de um caminho nunca muda).
pub fn caminho_novo(empresa_id: i32, pasta: &str, mime: &str) -> String {
    let extensao = if mime == MIME_PDF { "pdf" } else { "xml" };
    format!(
        "{PREFIXO_BUCKET}{empresa_id}/{pasta}/{}.{extensao}",
        uuid::Uuid::new_v4().simple()
    )
}

fn hex32(valor: &str) -> bool {
    valor.len() == 32
        && valor
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Mesma regra de `public.autoos_caminho_nota_valido` (migration 0076).
pub fn caminho_valido(caminho: &str, empresa_id: i32) -> bool {
    let Some(resto) = caminho.strip_prefix(&format!("{PREFIXO_BUCKET}{empresa_id}/")) else {
        return false;
    };
    let Some((pasta, arquivo)) = resto.split_once('/') else {
        return false;
    };
    let Some((nome, ext)) = arquivo.rsplit_once('.') else {
        return false;
    };
    hex32(pasta) && hex32(nome) && matches!(ext, "pdf" | "xml")
}

// ─── Supabase Storage (tíquete + Edge Function) ─────────────────────────────

pub struct ArmazenamentoSupabase {
    base: String,
    endpoint: String,
    http: reqwest::Client,
    pool: PgPool,
    empresa_id: i32,
}

impl ArmazenamentoSupabase {
    pub fn para_projeto(url_projeto: &str, pool: PgPool, empresa_id: i32) -> Result<Self, String> {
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
            .map_err(|_| "Não foi possível iniciar o cliente de arquivos.".to_string())?;
        Ok(Self {
            endpoint: format!("{base}/functions/v1/{NOME_FUNCAO}"),
            base,
            http,
            pool,
            empresa_id,
        })
    }

    async fn emitir_tiquete(&self, operacao: &str, caminhos: &[String]) -> Result<String, String> {
        let mut bruto = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut bruto);
        let tiquete = hex::encode(bruto);
        sqlx::query("SELECT public.autoos_notas_emitir_tiquete($1, $2, $3, $4)")
            .bind(hash_hex(tiquete.as_bytes()))
            .bind(self.empresa_id)
            .bind(operacao)
            .bind(caminhos)
            .execute(&self.pool)
            .await
            .map_err(|erro| {
                warn!(operacao, %erro, "NOTA_FISCAL_TIQUETE_FALHOU");
                "Não foi possível autorizar o acesso ao arquivo da nota.".to_string()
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
        let resposta = pedido.send().await.map_err(|_| {
            warn!(acao, "NOTA_FISCAL_STORAGE_INDISPONIVEL");
            "Armazenamento de notas indisponível. Verifique a internet e tente de novo.".to_string()
        })?;
        let status = resposta.status();
        if !status.is_success() {
            warn!(%status, acao, "NOTA_FISCAL_STORAGE_RECUSOU");
            return Err(format!(
                "O armazenamento de notas recusou o pedido ({status})."
            ));
        }
        resposta
            .json()
            .await
            .map_err(|_| "Resposta inválida do armazenamento de notas.".to_string())
    }
}

impl ArmazenamentoNotas for ArmazenamentoSupabase {
    async fn gravar(&self, caminho: &str, mime: &'static str, bytes: Vec<u8>) -> Result<(), String> {
        let tiquete = self.emitir_tiquete("GRAVAR", &[caminho.to_string()]).await?;
        let resposta = self.chamar("gravar", &tiquete, Some((mime, bytes))).await?;
        if resposta.get("caminho").and_then(Value::as_str) != Some(caminho) {
            return Err("O armazenamento não confirmou a gravação do arquivo.".into());
        }
        Ok(())
    }

    async fn ler(&self, caminho: &str) -> Result<Vec<u8>, String> {
        let tiquete = self.emitir_tiquete("LER", &[caminho.to_string()]).await?;
        let resposta = self.chamar("ler", &tiquete, None).await?;
        let url = resposta
            .get("urls")
            .and_then(|urls| urls.get(caminho))
            .and_then(Value::as_str)
            .ok_or("O arquivo da nota não foi encontrado no armazenamento.")?;
        if !url.starts_with(&format!("{}/", self.base)) {
            return Err("Link de arquivo fora do projeto.".into());
        }
        let resposta = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|_| "Arquivo da nota indisponível.".to_string())?;
        if !resposta.status().is_success() {
            return Err(format!(
                "O armazenamento devolveu {} para o arquivo.",
                resposta.status()
            ));
        }
        let bytes = resposta
            .bytes()
            .await
            .map_err(|_| "Arquivo da nota indisponível.".to_string())?;
        if bytes.len() > MAX_BYTES_ARQUIVO {
            return Err("Arquivo da nota maior que o limite.".into());
        }
        Ok(bytes.to_vec())
    }

    async fn apagar(&self, caminhos: &[String]) -> Result<(), String> {
        if caminhos.is_empty() {
            return Ok(());
        }
        let tiquete = self.emitir_tiquete("APAGAR", caminhos).await?;
        self.chamar("apagar", &tiquete, None).await.map(|_| ())
    }
}

/// Provedor deste computador: o projeto Supabase da conexão (ou `AUTOOS_SUPABASE_URL`).
/// Sem Supabase (PostgreSQL local) não há onde guardar notas, e o anexo falha com aviso claro.
pub fn armazenamento_do_ambiente(
    pool: PgPool,
    empresa_id: i32,
) -> Result<ArmazenamentoSupabase, String> {
    let url = std::env::var("AUTOOS_SUPABASE_URL")
        .ok()
        .filter(|valor| !valor.trim().is_empty())
        .or_else(crate::db::url_projeto_supabase)
        .ok_or_else(|| {
            warn!("NOTA_FISCAL_SEM_STORAGE: conexão fora do Supabase");
            "Armazenamento de notas indisponível nesta conexão (o banco não é o Supabase)."
                .to_string()
        })?;
    ArmazenamentoSupabase::para_projeto(&url, pool, empresa_id)
}

// ─── Em memória (testes) ────────────────────────────────────────────────────

#[cfg(test)]
#[derive(Clone, Default)]
pub struct ArmazenamentoEmMemoria {
    pub objetos: Arc<Mutex<HashMap<String, (String, Vec<u8>)>>>,
    /// Liga uma falha em todas as operações, para simular o provedor fora do ar.
    pub falhar: Arc<std::sync::atomic::AtomicBool>,
    /// Falha só a partir da N-ésima gravação (0 = nunca), para simular falha no segundo arquivo.
    pub falhar_na_gravacao: Arc<std::sync::atomic::AtomicUsize>,
    gravacoes: Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(test)]
impl ArmazenamentoEmMemoria {
    fn verificar(&self) -> Result<(), String> {
        if self.falhar.load(std::sync::atomic::Ordering::SeqCst) {
            Err("Armazenamento de notas indisponível.".into())
        } else {
            Ok(())
        }
    }

    pub fn caminhos(&self) -> Vec<String> {
        let mut caminhos: Vec<String> = self.objetos.lock().unwrap().keys().cloned().collect();
        caminhos.sort();
        caminhos
    }
}

#[cfg(test)]
impl ArmazenamentoNotas for ArmazenamentoEmMemoria {
    async fn gravar(&self, caminho: &str, mime: &'static str, bytes: Vec<u8>) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        self.verificar()?;
        let n = self.gravacoes.fetch_add(1, Ordering::SeqCst) + 1;
        let limite = self.falhar_na_gravacao.load(Ordering::SeqCst);
        if limite != 0 && n >= limite {
            return Err("Armazenamento de notas indisponível.".into());
        }
        self.objetos
            .lock()
            .unwrap()
            .insert(caminho.to_string(), (mime.to_string(), bytes));
        Ok(())
    }

    async fn ler(&self, caminho: &str) -> Result<Vec<u8>, String> {
        self.verificar()?;
        self.objetos
            .lock()
            .unwrap()
            .get(caminho)
            .map(|(_, bytes)| bytes.clone())
            .ok_or_else(|| "O arquivo da nota não foi encontrado no armazenamento.".to_string())
    }

    async fn apagar(&self, caminhos: &[String]) -> Result<(), String> {
        self.verificar()?;
        let mut objetos = self.objetos.lock().unwrap();
        for caminho in caminhos {
            objetos.remove(caminho);
        }
        Ok(())
    }
}
