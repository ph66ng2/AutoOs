//! SMTP e token do bot do suporte (Slack) guardados uma vez por empresa no banco compartilhado
//! (`autoos_privado.config_integracoes_empresa`, migration 0068).
//!
//! Os segredos (senha SMTP, token do Slack) são cifrados aqui com XChaCha20-Poly1305 antes de
//! ir ao banco: nonce aleatório de 24 bytes por gravação e dado associado (AAD) que amarra a
//! empresa, o campo e a versão da chave. A senha SMTP amarra também host, porta, TLS e usuário:
//! trocar o servidor direto no banco invalida a senha em vez de mandá-la a outro destino.
//!
//! A chave (32 bytes) vem de `AUTOOS_CONFIG_ENCRYPTION_KEY` em tempo de execução (dev e testes)
//! ou do secret de mesmo nome compilado no instalador (`COMPILE_TIME_CONFIG_ENCRYPTION_KEY`).
//! Formato: base64 ou hex de 32 bytes, com prefixo opcional `v<N>:` para a versão (padrão 1).
//! Sem chave, a configuração da empresa fica indisponível neste computador e o app usa o cofre
//! local, como antes. A chave não é credencial de SMTP/Slack: nenhum segredo de integração vem
//! no instalador; a configuração da empresa no banco é o único caminho central. Nada aqui grava segredo em texto puro, devolve segredo ao frontend ou
//! escreve segredo em log/auditoria/mensagem de erro.

use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use chrono::{DateTime, Utc};
use rand::RngCore;
use serde::Serialize;
use sqlx::FromRow;
use tracing::warn;
use zeroize::Zeroizing;

pub(crate) const VARIAVEL_CHAVE: &str = "AUTOOS_CONFIG_ENCRYPTION_KEY";
const TAMANHO_NONCE: usize = 24;
const TAMANHO_ETIQUETA: usize = 16;

// ─── Chave ───────────────────────────────────────────────

/// Chave de cifra da configuração por empresa. Sem `Debug` derivado: o valor nunca aparece em
/// log; os bytes são zerados ao sair de escopo.
pub(crate) struct ChaveConfig {
    versao: i16,
    bytes: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for ChaveConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChaveConfig").field("versao", &self.versao).finish_non_exhaustive()
    }
}

impl ChaveConfig {
    pub(crate) fn versao(&self) -> i16 {
        self.versao
    }
}

/// Motivo (sem o valor da chave) de a configuração da empresa não poder ser lida ou gravada aqui.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChaveIndisponivel {
    Ausente,
    Invalida,
}

impl ChaveIndisponivel {
    pub(crate) fn mensagem(&self) -> &'static str {
        match self {
            Self::Ausente => "este computador não tem a chave de criptografia da configuração (instalador sem AUTOOS_CONFIG_ENCRYPTION_KEY)",
            Self::Invalida => "a chave de criptografia deste computador é inválida (AUTOOS_CONFIG_ENCRYPTION_KEY precisa ter 32 bytes em base64 ou hex)",
        }
    }
}

/// Interpreta `[v<N>:]<base64 ou hex de 32 bytes>`. Erros não repetem o texto recebido.
pub(crate) fn interpretar_chave(texto: &str) -> Result<ChaveConfig, ChaveIndisponivel> {
    let texto = texto.trim();
    if texto.is_empty() {
        return Err(ChaveIndisponivel::Ausente);
    }
    let (versao, material) = match texto.split_once(':') {
        Some((prefixo, resto)) if prefixo.starts_with('v') => {
            let versao = prefixo[1..].parse::<i16>().map_err(|_| ChaveIndisponivel::Invalida)?;
            if versao < 1 {
                return Err(ChaveIndisponivel::Invalida);
            }
            (versao, resto.trim())
        }
        _ => (1, texto),
    };
    let decodificada = Zeroizing::new(if material.len() == 64 && material.chars().all(|c| c.is_ascii_hexdigit()) {
        hex::decode(material).map_err(|_| ChaveIndisponivel::Invalida)?
    } else {
        base64::engine::general_purpose::STANDARD
            .decode(material)
            .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(material))
            .map_err(|_| ChaveIndisponivel::Invalida)?
    });
    if decodificada.len() != 32 {
        return Err(ChaveIndisponivel::Invalida);
    }
    let mut bytes = Zeroizing::new([0u8; 32]);
    bytes.copy_from_slice(&decodificada);
    Ok(ChaveConfig { versao, bytes })
}

