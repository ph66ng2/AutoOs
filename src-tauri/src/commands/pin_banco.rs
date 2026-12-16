//! PIN de cada perfil no banco (migration 0073), atrás da flag `configuracoes_sistema.pin_no_banco`.
//!
//! O PIN nunca vai ao banco em texto puro e o hash nunca volta ao app:
//! - definir: o app gera um PHC Argon2id novo (sal aleatório) e envia; o banco guarda o prefixo
//!   público (custos e sal) e um bcrypt do hash Argon2;
//! - verificar: o app lê o prefixo público (`autoos_pin_status`), recalcula o Argon2 do PIN digitado
//!   e envia só o hash calculado (a "prova"); o banco compara com o bcrypt, conta a tentativa e
//!   devolve certo/errado/bloqueado. 5 erros bloqueiam o perfil por 15 minutos em todas as máquinas.
//!
//! Nada aqui registra PIN, prova, PHC ou hash em log ou auditoria.
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, SaltString},
    Algorithm, Argon2, Params, Version,
};
use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};
use std::collections::HashSet;
use tracing::{error, warn};

/// Custos aceitos no prefixo vindo do banco. Os mesmos limites de `autoos_pin_separar_phc`:
/// um prefixo adulterado não faz este computador gastar memória demais.
const M_COST_MAX: u32 = 262_144;
const T_COST_MAX: u32 = 10;
const P_COST_MAX: u32 = 8;

const LER_FLAG_SQL: &str = "SELECT coalesce((SELECT pin_no_banco FROM configuracoes_sistema WHERE id = 1), false)";

/// Estado do PIN de um perfil no banco, sem hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StatusPinBanco {
    pub tem_pin: bool,
    /// Prefixo PHC público (`$argon2id$v=19$m=…,t=…,p=…$<sal>`), só com `tem_pin`.
    pub argon2_parametros: Option<String>,
    pub pin_versao: Option<i32>,
    pub tentativas_falhas: i32,
    pub bloqueado_ate: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verificacao {
    Certo,
    Errado { tentativas_restantes: i32 },
    Bloqueado { ate: DateTime<Utc> },
    SemPin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OrigemDefinicao {
    Definido,
    Recuperacao,
}

impl OrigemDefinicao {
    fn como_sql(self) -> &'static str {
        match self {
            OrigemDefinicao::Definido => "DEFINIDO",
            OrigemDefinicao::Recuperacao => "RECUPERACAO",
        }
    }
}

// Usado pela migração silenciosa do PR 2 e pelo `test_pin_no_banco`.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Migracao {
    /// Este hash foi o primeiro: passou a valer em todos os computadores.
    Gravado,
    /// O perfil já tinha PIN no banco; nada mudou.
    Existente,
}

/// Lê a flag. Sem a coluna (banco ainda sem a 0073) vale "desligada", como antes da migration.
pub(crate) async fn ligado(pool: &PgPool) -> Result<bool, String> {
    match sqlx::query_scalar::<_, bool>(LER_FLAG_SQL).fetch_one(pool).await {
        Ok(valor) => Ok(valor),
        Err(sqlx::Error::Database(erro)) if erro.code().as_deref() == Some("42703") => Ok(false),
        Err(erro) => Err(super::operator_errors::mapear_erro_sql(erro)),
    }
}

/// Mensagem do bloqueio, igual à do contador em memória.
pub(crate) fn mensagem_bloqueio(ate: DateTime<Utc>) -> String {
    let minutos = (ate - Utc::now()).num_minutes().max(1);
    format!("Muitas tentativas inválidas. Tente novamente em {} minuto(s).", minutos)
}

fn mapear_erro(erro: sqlx::Error) -> String {
    if let sqlx::Error::Database(ref banco) = erro {
        let mensagem = banco.message();
        if mensagem.contains("AUTOOS_PIN_PERFIL_INDISPONIVEL") {
            return "Perfil indisponível para configurar o PIN nesta empresa.".to_string();
        }
        if mensagem.contains("AUTOOS_PIN_HASH_INVALIDO") {
            return "O PIN deste computador está num formato antigo e não pode ser enviado ao banco.".to_string();
        }
    }
    super::operator_errors::mapear_erro_sql(erro)
}

pub(crate) async fn status<'e, E>(executor: E, profile_id: i32, empresa_id: i32) -> Result<StatusPinBanco, String>
where
    E: sqlx::Executor<'e, Database = sqlx::Postgres>,
{
    let (tem_pin, argon2_parametros, pin_versao, tentativas_falhas, bloqueado_ate): (
        bool,
        Option<String>,
        Option<i32>,
        i32,
        Option<DateTime<Utc>>,
    ) = sqlx::query_as(
        "SELECT tem_pin, argon2_parametros, pin_versao, tentativas_falhas, bloqueado_ate
           FROM autoos_privado.autoos_pin_status($1, $2)",
    )
    .bind(profile_id)
    .bind(empresa_id)
    .fetch_one(executor)
    .await
    .map_err(mapear_erro)?;
    Ok(StatusPinBanco { tem_pin, argon2_parametros, pin_versao, tentativas_falhas, bloqueado_ate })
}