/// Chave em uso: a variável de ambiente (dev/testes) vale mais que a do instalador.
pub(crate) fn chave_atual() -> Result<ChaveConfig, ChaveIndisponivel> {
    let ambiente = std::env::var(VARIAVEL_CHAVE).ok().map(Zeroizing::new);
    match ambiente.as_deref().map(|valor| valor.trim()).filter(|valor| !valor.is_empty()) {
        Some(valor) => interpretar_chave(valor),
        None => option_env!("COMPILE_TIME_CONFIG_ENCRYPTION_KEY")
            .ok_or(ChaveIndisponivel::Ausente)
            .and_then(interpretar_chave),
    }
}

// ─── Cifra ───────────────────────────────────────────────

/// Campo cifrado. Entra no dado associado: o texto cifrado de um campo (ou de outra empresa)
/// não decifra em outro lugar.
pub(crate) enum CampoSecreto<'a> {
    SenhaSmtp { host: &'a str, porta: u16, usa_tls: bool, usuario: &'a str },
    TokenSlack,
}

fn dado_associado(empresa_id: i32, campo: &CampoSecreto<'_>, versao: i16) -> Vec<u8> {
    let base = format!("autoos/config_integracoes_empresa/v1|empresa={empresa_id}|chave={versao}");
    match campo {
        CampoSecreto::SenhaSmtp { host, porta, usa_tls, usuario } => format!(
            "{base}|campo=smtp_senha|host={}|porta={porta}|tls={usa_tls}|usuario={}",
            host.trim().to_ascii_lowercase(),
            usuario.trim(),
        ),
        CampoSecreto::TokenSlack => format!("{base}|campo=slack_token"),
    }
    .into_bytes()
}

/// Cifra `texto` para gravar no banco: `nonce (24) || cifrado+etiqueta`.
pub(crate) fn cifrar(chave: &ChaveConfig, empresa_id: i32, campo: &CampoSecreto<'_>, texto: &str) -> Result<Vec<u8>, String> {
    let cifra = XChaCha20Poly1305::new_from_slice(chave.bytes.as_ref()).map_err(|_| "Chave de criptografia inválida.".to_string())?;
    let mut nonce = [0u8; TAMANHO_NONCE];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let aad = dado_associado(empresa_id, campo, chave.versao);
    let cifrado = cifra
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: texto.as_bytes(), aad: &aad })
        .map_err(|_| "Não foi possível cifrar a configuração.".to_string())?;
    let mut saida = Vec::with_capacity(TAMANHO_NONCE + cifrado.len());
    saida.extend_from_slice(&nonce);
    saida.extend_from_slice(&cifrado);
    Ok(saida)
}

/// Decifra o que `cifrar` gravou. Falha (sem detalhes) se a chave, a versão, a empresa, o
/// campo ou os dados amarrados não forem os mesmos da gravação.
pub(crate) fn decifrar(
    chave: &ChaveConfig,
    versao_gravada: i16,
    empresa_id: i32,
    campo: &CampoSecreto<'_>,
    gravado: &[u8],
) -> Result<String, String> {
    if versao_gravada != chave.versao {
        return Err(format!(
            "o segredo foi cifrado com a versão {versao_gravada} da chave e este computador tem a versão {}",
            chave.versao
        ));
    }
    if gravado.len() <= TAMANHO_NONCE + TAMANHO_ETIQUETA {
        return Err("o segredo gravado está incompleto".to_string());
    }
    let cifra = XChaCha20Poly1305::new_from_slice(chave.bytes.as_ref()).map_err(|_| "chave de criptografia inválida".to_string())?;
    let (nonce, cifrado) = gravado.split_at(TAMANHO_NONCE);
    let aad = dado_associado(empresa_id, campo, versao_gravada);
    let aberto = Zeroizing::new(
        cifra
            .decrypt(XNonce::from_slice(nonce), Payload { msg: cifrado, aad: &aad })
            .map_err(|_| "o segredo não confere com a chave ou com os dados da empresa (foi alterado ou é de outra configuração)".to_string())?,
    );
    String::from_utf8(aberto.to_vec()).map_err(|_| "o segredo gravado não é texto válido".to_string())
}

// ─── Origem e precedência ────────────────────────────────

/// De onde veio a configuração em uso neste computador.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OrigemConfig {
    Empresa,
    Computador,
}

/// Precedência: (1) configuração da empresa no banco; (2) cofre deste computador (legado), só
/// quando a empresa não tem configuração ou ela não pode ser decifrada aqui.
pub(crate) fn escolher_origem<T>(empresa: Option<T>, computador: Option<T>) -> Option<(T, OrigemConfig)> {
    empresa
        .map(|valor| (valor, OrigemConfig::Empresa))
        .or_else(|| computador.map(|valor| (valor, OrigemConfig::Computador)))
}

/// O que a tela de Configurações mostra sobre a origem (nunca o segredo).
#[derive(Debug, Clone, Default, Serialize)]
pub struct DetalhesOrigem {
    /// Origem da configuração em uso neste computador (`null`: nenhuma).
    pub origem: Option<OrigemConfig>,
    /// A empresa tem o segredo gravado (cifrado) no banco.
    pub empresa_configurada: bool,
    /// Este computador consegue decifrar a configuração da empresa.
    pub empresa_disponivel: bool,
    /// Por que a configuração da empresa não pode ser usada aqui.
    pub empresa_indisponivel_motivo: Option<String>,
    pub empresa_atualizado_em: Option<String>,
    pub empresa_atualizado_por: Option<String>,
    /// O cofre deste computador tem a configuração (com senha/token).
    pub neste_computador: bool,
    /// Este computador tem a chave e pode gravar a configuração da empresa.
    pub chave_disponivel: bool,
}

// ─── Banco ───────────────────────────────────────────────

/// Linha da empresa. Sem `Debug`: carrega textos cifrados e não deve parar em log.
#[derive(FromRow, Default)]
pub(crate) struct LinhaConfigEmpresa {
    pub smtp_host: Option<String>,
    pub smtp_porta: Option<i32>,
    pub smtp_usa_tls: Option<bool>,
    pub smtp_usuario: Option<String>,
    pub smtp_remetente_nome: Option<String>,
    pub smtp_remetente_email: Option<String>,
    pub smtp_senha_cifrada: Option<Vec<u8>>,
    pub smtp_senha_versao_chave: Option<i16>,
    pub smtp_atualizado_em: Option<DateTime<Utc>>,
    pub smtp_atualizado_por: Option<String>,
    pub slack_token_cifrado: Option<Vec<u8>>,
    pub slack_token_versao_chave: Option<i16>,
    pub slack_atualizado_em: Option<DateTime<Utc>>,
    pub slack_atualizado_por: Option<String>,
}

pub(crate) fn timestamp_integracao_para_tela(valor: DateTime<Utc>) -> String {
    valor.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
}

const ERRO_TABELA_AUSENTE: &str =
    "o banco ainda não tem a configuração por empresa (aplique a migration 0068)";

fn mensagem_erro_banco(erro: &sqlx::Error) -> String {
    match erro.as_database_error().and_then(|e| e.code()).as_deref() {
        Some("42P01") | Some("3F000") => ERRO_TABELA_AUSENTE.to_string(),
        Some("42501") => "o usuário do banco deste computador não tem acesso à configuração por empresa".to_string(),
        _ => "não foi possível ler a configuração da empresa no banco".to_string(),
    }
}

/// Lê a linha da empresa. O erro já vem sem detalhes do banco (para tela e log).
pub(crate) async fn ler_linha(pool: &sqlx::PgPool, empresa_id: i32) -> Result<Option<LinhaConfigEmpresa>, String> {
    sqlx::query_as::<_, LinhaConfigEmpresa>(
        "SELECT smtp_host, smtp_porta, smtp_usa_tls, smtp_usuario, smtp_remetente_nome, smtp_remetente_email,
                smtp_senha_cifrada, smtp_senha_versao_chave, smtp_atualizado_em, smtp_atualizado_por,
                slack_token_cifrado, slack_token_versao_chave, slack_atualizado_em, slack_atualizado_por
         FROM autoos_privado.config_integracoes_empresa WHERE empresa_id = $1",
    )
    .bind(empresa_id)
    .fetch_optional(pool)
    .await
    .map_err(|erro| {
        let mensagem = mensagem_erro_banco(&erro);
        warn!("Configuração de integrações da empresa indisponível: {mensagem}");
        mensagem
    })
}