/// IDs dos perfis com PIN no banco, nas empresas informadas.
pub(crate) async fn perfis_com_pin(pool: &PgPool, empresas: &[i32]) -> Result<HashSet<i32>, String> {
    let mut distintas: Vec<i32> = empresas.to_vec();
    distintas.sort_unstable();
    distintas.dedup();
    let ids: Vec<i32> = sqlx::query_scalar(
        "SELECT pid FROM unnest($1::int[]) AS e(id), autoos_privado.autoos_pin_perfis_com_pin(e.id) AS pid",
    )
    .bind(&distintas)
    .fetch_all(pool)
    .await
    .map_err(mapear_erro)?;
    Ok(ids.into_iter().collect())
}

/// PHC Argon2id novo do PIN (mesmo formato e custos do keyring). Fora do worker async.
pub(crate) async fn gerar_phc(pin: &str) -> Result<String, String> {
    let pin = pin.trim().to_string();
    tokio::task::spawn_blocking(move || {
        let sal = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(pin.as_bytes(), &sal)
            .map(|hash| hash.to_string())
            .map_err(|erro| {
                error!("Erro ao gerar hash Argon2 do PIN: {}", erro);
                "Erro ao proteger o PIN informado".to_string()
            })
    })
    .await
    .map_err(|_| "Erro ao proteger o PIN informado".to_string())?
}

/// Recalcula o Argon2 do PIN com o prefixo público do banco e devolve só o hash (base64 sem
/// preenchimento, 43 caracteres). Recusa prefixo fora do formato ou dos limites.
pub(crate) fn prova_do_pin(pin: &str, argon2_parametros: &str) -> Result<String, String> {
    let invalido = || "O PIN guardado no banco está num formato inesperado. Use a recuperação de PIN.".to_string();
    let parsed = PasswordHash::new(argon2_parametros).map_err(|_| invalido())?;
    if parsed.algorithm.as_str() != "argon2id" || parsed.version != Some(0x13) || parsed.hash.is_some() {
        return Err(invalido());
    }
    let params = Params::try_from(&parsed).map_err(|_| invalido())?;
    if params.m_cost() > M_COST_MAX || params.t_cost() > T_COST_MAX || params.p_cost() > P_COST_MAX {
        return Err(invalido());
    }
    let sal = parsed.salt.ok_or_else(invalido)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let calculado = argon.hash_password(pin.trim().as_bytes(), sal).map_err(|_| invalido())?;
    calculado.hash.map(|hash| hash.to_string()).ok_or_else(invalido)
}

async fn prova_fora_do_worker(pin: &str, argon2_parametros: &str) -> Result<String, String> {
    let pin = pin.to_string();
    let parametros = argon2_parametros.to_string();
    tokio::task::spawn_blocking(move || prova_do_pin(&pin, &parametros))
        .await
        .map_err(|_| "Não foi possível conferir o PIN agora. Tente de novo.".to_string())?
}

/// Confere o PIN no banco. Lê o prefixo, calcula a prova e chama a RPC; se o PIN mudou no meio
/// (DESATUALIZADO), relê uma vez. Cada chamada à RPC roda fora de transação do chamador, para
/// a tentativa errada ficar gravada.
pub(crate) async fn verificar(pool: &PgPool, profile_id: i32, empresa_id: i32, pin: &str) -> Result<Verificacao, String> {
    for _ in 0..2 {
        let estado = status(pool, profile_id, empresa_id).await?;
        if !estado.tem_pin {
            return Ok(Verificacao::SemPin);
        }
        if let Some(ate) = estado.bloqueado_ate {
            return Ok(Verificacao::Bloqueado { ate });
        }
        let parametros = estado.argon2_parametros.as_deref().unwrap_or_default();
        let prova = prova_fora_do_worker(pin, parametros).await?;
        let (resultado, bloqueado_ate, restantes): (String, Option<DateTime<Utc>>, Option<i32>) = sqlx::query_as(
            "SELECT resultado, bloqueado_ate, tentativas_restantes
               FROM autoos_privado.autoos_pin_verificar($1, $2, $3, $4)",
        )
        .bind(profile_id)
        .bind(empresa_id)
        .bind(estado.pin_versao)
        .bind(&prova)
        .fetch_one(pool)
        .await
        .map_err(mapear_erro)?;
        match resultado.as_str() {
            "CERTO" => return Ok(Verificacao::Certo),
            "ERRADO" => return Ok(Verificacao::Errado { tentativas_restantes: restantes.unwrap_or(0) }),
            "BLOQUEADO" => {
                return Ok(Verificacao::Bloqueado { ate: bloqueado_ate.unwrap_or_else(Utc::now) });
            }
            "SEM_PIN" => return Ok(Verificacao::SemPin),
            "DESATUALIZADO" => continue,
            outro => {
                warn!(resultado = outro, "Resposta inesperada da verificação de PIN no banco");
                return Err("Não foi possível conferir o PIN agora. Tente de novo.".to_string());
            }
        }
    }
    Err("O PIN deste perfil acabou de mudar em outro computador. Tente de novo.".to_string())
}

/// Define ou troca o PIN no banco dentro da conexão/transação do chamador. Devolve a versão.
pub(crate) async fn definir(
    conn: &mut PgConnection,
    profile_id: i32,
    empresa_id: i32,
    pin: &str,
    origem: OrigemDefinicao,
    ator: Option<i32>,
) -> Result<i32, String> {
    let phc = gerar_phc(pin).await?;
    sqlx::query_scalar("SELECT autoos_privado.autoos_pin_definir($1, $2, $3, $4, $5)")
        .bind(profile_id)
        .bind(empresa_id)
        .bind(&phc)
        .bind(origem.como_sql())
        .bind(ator)
        .fetch_one(conn)
        .await
        .map_err(mapear_erro)
}

/// Envia ao banco o hash Argon2 (PHC) que já está no keyring. Grava só se o perfil ainda não tem
/// PIN no banco (o primeiro vence). Hashes SHA-256 legados são recusados pelo banco.
#[allow(dead_code)] // PR 2 (migração silenciosa) e `test_pin_no_banco`.
pub(crate) async fn migrar_hash(pool: &PgPool, profile_id: i32, empresa_id: i32, phc: &str) -> Result<Migracao, String> {
    let resultado: String = sqlx::query_scalar("SELECT autoos_privado.autoos_pin_migrar_hash($1, $2, $3)")
        .bind(profile_id)
        .bind(empresa_id)
        .bind(phc)
        .fetch_one(pool)
        .await
        .map_err(mapear_erro)?;
    match resultado.as_str() {
        "GRAVADO" => Ok(Migracao::Gravado),
        "EXISTENTE" => Ok(Migracao::Existente),
        _ => Err("Resposta inesperada ao migrar o PIN.".to_string()),
    }
}

/// Consome o código de uso único (já conferido por `conferir_codigo_primeiro_acesso`) e grava o
/// PIN novo, na mesma instrução. `false` quando o código deixou de valer.
pub(crate) async fn redefinir_com_codigo(
    conn: &mut PgConnection,
    profile_id: i32,
    empresa_id: i32,
    codigo_id: i32,
    pin: &str,
) -> Result<bool, String> {
    let phc = gerar_phc(pin).await?;
    let resultado: String = sqlx::query_scalar("SELECT autoos_privado.autoos_pin_redefinir_com_codigo($1, $2, $3, $4)")
        .bind(profile_id)
        .bind(empresa_id)
        .bind(codigo_id)
        .bind(&phc)
        .fetch_one(conn)
        .await
        .map_err(mapear_erro)?;
    Ok(resultado == "REDEFINIDO")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prova_recalcula_o_hash_de_um_phc_do_keyring() {
        let sal = SaltString::generate(&mut OsRng);
        let phc = Argon2::default().hash_password(b"2580", &sal).unwrap().to_string();
        let (prefixo, hash) = phc.rsplit_once('$').unwrap();
        assert_eq!(prova_do_pin("2580", prefixo).unwrap(), hash);
        assert_eq!(prova_do_pin(" 2580 ", prefixo).unwrap(), hash);
        assert_ne!(prova_do_pin("2581", prefixo).unwrap(), hash);
        assert_eq!(hash.len(), 43);
    }

    #[test]
    fn prova_recusa_prefixo_fora_do_formato_ou_dos_limites() {
        let sal = SaltString::generate(&mut OsRng);
        let phc = Argon2::default().hash_password(b"2580", &sal).unwrap().to_string();
        // Com o hash junto, não é um prefixo: recusado.
        assert!(prova_do_pin("2580", &phc).is_err());
        assert!(prova_do_pin("2580", "e3b0c44298fc1c149afbf4c8996fb924").is_err());
        assert!(prova_do_pin("2580", "$argon2i$v=19$m=19456,t=2,p=1$c2FsdHNhbHRzYWx0c2FsdA").is_err());
        assert!(prova_do_pin("2580", "$argon2id$v=19$m=4194304,t=2,p=1$c2FsdHNhbHRzYWx0c2FsdA").is_err());
        assert!(prova_do_pin("2580", "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHRzYWx0c2FsdA").is_ok());
    }

    #[tokio::test]
    async fn phc_gerado_tem_o_formato_aceito_pelo_banco() {
        let phc = gerar_phc(" 2580 ").await.unwrap();
        assert!(phc.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
        let (prefixo, hash) = phc.rsplit_once('$').unwrap();
        assert_eq!(prova_do_pin("2580", prefixo).unwrap(), hash);
    }

    #[test]
    fn mensagem_de_bloqueio_igual_a_do_contador_local() {
        let msg = mensagem_bloqueio(Utc::now() + chrono::Duration::minutes(15));
        assert!(msg.starts_with("Muitas tentativas inválidas. Tente novamente em "));
    }
}