/// Garante e trava a linha estável da empresa antes de validar qualquer segredo existente.
/// A linha recém-criada só persiste se a transação chamadora fizer commit; em erro ou conflito,
/// o rollback também a remove. Todos os campos de integração são nullable e `criado_em` tem
/// default, então a linha vazia equivale a uma empresa ainda sem integrações configuradas.
pub(crate) async fn travar_linha<'a>(
    tx: &mut sqlx::Transaction<'a, sqlx::Postgres>,
    empresa_id: i32,
) -> Result<Option<LinhaConfigEmpresa>, String> {
    sqlx::query(
        "INSERT INTO autoos_privado.config_integracoes_empresa (empresa_id) VALUES ($1)
         ON CONFLICT (empresa_id) DO NOTHING",
    )
    .bind(empresa_id)
    .execute(&mut **tx)
    .await
    .map_err(|erro| mensagem_erro_banco(&erro))?;
    sqlx::query_as::<_, LinhaConfigEmpresa>(
        "SELECT smtp_host, smtp_porta, smtp_usa_tls, smtp_usuario, smtp_remetente_nome, smtp_remetente_email,
                smtp_senha_cifrada, smtp_senha_versao_chave, smtp_atualizado_em, smtp_atualizado_por,
                slack_token_cifrado, slack_token_versao_chave, slack_atualizado_em, slack_atualizado_por
         FROM autoos_privado.config_integracoes_empresa WHERE empresa_id = $1 FOR UPDATE",
    )
    .bind(empresa_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|erro| mensagem_erro_banco(&erro))
}

/// SMTP da empresa já pronto para uso (senha aberta só em memória).
pub(crate) struct SmtpDaEmpresa {
    pub host: String,
    pub port: u16,
    pub use_tls: bool,
    pub username: String,
    pub from_name: String,
    pub from_email: String,
    pub password: String,
}

impl std::fmt::Debug for SmtpDaEmpresa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpDaEmpresa")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("use_tls", &self.use_tls)
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

/// Campos públicos do SMTP da empresa (sem senha), quando o servidor está completo.
pub(crate) struct SmtpPublico {
    pub host: String,
    pub port: u16,
    pub use_tls: bool,
    pub username: String,
    pub from_name: String,
    pub from_email: String,
}

impl LinhaConfigEmpresa {
    /// Recusa misturar chaves dentro da mesma linha de empresa. A chamada deve ocorrer
    /// enquanto a linha está travada para atualização, antes de qualquer gravação.
    pub(crate) fn validar_chave_integracoes(&self, empresa_id: i32, chave: &ChaveConfig) -> Result<(), String> {
        let smtp_invalido = self.smtp_senha_cifrada.is_some()
            && !matches!(self.abrir_smtp(empresa_id, Ok(chave)), Ok(Some(_)));
        let slack_invalido = self.slack_token_cifrado.is_some()
            && !matches!(self.abrir_token_slack(empresa_id, Ok(chave)), Ok(Some(_)));
        if smtp_invalido || slack_invalido {
            let campos = match (smtp_invalido, slack_invalido) {
                (true, true) => "senha SMTP e token Slack",
                (true, false) => "senha SMTP",
                (false, true) => "token Slack",
                (false, false) => unreachable!(),
            };
            return Err(format!("Não é possível gravar nesta empresa: a configuração da empresa ({campos}) foi cifrada com outra chave. Este computador não pode gravar nela para não misturar chaves; use um computador com a chave correta."));
        }
        Ok(())
    }

    pub(crate) fn smtp_publico(&self) -> Option<SmtpPublico> {
        Some(SmtpPublico {
            host: self.smtp_host.clone()?,
            port: u16::try_from(self.smtp_porta?).ok()?,
            use_tls: self.smtp_usa_tls?,
            username: self.smtp_usuario.clone()?,
            from_name: self.smtp_remetente_nome.clone()?,
            from_email: self.smtp_remetente_email.clone()?,
        })
    }

    pub(crate) fn smtp_configurado(&self) -> bool {
        self.smtp_senha_cifrada.is_some() && self.smtp_publico().is_some()
    }

    /// Abre o SMTP da empresa. `Ok(None)`: a empresa não tem SMTP. `Err`: tem, mas este
    /// computador não consegue usá-lo (motivo sem segredo).
    pub(crate) fn abrir_smtp(&self, empresa_id: i32, chave: Result<&ChaveConfig, &ChaveIndisponivel>) -> Result<Option<SmtpDaEmpresa>, String> {
        let (Some(publico), Some(cifrada), Some(versao)) = (self.smtp_publico(), self.smtp_senha_cifrada.as_deref(), self.smtp_senha_versao_chave) else {
            return Ok(None);
        };
        let chave = chave.map_err(|motivo| motivo.mensagem().to_string())?;
        let campo = CampoSecreto::SenhaSmtp { host: &publico.host, porta: publico.port, usa_tls: publico.use_tls, usuario: &publico.username };
        let password = decifrar(chave, versao, empresa_id, &campo, cifrada)?;
        Ok(Some(SmtpDaEmpresa {
            host: publico.host,
            port: publico.port,
            use_tls: publico.use_tls,
            username: publico.username,
            from_name: publico.from_name,
            from_email: publico.from_email,
            password,
        }))
    }

    /// Abre o token do Slack da empresa (mesmas regras de `abrir_smtp`).
    pub(crate) fn abrir_token_slack(&self, empresa_id: i32, chave: Result<&ChaveConfig, &ChaveIndisponivel>) -> Result<Option<String>, String> {
        let (Some(cifrado), Some(versao)) = (self.slack_token_cifrado.as_deref(), self.slack_token_versao_chave) else {
            return Ok(None);
        };
        let chave = chave.map_err(|motivo| motivo.mensagem().to_string())?;
        decifrar(chave, versao, empresa_id, &CampoSecreto::TokenSlack, cifrado).map(Some)
    }
}

/// Grava o SMTP da empresa com a senha já em texto (só em memória), cifrando aqui.
pub(crate) async fn gravar_smtp<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    empresa_id: i32,
    smtp: &SmtpDaEmpresa,
    chave: &ChaveConfig,
    autor: &str,
    token: Option<DateTime<Utc>>,
) -> Result<(), String> {
    let campo = CampoSecreto::SenhaSmtp { host: &smtp.host, porta: smtp.port, usa_tls: smtp.use_tls, usuario: &smtp.username };
    let cifrada = cifrar(chave, empresa_id, &campo, &smtp.password)?;
    let resultado = sqlx::query(
        "INSERT INTO autoos_privado.config_integracoes_empresa
            (empresa_id, smtp_host, smtp_porta, smtp_usa_tls, smtp_usuario, smtp_remetente_nome,
             smtp_remetente_email, smtp_senha_cifrada, smtp_senha_versao_chave, smtp_atualizado_em, smtp_atualizado_por)
         SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, GREATEST(now(), COALESCE($11::timestamptz, '-infinity') + interval '1 microsecond'), $10
         WHERE $11::timestamptz IS NULL OR EXISTS (
             SELECT 1 FROM autoos_privado.config_integracoes_empresa atual
             WHERE atual.empresa_id = $1 AND atual.smtp_atualizado_em IS NOT DISTINCT FROM $11::timestamptz
         )
         ON CONFLICT (empresa_id) DO UPDATE SET
            smtp_host = EXCLUDED.smtp_host,
            smtp_porta = EXCLUDED.smtp_porta,
            smtp_usa_tls = EXCLUDED.smtp_usa_tls,
            smtp_usuario = EXCLUDED.smtp_usuario,
            smtp_remetente_nome = EXCLUDED.smtp_remetente_nome,
            smtp_remetente_email = EXCLUDED.smtp_remetente_email,
            smtp_senha_cifrada = EXCLUDED.smtp_senha_cifrada,
            smtp_senha_versao_chave = EXCLUDED.smtp_senha_versao_chave,
            smtp_atualizado_em = EXCLUDED.smtp_atualizado_em,
            smtp_atualizado_por = EXCLUDED.smtp_atualizado_por
         WHERE autoos_privado.config_integracoes_empresa.smtp_atualizado_em IS NOT DISTINCT FROM $11::timestamptz",
    )
    .bind(empresa_id)
    .bind(&smtp.host)
    .bind(i32::from(smtp.port))
    .bind(smtp.use_tls)
    .bind(&smtp.username)
    .bind(&smtp.from_name)
    .bind(&smtp.from_email)
    .bind(cifrada)
    .bind(chave.versao)
    .bind(autor)
    .bind(token)
    .execute(executor)
    .await
    .map_err(|erro| format!("Não foi possível gravar a configuração da empresa: {}.", mensagem_erro_banco(&erro)))?;
    if resultado.rows_affected() == 0 {
        return Err("Conflito de concorrência: a configuração SMTP da empresa foi alterada em outro computador. Recarregue antes de salvar novamente.".to_string());
    }
    Ok(())
}

/// Grava o token do bot do suporte da empresa, cifrando aqui.
pub(crate) async fn gravar_token_slack<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    empresa_id: i32,
    token: &str,
    chave: &ChaveConfig,
    autor: &str,
    token_esperado: Option<DateTime<Utc>>,
) -> Result<(), String> {
    let cifrado = cifrar(chave, empresa_id, &CampoSecreto::TokenSlack, token)?;
    let resultado = sqlx::query(
        "INSERT INTO autoos_privado.config_integracoes_empresa
            (empresa_id, slack_token_cifrado, slack_token_versao_chave, slack_atualizado_em, slack_atualizado_por)
         SELECT $1, $2, $3, GREATEST(now(), COALESCE($5::timestamptz, '-infinity') + interval '1 microsecond'), $4
         WHERE $5::timestamptz IS NULL OR EXISTS (
             SELECT 1 FROM autoos_privado.config_integracoes_empresa atual
             WHERE atual.empresa_id = $1 AND atual.slack_atualizado_em IS NOT DISTINCT FROM $5::timestamptz
         )
         ON CONFLICT (empresa_id) DO UPDATE SET
            slack_token_cifrado = EXCLUDED.slack_token_cifrado,
            slack_token_versao_chave = EXCLUDED.slack_token_versao_chave,
            slack_atualizado_em = EXCLUDED.slack_atualizado_em,
            slack_atualizado_por = EXCLUDED.slack_atualizado_por
         WHERE autoos_privado.config_integracoes_empresa.slack_atualizado_em IS NOT DISTINCT FROM $5::timestamptz",
    )
    .bind(empresa_id)
    .bind(cifrado)
    .bind(chave.versao)
    .bind(autor)
    .bind(token_esperado)
    .execute(executor)
    .await
    .map_err(|erro| format!("Não foi possível gravar a configuração da empresa: {}.", mensagem_erro_banco(&erro)))?;
    if resultado.rows_affected() == 0 {
        return Err("Conflito de concorrência: o token do Slack da empresa foi alterado em outro computador. Recarregue antes de salvar novamente.".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn chave(versao: i16, byte: u8) -> ChaveConfig {
        ChaveConfig { versao, bytes: Zeroizing::new([byte; 32]) }
    }

    const SMTP: CampoSecreto<'static> = CampoSecreto::SenhaSmtp { host: "smtp.exemplo.test", porta: 465, usa_tls: true, usuario: "envio@exemplo.test" };

    #[test]
    fn timestamp_smtp_preserva_microssegundos_na_ida_e_volta() {
        let valor = DateTime::parse_from_rfc3339("2026-12-04T12:34:56.123456Z").unwrap().with_timezone(&Utc);
        let texto = timestamp_integracao_para_tela(valor);
        assert_eq!(texto, "2026-12-04T12:34:56.123456Z");
        assert_eq!(DateTime::parse_from_rfc3339(&texto).unwrap().with_timezone(&Utc), valor);
    }

    #[test]
    fn cifra_e_decifra_ida_e_volta() {
        let chave = chave(1, 7);
        let gravado = cifrar(&chave, 3, &SMTP, "senha-ficticia").unwrap();
        assert!(!gravado.windows(14).any(|janela| janela == b"senha-ficticia"));
        assert_eq!(decifrar(&chave, 1, 3, &SMTP, &gravado).unwrap(), "senha-ficticia");
        let token = cifrar(&chave, 3, &CampoSecreto::TokenSlack, "xoxb-ficticio").unwrap();
        assert_eq!(decifrar(&chave, 1, 3, &CampoSecreto::TokenSlack, &token).unwrap(), "xoxb-ficticio");
    }

    #[test]
    fn nonce_novo_a_cada_gravacao() {
        let chave = chave(1, 7);
        let a = cifrar(&chave, 3, &SMTP, "mesma").unwrap();
        let b = cifrar(&chave, 3, &SMTP, "mesma").unwrap();
        assert_ne!(a[..TAMANHO_NONCE], b[..TAMANHO_NONCE]);
        assert_ne!(a, b);
    }

    #[test]
    fn dado_associado_errado_nao_decifra() {
        let chave = chave(1, 7);
        let gravado = cifrar(&chave, 3, &SMTP, "senha-ficticia").unwrap();
        // Outra empresa.
        assert!(decifrar(&chave, 1, 4, &SMTP, &gravado).is_err());
        // Outro campo (ciphertext da senha colado no lugar do token).
        assert!(decifrar(&chave, 1, 3, &CampoSecreto::TokenSlack, &gravado).is_err());
        // Servidor trocado direto no banco.
        for outro in [
            CampoSecreto::SenhaSmtp { host: "smtp.atacante.test", porta: 465, usa_tls: true, usuario: "envio@exemplo.test" },
            CampoSecreto::SenhaSmtp { host: "smtp.exemplo.test", porta: 25, usa_tls: true, usuario: "envio@exemplo.test" },
            CampoSecreto::SenhaSmtp { host: "smtp.exemplo.test", porta: 465, usa_tls: false, usuario: "envio@exemplo.test" },
            CampoSecreto::SenhaSmtp { host: "smtp.exemplo.test", porta: 465, usa_tls: true, usuario: "outro@exemplo.test" },
        ] {
            assert!(decifrar(&chave, 1, 3, &outro, &gravado).is_err());
        }
        // Outra chave, outra versão, byte adulterado, conteúdo truncado.
        assert!(decifrar(&super::testes::chave(1, 8), 1, 3, &SMTP, &gravado).is_err());
        assert!(decifrar(&super::testes::chave(2, 7), 1, 3, &SMTP, &gravado).is_err());
        let mut adulterado = gravado.clone();
        *adulterado.last_mut().unwrap() ^= 1;
        assert!(decifrar(&chave, 1, 3, &SMTP, &adulterado).is_err());
        assert!(decifrar(&chave, 1, 3, &SMTP, &gravado[..TAMANHO_NONCE + 4]).is_err());
    }

    #[test]
    fn erros_de_decifra_nao_repetem_o_segredo() {
        let chave = chave(1, 7);
        let gravado = cifrar(&chave, 3, &SMTP, "senha-ficticia").unwrap();
        let erro = decifrar(&chave, 1, 4, &SMTP, &gravado).unwrap_err();
        assert!(!erro.contains("senha-ficticia"));
        assert!(!format!("{:?}", chave).contains("7"));
    }

    #[test]
    fn interpreta_chave_em_base64_hex_e_com_versao() {
        let base64 = base64::engine::general_purpose::STANDARD.encode([9u8; 32]);
        assert_eq!(interpretar_chave(&base64).unwrap().versao(), 1);
        assert_eq!(interpretar_chave(&format!("v3:{base64}")).unwrap().versao(), 3);
        assert_eq!(interpretar_chave(&"ab".repeat(32)).unwrap().versao(), 1);
        assert_eq!(interpretar_chave("").unwrap_err(), ChaveIndisponivel::Ausente);
        for invalida in ["curta", "v0:AAAA", "vx:AAAA", &base64::engine::general_purpose::STANDARD.encode([1u8; 16])] {
            assert_eq!(interpretar_chave(invalida).unwrap_err(), ChaveIndisponivel::Invalida);
        }
        // Mesma chave em base64 e hex decifra igual.
        let a = interpretar_chave(&base64).unwrap();
        let b = interpretar_chave(&"09".repeat(32)).unwrap();
        let gravado = cifrar(&a, 1, &CampoSecreto::TokenSlack, "xoxb-ficticio").unwrap();
        assert_eq!(decifrar(&b, 1, 1, &CampoSecreto::TokenSlack, &gravado).unwrap(), "xoxb-ficticio");
    }

    #[test]
    fn precedencia_das_origens() {
        use OrigemConfig::*;
        // A empresa vem primeiro; o cofre local só vale sem configuração da empresa utilizável.
        assert_eq!(escolher_origem(Some("emp"), Some("pc")), Some(("emp", Empresa)));
        assert_eq!(escolher_origem(None, Some("pc")), Some(("pc", Computador)));
        assert_eq!(escolher_origem(Some("emp"), None), Some(("emp", Empresa)));
        assert_eq!(escolher_origem::<&str>(None, None), None);
    }

    #[test]
    fn linha_sem_chave_fica_indisponivel_e_sem_segredo() {
        let chave = chave(1, 7);
        let linha = LinhaConfigEmpresa {
            slack_token_cifrado: Some(cifrar(&chave, 5, &CampoSecreto::TokenSlack, "xoxb-ficticio").unwrap()),
            slack_token_versao_chave: Some(1),
            ..Default::default()
        };
        let erro = linha.abrir_token_slack(5, Err(&ChaveIndisponivel::Ausente)).unwrap_err();
        assert!(erro.contains("AUTOOS_CONFIG_ENCRYPTION_KEY"));
        assert_eq!(linha.abrir_token_slack(5, Ok(&chave)).unwrap().as_deref(), Some("xoxb-ficticio"));
        assert!(linha.abrir_smtp(5, Ok(&chave)).unwrap().is_none());
        assert!(LinhaConfigEmpresa::default().abrir_token_slack(5, Err(&ChaveIndisponivel::Ausente)).unwrap().is_none());
    }

    #[test]
    fn validacao_de_gravacao_exige_chave_comum_aos_segredos_da_linha() {
        let chave_a = chave(1, 7);
        let chave_b = chave(1, 8);
        let linha = LinhaConfigEmpresa {
            smtp_host: Some("smtp.exemplo.test".into()),
            smtp_porta: Some(465),
            smtp_usa_tls: Some(true),
            smtp_usuario: Some("envio@exemplo.test".into()),
            smtp_remetente_nome: Some("Loja".into()),
            smtp_remetente_email: Some("envio@exemplo.test".into()),
            smtp_senha_cifrada: Some(cifrar(&chave_a, 5, &SMTP, "senha-ficticia").unwrap()),
            smtp_senha_versao_chave: Some(1),
            slack_token_cifrado: Some(cifrar(&chave_a, 5, &CampoSecreto::TokenSlack, "xoxb-ficticio").unwrap()),
            slack_token_versao_chave: Some(1),
            ..Default::default()
        };
        assert!(linha.validar_chave_integracoes(5, &chave_a).is_ok());
        let erro = linha.validar_chave_integracoes(5, &chave_b).unwrap_err();
        assert!(erro.contains("senha SMTP e token Slack"));
        assert!(!erro.contains("senha-ficticia") && !erro.contains("xoxb-ficticio"));
        assert!(LinhaConfigEmpresa::default().validar_chave_integracoes(5, &chave_b).is_ok());
    }

    #[test]
    fn smtp_da_empresa_nao_mostra_senha_no_debug() {
        let smtp = SmtpDaEmpresa {
            host: "smtp.exemplo.test".into(),
            port: 465,
            use_tls: true,
            username: "envio@exemplo.test".into(),
            from_name: "Loja".into(),
            from_email: "envio@exemplo.test".into(),
            password: "senha-ficticia".into(),
        };
        assert!(!format!("{smtp:?}").contains("senha-ficticia"));
    }
}
