use crate::commands::types::{LoginEmpresaResult, RegistroEmpresaResult};
use crate::db::{self, get_pool};
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use chrono::{DateTime, Duration, Utc};
use keyring::Entry;
use super::cofre_passagem::{com_passagem, PassagemCofre};
use super::pin_banco;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgPool, Row};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};
use tracing::{debug, error, instrument, warn};

const KEYRING_SERVICE: &str = "autoos";
const LEGACY_KEYRING_USER: &str = "sensitive_access_pin";
const PROFILE_KEYRING_PREFIX: &str = "sensitive_access_profile_";
const SESSION_TIMEOUT_MINUTES: i64 = 15;
const MAX_UNLOCK_ATTEMPTS: u32 = 5;
const LOCKOUT_DURATION_MINUTES: i64 = 15;

pub const PERMISSION_COMMUNICATION_SETTINGS: &str = "COMMUNICATION_SETTINGS";
pub const PERMISSION_DELETE_RECORDS: &str = "DELETE_RECORDS";
pub const PERMISSION_FINANCIAL_ACTIONS: &str = "FINANCIAL_ACTIONS";
pub const PERMISSION_STOCK_CONTROL: &str = "STOCK_CONTROL";
pub const PERMISSION_MANAGE_PROFILES: &str = "MANAGE_PROFILES";
pub const PERMISSION_MANAGE_STATUS_LINKS: &str = "MANAGE_STATUS_LINKS";
pub const PERMISSION_VIEW_EXPENSES: &str = "VIEW_EXPENSES";
pub const PERMISSION_PREPARE_QUOTES: &str = "PREPARE_QUOTES";

const ALL_PERMISSIONS: [&str; 8] = [
    PERMISSION_COMMUNICATION_SETTINGS,
    PERMISSION_DELETE_RECORDS,
    PERMISSION_FINANCIAL_ACTIONS,
    PERMISSION_STOCK_CONTROL,
    PERMISSION_MANAGE_PROFILES,
    PERMISSION_MANAGE_STATUS_LINKS,
    PERMISSION_VIEW_EXPENSES,
    PERMISSION_PREPARE_QUOTES,
];

/// Trava de transição: a v0.5.6 recusa perfis não-administradores sem permissões ou com
/// permissões novas, e a lista de perfis dela fica vazia. Desligada em 10/11/2026, com toda a
/// frota na 0.6.2, junto com a migration 0048 (PREPARE_QUOTES para Técnico/Financeiro).
/// Não religar: a 0048 já grava a permissão nova em perfis não-administradores.
pub const COMPATIBILIDADE_056_ATIVA: bool = false;

const PERMISSIONS_RECONHECIDAS_056: [&str; 7] = [
    "CONFIG_SMTP",
    "CONFIG_WHATSAPP",
    PERMISSION_DELETE_RECORDS,
    PERMISSION_FINANCIAL_ACTIONS,
    PERMISSION_STOCK_CONTROL,
    PERMISSION_MANAGE_PROFILES,
    PERMISSION_VIEW_EXPENSES,
];

pub const MSG_COMPATIBILIDADE_056: &str = "Ainda há computadores na versão 0.5.6. Até todos atualizarem, perfis que não são Administrador precisam de ao menos uma permissão e não podem usar as permissões novas (Elaborar e enviar orçamentos, Links e Portal do Cliente).";

fn validar_compatibilidade_056(role: &str, permissions: &[String], ativa: bool) -> Result<(), String> {
    if !ativa || role == "ADMIN" {
        return Ok(());
    }
    let incompativel = permissions.is_empty()
        || permissions
            .iter()
            .any(|permission| !PERMISSIONS_RECONHECIDAS_056.contains(&permission.as_str()));
    if incompativel {
        return Err(MSG_COMPATIBILIDADE_056.to_string());
    }
    Ok(())
}

/// Qualquer escrita que deixe o perfil ativo (criar, editar, reativar) passa por aqui.
fn validar_perfil_ativo_056(role: &str, permissions: &[String]) -> Result<(), String> {
    validar_compatibilidade_056(role, permissions, COMPATIBILIDADE_056_ATIVA)
}

static SENSITIVE_SESSION: OnceLock<Mutex<SensitiveSession>> = OnceLock::new();
static UNLOCK_ATTEMPTS: OnceLock<Mutex<HashMap<i32, UnlockAttemptTracker>>> = OnceLock::new();
static SELECTED_PROFILE_ID: AtomicI32 = AtomicI32::new(0);
static INACTIVITY_LOCK_ENABLED: AtomicBool = AtomicBool::new(false);
static INACTIVITY_CONFIG_LOADED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Default, Clone)]
struct UnlockAttemptTracker {
    failed_attempts: u32,
    locked_until: Option<DateTime<Utc>>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct SensitiveSession {
    pub(crate) unlocked_until: Option<DateTime<Utc>>,
    pub(crate) profile_obfuscated: Option<Vec<u8>>,
    pub(crate) profile_key: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SecurityProfileSummary {
    pub id: i32,
    pub nome: String,
    pub role: String,
    pub permissions: Vec<String>,
    pub pin_configured: bool,
    pub pin_required: bool,
    pub is_default: bool,
    pub ativo: bool,
    #[serde(default)]
    pub avatar_icone: Option<String>,
    #[serde(default)]
    pub avatar_cor: Option<String>,
    #[serde(default)]
    pub tema: Option<String>,
    #[serde(default)]
    pub onboarding_pendente: bool,
    /// Permissões que o tour já apresentou. `None` = o tour nunca foi visto.
    #[serde(default)]
    pub tour_permissoes_vistas: Option<Vec<String>>,
    /// E-mail profissional; vazio em perfis antigos até alguém preencher.
    #[serde(default)]
    pub email_profissional: Option<String>,
    /// Aparece na lista de técnicos da OS.
    #[serde(default)]
    pub atende_tecnico: bool,
    /// Tipos de aviso que o perfil não quer no sino (0054). Vazio = todos.
    #[serde(default)]
    pub avisos_desligados: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PermissionGateFailure {
    SessionLocked,
    MissingPermission(Box<SecurityProfileSummary>),
}

#[derive(Debug, Serialize)]
pub struct SensitiveAccessStatus {
    pub pin_configured: bool,
    pub unlocked: bool,
    pub expires_at: Option<String>,
    pub active_profile_id: Option<i32>,
    pub active_empresa_id: Option<i32>,
    pub active_profile_name: Option<String>,
    pub active_role: Option<String>,
    pub permissions: Vec<String>,
    pub can_manage_profiles: bool,
    pub profiles: Vec<SecurityProfileSummary>,
    /// O cofre não respondeu. Com a flag ligada, quem tem `pin_configured` já tem PIN no banco.
    /// Os demais podem ter um PIN local que não foi possível consultar.
    #[serde(default)]
    pub keyring_bloqueado: bool,
    pub pin_no_banco: bool,
}

#[derive(Debug, Serialize, FromRow)]
pub struct SecurityAuditEventRow {
    pub id: i32,
    pub event_type: String,
    pub profile_id: Option<i32>,
    pub profile_name: Option<String>,
    pub details: Option<String>,
    pub success: bool,
    pub created_at: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct SecurityProfileInput {
    pub nome: String,
    pub role: String,
    pub permissions: Vec<String>,
    /// E-mail profissional (obrigatório ao criar ou editar pela Equipe).
    pub email_profissional: Option<String>,
    /// Aparece como técnico nas OS (entrada e verificação).
    pub atende_tecnico: bool,
}

/// E-mail profissional do perfil: obrigatório, minúsculo, formato simples nome@dominio.tld.
pub(crate) fn validar_email_profissional(valor: Option<&str>) -> Result<String, String> {
    let email = valor.unwrap_or("").trim().to_lowercase();
    if email.is_empty() {
        return Err("Informe o e-mail profissional do perfil.".to_string());
    }
    let valido = email.len() <= 254
        && !email.chars().any(char::is_whitespace)
        && email.matches('@').count() == 1
        && email.split_once('@').is_some_and(|(local, dominio)| {
            !local.is_empty() && dominio.contains('.') && !dominio.starts_with('.') && !dominio.ends_with('.')
        });
    if !valido {
        return Err("E-mail profissional inválido.".to_string());
    }
    Ok(email)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StoredSensitivePin {
    pin_hash: String,
    created_at: String,
}

#[derive(Debug, Clone, FromRow)]
struct SecurityProfileRecord {
    id: i32,
    empresa_id: i32,
    nome: String,
    role: String,
    permissions: String,
    pin_required: bool,
    ativo: bool,
    is_default: bool,
    criado_em: chrono::NaiveDateTime,
    avatar_icone: Option<String>,
    avatar_cor: Option<String>,
    tema: Option<String>,
    onboarding_concluido_em: Option<DateTime<Utc>>,
    tour_permissoes_vistas: Option<String>,
    email_profissional: Option<String>,
    atende_tecnico: bool,
    avisos_desligados: Vec<String>,
}

/// Colunas de `SecurityProfileRecord`. Macro para compor SQL estático com `concat!`.
macro_rules! profile_columns {
    () => {
        "id, empresa_id, nome, role, permissions, pin_required, ativo, is_default, criado_em, \
         avatar_icone, avatar_cor, tema, onboarding_concluido_em, tour_permissoes_vistas, \
         email_profissional, atende_tecnico, avisos_desligados"
    };
}

pub(crate) fn session_state() -> &'static Mutex<SensitiveSession> {
    SENSITIVE_SESSION.get_or_init(|| Mutex::new(SensitiveSession::default()))
}

fn get_keyring_entry(user: &str) -> Result<Entry, String> {
    Entry::new(KEYRING_SERVICE, user).map_err(|e| {
        error!("Erro ao criar entrada keyring do acesso sensível: {}", e);
        e.to_string()
    })
}

fn profile_keyring_user(profile_id: i32) -> String {
    format!("{}{}", PROFILE_KEYRING_PREFIX, profile_id)
}

const PIN_SALT: &str = "autoos_pin_salt_v2_7a3b9c1d";

fn unlock_attempts() -> &'static Mutex<HashMap<i32, UnlockAttemptTracker>> {
    UNLOCK_ATTEMPTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn check_unlock_lockout(profile_id: i32) -> Result<(), String> {
    let mut attempts = unlock_attempts()
        .lock()
        .map_err(|_| "Controle de tentativas de PIN indisponível".to_string())?;
    let tracker = attempts.entry(profile_id).or_default();

    if let Some(locked_until) = tracker.locked_until {
        if locked_until > Utc::now() {
            let minutes = (locked_until - Utc::now()).num_minutes().max(1);
            return Err(format!(
                "Muitas tentativas inválidas. Tente novamente em {} minuto(s).",
                minutes
            ));
        }
        tracker.failed_attempts = 0;
        tracker.locked_until = None;
    }

    Ok(())
}

fn record_unlock_failure(profile_id: i32) {
    if let Ok(mut attempts) = unlock_attempts().lock() {
        let tracker = attempts.entry(profile_id).or_default();
        tracker.failed_attempts += 1;
        if tracker.failed_attempts >= MAX_UNLOCK_ATTEMPTS {
            tracker.locked_until = Some(Utc::now() + Duration::minutes(LOCKOUT_DURATION_MINUTES));
        }
    }
}

fn reset_unlock_attempts(profile_id: i32) {
    if let Ok(mut attempts) = unlock_attempts().lock() {
        attempts.remove(&profile_id);
    }
}

fn hash_pin_argon2(pin: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(pin.trim().as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| {
            error!("Erro ao gerar hash Argon2 do PIN: {}", error);
            "Erro ao proteger o PIN informado".to_string()
        })
}

fn hash_pin_salted(pin: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(pin.as_bytes());
    hasher.update(PIN_SALT.as_bytes());
    hex::encode(hasher.finalize())
}

fn hash_pin_unsalted(pin: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(pin.as_bytes());
    hex::encode(hasher.finalize())
}

/// `verify_pin` fora do worker async: o Argon2 leva centenas de ms e prenderia o worker.
/// Mesma verificação, mesmos parâmetros; se a thread falhar, o PIN é recusado.
pub(crate) async fn verify_pin_async(pin: &str, stored: &StoredSensitivePin) -> bool {
    let pin = pin.to_string();
    let stored = stored.clone();
    tokio::task::spawn_blocking(move || verify_pin(&pin, &stored))
        .await
        .unwrap_or(false)
}

pub(crate) fn verify_pin(pin: &str, stored: &StoredSensitivePin) -> bool {
    let trimmed = pin.trim();
    if stored.pin_hash.starts_with("$argon2") {
        if let Ok(parsed) = PasswordHash::new(&stored.pin_hash) {
            return Argon2::default()
                .verify_password(trimmed.as_bytes(), &parsed)
                .is_ok();
        }
        return false;
    }
    if stored.pin_hash == hash_pin_salted(trimmed) {
        return true;
    }
    if stored.pin_hash == hash_pin_unsalted(trimmed) {
        return true;
    }
    false
}

fn hash_pin(pin: &str) -> Result<String, String> {
    hash_pin_argon2(pin)
}

fn upgrade_pin_hash_if_legacy(pin: &str, stored: &StoredSensitivePin) -> Result<Option<StoredSensitivePin>, String> {
    if stored.pin_hash.starts_with("$argon2") {
        return Ok(None);
    }
    novo_registro_pin(pin).map(Some)
}

fn regravar_pin_legado(profile_id: i32, pin: &str, stored: &StoredSensitivePin) -> Result<(), String> {
    if let Some(novo) = upgrade_pin_hash_if_legacy(pin, stored)? {
        store_profile_pin_record(profile_id, &novo)?;
    }
    Ok(())
}

fn validate_pin_format(pin: &str) -> Result<(), String> {
    let trimmed = pin.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if !(4..=8).contains(&trimmed.len()) || !trimmed.chars().all(|character| character.is_ascii_digit()) {
        return Err("PIN deve conter entre 4 e 8 dígitos numéricos".to_string());
    }

    Ok(())
}

/// Regras de um PIN **novo**. Valem só quando um PIN é criado ou trocado; conferir um PIN
/// já salvo continua usando apenas `validate_pin_format`, então PINs antigos seguem valendo.
fn validate_new_pin(pin: &str) -> Result<(), String> {
    validate_pin_format(pin)?;
    let digits = pin.trim().as_bytes();
    if digits.is_empty() {
        return Ok(());
    }
    if digits.iter().all(|digit| *digit == digits[0]) {
        return Err("O PIN não pode ter todos os números iguais (como 1111).".to_string());
    }
    let ascending = digits.windows(2).all(|pair| pair[1] == pair[0] + 1);
    let descending = digits.windows(2).all(|pair| pair[0] == pair[1] + 1);
    if ascending || descending {
        return Err("O PIN não pode ser uma sequência (como 1234 ou 4321).".to_string());
    }
    Ok(())
}

fn normalize_role(role: &str) -> Result<String, String> {
    let trimmed = role.trim();
    if trimmed.is_empty() {
        return Err("Perfil deve informar um papel válido".to_string());
    }

    Ok(trimmed
        .chars()
        .map(|character| match character {
            'a'..='z' => character.to_ascii_uppercase(),
            'A'..='Z' | '0'..='9' => character,
            ' ' | '-' => '_',
            '_' => character,
            _ => '_',
        })
        .collect())
}

fn normalize_permissions(role: &str, permissions: &[String]) -> Result<Vec<String>, String> {
    if role == "ADMIN" {
        return Ok(ALL_PERMISSIONS.iter().map(|permission| permission.to_string()).collect());
    }

    let mut normalized = BTreeSet::new();
    for permission in permissions {
        let candidate = permission.trim().to_uppercase();
        if !ALL_PERMISSIONS.contains(&candidate.as_str()) {
            return Err(format!("Permissão inválida: {}", permission));
        }
        normalized.insert(candidate);
    }

    Ok(normalized.into_iter().collect())
}

fn ensure_pinless_session_allowed(profile: &SecurityProfileSummary) -> Result<(), String> {
    if profile.pin_required || profile.role == "ADMIN" {
        return Err("Este perfil exige PIN. Configure o acesso neste computador com um administrador ou use a recuperação de acesso.".to_string());
    }
    Ok(())
}

fn parse_permissions(raw: &str) -> Result<Vec<String>, String> {
    serde_json::from_str::<Vec<String>>(raw).map_err(|e| {
        error!("Erro ao deserializar permissões de segurança: {}", e);
        e.to_string()
    })
}

/// Só a ausência da entrada significa "sem PIN neste computador". Qualquer outra falha do
/// keyring (cofre travado, prompt cancelado, serviço ausente) não pode virar "sem PIN": quem
/// não exige PIN abriria a sessão sem ele. Nesses casos a leitura falha e o acesso é recusado.
fn interpretar_leitura_do_cofre(leitura: Result<String, keyring::Error>) -> Result<Option<StoredSensitivePin>, String> {
    let json = match leitura {
        Ok(value) => value,
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(error) => {
            error!("Erro ao ler PIN do acesso sensível no keyring: {}", error);
            return Err(KEYRING_UNAVAILABLE_MESSAGE.to_string());
        }
    };

    serde_json::from_str(&json).map(Some).map_err(|e| {
        error!(linha = e.line(), coluna = e.column(), "Erro ao deserializar registro de PIN no cofre");
        e.to_string()
    })
}

fn load_stored_pin_by_user(user: &str) -> Result<Option<StoredSensitivePin>, String> {
    com_passagem(KEYRING_SERVICE, |passagem| interpretar_leitura_do_cofre(passagem.ler(user)))
}

pub(crate) fn load_profile_pin(profile_id: i32) -> Result<Option<StoredSensitivePin>, String> {
    load_stored_pin_by_user(&profile_keyring_user(profile_id))
}

/// Os IDs locais de perfil podem ser reutilizados após um restore ou uma
/// reinstalação. Um segredo criado antes do perfil atual pertence à instalação
/// anterior e não pode ser usado para bloquear o novo perfil.
fn load_profile_pin_for_record(profile: &SecurityProfileRecord) -> Result<Option<StoredSensitivePin>, String> {
    com_passagem(KEYRING_SERVICE, |passagem| ler_pin_do_perfil(passagem, profile))
}

/// Como `load_profile_pin_for_record`, dentro de uma passagem já aberta pelo cofre: lê a entrada
/// do perfil e remove o PIN órfão (anterior à criação do perfil) na mesma conexão.
fn ler_pin_do_perfil(
    passagem: &mut dyn PassagemCofre,
    profile: &SecurityProfileRecord,
) -> Result<Option<StoredSensitivePin>, String> {
    let usuario = profile_keyring_user(profile.id);
    let Some(stored) = interpretar_leitura_do_cofre(passagem.ler(&usuario))? else {
        return Ok(None);
    };

    if pin_record_is_older_than_profile(&stored, profile) {
        warn!(profile_id = profile.id, "PIN órfão removido do keyring");
        interpretar_remocao_de_pin_orfao(passagem.apagar(&usuario))?;
        return Ok(None);
    }

    Ok(Some(stored))
}

/// Remoção do PIN órfão: "não existe mais" é sucesso. Duas leituras de status simultâneas (a
/// abertura do app faz isso) acham o mesmo órfão; a segunda encontraria a entrada já apagada e,
/// tratando isso como falha, mostraria "cofre bloqueado" e ninguém entraria naquele computador.
fn interpretar_remocao_de_pin_orfao(resultado: Result<(), keyring::Error>) -> Result<(), String> {
    match resultado {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => {
            error!("Erro ao remover PIN órfão do keyring: {}", error);
            Err("Não foi possível remover o PIN local antigo. Use a recuperação de PIN.".to_string())
        }
    }
}

fn pin_record_is_older_than_profile(stored: &StoredSensitivePin, profile: &SecurityProfileRecord) -> bool {
    let Ok(stored_created_at) = DateTime::parse_from_rfc3339(&stored.created_at) else {
        // Não apagamos registros legados sem data confiável automaticamente.
        return false;
    };
    let profile_created_at = DateTime::<Utc>::from_naive_utc_and_offset(profile.criado_em, Utc);
    stored_created_at.with_timezone(&Utc) < profile_created_at
}

const KEYRING_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Leituras do keyring nunca rodam no worker async: um cofre esperando resposta do usuário
/// prenderia o worker. Com limite de tempo e erro claro.
async fn load_profile_pin_async(profile_id: i32) -> Result<Option<StoredSensitivePin>, String> {
    run_keyring_blocking(KEYRING_READ_TIMEOUT, move || load_profile_pin(profile_id)).await
}

async fn load_profile_pin_for_record_async(record: &SecurityProfileRecord) -> Result<Option<StoredSensitivePin>, String> {
    let record = record.clone();
    run_keyring_blocking(KEYRING_READ_TIMEOUT, move || load_profile_pin_for_record(&record)).await
}

fn load_legacy_pin() -> Result<Option<StoredSensitivePin>, String> {
    load_stored_pin_by_user(LEGACY_KEYRING_USER)
}

fn store_profile_pin_record(profile_id: i32, record: &StoredSensitivePin) -> Result<(), String> {
    let entry = get_keyring_entry(&profile_keyring_user(profile_id))?;
    let json = serde_json::to_string(record).map_err(|e| {
        error!("Erro ao serializar PIN do acesso sensível: {}", e);
        e.to_string()
    })?;

    entry.set_password(&json).map_err(|e| {
        error!("Erro ao salvar PIN do acesso sensível: {}", e);
        KEYRING_UNAVAILABLE_MESSAGE.to_string()
    })
}

const KEYRING_UNAVAILABLE_MESSAGE: &str =
    "O cofre de senhas do sistema está bloqueado ou indisponível. Desbloqueie-o e tente de novo.";
const KEYRING_TIMEOUT_MESSAGE: &str =
    "O cofre de senhas do sistema não respondeu a tempo. Responda ao aviso do sistema ou desbloqueie o cofre e tente de novo.";
const KEYRING_WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Uma ativação por vez neste processo: duplo clique ou Enter repetido não pode misturar o
/// "guardar PIN anterior / gravar / consumir / desfazer" de duas chamadas sobre o mesmo cofre.
/// A trava é tomada com `try_lock_owned` e acompanha a gravação no keyring: se o limite de tempo
/// estourar, ela fica com a thread de fundo até a gravação terminar e ser desfeita, então uma nova
/// tentativa nesse intervalo recebe um aviso imediato em vez de disputar o cofre.
static ATIVACAO_EM_ANDAMENTO: OnceLock<std::sync::Arc<tokio::sync::Mutex<()>>> = OnceLock::new();

fn ativacao_em_andamento() -> std::sync::Arc<tokio::sync::Mutex<()>> {
    ATIVACAO_EM_ANDAMENTO
        .get_or_init(|| std::sync::Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

const ATIVACAO_OCUPADA_MESSAGE: &str =
    "Já há uma ativação em andamento neste computador, esperando o cofre de senhas. Aguarde alguns instantes, ou desbloqueie o cofre, e tente de novo.";

/// Roda uma chamada síncrona do keyring fora do worker async, com limite de tempo. Um cofre
/// travado esperando resposta do usuário não pode prender o worker nem uma transação aberta.
async fn run_keyring_blocking<T, F>(limit: std::time::Duration, work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    match tokio::time::timeout(limit, tokio::task::spawn_blocking(work)).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(KEYRING_UNAVAILABLE_MESSAGE.to_string()),
        Err(_) => Err(KEYRING_TIMEOUT_MESSAGE.to_string()),
    }
}

#[derive(PartialEq)]
enum FaseGravacao {
    Gravando,
    Concluida,
    Cancelada,
}

/// Como `run_keyring_blocking`, mas para uma gravação que precisa ser desfeita se terminar depois
/// do limite de tempo. Estourado o limite, a chamada devolve o erro de tempo e a própria thread,
/// ao terminar a gravação, executa `desfazer` com o que gravou. A fase é decidida sob um mutex:
/// ou a gravação conclui antes do cancelamento (e o resultado é entregue) ou depois (e é desfeita).
///
/// `retida` é uma trava (a de ativação) que viaja com a thread: volta ao chamador junto com o
/// resultado quando a gravação conclui a tempo, e só é solta quando a thread termina (depois de
/// desfazer) se o limite estourou. Assim nada mais mexe no cofre enquanto a gravação tardia pode
/// acontecer.
async fn run_keyring_cancelable<T, G, W, U>(
    limit: std::time::Duration,
    retida: G,
    work: W,
    desfazer: U,
) -> Result<(T, G), String>
where
    T: Send + 'static,
    G: Send + 'static,
    W: FnOnce() -> Result<T, String> + Send + 'static,
    U: FnOnce(&T) + Send + 'static,
{
    let fase = std::sync::Arc::new(Mutex::new(FaseGravacao::Gravando));
    let fase_da_thread = fase.clone();
    let mut tarefa = tokio::task::spawn_blocking(move || {
        let retida = retida;
        let produzido = work()?;
        let mut fase = fase_da_thread.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if *fase == FaseGravacao::Cancelada {
            drop(fase);
            desfazer(&produzido);
            return Err(KEYRING_TIMEOUT_MESSAGE.to_string());
        }
        *fase = FaseGravacao::Concluida;
        Ok((produzido, retida))
    });
    match tokio::time::timeout(limit, &mut tarefa).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(KEYRING_UNAVAILABLE_MESSAGE.to_string()),
        Err(_) => {
            let ja_concluida = {
                let mut fase = fase.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if *fase == FaseGravacao::Concluida {
                    true
                } else {
                    *fase = FaseGravacao::Cancelada;
                    false
                }
            };
            if ja_concluida {
                // Terminou no instante do limite: o resultado já existe, é só entregá-lo.
                match tarefa.await {
                    Ok(result) => result,
                    Err(_) => Err(KEYRING_UNAVAILABLE_MESSAGE.to_string()),
                }
            } else {
                Err(KEYRING_TIMEOUT_MESSAGE.to_string())
            }
        }
    }
}

fn novo_registro_pin(pin: &str) -> Result<StoredSensitivePin, String> {
    Ok(StoredSensitivePin {
        pin_hash: hash_pin(pin.trim())?,
        created_at: Utc::now().to_rfc3339(),
    })
}

pub(crate) fn store_profile_pin(profile_id: i32, pin: &str) -> Result<(), String> {
    store_profile_pin_record(profile_id, &novo_registro_pin(pin)?)
}

async fn any_profile_has_pin() -> Result<bool, String> {
    let usuarios: Vec<String> = fetch_profile_records()
        .await?
        .iter()
        .map(|profile| profile_keyring_user(profile.id))
        .collect();
    run_keyring_blocking(KEYRING_READ_TIMEOUT, move || {
        com_passagem(KEYRING_SERVICE, |passagem| {
            for usuario in &usuarios {
                if interpretar_leitura_do_cofre(passagem.ler(usuario))?.is_some() {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    })
    .await
}

/// O PIN de cada perfil vive no keyring de cada computador, então o que decide se um perfil
/// tem (ou terá) PIN é o banco: `pin_required`. `pin_configured` (só este computador) cobre
/// perfis antigos que já têm PIN aqui. Quem exige PIN nunca abre sessão sem ele.
fn profile_requires_pin(profile: &SecurityProfileSummary) -> bool {
    profile.pin_required || profile.pin_configured
}

fn has_permission_values(permissions: &[String], permission: &str) -> bool {
    permissions.iter().any(|value| value == permission)
}

fn has_permission(profile: &SecurityProfileSummary, permission: &str) -> bool {
    profile.role == "ADMIN" || has_permission_values(&profile.permissions, permission)
}

pub fn profile_has_permission(profile: &SecurityProfileSummary, permission: &str) -> bool {
    has_permission(profile, permission)
}

fn evaluate_permission_gate(
    profile: Option<SecurityProfileSummary>,
    permission: &str,
) -> Result<SecurityProfileSummary, PermissionGateFailure> {
    let profile = profile.ok_or(PermissionGateFailure::SessionLocked)?;
    if has_permission(&profile, permission) {
        Ok(profile)
    } else {
        Err(PermissionGateFailure::MissingPermission(Box::new(profile)))
    }
}

fn evaluate_any_permission_gate(
    profile: Option<SecurityProfileSummary>,
    permissions: &[&str],
) -> Result<SecurityProfileSummary, PermissionGateFailure> {
    let profile = profile.ok_or(PermissionGateFailure::SessionLocked)?;
    if permissions.iter().any(|permission| has_permission(&profile, permission)) {
        Ok(profile)
    } else {
        Err(PermissionGateFailure::MissingPermission(Box::new(profile)))
    }
}

fn spawn_security_event(
    event_type: &'static str,
    profile: Option<SecurityProfileSummary>,
    details: String,
    success: bool,
) {
    tauri::async_runtime::spawn(async move {
        record_security_event(event_type, profile.as_ref(), details, success).await;
    });
}

fn generate_session_key() -> Vec<u8> {
    let entropy = format!(
        "{}{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0),
        std::process::id()
    );
    let mut hasher = Sha256::new();
    hasher.update(entropy.as_bytes());
    hasher.finalize().to_vec()
}

fn obfuscate_profile(profile: &SecurityProfileSummary, key: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let plain = serde_json::to_vec(profile).map_err(|e| {
        error!("Erro ao serializar perfil para sessão: {}", e);
        e.to_string()
    })?;
    let obfuscated: Vec<u8> = plain.iter().enumerate().map(|(i, byte)| byte ^ key[i % key.len()]).collect();
    Ok((obfuscated, key.to_vec()))
}

fn deobfuscate_profile(data: &[u8], key: &[u8]) -> Result<SecurityProfileSummary, String> {
    let plain: Vec<u8> = data.iter().enumerate().map(|(i, byte)| byte ^ key[i % key.len()]).collect();
    serde_json::from_slice(&plain).map_err(|e| {
        error!("Erro ao deserializar perfil da sessão: {}", e);
        e.to_string()
    })
}

fn clear_session() -> Result<(), String> {
    let mut session = session_state().lock().map_err(|_| "Sessão sensível indisponível".to_string())?;
    session.unlocked_until = None;
    session.profile_obfuscated = None;
    session.profile_key = None;
    Ok(())
}

async fn read_inactivity_config_from_db() -> Result<bool, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let row = db::leitura_resiliente(&pool, "inatividade", |conexao| {
        Box::pin(
            sqlx::query_scalar::<_, bool>("SELECT inactivity_lock_enabled FROM configuracoes_sistema WHERE id = 1")
                .fetch_one(&mut **conexao),
        )
    })
    .await
    .map_err(|e| {
        error!("Erro ao ler configuração de inatividade: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;
    INACTIVITY_LOCK_ENABLED.store(row, Ordering::Relaxed);
    INACTIVITY_CONFIG_LOADED.store(true, Ordering::Relaxed);
    Ok(row)
}

/// Garante que a flag de bloqueio por inatividade veio do banco, sem depender de alguém abrir
/// Configurações. Lê uma vez por processo e de novo a cada status com a sessão bloqueada, então
/// uma mudança feita em outro computador vale no próximo desbloqueio. Se a leitura falhar, a
/// flag continua como estava e a próxima consulta tenta de novo.
async fn refresh_inactivity_config_if_needed() {
    let locked = !matches!(current_session_profile(), Ok(Some(_)));
    if INACTIVITY_CONFIG_LOADED.load(Ordering::Relaxed) && !locked {
        return;
    }
    if let Err(error) = read_inactivity_config_from_db().await {
        warn!("Não foi possível carregar a configuração de inatividade: {}", error);
    }
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn verificar_config_inatividade() -> Result<bool, String> {
    read_inactivity_config_from_db().await
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn salvar_config_inatividade(enabled: bool) -> Result<bool, String> {
    let actor = require_permission(PERMISSION_MANAGE_PROFILES)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;

    sqlx::query(
        "UPDATE configuracoes_sistema SET inactivity_lock_enabled = $1, updated_at = NOW() WHERE id = 1"
    )
    .bind(enabled)
    .execute(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao salvar configuração de inatividade: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    INACTIVITY_LOCK_ENABLED.store(enabled, Ordering::Relaxed);

    record_security_event(
        "INACTIVITY_LOCK_TOGGLED",
        Some(&actor),
        format!("inactivity_lock_enabled={}", enabled),
        true,
    )
    .await;

    Ok(enabled)
}

/// Prazo de garantia dos serviços, em dias contados de quando ficou pronta (0057). Não é sensível: a Nova
/// entrada de qualquer perfil usa para avisar retorno dentro da garantia.
#[tauri::command]
#[instrument(skip_all)]
pub async fn obter_garantia_servicos_dias() -> Result<i32, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let dias: Option<i32> = sqlx::query_scalar("SELECT garantia_servicos_dias FROM configuracoes_sistema WHERE id = 1")
        .fetch_optional(&pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    Ok(dias.unwrap_or(GARANTIA_SERVICOS_DIAS_PADRAO))
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn salvar_garantia_servicos_dias(dias: i32) -> Result<i32, String> {
    let actor = require_permission(PERMISSION_MANAGE_PROFILES)?;
    validar_garantia_dias(dias)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    sqlx::query("UPDATE configuracoes_sistema SET garantia_servicos_dias = $1, updated_at = NOW() WHERE id = 1")
        .bind(dias)
        .execute(&pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    record_security_event("GARANTIA_SERVICOS_ALTERADA", Some(&actor), format!("garantia_servicos_dias={}", dias), true).await;
    Ok(dias)
}

const GARANTIA_SERVICOS_DIAS_PADRAO: i32 = 90;

fn validar_garantia_dias(dias: i32) -> Result<(), String> {
    if (0..=3650).contains(&dias) {
        Ok(())
    } else {
        Err("Informe um prazo de garantia entre 0 e 3650 dias.".to_string())
    }
}

pub(crate) fn current_session_profile() -> Result<Option<(DateTime<Utc>, SecurityProfileSummary)>, String> {
    let mut session = session_state().lock().map_err(|_| "Sessão sensível indisponível".to_string())?;
    match (session.unlocked_until, session.profile_obfuscated.clone(), session.profile_key.clone()) {
        (Some(until), Some(data), Some(key)) => {
            let inactivity_enabled = INACTIVITY_LOCK_ENABLED.load(Ordering::Relaxed);
            if inactivity_enabled && until <= Utc::now() {
                session.unlocked_until = None;
                session.profile_obfuscated = None;
                session.profile_key = None;
                return Ok(None);
            }
            match deobfuscate_profile(&data, &key) {
                Ok(profile) => Ok(Some((until, profile))),
                Err(_) => {
                    session.unlocked_until = None;
                    session.profile_obfuscated = None;
                    session.profile_key = None;
                    Ok(None)
                }
            }
        },
        _ => {
            session.unlocked_until = None;
            session.profile_obfuscated = None;
            session.profile_key = None;
            Ok(None)
        }
    }
}

pub(crate) fn unlock_session(profile: SecurityProfileSummary) -> Result<(), String> {
    let expires_at = Utc::now() + Duration::minutes(SESSION_TIMEOUT_MINUTES);
    let key = generate_session_key();
    let (obfuscated, key) = obfuscate_profile(&profile, &key)?;
    let mut session = session_state().lock().map_err(|_| "Sessão sensível indisponível".to_string())?;
    SELECTED_PROFILE_ID.store(profile.id, Ordering::Relaxed);
    session.unlocked_until = Some(expires_at);
    session.profile_obfuscated = Some(obfuscated);
    session.profile_key = Some(key);
    Ok(())
}

pub fn touch_sensitive_access() -> Result<(), String> {
    let mut session = session_state().lock().map_err(|_| "Sessão sensível indisponível".to_string())?;
    match (session.unlocked_until, session.profile_obfuscated.clone(), session.profile_key.clone()) {
        // Com o bloqueio por inatividade desativado a sessão não expira: segue o que
        // `current_session_profile` já considera válido.
        (Some(until), Some(_), Some(_)) if until > Utc::now() || !INACTIVITY_LOCK_ENABLED.load(Ordering::Relaxed) => {
            session.unlocked_until = Some(Utc::now() + Duration::minutes(SESSION_TIMEOUT_MINUTES));
            Ok(())
        }
        _ => {
            session.unlocked_until = None;
            session.profile_obfuscated = None;
            session.profile_key = None;
            Err("Acesso sensível bloqueado. Informe o PIN para continuar.".to_string())
        }
    }
}

pub fn require_sensitive_access() -> Result<SecurityProfileSummary, String> {
    let (_, profile) = match current_session_profile()? {
        Some(current) => current,
        None => {
            spawn_security_event(
                "SENSITIVE_ACCESS_DENIED",
                None,
                "Sessão sensível bloqueada".to_string(),
                false,
            );
            return Err("Acesso sensível bloqueado. Informe o PIN para continuar.".to_string());
        }
    };
    touch_sensitive_access()?;
    Ok(profile)
}

/// Confere a sessão sem renová-la e sem registrar tentativa negada na auditoria. É para leituras
/// de segundo plano (o sino do portal consulta a cada 30 s): só a ação do usuário prorroga os
/// 15 minutos, senão o bloqueio por inatividade nunca dispara.
/// Checagem silenciosa (sem evento de auditoria nem renovar a sessão), para dados opcionais
/// que só aparecem a quem tem a permissão, como o faturado do resumo do cliente.
pub fn session_has_permission(permission: &str) -> bool {
    require_sensitive_access_without_touch()
        .map(|profile| has_permission(&profile, permission))
        .unwrap_or(false)
}

pub fn require_sensitive_access_without_touch() -> Result<SecurityProfileSummary, String> {
    current_session_profile()?
        .map(|(_, profile)| profile)
        .ok_or_else(|| "Acesso sensível bloqueado. Informe o PIN para continuar.".to_string())
}

/// Resolve a empresa exclusivamente a partir do perfil atualmente autenticado.
/// Valores recebidos da interface nunca devem escolher o tenant de uma escrita.
/// Nome da empresa da sessão, para o topo do menu lateral.
#[tauri::command]
pub async fn obter_empresa_ativa() -> Result<String, String> {
    let pool = crate::db::get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    sqlx::query_scalar::<_, String>("SELECT nome FROM empresas WHERE id = $1")
        .bind(empresa_id)
        .fetch_one(&pool)
        .await
        .map_err(|e| e.to_string())
}

pub async fn require_active_session_company_id(pool: &PgPool) -> Result<i32, String> {
    let profile = require_sensitive_access()?;
    company_id_for_profile(pool, &profile).await
}

/// Empresa da sessão para uma leitura. `segundo_plano` = Some(true) é a recarga automática
/// (atualização ao vivo, foco da janela): exige a sessão desbloqueada, mas não a renova, senão
/// mudanças de outro computador manteriam aberta uma estação abandonada.
pub async fn empresa_da_sessao(pool: &PgPool, segundo_plano: Option<bool>) -> Result<i32, String> {
    if segundo_plano == Some(true) {
        require_active_session_company_id_without_touch(pool).await
    } else {
        require_active_session_company_id(pool).await
    }
}

/// Igual a `require_active_session_company_id`, para consultas de segundo plano: não renova a sessão.
pub async fn require_active_session_company_id_without_touch(pool: &PgPool) -> Result<i32, String> {
    let profile = require_sensitive_access_without_touch()?;
    company_id_for_profile(pool, &profile).await
}

async fn company_id_for_profile(pool: &PgPool, profile: &SecurityProfileSummary) -> Result<i32, String> {
    let company_id = sqlx::query_scalar(
        "SELECT e.id
         FROM security_profiles p
         JOIN empresas e ON e.id = p.empresa_id AND LOWER(e.status) = 'ativo'
         WHERE p.id = $1 AND p.ativo = true",
    )
    .bind(profile.id)
    .fetch_optional(pool)
    .await;
    let company_id = match company_id {
        Ok(company_id) => company_id,
        Err(error) => return Err(active_session_company_query_error(error).await),
    };
    company_id.ok_or_else(|| {
        "O perfil autenticado não está vinculado a uma empresa ativa. Vincule uma empresa ao perfil antes de continuar."
            .to_string()
    })
}

async fn active_session_company_query_error(error: sqlx::Error) -> String {
    format!(
        "Erro ao identificar a empresa do perfil autenticado: {}",
        db::database_operation_error(error).await
    )
}

pub fn require_permission(permission: &str) -> Result<SecurityProfileSummary, String> {
    require_permission_para_leitura(permission, None)
}

pub fn require_permission_para_leitura(
    permission: &str,
    segundo_plano: Option<bool>,
) -> Result<SecurityProfileSummary, String> {
    let segundo_plano = segundo_plano == Some(true);
    let sessao = if segundo_plano {
        require_sensitive_access_without_touch()?
    } else {
        require_sensitive_access()?
    };
    let profile = evaluate_permission_gate(Some(sessao), permission)
    .map_err(|failure| match failure {
        // Leitura em segundo plano (ao vivo, foco) nega sem auditar: cada aviso de outro
        // computador geraria um registro de negação.
        PermissionGateFailure::SessionLocked if segundo_plano => {
            "Acesso sensível bloqueado. Informe o PIN para continuar.".to_string()
        }
        PermissionGateFailure::MissingPermission(profile) if segundo_plano => format!(
            "Perfil {} não possui permissão necessária para esta ação.",
            profile.nome
        ),
        PermissionGateFailure::SessionLocked => {
            spawn_security_event(
                "SENSITIVE_ACCESS_DENIED",
                None,
                format!("permission={}", permission),
                false,
            );
            "Acesso sensível bloqueado. Informe o PIN para continuar.".to_string()
        }
        PermissionGateFailure::MissingPermission(profile) => {
            let profile_name = profile.nome.clone();
            spawn_security_event(
                "PERMISSION_DENIED",
                Some(*profile),
                format!("permission={}", permission),
                false,
            );
            format!(
                "Perfil {} não possui permissão necessária para esta ação.",
                profile_name
            )
        }
    })?;

    if !segundo_plano {
        touch_sensitive_access()?;
    }
    Ok(profile)
}

pub fn require_any_permission(permissions: &[&str]) -> Result<SecurityProfileSummary, String> {
    let permission_label = permissions.join("|");
    let profile = evaluate_any_permission_gate(Some(require_sensitive_access()?), permissions)
    .map_err(|failure| match failure {
        PermissionGateFailure::SessionLocked => {
            spawn_security_event(
                "SENSITIVE_ACCESS_DENIED",
                None,
                format!("permission={}", permission_label),
                false,
            );
            "Acesso sensível bloqueado. Informe o PIN para continuar.".to_string()
        }
        PermissionGateFailure::MissingPermission(profile) => {
            let profile_name = profile.nome.clone();
            spawn_security_event(
                "PERMISSION_DENIED",
                Some(*profile),
                format!("permission={}", permission_label),
                false,
            );
            format!(
                "Perfil {} não possui permissão necessária para esta ação.",
                profile_name
            )
        }
    })?;

    touch_sensitive_access()?;
    Ok(profile)
}

macro_rules! empresa_ativa_do_perfil_sql {
    () => {
        "EXISTS (
            SELECT 1 FROM empresas WHERE id = security_profiles.empresa_id AND LOWER(status) = 'ativo'
        )"
    };
}

const MARCAR_PIN_OBRIGATORIO_SQL: &str = "UPDATE security_profiles SET pin_required = true
    WHERE empresa_id = $1 AND id = $2 AND ativo
      AND (NOT $3 OR NOT pin_required)
      AND EXISTS (SELECT 1 FROM empresas WHERE id = $1 AND LOWER(status) = 'ativo')";

async fn mark_profile_pin_required(
    conn: &mut sqlx::PgConnection,
    empresa_id: i32,
    profile_id: i32,
    primeiro_pin: bool,
) -> Result<(), String> {
    let result = sqlx::query(MARCAR_PIN_OBRIGATORIO_SQL)
        .bind(empresa_id)
        .bind(profile_id)
        .bind(primeiro_pin)
        .execute(conn)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    if result.rows_affected() != 1 {
        return Err("Perfil indisponível para configurar o PIN nesta empresa.".to_string());
    }
    Ok(())
}

/// Técnicos da OS: perfis ativos com "faz atendimento técnico" da empresa da sessão. O e-mail
/// profissional deles vai em cópia nos e-mails automáticos com PDF do cliente, então nunca entra
/// perfil de outra empresa nem perfil desativado ou que não atende.
pub(crate) const TECNICOS_DA_EMPRESA_SQL: &str = "SELECT id, nome, email_profissional
     FROM security_profiles
     WHERE empresa_id = $1 AND ativo = true AND atende_tecnico = true
     ORDER BY nome ASC, id ASC";

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct TecnicoDaEmpresa {
    pub id: i32,
    pub nome: String,
    pub email_profissional: Option<String>,
}

/// Lista os técnicos da empresa da sessão. Chamado sozinho quando a sessão muda: exige a sessão
/// desbloqueada, mas não a renova.
#[tauri::command]
#[instrument(skip_all)]
pub async fn listar_tecnicos_da_empresa() -> Result<Vec<TecnicoDaEmpresa>, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id_without_touch(&pool).await?;
    sqlx::query_as::<_, TecnicoDaEmpresa>(TECNICOS_DA_EMPRESA_SQL)
        .bind(empresa_id)
        .fetch_all(&pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)
}

/// Só os testes usam o pool/transação direto; os comandos passam por `query_profile_records_resiliente`.
#[cfg(test)]
async fn query_profile_records<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    empresa_id: Option<i32>,
    include_inactive: bool,
) -> Result<Vec<SecurityProfileRecord>, String> {
    query_profile_records_sql(executor, empresa_id, include_inactive)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)
}

async fn query_profile_records_sql<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    empresa_id: Option<i32>,
    include_inactive: bool,
) -> Result<Vec<SecurityProfileRecord>, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT ", profile_columns!(), " FROM security_profiles WHERE ",
        empresa_ativa_do_perfil_sql!(),
        " AND ($1 IS NULL OR empresa_id = $1) AND ($2 OR ativo)
          ORDER BY ativo DESC, is_default DESC, nome ASC"
    ))
        .bind(empresa_id)
        .bind(include_inactive)
        .fetch_all(executor)
        .await
}

/// Leitura dos perfis com prazo e nova tentativa (ver `db::leitura_resiliente`).
async fn query_profile_records_resiliente(
    pool: &PgPool,
    empresa_id: Option<i32>,
    include_inactive: bool,
) -> Result<Vec<SecurityProfileRecord>, String> {
    db::leitura_resiliente(pool, "perfis", |conexao| {
        Box::pin(query_profile_records_sql(&mut **conexao, empresa_id, include_inactive))
    })
    .await
    .map_err(super::operator_errors::mapear_erro_sql)
}

async fn fetch_profile_records_with_scope(include_inactive: bool) -> Result<Vec<SecurityProfileRecord>, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id_without_touch(&pool).await?;
    query_profile_records_resiliente(&pool, Some(empresa_id), include_inactive).await
}

// O seletor de login é compartilhado. O perfil autenticado determina a empresa da sessão.
async fn fetch_profile_records() -> Result<Vec<SecurityProfileRecord>, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    query_profile_records_resiliente(&pool, None, false).await
}

fn selecionar_perfil_ativo(
    perfis: &[SecurityProfileRecord],
    selecionado: i32,
) -> Result<&SecurityProfileRecord, String> {
    perfis
        .iter()
        .find(|perfil| perfil.id == selecionado)
        .or_else(|| perfis.iter().find(|perfil| perfil.is_default))
        .or_else(|| perfis.first())
        .ok_or_else(|| "Nenhum perfil de segurança ativo encontrado".to_string())
}

async fn fetch_active_profile_record() -> Result<SecurityProfileRecord, String> {
    let records = fetch_profile_records().await?;
    selecionar_perfil_ativo(&records, SELECTED_PROFILE_ID.load(Ordering::Relaxed)).cloned()
}

async fn query_profile_by_id<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    empresa_id: Option<i32>,
    profile_id: i32,
    include_inactive: bool,
) -> Result<SecurityProfileRecord, String> {
    query_profile_by_id_sql(executor, empresa_id, profile_id, include_inactive)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?
        .ok_or_else(|| "Perfil de segurança indisponível".to_string())
}

async fn query_profile_by_id_sql<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    empresa_id: Option<i32>,
    profile_id: i32,
    include_inactive: bool,
) -> Result<Option<SecurityProfileRecord>, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT ", profile_columns!(), " FROM security_profiles WHERE ",
        empresa_ativa_do_perfil_sql!(),
        " AND ($1 IS NULL OR empresa_id = $1) AND id = $2 AND ($3 OR ativo)"
    ))
        .bind(empresa_id)
        .bind(profile_id)
        .bind(include_inactive)
        .fetch_optional(executor)
        .await
}

async fn fetch_profile_record_by_id(profile_id: i32) -> Result<SecurityProfileRecord, String> {
    fetch_company_profile_by_id(profile_id, false).await
}

async fn fetch_profile_record_by_id_any(profile_id: i32) -> Result<SecurityProfileRecord, String> {
    fetch_company_profile_by_id(profile_id, true).await
}

async fn fetch_company_profile_by_id(profile_id: i32, include_inactive: bool) -> Result<SecurityProfileRecord, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id_without_touch(&pool).await?;
    query_profile_by_id(&pool, Some(empresa_id), profile_id, include_inactive).await
}

/// Resultado da consulta única ao cofre em cada status. Só leitura.
struct ConsultaCofre {
    com_pin: std::collections::HashSet<i32>,
    /// O perfil ativo ainda não tem PIN próprio, mas existe o PIN do modelo antigo (um só para
    /// todos) no cofre: ele deve ser copiado para o perfil, depois de marcá-lo no banco.
    legado_pendente: bool,
}

/// Lê o cofre de uma vez só e descobre quais perfis têm PIN neste computador e se há PIN legado a
/// migrar. Não grava nada. Para na primeira falha, sem insistir.
fn consultar_cofre(records: &[SecurityProfileRecord], active_id: i32) -> Result<ConsultaCofre, String> {
    com_passagem(KEYRING_SERVICE, |passagem| consultar_cofre_na_passagem(passagem, records, active_id))
}

/// Corpo de `consultar_cofre` sobre uma passagem: no Linux, uma conexão e uma busca para todos.
fn consultar_cofre_na_passagem(
    passagem: &mut dyn PassagemCofre,
    records: &[SecurityProfileRecord],
    active_id: i32,
) -> Result<ConsultaCofre, String> {
    let legado_pendente = interpretar_leitura_do_cofre(passagem.ler(&profile_keyring_user(active_id)))?.is_none()
        && interpretar_leitura_do_cofre(passagem.ler(LEGACY_KEYRING_USER))?.is_some();

    let mut com_pin = std::collections::HashSet::new();
    for record in records {
        if ler_pin_do_perfil(passagem, record)?.is_some() {
            com_pin.insert(record.id);
        }
    }
    Ok(ConsultaCofre { com_pin, legado_pendente })
}

/// Conclui a consulta ao cofre: com PIN legado pendente, marca o perfil ativo e copia o PIN.
/// O erro de fora é do banco; o de dentro, do cofre (vira `keyring_bloqueado`).
async fn migrar_pin_legado_se_pendente(
    consulta: Result<ConsultaCofre, String>,
    active: &SecurityProfileRecord,
) -> Result<Result<ConsultaCofre, String>, String> {
    let active_id = active.id;
    Ok(match consulta {
        Ok(mut consulta) if consulta.legado_pendente => {
            // O PIN legado vale para o perfil ativo: ele passa a exigir PIN em todos os computadores.
            // A marcação no banco vem ANTES da cópia: se a gravação no cofre estourar o limite e
            // terminar depois, o perfil já está marcado e nenhum computador abre sem PIN.
            // Só marca na empresa do próprio perfil e só se ela estiver ativa.
            let pool = get_pool().await.map_err(|e| e.to_string())?;
            let mut conn = pool.acquire().await.map_err(super::operator_errors::mapear_erro_sql)?;
            mark_profile_pin_required(&mut conn, active.empresa_id, active_id, false).await?;
            drop(conn);
            match run_keyring_blocking(KEYRING_READ_TIMEOUT, move || copiar_pin_legado(active_id)).await {
                Ok(()) => {
                    consulta.com_pin.insert(active_id);
                    Ok(consulta)
                }
                Err(motivo) => Err(motivo),
            }
        }
        outro => outro,
    })
}

/// Copia o PIN legado para o perfil ativo. Só deve rodar depois de `mark_profile_pin_required`.
fn copiar_pin_legado(active_id: i32) -> Result<(), String> {
    if let Some(legacy_pin) = load_legacy_pin()? {
        store_profile_pin_record(active_id, &legacy_pin)?;
    }
    Ok(())
}

/// Resumo do perfil lendo o cofre fora do worker async. Falha se o cofre estiver indisponível.
/// Com `pin_no_banco` ligado, `pin_configured` vem do banco e o cofre não é lido.
async fn to_profile_summary(record: SecurityProfileRecord) -> Result<SecurityProfileSummary, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    if pin_banco::ligado(&pool).await? {
        let estado = pin_banco::status(&pool, record.id, record.empresa_id).await?;
        return profile_summary(record, estado.tem_pin);
    }
    let pin_configured = load_profile_pin_for_record_async(&record).await?.is_some();
    profile_summary(record, pin_configured)
}

/// Lê o PIN do perfil uma vez só (fora do worker async) e monta o resumo com ele. Para os
/// comandos que conferem o PIN: antes, o resumo e a conferência liam a mesma entrada duas vezes.
async fn resumo_e_pin(
    record: SecurityProfileRecord,
) -> Result<(SecurityProfileSummary, Option<StoredSensitivePin>), String> {
    let stored = db::etapa("cofre", load_profile_pin_for_record_async(&record)).await?;
    let summary = profile_summary(record, stored.is_some())?;
    Ok((summary, stored))
}

/// De onde vem o PIN do perfil: do keyring deste computador (flag `pin_no_banco` desligada, como
/// sempre foi) ou do banco (flag ligada; nunca há desbloqueio sem banco nem volta ao keyring).
enum PinDoPerfil {
    Local(Option<StoredSensitivePin>),
    /// Com PIN no banco ou com PIN local ainda pendente de migração. `estado` é o que o banco
    /// disse agora, reaproveitado na conferência do PIN.
    Banco { configurado: bool, estado: pin_banco::StatusPinBanco },
}

impl PinDoPerfil {
    fn configurado(&self) -> bool {
        match self {
            PinDoPerfil::Local(stored) => stored.is_some(),
            PinDoPerfil::Banco { configurado, .. } => *configurado,
        }
    }
}

/// Como `resumo_e_pin`, escolhendo a fonte pela flag.
async fn resumo_e_pin_do_perfil(
    pool: &PgPool,
    record: SecurityProfileRecord,
) -> Result<(SecurityProfileSummary, PinDoPerfil), String> {
    let ligado = pin_banco::ligado(pool).await?;
    resumo_e_pin_com_flag(pool, record, ligado).await
}

/// Como `resumo_e_pin_do_perfil`, com a flag já lida pelo chamador.
async fn resumo_e_pin_com_flag(
    pool: &PgPool,
    record: SecurityProfileRecord,
    ligado: bool,
) -> Result<(SecurityProfileSummary, PinDoPerfil), String> {
    if ligado {
        let estado = pin_banco::status(pool, record.id, record.empresa_id).await?;
        let configurado = estado.tem_pin || pin_local_pendente(&record).await?;
        let summary = profile_summary(record, configurado)?;
        return Ok((summary, PinDoPerfil::Banco { configurado, estado }));
    }
    let (summary, stored) = resumo_e_pin(record).await?;
    Ok((summary, PinDoPerfil::Local(stored)))
}

/// Perfil sem PIN no banco e sem PIN neste computador (flag ligada): o caminho é o código do administrador.
const SEM_PIN_NO_BANCO: &str = "Este perfil ainda não tem PIN cadastrado. Peça ao administrador um código de acesso e use \"Criar PIN com código\". O PIN vai valer em todos os computadores.";

/// "O primeiro vence": o banco já tem outro PIN para o perfil e o digitado é o antigo deste computador.
const CONFLITO_PIN_ENTRE_COMPUTADORES: &str = "O seu PIN mudou. Use o PIN cadastrado no outro computador ou peça ao administrador um código de acesso e escolha \"Esqueci meu PIN: tenho um código do administrador\".";

/// A migração precisa ler o PIN guardado neste computador e o cofre não respondeu.
const COFRE_INDISPONIVEL_NA_MIGRACAO: &str = "Não foi possível consultar o PIN guardado neste computador. Desbloqueie o cofre de senhas do sistema e tente de novo, ou peça ao administrador um código de acesso.";

/// Consultas auxiliares da transição (status e mensagens) têm uma espera curta pelo cofre.
const KEYRING_TRANSICAO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// Lê o PIN deste computador para a migração, **sem gravar nem apagar** (nem o órfão). Com a flag
/// ligada o keyring do PIN é só leitura: origem da migração e fonte de volta se a flag for
/// desligada (ver "Limpeza (PR 3)" em `docs/PIN_NO_BANCO.md`). Um PIN anterior à criação do perfil
/// é ignorado.
fn ler_pin_local_sem_alterar(
    passagem: &mut dyn PassagemCofre,
    record: &SecurityProfileRecord,
) -> Result<Option<StoredSensitivePin>, String> {
    let stored = interpretar_leitura_do_cofre(passagem.ler(&profile_keyring_user(record.id)))
        .map_err(|_| KEYRING_UNAVAILABLE_MESSAGE.to_string())?;
    Ok(stored.filter(|stored| !pin_record_is_older_than_profile(stored, record)))
}

async fn ler_pin_local_para_migrar(
    record: &SecurityProfileRecord,
    limite: std::time::Duration,
) -> Result<Option<StoredSensitivePin>, String> {
    let record = record.clone();
    run_keyring_blocking(limite, move || {
        com_passagem(KEYRING_SERVICE, |passagem| ler_pin_local_sem_alterar(passagem, &record))
    })
    .await
}

/// Com a flag ligada: dos perfis sem PIN no banco, quais ainda têm PIN neste computador (vão
/// migrar no primeiro uso). Uma passagem pelo cofre, só leitura; sem nenhum pendente possível,
/// o cofre nem é aberto.
async fn pins_locais_pendentes(
    records: &[SecurityProfileRecord],
    no_banco: &std::collections::HashSet<i32>,
) -> Result<std::collections::HashSet<i32>, String> {
    let candidatos: Vec<SecurityProfileRecord> =
        records.iter().filter(|record| !no_banco.contains(&record.id)).cloned().collect();
    if candidatos.is_empty() {
        return Ok(std::collections::HashSet::new());
    }
    run_keyring_blocking(KEYRING_TRANSICAO_TIMEOUT, move || {
        com_passagem(KEYRING_SERVICE, |passagem| {
            let mut pendentes = std::collections::HashSet::new();
            for record in &candidatos {
                if ler_pin_local_sem_alterar(passagem, record)?.is_some() {
                    pendentes.insert(record.id);
                }
            }
            Ok(pendentes)
        })
    })
    .await
}

/// Como `pins_locais_pendentes`, para um perfil só: sem PIN no banco, ele ainda tem PIN aqui?
/// Falha do cofre é erro (nunca vira "sem PIN").
async fn pin_local_pendente(record: &SecurityProfileRecord) -> Result<bool, String> {
    Ok(ler_pin_local_para_migrar(record, KEYRING_TRANSICAO_TIMEOUT)
        .await
        .map_err(|_| COFRE_INDISPONIVEL_NA_MIGRACAO.to_string())?
        .is_some())
}

enum MigracaoNoUso {
    Enviada,
    Errado,
    SemPinLocal,
    CofreIndisponivel,
    Bloqueado(String),
}

/// PHC que vai ao banco: o do keyring, se o banco o aceita; senão (SHA-256 legado, Argon2 antigo)
/// um PHC novo do PIN já conferido. Com a flag ligada o keyring não recebe nenhuma gravação (PR 3):
/// o legado fica como estava, só como origem da migração e para a volta da flag, em que o
/// desbloqueio de sempre ainda o aceita e o regrava em Argon2 (`upgrade_pin_hash_if_legacy`).
async fn phc_para_migrar(pin: &str, stored: &StoredSensitivePin) -> Result<String, String> {
    if pin_banco::phc_aceito_pelo_banco(&stored.pin_hash) {
        return Ok(stored.pin_hash.clone());
    }
    let pin = pin.to_string();
    let novo = tokio::task::spawn_blocking(move || novo_registro_pin(&pin))
        .await
        .map_err(|_| "Erro ao proteger o PIN informado".to_string())??;
    Ok(novo.pin_hash)
}

/// Migração silenciosa (PR 2): o perfil não tem PIN no banco. Se este computador tem PIN para ele
/// e o digitado confere, o hash vai ao banco (`autoos_pin_migrar_hash`, o primeiro vence).
async fn migrar_pin_local_para_o_banco(
    pool: &PgPool,
    record: &SecurityProfileRecord,
    pin: &str,
) -> Result<MigracaoNoUso, String> {
    let stored = match ler_pin_local_para_migrar(record, KEYRING_READ_TIMEOUT).await {
        Ok(Some(stored)) => stored,
        Ok(None) => return Ok(MigracaoNoUso::SemPinLocal),
        Err(motivo) => {
            warn!(profile_id = record.id, "Cofre indisponível na migração do PIN para o banco: {}", motivo);
            return Ok(MigracaoNoUso::CofreIndisponivel);
        }
    };
    // Sem linha no banco não há contador central: até migrar, vale o contador em memória de sempre.
    if let Err(mensagem) = check_unlock_lockout(record.id) {
        return Ok(MigracaoNoUso::Bloqueado(mensagem));
    }
    if !verify_pin_async(pin.trim(), &stored).await {
        record_unlock_failure(record.id);
        return Ok(MigracaoNoUso::Errado);
    }
    let phc = phc_para_migrar(pin.trim(), &stored).await?;
    pin_banco::migrar_hash(pool, record.id, record.empresa_id, &phc).await?;
    reset_unlock_attempts(record.id);
    Ok(MigracaoNoUso::Enviada)
}

/// O PIN digitado (recusado pelo banco) é o antigo deste computador? Só para escolher a mensagem:
/// qualquer falha do cofre vale "não".
async fn pin_digitado_e_o_local(record: &SecurityProfileRecord, pin: &str) -> bool {
    match ler_pin_local_para_migrar(record, KEYRING_TRANSICAO_TIMEOUT).await {
        Ok(Some(stored)) => verify_pin_async(pin.trim(), &stored).await,
        _ => false,
    }
}

/// Só o servidor autoriza a entrada. Quando ainda não há PIN no banco, o PIN local permite
/// migrar o hash. A segunda verificação também cobre uma migração ou um reset feito em paralelo.
async fn conferir_pin_no_banco(
    pool: &PgPool,
    record: &SecurityProfileRecord,
    pin: &str,
) -> Result<bool, String> {
    conferir_pin_no_banco_com_estado(pool, record, pin, None).await
}

/// Como `conferir_pin_no_banco`, com o estado do PIN já lido pelo chamador (uma ida a menos).
async fn conferir_pin_no_banco_com_estado(
    pool: &PgPool,
    record: &SecurityProfileRecord,
    pin: &str,
    estado_lido: Option<pin_banco::StatusPinBanco>,
) -> Result<bool, String> {
    let mut verificacao =
        pin_banco::verificar_com_estado(pool, record.id, record.empresa_id, pin, estado_lido).await?;
    if verificacao == pin_banco::Verificacao::SemPin {
        let migracao = migrar_pin_local_para_o_banco(pool, record, pin).await?;
        verificacao = pin_banco::verificar(pool, record.id, record.empresa_id, pin).await?;
        if verificacao == pin_banco::Verificacao::SemPin {
            return match migracao {
                MigracaoNoUso::Errado => Ok(false),
                MigracaoNoUso::CofreIndisponivel => Err(COFRE_INDISPONIVEL_NA_MIGRACAO.to_string()),
                MigracaoNoUso::Bloqueado(mensagem) => Err(mensagem),
                MigracaoNoUso::SemPinLocal | MigracaoNoUso::Enviada => Err(SEM_PIN_NO_BANCO.to_string()),
            };
        }
    }
    match verificacao {
        pin_banco::Verificacao::Certo => Ok(true),
        pin_banco::Verificacao::Errado { .. } => {
            if !pin_digitado_e_o_local(record, pin).await {
                return Ok(false);
            }
            if let Ok(resumo) = profile_summary(record.clone(), true) {
                record_security_event(
                    "PIN_DB_CONFLITO_LOCAL",
                    Some(&resumo),
                    "PIN antigo deste computador recusado: vale o PIN do banco",
                    false,
                )
                .await;
            }
            Err(CONFLITO_PIN_ENTRE_COMPUTADORES.to_string())
        }
        pin_banco::Verificacao::Bloqueado { ate } => Err(pin_banco::mensagem_bloqueio(ate)),
        pin_banco::Verificacao::SemPin => Err(SEM_PIN_NO_BANCO.to_string()),
    }
}

/// PIN do administrador da sessão em ações de gestão (editar, excluir perfil). `None` com a flag
/// desligada: o chamador segue com a conferência local de sempre.
async fn conferir_pin_admin_no_banco(
    actor: &SecurityProfileSummary,
    admin_pin: &str,
) -> Result<Option<bool>, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    if !pin_banco::ligado(&pool).await? {
        return Ok(None);
    }
    let record = fetch_profile_record_by_id(actor.id).await?;
    conferir_pin_no_banco(&pool, &record, admin_pin).await.map(Some)
}

/// Resumo do perfil sem consultar o cofre: `pin_configured` vem de quem já o consultou.
fn profile_summary(record: SecurityProfileRecord, pin_configured: bool) -> Result<SecurityProfileSummary, String> {
    let parsed_permissions = parse_permissions(&record.permissions)?;
    let permissions = normalize_permissions(&record.role, &parsed_permissions)?;
    Ok(SecurityProfileSummary {
        id: record.id,
        nome: record.nome,
        role: record.role,
        permissions,
        pin_configured,
        pin_required: record.pin_required,
        is_default: record.is_default,
        ativo: record.ativo,
        avatar_icone: record.avatar_icone,
        avatar_cor: record.avatar_cor,
        tema: record.tema,
        onboarding_pendente: record.onboarding_concluido_em.is_none(),
        tour_permissoes_vistas: match record.tour_permissoes_vistas.as_deref() {
            Some(raw) => Some(parse_permissions(raw)?),
            None => None,
        },
        email_profissional: record.email_profissional,
        atende_tecnico: record.atende_tecnico,
        avisos_desligados: record.avisos_desligados,
    })
}

pub(crate) async fn record_security_event(
    event_type: &str,
    profile: Option<&SecurityProfileSummary>,
    details: impl Into<String>,
    success: bool,
) {
    let details = details.into();
    match get_pool().await {
        Ok(pool) => {
            let inicio = std::time::Instant::now();
            let tipo = event_type.to_string();
            let profile_id = profile.map(|value| value.id);
            let profile_name = profile.map(|value| value.nome.clone());
            let details = if details.trim().is_empty() { None } else { Some(details) };
            // Prazo e descarte da conexão que falhou: uma auditoria presa não segura uma das 3
            // vagas de consulta do pool. Escrita: nunca repetida.
            let result = db::gravacao_com_limite(&pool, "auditoria", db::LIMITE_GRAVACAO_AUDITORIA, |conexao| {
                Box::pin(
                    sqlx::query(
                        "INSERT INTO security_audit_log
                            (event_type, profile_id, profile_name, details, success, empresa_id)
                         VALUES ($1, $2, $3, $4, $5,
                            (SELECT empresa_id FROM security_profiles WHERE id = $2))"
                    )
                    .bind(tipo.clone())
                    .bind(profile_id)
                    .bind(profile_name.clone())
                    .bind(details.clone())
                    .bind(success)
                    .execute(&mut **conexao),
                )
            })
            .await;

            let tempo = inicio.elapsed();
            if let Err(error_value) = result {
                warn!(tempo_ms = tempo.as_millis() as u64, "Falha ao registrar evento de auditoria {}: {}", event_type, error_value);
            } else if tempo >= std::time::Duration::from_secs(1) {
                warn!(tempo_ms = tempo.as_millis() as u64, "Evento de auditoria {} demorou para gravar", event_type);
            }
        }
        Err(error_value) => {
            warn!("Falha ao obter pool para auditoria {}: {}", event_type, error_value);
        }
    }
}

async fn count_manager_profiles_excluding(profile_id: i32) -> Result<i64, String> {
    let profiles = fetch_profile_records_with_scope(false).await?;
    Ok(profiles
        .into_iter()
        .filter(|profile| profile.id != profile_id)
        .filter_map(|profile| profile_summary(profile, false).ok())
        .filter(|profile| has_permission(profile, PERMISSION_MANAGE_PROFILES))
        .count() as i64)
}

async fn count_active_profiles_excluding(profile_id: i32) -> Result<i64, String> {
    let profiles = fetch_profile_records_with_scope(false).await?;
    Ok(profiles
        .into_iter()
        .filter(|profile| profile.id != profile_id)
        .count() as i64)
}

/// Quantas vezes o status é remontado quando outra sessão foi aberta no meio da montagem.
const STATUS_SNAPSHOT_ATTEMPTS: usize = 3;

async fn status_snapshot() -> Result<SensitiveAccessStatus, String> {
    status_snapshot_com_flag(None).await
}

/// Como `status_snapshot`, com a flag `pin_no_banco` que o comando acabou de ler (uma ida a menos
/// no login). `None` relê a flag.
async fn status_snapshot_com_flag(pin_no_banco: Option<bool>) -> Result<SensitiveAccessStatus, String> {
    db::medir_comando("status", false, async {
        let mut attempt = 1;
        loop {
            match status_snapshot_attempt(attempt == STATUS_SNAPSHOT_ATTEMPTS, pin_no_banco).await? {
                Some(status) => return Ok(status),
                None => attempt += 1,
            }
        }
    })
    .await
}

/// Ordem do perfil selecionado lida no início da montagem e no fim. `unlock_session` troca a
/// seleção e a sessão juntas; se a troca aconteceu enquanto o status consultava banco e cofre, a
/// sessão nova pertence à seleção atual e não pode ser apagada por um status montado com a antiga.
fn selection_changed_since(selected_at_start: i32) -> bool {
    SELECTED_PROFILE_ID.load(Ordering::Relaxed) != selected_at_start
}

/// `None` quando outra sessão foi aberta durante a montagem (ex.: ativação com código enquanto a
/// consulta periódica de 30 s esperava o cofre). Na última tentativa devolve o status sem apagar a sessão.
async fn status_snapshot_attempt(
    last_attempt: bool,
    pin_no_banco_lido: Option<bool>,
) -> Result<Option<SensitiveAccessStatus>, String> {
    refresh_inactivity_config_if_needed().await;
    let selected_at_start = SELECTED_PROFILE_ID.load(Ordering::Relaxed);
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    // A lista de perfis e a flag não dependem uma da outra: vão ao banco juntas.
    let (records, pin_no_banco) = tokio::join!(fetch_profile_records(), async {
        match pin_no_banco_lido {
            Some(valor) => Ok(valor),
            None => pin_banco::ligado(&pool).await,
        }
    });
    let (records, pin_no_banco) = (records?, pin_no_banco?);
    let active_profile = selecionar_perfil_ativo(&records, selected_at_start)?.clone();
    let active_id = active_profile.id;
    let (com_pin, keyring_bloqueado) = if pin_no_banco {
        // PIN no banco. O cofre deste computador só é lido (sem alterar) para os perfis sem PIN no
        // banco: quem ainda tem PIN aqui aparece com PIN e migra no primeiro desbloqueio. Cofre
        // travado só pesa para os perfis sem PIN no banco; quem já tem PIN no banco entra.
        let empresas: Vec<i32> = records.iter().map(|record| record.empresa_id).collect();
        let mut com_pin = pin_banco::perfis_com_pin(&pool, &empresas).await?;
        match pins_locais_pendentes(&records, &com_pin).await {
            Ok(pendentes) => {
                com_pin.extend(pendentes);
                (com_pin, false)
            }
            Err(motivo) => {
                warn!("Cofre de senhas indisponível ao montar o status (PIN no banco): {}", motivo);
                (com_pin, true)
            }
        }
    } else {
        // O cofre é consultado uma única vez por status, fora do worker async e com limite de tempo.
        // Se estiver travado, o status sai marcado em vez de repetir um prompt do sistema por perfil.
        let records_para_o_cofre = records.clone();
        let consulta = db::etapa(
            "cofre",
            run_keyring_blocking(KEYRING_READ_TIMEOUT, move || consultar_cofre(&records_para_o_cofre, active_id)),
        )
        .await;
        let consulta = migrar_pin_legado_se_pendente(consulta, &active_profile).await?;
        match consulta {
            Ok(consulta) => (consulta.com_pin, false),
            Err(motivo) => {
                warn!("Cofre de senhas indisponível ao montar o status: {}", motivo);
                (std::collections::HashSet::new(), true)
            }
        }
    };

    let mut profiles = Vec::new();
    for profile in records {
        let pin_configured = com_pin.contains(&profile.id);
        let mesma_empresa = profile.empresa_id == active_profile.empresa_id;
        let mut summary = profile_summary(profile, pin_configured)?;
        if !mesma_empresa {
            summary.permissions.clear();
            summary.tour_permissoes_vistas = None;
        }
        profiles.push(summary);
    }

    let active_summary = profiles
        .iter()
        .find(|profile| profile.id == active_id)
        .cloned()
        .ok_or_else(|| "Perfil ativo indisponível".to_string())?;

    let active_empresa_id = match current_session_profile()? {
        // `records` só traz perfis ativos de empresas ativas (o mesmo filtro de
        // `company_id_for_profile`), então a empresa do perfil ativo já é a da sessão, sem
        // outra consulta.
        Some((_, profile)) if profile.id == active_summary.id => Some(active_profile.empresa_id),
        _ => None,
    };

    let (unlocked, expires_at) = match current_session_profile()? {
        Some((until, profile)) if profile.id == active_summary.id => {
            let mut session = session_state().lock().map_err(|_| "Sessão sensível indisponível".to_string())?;
            let key = generate_session_key();
            if let Ok((obfuscated, key)) = obfuscate_profile(&active_summary, &key) {
                session.profile_obfuscated = Some(obfuscated);
                session.profile_key = Some(key);
            }
            (true, Some(until.to_rfc3339()))
        }
        Some(_) if selection_changed_since(selected_at_start) => {
            if !last_attempt {
                return Ok(None);
            }
            (false, None)
        }
        Some(_) => {
            clear_session()?;
            (false, None)
        }
        None => (false, None),
    };

    let visible_profiles = if unlocked {
        profiles
    } else {
        profiles
            .into_iter()
            .map(|mut profile| {
                profile.permissions = Vec::new();
                profile.tour_permissoes_vistas = None;
                profile
            })
            .collect()
    };

    Ok(Some(SensitiveAccessStatus {
        pin_configured: active_summary.pin_configured,
        unlocked,
        expires_at,
        active_profile_id: Some(active_summary.id),
        active_empresa_id: active_empresa_id.filter(|_| unlocked),
        active_profile_name: Some(active_summary.nome.clone()),
        active_role: if unlocked {
            Some(active_summary.role.clone())
        } else {
            None
        },
        permissions: if unlocked {
            active_summary.permissions.clone()
        } else {
            Vec::new()
        },
        can_manage_profiles: unlocked && has_permission(&active_summary, PERMISSION_MANAGE_PROFILES),
        profiles: visible_profiles,
        keyring_bloqueado,
        pin_no_banco,
    }))
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn get_sensitive_access_status() -> Result<SensitiveAccessStatus, String> {
    status_snapshot().await
}

/// O que a troca/criação de PIN exige de quem chama, conforme o estado do perfil alvo.
#[derive(Debug, PartialEq, Eq)]
enum ExigenciaDoPin {
    PinAtual,
    GerenciarPerfis,
    Nenhuma,
}

fn exigencia_para_configurar_pin(pin_local: bool, pin_required: bool, algum_pin_no_computador: bool) -> ExigenciaDoPin {
    if pin_local {
        ExigenciaDoPin::PinAtual
    } else if pin_required || algum_pin_no_computador {
        ExigenciaDoPin::GerenciarPerfis
    } else {
        ExigenciaDoPin::Nenhuma
    }
}

/// Só o perfil explicitamente selecionado (e ativo, de empresa ativa) pode ter o PIN configurado
/// por este comando. Ao contrário de `select_active_profile`, não cai no perfil padrão.
fn perfil_selecionado_para_pin(records: &[SecurityProfileRecord], selected_id: i32) -> Result<SecurityProfileRecord, String> {
    records.iter()
        .find(|profile| profile.id == selected_id)
        .cloned()
        .ok_or_else(|| "O perfil selecionado não está mais disponível. Escolha o perfil novamente antes de configurar o PIN.".to_string())
}

/// O que a tela de entrar precisa saber, lido na hora, para escolher entre criar PIN, desbloquear
/// com PIN ou entrar sem PIN: o perfil ativo e se ele tem PIN neste computador. Uma leitura do
/// banco e uma passagem pelo cofre só com o perfil ativo (e o PIN legado), em vez do status inteiro.
/// Com o cofre indisponível, `keyring_bloqueado` sai verdadeiro e `pin_configured` falso: a tela
/// para no aviso e nunca trata isso como "sem PIN".
#[derive(Debug, Serialize)]
pub struct PreparoDesbloqueio {
    pub active_profile_id: i32,
    pub nome: String,
    pub role: String,
    pub pin_configured: bool,
    pub pin_required: bool,
    pub keyring_bloqueado: bool,
    pub pin_no_banco: bool,
}

/// Chamado pela tela de PIN ao abrir e ao começar a digitar: o ping ou a reconexão das conexões
/// do login acontece enquanto a pessoa digita, não depois do "Entrar". Não lê dados nem renova a sessão.
#[tauri::command]
#[instrument(skip_all)]
pub async fn aquecer_conexao_login() -> bool {
    db::aquecer_conexoes_do_login().await
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn preparar_desbloqueio() -> Result<PreparoDesbloqueio, String> {
    db::medir_comando("preparar_desbloqueio", true, preparar_desbloqueio_medido()).await
}

async fn preparar_desbloqueio_medido() -> Result<PreparoDesbloqueio, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let (record, ligado) = tokio::join!(fetch_active_profile_record(), pin_banco::ligado(&pool));
    let record = record?;
    let active_id = record.id;
    if ligado? {
        let estado = pin_banco::status(&pool, active_id, record.empresa_id).await?;
        // Sem PIN no banco, o PIN deste computador (se houver) migra no desbloqueio.
        let consulta = if estado.tem_pin { Ok(true) } else { pin_local_pendente(&record).await };
        let (pin_configured, keyring_bloqueado) = match consulta {
            Ok(pendente) => (pendente, false),
            Err(motivo) => {
                warn!("Cofre de senhas indisponível ao preparar o desbloqueio (PIN no banco): {}", motivo);
                (false, true)
            }
        };
        return Ok(PreparoDesbloqueio {
            active_profile_id: active_id,
            nome: record.nome,
            role: record.role,
            pin_configured,
            pin_required: record.pin_required,
            keyring_bloqueado,
            pin_no_banco: true,
        });
    }
    let so_o_ativo = vec![record.clone()];
    let consulta = db::etapa(
        "cofre",
        run_keyring_blocking(KEYRING_READ_TIMEOUT, move || consultar_cofre(&so_o_ativo, active_id)),
    )
    .await;
    let legado_pendente = matches!(&consulta, Ok(consulta) if consulta.legado_pendente);
    let consulta = migrar_pin_legado_se_pendente(consulta, &record).await?;
    let (pin_configured, keyring_bloqueado) = match consulta {
        Ok(consulta) => (consulta.com_pin.contains(&active_id), false),
        Err(motivo) => {
            warn!("Cofre de senhas indisponível ao preparar o desbloqueio: {}", motivo);
            (false, true)
        }
    };
    Ok(PreparoDesbloqueio {
        active_profile_id: active_id,
        nome: record.nome,
        role: record.role,
        pin_configured,
        pin_required: record.pin_required || legado_pendente,
        keyring_bloqueado,
        pin_no_banco: false,
    })
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn configure_sensitive_pin(pin: String, current_pin: Option<String>) -> Result<SensitiveAccessStatus, String> {
    validate_new_pin(&pin)?;

    let records = fetch_profile_records().await?;
    let active_record = perfil_selecionado_para_pin(&records, SELECTED_PROFILE_ID.load(Ordering::Relaxed))?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    if pin_banco::ligado(&pool).await? {
        return configurar_pin_no_banco(&pool, &records, active_record, &pin, current_pin).await;
    }
    let (active_profile, stored) = resumo_e_pin(active_record.clone()).await?;
    let algum_pin = if stored.is_some() || active_record.pin_required { true } else { any_profile_has_pin().await? };
    match exigencia_para_configurar_pin(stored.is_some(), active_record.pin_required, algum_pin) {
        ExigenciaDoPin::PinAtual => {
            let stored = stored.as_ref().ok_or_else(|| "PIN local indisponível".to_string())?;
            let provided_pin = current_pin.ok_or_else(|| "Informe o PIN atual para alterar o acesso sensível.".to_string())?;
            if !verify_pin_async(provided_pin.trim(), stored).await {
                warn!("Tentativa de alteração de PIN com credencial inválida");
                record_security_event("PIN_CHANGE_FAILED", Some(&active_profile), "PIN atual inválido", false).await;
                return Err(format!(
                    "Não foi possível criar um PIN novo porque o perfil \"{}\" (ID {}) já possui um PIN local configurado. O PIN atual informado não confere. Use \"Esqueci minha senha\" para redefini-lo ou remova o PIN pelo administrador.",
                    active_profile.nome, active_profile.id
                ));
            }
        }
        ExigenciaDoPin::GerenciarPerfis => {
            require_permission(PERMISSION_MANAGE_PROFILES)?;
        }
        ExigenciaDoPin::Nenhuma => {}
    }

    if pin.trim().is_empty() {
        return Err("Informe um PIN de 4 a 8 dígitos.".to_string());
    }
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
    let primeiro_pin = !active_record.pin_required && !active_profile.pin_configured;
    mark_profile_pin_required(&mut tx, active_record.empresa_id, active_profile.id, primeiro_pin).await?;
    store_profile_pin(active_profile.id, &pin)?;
    tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;
    reset_unlock_attempts(active_profile.id);
    unlock_session(active_profile.clone())?;
    record_security_event("PIN_CHANGED", Some(&active_profile), "PIN do perfil ativo atualizado", true).await;
    status_snapshot().await
}

/// `configure_sensitive_pin` com o PIN no banco: mesmas exigências, mas "tem PIN" e o PIN atual
/// vêm do banco (a conferência do PIN atual conta tentativa no contador central) e o PIN novo é
/// gravado pela RPC na mesma transação que marca `pin_required`.
async fn configurar_pin_no_banco(
    pool: &PgPool,
    records: &[SecurityProfileRecord],
    active_record: SecurityProfileRecord,
    pin: &str,
    current_pin: Option<String>,
) -> Result<SensitiveAccessStatus, String> {
    let profile_id = active_record.id;
    let empresa_id = active_record.empresa_id;
    let estado = pin_banco::status(pool, profile_id, empresa_id).await?;
    // O PIN atual pode estar só neste computador: conta como "tem PIN" e migra ao ser conferido.
    let tem_pin = estado.tem_pin || pin_local_pendente(&active_record).await?;
    if active_record.pin_required && !tem_pin {
        return Err(SEM_PIN_NO_BANCO.to_string());
    }
    let active_profile = profile_summary(active_record.clone(), tem_pin)?;
    let algum_pin = if tem_pin || active_record.pin_required {
        true
    } else {
        let empresas: Vec<i32> = records.iter().map(|record| record.empresa_id).collect();
        let com_pin = pin_banco::perfis_com_pin(pool, &empresas).await?;
        // Cofre travado conta como "pode haver PIN": exige gerenciar perfis, nunca libera.
        records.iter().any(|record| com_pin.contains(&record.id))
            || pins_locais_pendentes(records, &com_pin).await.map(|pendentes| !pendentes.is_empty()).unwrap_or(true)
    };
    let mut ator = profile_id;
    match exigencia_para_configurar_pin(tem_pin, active_record.pin_required, algum_pin) {
        ExigenciaDoPin::PinAtual => {
            let provided_pin = current_pin.ok_or_else(|| "Informe o PIN atual para alterar o acesso sensível.".to_string())?;
            validate_pin_format(&provided_pin)?;
            if !conferir_pin_no_banco(pool, &active_record, &provided_pin).await? {
                warn!("Tentativa de alteração de PIN com credencial inválida");
                record_security_event("PIN_CHANGE_FAILED", Some(&active_profile), "PIN atual inválido", false).await;
                return Err(format!(
                    "Não foi possível criar um PIN novo porque o perfil \"{}\" (ID {}) já possui um PIN configurado. O PIN atual informado não confere. Use \"Esqueci minha senha\" para redefini-lo ou peça um código ao administrador.",
                    active_profile.nome, active_profile.id
                ));
            }
        }
        ExigenciaDoPin::GerenciarPerfis => {
            ator = require_permission(PERMISSION_MANAGE_PROFILES)?.id;
        }
        ExigenciaDoPin::Nenhuma => {}
    }

    if pin.trim().is_empty() {
        return Err("Informe um PIN de 4 a 8 dígitos.".to_string());
    }
    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
    let primeiro_pin = !active_record.pin_required && !tem_pin;
    mark_profile_pin_required(&mut tx, empresa_id, profile_id, primeiro_pin).await?;
    pin_banco::definir(&mut tx, profile_id, empresa_id, pin, pin_banco::OrigemDefinicao::Definido, Some(ator)).await?;
    tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;
    let mut active_profile = active_profile;
    active_profile.pin_configured = true;
    unlock_session(active_profile.clone())?;
    record_security_event("PIN_CHANGED", Some(&active_profile), "PIN do perfil ativo atualizado no banco", true).await;
    status_snapshot().await
}

/// `unlock_sensitive_access` com o PIN no banco. Sem banco não há desbloqueio.
async fn desbloquear_com_pin_no_banco(
    pool: &PgPool,
    active_record: SecurityProfileRecord,
    pin: &str,
) -> Result<SensitiveAccessStatus, String> {
    let active_profile = profile_summary(active_record.clone(), true)?;
    if !conferir_pin_no_banco(pool, &active_record, pin).await? {
        warn!("Tentativa de desbloqueio sensível com PIN inválido");
        spawn_security_event("UNLOCK_FAILED", Some(active_profile.clone()), "PIN inválido".to_string(), false);
        return Err(format!(
            "O PIN informado não corresponde ao PIN já configurado para o perfil \"{}\" (ID {}). Esta ação é um desbloqueio, não a criação de um PIN novo. Se você não reconhece esse PIN, use \"Esqueci minha senha\" para redefini-lo.",
            active_profile.nome, active_profile.id
        ));
    }
    debug!("Acesso sensível desbloqueado para perfil {}", active_profile.nome);
    unlock_session(active_profile.clone())?;
    // Auditoria em segundo plano: banco lento não segura o "Validando...".
    spawn_security_event("UNLOCK_SUCCESS", Some(active_profile.clone()), "Sessão sensível desbloqueada".to_string(), true);
    status_snapshot_com_flag(Some(true)).await
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn unlock_sensitive_access(pin: String) -> Result<SensitiveAccessStatus, String> {
    db::medir_comando("desbloquear", true, unlock_sensitive_access_medido(pin)).await
}

async fn unlock_sensitive_access_medido(pin: String) -> Result<SensitiveAccessStatus, String> {
    validate_pin_format(&pin)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let (active_record, ligado) = tokio::join!(fetch_active_profile_record(), pin_banco::ligado(&pool));
    let active_record = active_record?;
    if ligado? {
        return desbloquear_com_pin_no_banco(&pool, active_record, &pin).await;
    }
    let (active_profile, stored) = resumo_e_pin(active_record).await?;
    check_unlock_lockout(active_profile.id)?;
    let stored = stored.ok_or_else(|| format!(
        "O perfil \"{}\" (ID {}) não possui PIN local configurado. Esta tela está tentando desbloquear um PIN inexistente; feche e abra o AutoOS novamente para iniciar a criação do PIN.",
        active_profile.nome, active_profile.id
    ))?;

    if !db::etapa("argon2", verify_pin_async(pin.trim(), &stored)).await {
        record_unlock_failure(active_profile.id);
        warn!("Tentativa de desbloqueio sensível com PIN inválido");
        spawn_security_event("UNLOCK_FAILED", Some(active_profile.clone()), "PIN inválido".to_string(), false);
        return Err(format!(
            "O PIN informado não corresponde ao PIN já configurado para o perfil \"{}\" (ID {}). Esta ação é um desbloqueio, não a criação de um PIN novo. Se você não reconhece esse PIN, use \"Esqueci minha senha\" para redefini-lo.",
            active_profile.nome, active_profile.id
        ));
    }

    regravar_pin_legado(active_profile.id, pin.trim(), &stored)?;
    reset_unlock_attempts(active_profile.id);
    debug!("Acesso sensível desbloqueado para perfil {}", active_profile.nome);
    unlock_session(active_profile.clone())?;
    // A auditoria grava em segundo plano: banco lento não segura o "Validando...".
    spawn_security_event("UNLOCK_SUCCESS", Some(active_profile.clone()), "Sessão sensível desbloqueada".to_string(), true);
    status_snapshot_com_flag(Some(false)).await
}

/// Confirma novamente o PIN do perfil que já está autenticado, sem trocar a
/// identidade da sessão. Operações persistentes em lote usam esta etapa para
/// exigir presença administrativa e manter o mesmo controle de tentativas.
pub(crate) async fn confirm_authenticated_profile_pin(
    profile: &SecurityProfileSummary,
    pin: &str,
) -> Result<(), String> {
    validate_pin_format(pin)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    if pin_banco::ligado(&pool).await? {
        let record = fetch_profile_record_by_id(profile.id).await?;
        if !conferir_pin_no_banco(&pool, &record, pin).await? {
            warn!("Confirmação administrativa em lote com PIN inválido");
            record_security_event(
                "ADMIN_CONFIRMATION_FAILED",
                Some(profile),
                "PIN inválido em operação persistente em lote",
                false,
            )
            .await;
            return Err("PIN do administrador inválido.".to_string());
        }
        return Ok(());
    }
    check_unlock_lockout(profile.id)?;
    let record = fetch_profile_record_by_id(profile.id).await?;
    let stored = load_profile_pin_for_record_async(&record).await?
        .ok_or_else(|| "O perfil administrador não possui PIN configurado.".to_string())?;

    if !verify_pin_async(pin.trim(), &stored).await {
        record_unlock_failure(profile.id);
        warn!("Confirmação administrativa em lote com PIN inválido");
        record_security_event(
            "ADMIN_CONFIRMATION_FAILED",
            Some(profile),
            "PIN inválido em operação persistente em lote",
            false,
        )
        .await;
        return Err("PIN do administrador inválido.".to_string());
    }

    regravar_pin_legado(profile.id, pin.trim(), &stored)?;
    reset_unlock_attempts(profile.id);
    Ok(())
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn unlock_session_without_pin() -> Result<SensitiveAccessStatus, String> {
    db::medir_comando("desbloquear_sem_pin", true, unlock_session_without_pin_medido()).await
}

async fn unlock_session_without_pin_medido() -> Result<SensitiveAccessStatus, String> {
    let active_record = fetch_active_profile_record().await?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let (active_profile, pin_do_perfil) = resumo_e_pin_do_perfil(&pool, active_record).await?;
    if let PinDoPerfil::Banco { configurado, .. } = pin_do_perfil {
        if configurado {
            return Err("Este perfil tem PIN cadastrado. Informe esse PIN para desbloquear.".to_string());
        }
        if active_profile.pin_required {
            return Err(SEM_PIN_NO_BANCO.to_string());
        }
    } else if pin_do_perfil.configurado() {
        return Err(format!(
            "O perfil \"{}\" (ID {}) possui um PIN local configurado. Informe esse PIN para desbloquear ou use \"Esqueci minha senha\" para redefini-lo.",
            active_profile.nome, active_profile.id
        ));
    }
    ensure_pinless_session_allowed(&active_profile)?;
    unlock_session(active_profile.clone())?;
    spawn_security_event("SESSION_UNLOCKED_NO_PIN", Some(active_profile.clone()), "Sessão desbloqueada sem PIN".to_string(), true);
    status_snapshot().await
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn lock_sensitive_access() -> Result<bool, String> {
    let profile = current_session_profile()?.map(|(_, profile)| profile);
    clear_session()?;
    if let Some(profile) = profile.as_ref() {
        record_security_event("LOCK", Some(profile), "Sessão sensível bloqueada", true).await;
    }
    Ok(true)
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn set_active_security_profile(profile_id: i32, pin: String, confirm_pin: Option<String>) -> Result<SensitiveAccessStatus, String> {
    db::medir_comando("trocar_perfil", true, set_active_security_profile_medido(profile_id, pin, confirm_pin)).await
}

async fn set_active_security_profile_medido(profile_id: i32, pin: String, confirm_pin: Option<String>) -> Result<SensitiveAccessStatus, String> {
    // The actor is only used for the audit event. Read it from the current
    // session instead of issuing another profile query before the actual switch.
    let actor = current_session_profile()?.map(|(_, profile)| profile);
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    // O perfil e a flag não dependem um do outro: vão ao banco juntos.
    let (profile, ligado) = tokio::join!(
        db::leitura_resiliente(&pool, "perfis", |conexao| {
            Box::pin(query_profile_by_id_sql(&mut **conexao, None, profile_id, false))
        }),
        pin_banco::ligado(&pool),
    );
    let profile = profile
        .map_err(super::operator_errors::mapear_erro_sql)?
        .ok_or_else(|| "Perfil de segurança indisponível".to_string())?;
    let (summary, pin_do_perfil) = resumo_e_pin_com_flag(&pool, profile.clone(), ligado?).await?;
    let tem_pin = pin_do_perfil.configurado();
    let pin_no_banco = matches!(pin_do_perfil, PinDoPerfil::Banco { .. });
    let (stored, estado_no_banco) = match pin_do_perfil {
        PinDoPerfil::Local(stored) => (stored, None),
        PinDoPerfil::Banco { estado, .. } => (None, Some(estado)),
    };
    let provision_admin_pin = !tem_pin && summary.role == "ADMIN" && !profile.pin_required;
    if !tem_pin && profile.pin_required {
        if pin_no_banco {
            return Err(SEM_PIN_NO_BANCO.to_string());
        }
        return Err("Este perfil exige PIN, mas ele não está configurado neste computador. Peça a um administrador para configurar o PIN em Equipe e acessos, ou use a recuperação de acesso.".to_string());
    }
    if let Some(ref stored_pin) = stored {
        validate_pin_format(&pin)?;
        check_unlock_lockout(profile_id)?;
        if !db::etapa("argon2", verify_pin_async(pin.trim(), stored_pin)).await {
            record_unlock_failure(profile_id);
            spawn_security_event("PROFILE_SWITCH_FAILED", actor.clone(), "PIN do perfil de destino inválido".to_string(), false);
            return Err("PIN do perfil selecionado inválido".to_string());
        }
        regravar_pin_legado(profile_id, pin.trim(), stored_pin)?;
    } else if pin_no_banco && tem_pin {
        validate_pin_format(&pin)?;
        if !conferir_pin_no_banco_com_estado(&pool, &profile, &pin, estado_no_banco).await? {
            spawn_security_event("PROFILE_SWITCH_FAILED", actor.clone(), "PIN do perfil de destino inválido".to_string(), false);
            return Err("PIN do perfil selecionado inválido".to_string());
        }
    } else if provision_admin_pin {
        validate_new_pin(&pin)?;
        if pin.trim().is_empty() {
            return Err("Defina um PIN para o perfil administrador".to_string());
        }
        if confirm_pin.as_deref() != Some(pin.as_str()) {
            return Err("Os PINs não conferem".to_string());
        }
    } else if !pin.is_empty() {
        return Err("Este perfil não possui PIN configurado".to_string());
    } else {
        ensure_pinless_session_allowed(&summary)?;
    }
    // A troca pertence somente a esta instância do aplicativo. Nunca altera
    // is_default no banco compartilhado nem os timestamps de outros perfis.
    if provision_admin_pin {
        let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
        mark_profile_pin_required(&mut tx, profile.empresa_id, profile_id, true).await?;
        if pin_no_banco {
            pin_banco::definir(&mut tx, profile_id, profile.empresa_id, &pin, pin_banco::OrigemDefinicao::Definido, Some(profile_id)).await?;
        } else {
            store_profile_pin(profile_id, &pin)?;
        }
        tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;
    }

    reset_unlock_attempts(profile_id);
    let mut summary = summary;
    if provision_admin_pin && pin_no_banco {
        summary.pin_configured = true;
    }
    unlock_session(summary.clone())?;
    // Auditoria em segundo plano: banco lento não segura a troca de perfil.
    if provision_admin_pin {
        spawn_security_event("PIN_CONFIGURED_ON_SWITCH", Some(summary.clone()), "PIN inicial do perfil configurado".to_string(), true);
    }
    spawn_security_event(
        "PROFILE_SWITCH",
        actor.clone(),
        format!("Perfil ativo alterado para {}", summary.nome),
        true,
    );
    status_snapshot_com_flag(Some(pin_no_banco)).await
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn create_security_profile(input: SecurityProfileInput, pin: String) -> Result<SensitiveAccessStatus, String> {
    let actor = require_permission(PERMISSION_MANAGE_PROFILES)?;

    let nome = input.nome.trim();
    if nome.chars().count() < 3 {
        return Err("Nome do perfil deve ter no mínimo 3 caracteres".to_string());
    }
    validate_new_pin(&pin)?;
    let email = validar_email_profissional(input.email_profissional.as_deref())?;

    let role = normalize_role(&input.role)?;
    let permissions = normalize_permissions(&role, &input.permissions)?;
    validar_perfil_ativo_056(&role, &permissions)?;
    if pin.trim().is_empty() && (role == "ADMIN" || has_permission_values(&permissions, PERMISSION_MANAGE_PROFILES)) {
        return Err("Perfis com acesso à administração exigem PIN".to_string());
    }
    let permissions_json = serde_json::to_string(&permissions).map_err(|e| e.to_string())?;

    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = company_id_for_profile(&pool, &actor).await?;
    let pin_no_banco = pin_banco::ligado(&pool).await?;
    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
    let row = sqlx::query(
        "INSERT INTO security_profiles (nome, role, permissions, ativo, is_default, pin_required, empresa_id, email_profissional, atende_tecnico, atualizado_em)
         VALUES ($1, $2, $3, true, false, $4, $5, $6, $7, NOW()) RETURNING id"
    )
    .bind(nome)
    .bind(&role)
    .bind(&permissions_json)
    .bind(!pin.trim().is_empty())
    .bind(empresa_id)
    .bind(&email)
    .bind(input.atende_tecnico)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        let resposta = super::operator_errors::mapear_erro_sql(e);
        if resposta.starts_with("AUTOOS:23505") {
            resposta
        } else {
            super::operator_errors::trocar_frase(&resposta, "Não foi possível criar o perfil. Tente novamente.")
        }
    })?;

    let profile_id: i32 = row.try_get("id").map_err(super::operator_errors::mapear_erro_sql)?;
    if !pin.trim().is_empty() {
        if pin_no_banco {
            pin_banco::definir(&mut tx, profile_id, empresa_id, &pin, pin_banco::OrigemDefinicao::Definido, Some(actor.id)).await?;
        } else {
            store_profile_pin(profile_id, &pin)?;
        }
    }
    tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;

    let created = to_profile_summary(fetch_profile_record_by_id(profile_id).await?).await?;
    record_security_event(
        "PROFILE_CREATED",
        Some(&actor),
        format!("Perfil {} criado com papel {}", created.nome, created.role),
        true,
    )
    .await;
    status_snapshot().await
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn update_security_profile(profile_id: i32, input: SecurityProfileInput, admin_pin: String) -> Result<SensitiveAccessStatus, String> {
    let actor = require_permission(PERMISSION_MANAGE_PROFILES)?;

    match conferir_pin_admin_no_banco(&actor, &admin_pin).await? {
        Some(true) => {}
        Some(false) => {
            spawn_security_event("PROFILE_UPDATE_FAILED", Some(actor.clone()), "PIN do administrador inválido".to_string(), false);
            return Err("PIN do administrador inválido".to_string());
        }
        None => {
            let stored = load_profile_pin_async(actor.id).await?;
            if let Some(ref stored_pin) = stored {
                if !verify_pin_async(admin_pin.trim(), stored_pin).await {
                    spawn_security_event("PROFILE_UPDATE_FAILED", Some(actor.clone()), "PIN do administrador inválido".to_string(), false);
                    return Err("PIN do administrador inválido".to_string());
                }
            } else {
                return Err("Seu perfil não possui PIN configurado".to_string());
            }
        }
    }

    let current = to_profile_summary(fetch_profile_record_by_id(profile_id).await?).await?;
    let nome = input.nome.trim();
    if nome.len() < 3 {
        return Err("Nome do perfil deve ter no mínimo 3 caracteres".to_string());
    }
    let email = validar_email_profissional(input.email_profissional.as_deref())?;

    let role = normalize_role(&input.role)?;
    let permissions = normalize_permissions(&role, &input.permissions)?;
    validar_perfil_ativo_056(&role, &permissions)?;
    if !profile_requires_pin(&current) && (role == "ADMIN" || has_permission_values(&permissions, PERMISSION_MANAGE_PROFILES)) {
        return Err("Este perfil não exige PIN. Gere um código de acesso para a pessoa criar o PIN antes de conceder acesso à administração".to_string());
    }
    if !has_permission_values(&permissions, PERMISSION_MANAGE_PROFILES)
        && has_permission(&current, PERMISSION_MANAGE_PROFILES)
        && count_manager_profiles_excluding(profile_id).await? == 0
    {
        return Err("Deve existir pelo menos um perfil com permissão para gerenciar perfis".to_string());
    }

    let permissions_json = serde_json::to_string(&permissions).map_err(|e| e.to_string())?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    sqlx::query(
        "UPDATE security_profiles
         SET nome = $1, role = $2, permissions = $3, email_profissional = $5, atende_tecnico = $6, atualizado_em = NOW()
         WHERE id = $4"
    )
    .bind(nome)
    .bind(&role)
    .bind(&permissions_json)
    .bind(profile_id)
    .bind(&email)
    .bind(input.atende_tecnico)
    .execute(&pool)
    .await
    .map_err(|e| {
        let resposta = super::operator_errors::mapear_erro_sql(e);
        if resposta.starts_with("AUTOOS:23505") {
            resposta
        } else {
            super::operator_errors::trocar_frase(&resposta, "Não foi possível atualizar o perfil. Tente novamente.")
        }
    })?;

    if actor.id == profile_id {
        clear_session()?;
    }

    record_security_event(
        "PROFILE_UPDATED",
        Some(&actor),
        format!("Perfil {} atualizado", nome),
        true,
    )
    .await;
    status_snapshot().await
}

// IDs de perfis são positivos. O limite da prova de banco é por instalação e separado do PIN.
const TENTATIVAS_CREDENCIAIS_BANCO: i32 = 0;
static PROVA_BANCO_EM_ANDAMENTO: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn alvo_banco_confere(
    options: &sqlx::postgres::PgConnectOptions,
    host: &str,
    port: u16,
    database: &str,
    username: &str,
) -> bool {
    let host = host.trim().trim_end_matches('.');
    let host_configurado = options.get_host().trim_end_matches('.');
    let mesmo_host = match (host.parse::<std::net::IpAddr>(), host_configurado.parse::<std::net::IpAddr>()) {
        (Ok(ip), Ok(ip_configurado)) => ip == ip_configurado,
        _ => host.eq_ignore_ascii_case(host_configurado),
    };
    options.get_socket().is_none()
        && mesmo_host
        && port == options.get_port()
        && database.trim() == options.get_database().unwrap_or(options.get_username())
        && username.trim() == options.get_username()
}

fn alvo_da_prova_confere(
    options: &sqlx::postgres::PgConnectOptions,
    host: &str,
    port: u16,
    database: &str,
    username: &str,
) -> bool {
    // O diálogo envia o destino vazio para usar as coordenadas do próprio pool.
    if (host, port, database, username) == ("", 0, "", "") {
        return options.get_socket().is_none();
    }
    alvo_banco_confere(options, host, port, database, username)
}

async fn provar_credenciais_banco(
    pool: &PgPool,
    host: &str,
    port: u16,
    database: &str,
    username: &str,
    password: &str,
) -> Result<bool, String> {
    use sqlx::Connection;

    let _prova = PROVA_BANCO_EM_ANDAMENTO
        .try_lock()
        .map_err(|_| "Uma verificação do banco já está em andamento.".to_string())?;
    check_unlock_lockout(TENTATIVAS_CREDENCIAIS_BANCO)?;

    let options = pool.connect_options();
    let validas = if !password.is_empty()
        && alvo_da_prova_confere(&options, host, port, database, username)
    {
        let autenticacao = options.as_ref().clone().password(password);
        let sem_senha = options.as_ref().clone().password("");
        tokio::time::timeout(std::time::Duration::from_secs(6), async {
            let Ok(mut conn) = sqlx::PgConnection::connect_with(&autenticacao).await else {
                return false;
            };
            if sqlx::query("SELECT 1").execute(&mut conn).await.is_err() {
                return false;
            }
            drop(conn);
            // Uma autenticação sem senha (ex.: trust) não fornece o fator de recuperação.
            matches!(
                sqlx::PgConnection::connect_with(&sem_senha).await,
                Err(sqlx::Error::Database(ref err)) if err.code().as_deref() == Some("28P01")
            )
        })
        .await
        .unwrap_or(false)
    } else {
        false
    };

    if validas {
        reset_unlock_attempts(TENTATIVAS_CREDENCIAIS_BANCO);
    } else {
        record_unlock_failure(TENTATIVAS_CREDENCIAIS_BANCO);
    }
    Ok(validas)
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn verificar_credenciais_banco(
    host: String,
    port: u16,
    database: String,
    username: String,
    password: String,
) -> Result<bool, String> {
    let pool = get_pool().await.map_err(|_| "Banco ativo indisponível.".to_string())?;
    provar_credenciais_banco(&pool, &host, port, &database, &username, &password).await
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn redefinir_pin_via_db(
    host: String,
    port: u16,
    database: String,
    username: String,
    password: String,
    profile_id: i32,
    new_pin: String,
) -> Result<bool, String> {
    record_security_event(
        "PIN_RECOVERY_ATTEMPT",
        None,
        format!("Tentativa de recovery de PIN para o perfil {}", profile_id),
        true,
    )
    .await;

    validate_new_pin(&new_pin)?;
    if new_pin.trim().is_empty() {
        return Err("Informe um PIN de 4 a 8 dígitos.".to_string());
    }

    let pool = get_pool().await.map_err(|_| "Banco ativo indisponível.".to_string())?;
    let prova = async {
        let empresa_id = match current_session_profile()? {
            Some((_, profile)) => Some(company_id_for_profile(&pool, &profile).await?),
            None => None,
        };
        let record = query_profile_by_id(&pool, empresa_id, profile_id, false).await?;
        if provar_credenciais_banco(&pool, &host, port, &database, &username, &password).await? {
            Ok(record)
        } else {
            Err("Credenciais do banco de dados inválidas".to_string())
        }
    }
    .await;
    let record = match prova {
        Ok(record) => record,
        Err(motivo) => {
            record_security_event(
                "PIN_RECOVERY_FAILED",
                None,
                format!("Prova de recuperação negada para o perfil {}", profile_id),
                false,
            )
            .await;
            return Err(motivo);
        }
    };
    let profile = to_profile_summary(record.clone()).await?;
    let pin_no_banco = pin_banco::ligado(&pool).await?;
    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
    mark_profile_pin_required(&mut tx, record.empresa_id, profile_id, false).await?;
    if pin_no_banco {
        pin_banco::definir(&mut tx, profile_id, record.empresa_id, &new_pin, pin_banco::OrigemDefinicao::Recuperacao, None).await?;
    } else {
        store_profile_pin(profile_id, &new_pin)?;
    }
    tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;

    record_security_event(
        "PIN_RECOVERY_SUCCESS",
        None,
        format!("PIN redefinido via recovery para o perfil {}", profile.nome),
        true,
    )
    .await;

    Ok(true)
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn list_security_profiles(include_inactive: Option<bool>) -> Result<Vec<SecurityProfileSummary>, String> {
    require_permission(PERMISSION_MANAGE_PROFILES)?;
    let include_inactive = include_inactive.unwrap_or(false);
    let records = fetch_profile_records_with_scope(include_inactive).await?;
    resumos_lendo_o_cofre_uma_vez(records).await
}

/// Resumos de vários perfis com uma só passagem pelo cofre (um limite de tempo, e para na primeira
/// falha), em vez de uma leitura com limite próprio por perfil.
async fn resumos_lendo_o_cofre_uma_vez(records: Vec<SecurityProfileRecord>) -> Result<Vec<SecurityProfileSummary>, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    if pin_banco::ligado(&pool).await? {
        let empresas: Vec<i32> = records.iter().map(|record| record.empresa_id).collect();
        let mut com_pin = pin_banco::perfis_com_pin(&pool, &empresas).await?;
        // Como no status: quem ainda tem PIN só neste computador aparece com PIN (migra no uso).
        match pins_locais_pendentes(&records, &com_pin).await {
            Ok(pendentes) => com_pin.extend(pendentes),
            Err(motivo) => warn!("Cofre de senhas indisponível ao listar a equipe (PIN no banco): {}", motivo),
        }
        return records
            .into_iter()
            .map(|record| {
                let pin_configured = com_pin.contains(&record.id);
                profile_summary(record, pin_configured)
            })
            .collect();
    }
    let para_o_cofre = records.clone();
    let com_pin = run_keyring_blocking(KEYRING_READ_TIMEOUT, move || {
        com_passagem(KEYRING_SERVICE, |passagem| {
            let mut com_pin = std::collections::HashSet::new();
            for record in &para_o_cofre {
                if ler_pin_do_perfil(passagem, record)?.is_some() {
                    com_pin.insert(record.id);
                }
            }
            Ok(com_pin)
        })
    })
    .await?;
    records
        .into_iter()
        .map(|record| {
            let pin_configured = com_pin.contains(&record.id);
            profile_summary(record, pin_configured)
        })
        .collect()
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn deactivate_security_profile(profile_id: i32) -> Result<SensitiveAccessStatus, String> {
    let actor = require_permission(PERMISSION_MANAGE_PROFILES)?;
    let profile = to_profile_summary(fetch_profile_record_by_id(profile_id).await?).await?;

    if count_active_profiles_excluding(profile_id).await? == 0 {
        return Err("Deve permanecer pelo menos um perfil ativo no sistema".to_string());
    }

    if has_permission(&profile, PERMISSION_MANAGE_PROFILES)
        && count_manager_profiles_excluding(profile_id).await? == 0
    {
        return Err("Deve permanecer pelo menos um perfil com permissão para gerenciar perfis".to_string());
    }

    let pool = get_pool().await.map_err(|e| e.to_string())?;
    sqlx::query(
        "UPDATE security_profiles
         SET ativo = false, is_default = false, atualizado_em = NOW()
         WHERE id = $1"
    )
    .bind(profile_id)
    .execute(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao desativar perfil de segurança {}: {}", profile_id, e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    if actor.id == profile_id {
        clear_session()?;
    }

    record_security_event(
        "PROFILE_DEACTIVATED",
        Some(&actor),
        format!("Perfil {} desativado", profile.nome),
        true,
    )
    .await;
    status_snapshot().await
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn reactivate_security_profile(profile_id: i32) -> Result<SensitiveAccessStatus, String> {
    let actor = require_permission(PERMISSION_MANAGE_PROFILES)?;
    let profile = to_profile_summary(fetch_profile_record_by_id_any(profile_id).await?).await?;

    if profile.ativo {
        return status_snapshot().await;
    }

    validar_perfil_ativo_056(&profile.role, &profile.permissions)?;

    let pool = get_pool().await.map_err(|e| e.to_string())?;
    sqlx::query(
        "UPDATE security_profiles
         SET ativo = true, atualizado_em = NOW()
         WHERE id = $1"
    )
    .bind(profile_id)
    .execute(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao reativar perfil de segurança {}: {}", profile_id, e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    record_security_event(
        "PROFILE_REACTIVATED",
        Some(&actor),
        format!("Perfil {} reativado", profile.nome),
        true,
    )
    .await;
    status_snapshot().await
}

const EXCLUIR_PERFIL_SQL: &str = "DELETE FROM security_profiles WHERE id = $1 AND empresa_id = $2";

async fn excluir_perfil_da_empresa<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    empresa_id: i32,
    profile_id: i32,
) -> Result<u64, sqlx::Error> {
    sqlx::query(EXCLUIR_PERFIL_SQL)
        .bind(profile_id)
        .bind(empresa_id)
        .execute(executor)
        .await
        .map(|r| r.rows_affected())
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn deletar_perfil(
    profile_id: i32,
    admin_pin: String,
    db_username: String,
    db_password: String,
    db_host: String,
    db_port: u16,
    db_name: String,
) -> Result<bool, String> {
    let actor = require_permission(PERMISSION_MANAGE_PROFILES)?;

    let pin_no_banco = conferir_pin_admin_no_banco(&actor, &admin_pin).await?;
    match pin_no_banco {
        Some(true) => {}
        Some(false) => {
            spawn_security_event(
                "PROFILE_DELETE_FAILED",
                Some(actor.clone()),
                "PIN do administrador inválido".to_string(),
                false,
            );
            return Err("PIN do administrador inválido".to_string());
        }
        None => {
            let stored = load_profile_pin_async(actor.id).await?;
            if let Some(ref stored_pin) = stored {
                if !verify_pin_async(admin_pin.trim(), stored_pin).await {
                    spawn_security_event(
                        "PROFILE_DELETE_FAILED",
                        Some(actor.clone()),
                        "PIN do administrador inválido".to_string(),
                        false,
                    );
                    return Err("PIN do administrador inválido".to_string());
                }
            } else {
                return Err("O perfil administrador não possui PIN configurado".to_string());
            }
        }
    }

    // A prova vale só para o banco ativo do aplicativo: nunca abrimos conexão para um destino
    // enviado pela interface.
    let pool = get_pool().await.map_err(|_| "Banco ativo indisponível.".to_string())?;
    if !provar_credenciais_banco(&pool, &db_host, db_port, &db_name, &db_username, &db_password).await? {
        spawn_security_event(
            "PROFILE_DELETE_FAILED",
            Some(actor.clone()),
            "Credenciais do PostgreSQL inválidas".to_string(),
            false,
        );
        return Err("Credenciais do PostgreSQL inválidas".to_string());
    }

    let profile = to_profile_summary(fetch_profile_record_by_id_any(profile_id).await?).await?;

    if actor.id == profile_id {
        return Err("Não é possível excluir o perfil atualmente ativo. Troque de perfil primeiro.".to_string());
    }

    if count_active_profiles_excluding(profile_id).await? == 0 {
        return Err("Deve permanecer pelo menos um perfil ativo no sistema".to_string());
    }

    let empresa_id = company_id_for_profile(&pool, &actor).await?;
    let excluidos = excluir_perfil_da_empresa(&pool, empresa_id, profile_id).await.map_err(|e| {
        error!("Erro ao excluir perfil de segurança {}: {}", profile_id, e);
        super::operator_errors::mapear_erro_sql(e)
    })?;
    if excluidos != 1 {
        return Err("Perfil de segurança indisponível".to_string());
    }

    if pin_no_banco.is_none() {
        if let Ok(entry) = get_keyring_entry(&profile_keyring_user(profile_id)) {
            let _ = entry.delete_password();
        }
    } else {
        // Flag ligada: a linha do banco já saiu em cascata. O PIN local do perfil excluído não
        // serve nem para migrar nem para a volta da flag, então sai também, sem esperar pelo
        // cofre (uma falha só deixa o órfão, que nenhuma leitura usa).
        if let Err(motivo) =
            run_keyring_blocking(KEYRING_TRANSICAO_TIMEOUT, move || delete_profile_pin_record(profile_id)).await
        {
            warn!(profile_id, "PIN local do perfil excluído ficou no keyring: {}", motivo);
        }
    }

    record_security_event(
        "PROFILE_DELETED",
        Some(&actor),
        format!("Perfil {} excluído permanentemente", profile.nome),
        true,
    )
    .await;

    Ok(true)
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn register_security_audit_export(
    search: Option<String>,
    outcome: Option<String>,
    profile_id: Option<i32>,
    exported_count: i32,
) -> Result<bool, String> {
    let actor = require_permission(PERMISSION_MANAGE_PROFILES)?;
    let details = format!(
        "search={}; outcome={}; profile_id={}; exported_count={}",
        search.as_deref().map(str::trim).filter(|value| !value.is_empty()).unwrap_or("<vazio>"),
        outcome.as_deref().map(str::trim).filter(|value| !value.is_empty()).unwrap_or("ALL"),
        profile_id.map(|value| value.to_string()).unwrap_or_else(|| "ALL".to_string()),
        exported_count,
    );

    record_security_event("AUDIT_EXPORT", Some(&actor), details, true).await;
    Ok(true)
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn list_security_audit_events(limit: Option<i32>) -> Result<Vec<SecurityAuditEventRow>, String> {
    require_permission(PERMISSION_MANAGE_PROFILES)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let max_items = limit.unwrap_or(20).clamp(1, 100) as i64;

    sqlx::query_as::<_, SecurityAuditEventRow>(
        "SELECT id, event_type, profile_id, profile_name, details, success, created_at::text AS created_at
         FROM security_audit_log
         ORDER BY created_at DESC
         LIMIT $1"
    )
    .bind(max_items)
    .fetch_all(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao listar auditoria de segurança: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })
}

fn validate_email_format(email: &str) -> Result<(), String> {
    let trimmed = email.trim();
    if trimmed.is_empty() {
        return Err("Email é obrigatório".to_string());
    }
    if !trimmed.contains('@') {
        return Err("Email inválido".to_string());
    }
    let parts: Vec<&str> = trimmed.split('@').collect();
    if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() || !parts[1].contains('.') {
        return Err("Email inválido".to_string());
    }
    Ok(())
}

fn validate_senha_format(senha: &str) -> Result<(), String> {
    if senha.len() < 6 {
        return Err("Senha deve ter no mínimo 6 caracteres".to_string());
    }
    Ok(())
}

fn hash_company_password(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| {
            error!("Erro ao gerar hash da senha da empresa: {}", error);
            "Não foi possível proteger a senha da empresa".to_string()
        })
}

fn verify_company_password(password: &str, password_hash: &str) -> bool {
    PasswordHash::new(password_hash)
        .ok()
        .and_then(|parsed| Argon2::default().verify_password(password.as_bytes(), &parsed).ok())
        .is_some()
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn registrar_empresa(
    nome: String,
    email: String,
    cnpj: Option<String>,
    senha: String,
) -> Result<RegistroEmpresaResult, String> {
    validate_email_format(&email)?;
    validate_senha_format(&senha)?;

    let nome = nome.trim();
    if nome.is_empty() {
        return Err("Nome da empresa é obrigatório".to_string());
    }
    let senha_hash = hash_company_password(&senha)?;

    let pool = get_pool().await.map_err(|e| e.to_string())?;

    let existing = sqlx::query("SELECT id FROM empresas WHERE email = $1")
        .bind(&email)
        .fetch_optional(&pool)
        .await
        .map_err(|e| {
            error!("Erro ao verificar email existente: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    if existing.is_some() {
        return Err("Email já cadastrado".to_string());
    }

    let mut tx = pool.begin().await.map_err(|e| {
        error!("Erro ao iniciar transação de registro de empresa: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    let row = sqlx::query(
        "INSERT INTO empresas (nome, email, cnpj, status, senha_hash) VALUES ($1, $2, $3, 'pendente', $4) RETURNING id"
    )
    .bind(nome)
    .bind(&email)
    .bind(cnpj.as_deref().map(|valor| valor.trim().to_ascii_uppercase()))
    .bind(&senha_hash)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        error!("Erro ao registrar empresa: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    let empresa_id: i32 = row.try_get("id").map_err(super::operator_errors::mapear_erro_sql)?;

    let permissions = serde_json::to_string(&ALL_PERMISSIONS.iter().map(|p| p.to_string()).collect::<Vec<_>>())
        .map_err(|e| e.to_string())?;

    sqlx::query(
        "INSERT INTO security_profiles (nome, role, permissions, ativo, is_default, empresa_id, pin_required, atualizado_em) \
         VALUES ($1, $2, $3, true, true, $4, false, NOW())"
    )
    .bind("Administrador Local")
    .bind("ADMIN")
    .bind(&permissions)
    .bind(empresa_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        error!("Erro ao criar perfil administrador para empresa {}: {}", empresa_id, e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    tx.commit().await.map_err(|e| {
        error!("Erro ao confirmar transação de registro de empresa: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    Ok(RegistroEmpresaResult {
        empresa_id,
        status: "pendente".to_string(),
        mensagem: "Empresa registrada com sucesso. Aguarde aprovação.".to_string(),
    })
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn login_empresa(
    email: String,
    senha: String,
) -> Result<LoginEmpresaResult, String> {
    validate_email_format(&email)?;
    validate_senha_format(&senha)?;

    let pool = get_pool().await.map_err(|e| e.to_string())?;

    let row = sqlx::query("SELECT id, nome, status, senha_hash FROM empresas WHERE email = $1")
        .bind(&email)
        .fetch_optional(&pool)
        .await
        .map_err(|e| {
            error!("Erro ao buscar empresa por email: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    let Some(row) = row else {
        return Err("Email não cadastrado".to_string());
    };

    let empresa_id: i32 = row.try_get("id").map_err(super::operator_errors::mapear_erro_sql)?;
    let nome: String = row.try_get("nome").map_err(super::operator_errors::mapear_erro_sql)?;
    let status: String = row.try_get("status").map_err(super::operator_errors::mapear_erro_sql)?;
    let senha_hash: Option<String> = row.try_get("senha_hash").map_err(super::operator_errors::mapear_erro_sql)?;

    let Some(senha_hash) = senha_hash else {
        warn!(email = %email, "Login negado: empresa sem credencial central configurada");
        return Err("Esta conta ainda não possui uma senha central configurada. Solicite a recuperação de acesso.".to_string());
    };
    if !verify_company_password(&senha, &senha_hash) {
        warn!(email = %email, "Login de empresa com senha inválida");
        return Err("Email ou senha inválidos".to_string());
    }

    match status.as_str() {
        "pendente" => Err("Conta pendente de aprovação".to_string()),
        "suspenso" => Err("Conta suspensa".to_string()),
        "ativo" => Ok(LoginEmpresaResult { empresa_id, nome, status }),
        _ => Err("Status da conta inválido".to_string()),
    }
}

/// Empresa local do perfil criado por um código de matrícula. O código só carrega o UUID da
/// empresa na nuvem e o banco local não guarda esse UUID; hoje todo código nasce com o UUID da
/// instalação de uma empresa só (`DEFAULT_EMPRESA_ID`). Só esse caso tem mapeamento confiável:
/// o UUID precisa ser o dessa instalação e existir exatamente uma empresa ativa. Qualquer outra
/// situação recusa, em vez de adivinhar a empresa.
fn empresa_local_do_codigo(empresa_nuvem: Option<&str>, empresas_ativas: &[i32]) -> Result<i32, String> {
    use crate::commands::enrollment::DEFAULT_EMPRESA_ID;
    match (empresa_nuvem, empresas_ativas) {
        (Some(uuid), [unica]) if uuid.trim().eq_ignore_ascii_case(DEFAULT_EMPRESA_ID) => Ok(*unica),
        (_, []) => Err("Nenhuma empresa ativa neste computador. Ative a empresa antes de usar o código.".to_string()),
        (Some(uuid), [_, ..]) if uuid.trim().eq_ignore_ascii_case(DEFAULT_EMPRESA_ID) => Err(
            "Este computador tem mais de uma empresa ativa e o código não indica qual delas. Peça ao administrador para criar o perfil em Equipe e acessos.".to_string(),
        ),
        _ => Err("O código pertence a uma empresa que não pôde ser associada a este computador. Peça ao administrador para criar o perfil em Equipe e acessos.".to_string()),
    }
}

const INSERIR_PERFIL_MATRICULADO_SQL: &str = "INSERT INTO security_profiles
        (nome, role, permissions, ativo, is_default, atualizado_em, empresa_id)
    SELECT $1, 'TECNICO', '[]', true, false, NOW(), id
    FROM empresas WHERE id = $2 AND LOWER(status) = 'ativo'
    RETURNING id";

async fn empresas_ativas_ids(pool: &PgPool) -> Result<Vec<i32>, String> {
    sqlx::query_scalar::<_, i32>("SELECT id FROM empresas WHERE LOWER(status) = 'ativo' ORDER BY id")
        .fetch_all(pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)
}

/// Provisions a PIN for a new machine using an enrollment code.
///
/// Flow: validate enrollment code → create security profile (TECNICO role, empresa do código)
/// → store PIN in keyring. A empresa vem do código validado, nunca do chamador.
/// Called from the EnrollmentDialog when a new machine enters a code + sets a PIN.
#[tauri::command]
#[instrument(skip_all)]
pub async fn provision_pin_with_enrollment(
    enrollment_code: String,
    pin: String,
    profile_name: String,
) -> Result<serde_json::Value, String> {
    use crate::commands::enrollment::validar_codigo_de_matricula;

    validate_new_pin(&pin)?;

    let nome = profile_name.trim();
    if nome.len() < 3 {
        return Err("Nome do perfil deve ter no mínimo 3 caracteres".to_string());
    }

    // Falha antes de consumir o código: o perfil criado aqui nasce sem permissões.
    validar_perfil_ativo_056("TECNICO", &[])?;

    // Também antes de consumir o código: sem empresa local associável, nada é gasto.
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let ativas = empresas_ativas_ids(&pool).await?;
    empresa_local_do_codigo(Some(crate::commands::enrollment::DEFAULT_EMPRESA_ID), &ativas)?;

    // Valida o código (marca como usado no Supabase) só se a empresa dele também for associável.
    let validation = validar_codigo_de_matricula(enrollment_code, |empresa| {
        empresa_local_do_codigo(empresa.as_str(), &ativas).map(|_| ())
    })
    .await?;
    let empresa_nuvem = validation["empresa_id"].as_str();
    let empresa_id = empresa_local_do_codigo(empresa_nuvem, &ativas)?;
    let pin_no_banco = pin_banco::ligado(&pool).await?;

    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
    let profile_id: i32 = sqlx::query_scalar(INSERIR_PERFIL_MATRICULADO_SQL)
        .bind(nome)
        .bind(empresa_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| {
            error!("Erro ao criar perfil via enrollment: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })?
        .ok_or_else(|| "A empresa do código não está mais ativa neste computador.".to_string())?;

    // Store PIN in keyring (ou no banco, com a flag); se falhar, o perfil não fica órfão (a
    // transação é desfeita).
    if pin_no_banco {
        pin_banco::definir(&mut tx, profile_id, empresa_id, &pin, pin_banco::OrigemDefinicao::Definido, None).await?;
    } else {
        store_profile_pin(profile_id, &pin)?;
    }
    tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;

    // Audit event (fire-and-forget)
    spawn_security_event(
        "ENROLLMENT_PROVISIONED",
        None,
        format!(
            "Perfil '{}' (id={}) provisionado via enrollment code para a empresa local {}",
            nome, profile_id, empresa_id
        ),
        true,
    );

    debug!(
        "Perfil {} provisionado via enrollment (profile_id={}, empresa_id={})",
        nome, profile_id, empresa_id
    );

    Ok(serde_json::json!({
        "success": true,
        "profile_id": profile_id,
    }))
}

// ─── Perfil: primeiro acesso por código, personalização e tour ───────────────

/// Formas de avatar oferecidas na interface. Legados convertidos pela migration 0049.
const AVATAR_ICONES: [&str; 9] = [
    // Avatares geométricos (AVATAR_SHAPES em src/lib/profile-appearance.ts).
    "shape-orb", "shape-square", "shape-peak", "shape-pill", "shape-bean",
    "shape-hex", "shape-arch", "shape-cloud", "shape-block",
];
const AVATAR_CORES: [&str; 10] = [
    "#2563EB", "#4F46E5", "#7C3AED", "#C026D3", "#E11D48",
    "#EA580C", "#B45309", "#15803D", "#0F766E", "#475569",
];
/// Sem caracteres ambíguos (0/O, 1/I/L) para o código ser ditado sem erro.
const CODIGO_ALFABETO: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const CODIGO_TAMANHO: usize = 6;
const CODIGO_VALIDADE_HORAS: i64 = 24;
/// Palpites errados que um código aguenta antes de ser revogado. Contados no banco: não
/// somem ao reiniciar o app e não se misturam com o bloqueio de tentativas de PIN.
const CODIGO_MAX_TENTATIVAS: i32 = 5;

#[derive(Debug, Serialize)]
pub struct CodigoPrimeiroAcesso {
    pub profile_id: i32,
    pub nome: String,
    pub codigo: String,
    pub expira_em: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct PersonalizacaoPerfilInput {
    pub nome: String,
    /// O próprio dono pode preencher ou trocar o e-mail profissional. `None` mantém o atual.
    pub email_profissional: Option<String>,
    pub avatar_icone: Option<String>,
    pub avatar_cor: Option<String>,
    pub tema: Option<String>,
    pub concluir_onboarding: bool,
}

fn gerar_codigo_acesso() -> String {
    use rand::Rng;
    let mut rng = rand::rngs::OsRng;
    (0..CODIGO_TAMANHO)
        .map(|_| CODIGO_ALFABETO[rng.gen_range(0..CODIGO_ALFABETO.len())] as char)
        .collect()
}

pub(crate) fn normalizar_codigo_acesso(raw: &str) -> String {
    raw.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_uppercase())
        .collect()
}

fn formatar_codigo_acesso(codigo: &str) -> String {
    let (inicio, fim) = codigo.split_at(CODIGO_TAMANHO / 2);
    format!("{}-{}", inicio, fim)
}

fn validar_personalizacao(input: &PersonalizacaoPerfilInput) -> Result<(), String> {
    let nome = input.nome.trim();
    if nome.chars().count() < 3 || nome.chars().count() > 40 {
        return Err("O nome deve ter entre 3 e 40 caracteres.".to_string());
    }
    if let Some(icone) = input.avatar_icone.as_deref() {
        if !AVATAR_ICONES.contains(&icone) {
            return Err("Forma de perfil inválida.".to_string());
        }
    }
    if let Some(cor) = input.avatar_cor.as_deref() {
        if !AVATAR_CORES.contains(&cor) {
            return Err("Cor de perfil inválida.".to_string());
        }
    }
    if let Some(tema) = input.tema.as_deref() {
        validar_tema(tema)?;
    }
    Ok(())
}

fn validar_tema(tema: &str) -> Result<(), String> {
    if TEMAS_PERFIL.contains(&tema) {
        Ok(())
    } else {
        Err("Tema inválido.".to_string())
    }
}

/// Valores aceitos em `security_profiles.tema` (0056): claro, escuro ou o do sistema operacional.
const TEMAS_PERFIL: [&str; 3] = ["light", "dark", "system"];

/// Troca só o tema do perfil da sessão (Configurações › Geral). Não mexe em nome, e-mail nem visual.
#[tauri::command]
#[instrument(skip_all)]
pub async fn salvar_tema_perfil(tema: String) -> Result<SensitiveAccessStatus, String> {
    let perfil = require_sensitive_access()?;
    validar_tema(&tema)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    sqlx::query("UPDATE security_profiles SET tema = $1, atualizado_em = NOW() WHERE id = $2 AND ativo = true")
        .bind(&tema)
        .bind(perfil.id)
        .execute(&pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    status_snapshot().await
}

/// Revoga os códigos abertos do perfil e emite um novo dentro da transação recebida.
///
/// Dois administradores podem emitir ao mesmo tempo para o mesmo perfil: a linha do perfil é
/// travada para serializar as emissões (a segunda espera, revoga o código da primeira e emite
/// o seu) e o índice único parcial garante, no banco, no máximo um código aberto por perfil.
pub(crate) async fn emitir_codigo_primeiro_acesso(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    profile_id: i32,
    actor_id: i32,
) -> Result<(String, DateTime<Utc>), String> {
    sqlx::query("SELECT id FROM security_profiles WHERE id = $1 FOR UPDATE")
        .bind(profile_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;

    sqlx::query(
        "UPDATE codigos_primeiro_acesso SET revogado_em = NOW()
         WHERE profile_id = $1 AND usado_em IS NULL AND revogado_em IS NULL",
    )
    .bind(profile_id)
    .execute(&mut **tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;

    let codigo = gerar_codigo_acesso();
    let expira_em: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO codigos_primeiro_acesso (profile_id, codigo_hash, expira_em, criado_por_profile_id)
         VALUES ($1, $2, NOW() + make_interval(hours => $3), $4)
         RETURNING expira_em",
    )
    .bind(profile_id)
    .bind(hash_pin_argon2(&codigo)?)
    .bind(CODIGO_VALIDADE_HORAS as i32)
    .bind(actor_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;

    Ok((codigo, expira_em))
}

/// Cria um perfil sem PIN local e devolve o código que a pessoa usa no primeiro acesso.
/// O administrador nunca define nem conhece o PIN definitivo.
#[tauri::command]
#[instrument(skip_all)]
pub async fn criar_perfil_com_codigo(input: SecurityProfileInput, admin_pin: String) -> Result<CodigoPrimeiroAcesso, String> {
    let actor = require_permission(PERMISSION_MANAGE_PROFILES)?;
    confirm_authenticated_profile_pin(&actor, &admin_pin).await?;

    let nome = input.nome.trim();
    if nome.chars().count() < 3 {
        return Err("Nome do perfil deve ter no mínimo 3 caracteres".to_string());
    }
    let email = validar_email_profissional(input.email_profissional.as_deref())?;
    let role = normalize_role(&input.role)?;
    let permissions = normalize_permissions(&role, &input.permissions)?;
    validar_perfil_ativo_056(&role, &permissions)?;
    let permissions_json = serde_json::to_string(&permissions).map_err(|e| e.to_string())?;

    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
    // O novo membro herda a empresa de quem o cadastrou.
    let profile_id: i32 = sqlx::query_scalar(
        "INSERT INTO security_profiles (nome, role, permissions, ativo, is_default, pin_required, empresa_id, email_profissional, atende_tecnico, atualizado_em)
         VALUES ($1, $2, $3, true, false, true, (SELECT empresa_id FROM security_profiles WHERE id = $4), $5, $6, NOW())
         RETURNING id",
    )
    .bind(nome)
    .bind(&role)
    .bind(&permissions_json)
    .bind(actor.id)
    .bind(&email)
    .bind(input.atende_tecnico)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        let resposta = super::operator_errors::mapear_erro_sql(e);
        if resposta.starts_with("AUTOOS:23505") {
            resposta
        } else {
            super::operator_errors::trocar_frase(&resposta, "Não foi possível criar o perfil. Tente novamente.")
        }
    })?;
    let (codigo, expira_em) = emitir_codigo_primeiro_acesso(&mut tx, profile_id, actor.id).await?;
    tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;

    record_security_event(
        "PROFILE_CREATED",
        Some(&actor),
        format!("Perfil {} criado com papel {} e código de primeiro acesso", nome, role),
        true,
    )
    .await;

    Ok(CodigoPrimeiroAcesso {
        profile_id,
        nome: nome.to_string(),
        codigo: formatar_codigo_acesso(&codigo),
        expira_em: expira_em.to_rfc3339(),
    })
}

/// Gera um novo código para um perfil existente: outro computador ou PIN esquecido.
/// Qualquer código anterior ainda aberto deixa de valer. Como o código permite
/// criar um PIN novo para o perfil, exige o PIN do administrador, igual à troca de PIN.
#[tauri::command]
#[instrument(skip_all)]
pub async fn gerar_codigo_primeiro_acesso(profile_id: i32, admin_pin: String) -> Result<CodigoPrimeiroAcesso, String> {
    let actor = require_permission(PERMISSION_MANAGE_PROFILES)?;
    confirm_authenticated_profile_pin(&actor, &admin_pin).await?;
    let profile = fetch_profile_record_by_id(profile_id).await?;

    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
    let (codigo, expira_em) = emitir_codigo_primeiro_acesso(&mut tx, profile.id, actor.id).await?;
    tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;

    record_security_event(
        "ACCESS_CODE_ISSUED",
        Some(&actor),
        format!("Código de primeiro acesso gerado para o perfil {}", profile.nome),
        true,
    )
    .await;

    Ok(CodigoPrimeiroAcesso {
        profile_id: profile.id,
        nome: profile.nome,
        codigo: formatar_codigo_acesso(&codigo),
        expira_em: expira_em.to_rfc3339(),
    })
}

/// Confere o código sem consumi-lo. Palpite errado é contado no banco e revoga o código ao
/// atingir `CODIGO_MAX_TENTATIVAS`. A transação é curta e termina aqui, antes de qualquer
/// espera pelo keyring, para não deixar a linha do código travada.
pub(crate) async fn conferir_codigo_primeiro_acesso(
    pool: &PgPool,
    summary: &SecurityProfileSummary,
    codigo: &str,
) -> Result<i32, String> {
    let profile_id = summary.id;
    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;

    let abertos: Vec<(i32, String)> = sqlx::query_as(
        "SELECT id, codigo_hash FROM codigos_primeiro_acesso
         WHERE profile_id = $1 AND usado_em IS NULL AND revogado_em IS NULL AND expira_em > NOW()
         FOR UPDATE",
    )
    .bind(profile_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;

    let encontrado = abertos.into_iter().find(|(_, hash)| {
        PasswordHash::new(hash)
            .map(|parsed| Argon2::default().verify_password(codigo.as_bytes(), &parsed).is_ok())
            .unwrap_or(false)
    });

    let Some((codigo_id, _)) = encontrado else {
        let revogados: i64 = sqlx::query_scalar(
            "WITH atualizados AS (
                 UPDATE codigos_primeiro_acesso
                    SET tentativas = tentativas + 1,
                        revogado_em = CASE WHEN tentativas + 1 >= $2 THEN NOW() ELSE revogado_em END
                  WHERE profile_id = $1 AND usado_em IS NULL AND revogado_em IS NULL AND expira_em > NOW()
              RETURNING revogado_em
             )
             SELECT COUNT(*) FILTER (WHERE revogado_em IS NOT NULL) FROM atualizados",
        )
        .bind(profile_id)
        .bind(CODIGO_MAX_TENTATIVAS)
        .fetch_one(&mut *tx)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
        tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;

        let detalhe = if revogados > 0 {
            "Código de primeiro acesso inválido; revogado por excesso de tentativas"
        } else {
            "Código de primeiro acesso inválido ou expirado"
        };
        record_security_event("ACCESS_CODE_FAILED", Some(summary), detalhe, false).await;
        return Err(if revogados > 0 {
            "Muitas tentativas inválidas: o código foi bloqueado. Peça um novo código ao administrador.".to_string()
        } else {
            "Código inválido ou expirado. Peça um novo código ao administrador.".to_string()
        });
    };

    // Nada mudou: só libera a linha.
    tx.rollback().await.map_err(super::operator_errors::mapear_erro_sql)?;
    Ok(codigo_id)
}

/// Consome o código com uma única instrução condicional. Devolve `false` se ele já foi usado,
/// revogado ou expirou desde a conferência (por exemplo, usado em outro computador).
pub(crate) async fn consumir_codigo_primeiro_acesso(pool: &PgPool, codigo_id: i32) -> Result<bool, String> {
    let result = sqlx::query(
        "UPDATE codigos_primeiro_acesso SET usado_em = NOW()
         WHERE id = $1 AND usado_em IS NULL AND revogado_em IS NULL AND expira_em > NOW()",
    )
    .bind(codigo_id)
    .execute(pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    Ok(result.rows_affected() == 1)
}

fn delete_profile_pin_record(profile_id: i32) -> Result<(), String> {
    let entry = get_keyring_entry(&profile_keyring_user(profile_id))?;
    match entry.delete_password() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => {
            error!("Erro ao remover PIN do acesso sensível: {}", e);
            Err(KEYRING_UNAVAILABLE_MESSAGE.to_string())
        }
    }
}

/// Devolve o keyring ao estado anterior à ativação (PIN antigo, ou nenhum PIN), mas só se o PIN
/// que está lá ainda for o que esta chamada gravou: se outra coisa o trocou, não é mais nosso.
/// Devolve `false` quando o PIN mudou e nada foi desfeito.
fn restaurar_pin_anterior_sync(
    profile_id: i32,
    anterior: Option<StoredSensitivePin>,
    escrito: Option<StoredSensitivePin>,
) -> Result<bool, String> {
    if let (Some(mine), Some(current)) = (escrito.as_ref(), load_profile_pin(profile_id).ok().flatten()) {
        if current.pin_hash != mine.pin_hash || current.created_at != mine.created_at {
            return Ok(false);
        }
    }
    match anterior {
        Some(record) => store_profile_pin_record(profile_id, &record)?,
        None => delete_profile_pin_record(profile_id)?,
    }
    Ok(true)
}

pub(crate) async fn restaurar_pin_anterior(
    profile_id: i32,
    anterior: Option<StoredSensitivePin>,
    escrito: Option<StoredSensitivePin>,
) {
    let resultado = run_keyring_blocking(KEYRING_WRITE_TIMEOUT, move || {
        restaurar_pin_anterior_sync(profile_id, anterior, escrito)
    })
    .await;
    match resultado {
        Ok(true) => {}
        Ok(false) => warn!("PIN do perfil {} mudou depois da ativação; nada foi desfeito", profile_id),
        Err(motivo) => warn!("Não foi possível desfazer a gravação do PIN do perfil {}: {}", profile_id, motivo),
    }
}

/// Usa o código para ativar o perfil neste computador: grava o PIN escolhido pela
/// pessoa no keyring local e abre a sessão. Não exige sessão prévia.
///
/// Ordem: (1) confere o código numa transação curta; (2) grava o PIN no keyring, sem nenhuma
/// transação aberta, com limite de 30 s; (3) consome o código com um UPDATE condicional. Se o
/// keyring recusar ou demorar, o código continua valendo; uma gravação que só termine depois do
/// limite é desfeita pela própria thread. Se o código deixar de valer entre
/// (1) e (3), o PIN anterior volta ao keyring. Palpites errados são contados no banco.
#[tauri::command]
#[instrument(skip_all)]
pub async fn ativar_perfil_com_codigo(
    profile_id: i32,
    codigo: String,
    pin: String,
    confirm_pin: String,
) -> Result<SensitiveAccessStatus, String> {
    if pin.trim().is_empty() {
        return Err("Crie um PIN de 4 a 8 dígitos.".to_string());
    }
    validate_new_pin(&pin)?;
    if pin.trim() != confirm_pin.trim() {
        return Err("Os PINs não conferem.".to_string());
    }

    let ativacao = ativacao_em_andamento()
        .try_lock_owned()
        .map_err(|_| ATIVACAO_OCUPADA_MESSAGE.to_string())?;

    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let record = query_profile_by_id(&pool, None, profile_id, false).await?;
    let empresa_id = record.empresa_id;
    let summary = to_profile_summary(record).await?;
    let codigo = normalizar_codigo_acesso(&codigo);

    let codigo_id = conferir_codigo_primeiro_acesso(&pool, &summary, &codigo).await?;

    if pin_banco::ligado(&pool).await? {
        // PIN no banco: consumir o código e gravar o PIN acontecem na mesma transação, então não
        // há keyring a desfazer. O PIN novo vale em todos os computadores e zera o bloqueio.
        let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
        if !pin_banco::redefinir_com_codigo(&mut tx, profile_id, empresa_id, codigo_id, &pin).await? {
            // Mantém a auditoria gravada pela RPC.
            tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;
            record_security_event("ACCESS_CODE_FAILED", Some(&summary), "O código deixou de valer durante a ativação", false).await;
            return Err("Este código não vale mais (já foi usado, revogado ou expirou). Peça um novo código ao administrador.".to_string());
        }
        mark_profile_pin_required(&mut tx, empresa_id, profile_id, false).await?;
        tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;
        drop(ativacao);
        let summary = to_profile_summary(query_profile_by_id(&pool, Some(empresa_id), profile_id, false).await?).await?;
        unlock_session(summary.clone())?;
        record_security_event("ACCESS_CODE_REDEEMED", Some(&summary), "PIN criado no banco com código de uso único", true).await;
        return status_snapshot().await;
    }

    // Uma única chamada ao keyring, com um só limite de tempo: guarda o PIN anterior (recuperação
    // de PIN) para voltar se o código não puder ser consumido e grava o novo.
    let pin_para_gravar = pin.clone();
    // Se o cofre só responder depois do limite, a própria thread desfaz a gravação.
    let ((anterior, escrito), _ativacao) = match run_keyring_cancelable(
        KEYRING_WRITE_TIMEOUT,
        ativacao,
        move || {
            let anterior = load_profile_pin(profile_id).ok().flatten();
            store_profile_pin(profile_id, &pin_para_gravar)?;
            let escrito = load_profile_pin(profile_id).ok().flatten();
            Ok((anterior, escrito))
        },
        move |(anterior, escrito): &(Option<StoredSensitivePin>, Option<StoredSensitivePin>)| {
            if let Err(motivo) = restaurar_pin_anterior_sync(profile_id, anterior.clone(), escrito.clone()) {
                warn!("Não foi possível desfazer a gravação tardia do PIN do perfil {}: {}", profile_id, motivo);
            }
        },
    )
    .await
    {
        Ok(par) => par,
        Err(motivo) => {
            record_security_event("ACCESS_CODE_FAILED", Some(&summary), "Falha ao gravar o PIN no cofre de senhas do sistema; o código continua válido", false).await;
            return Err(format!("{motivo} O código continua válido."));
        }
    };

    match consumir_codigo_primeiro_acesso(&pool, codigo_id).await {
        Ok(true) => {}
        Ok(false) => {
            restaurar_pin_anterior(profile_id, anterior, escrito).await;
            record_security_event("ACCESS_CODE_FAILED", Some(&summary), "O código deixou de valer durante a ativação", false).await;
            return Err("Este código não vale mais (já foi usado, revogado ou expirou). Peça um novo código ao administrador.".to_string());
        }
        Err(erro) => {
            restaurar_pin_anterior(profile_id, anterior, escrito).await;
            return Err(erro);
        }
    }

    let mut conn = pool.acquire().await.map_err(super::operator_errors::mapear_erro_sql)?;
    mark_profile_pin_required(&mut conn, empresa_id, profile_id, false).await?;
    drop(conn);
    reset_unlock_attempts(profile_id);
    let summary = to_profile_summary(query_profile_by_id(&pool, Some(empresa_id), profile_id, false).await?).await?;
    unlock_session(summary.clone())?;
    record_security_event("ACCESS_CODE_REDEEMED", Some(&summary), "Perfil ativado neste computador com código de primeiro acesso", true).await;
    status_snapshot().await
}

/// Salva nome, ícone, cor e tema do perfil da sessão. Com `concluir_onboarding`,
/// marca o primeiro acesso como concluído.
#[tauri::command]
#[instrument(skip_all)]
pub async fn salvar_personalizacao_perfil(input: PersonalizacaoPerfilInput) -> Result<SensitiveAccessStatus, String> {
    let profile = require_sensitive_access()?;
    validar_personalizacao(&input)?;
    let email = match input.email_profissional.as_deref() {
        Some(valor) => Some(validar_email_profissional(Some(valor))?),
        None => None,
    };

    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let nome = input.nome.trim();
    sqlx::query(
        "UPDATE security_profiles
         SET nome = $1, avatar_icone = $2, avatar_cor = $3, tema = $4,
             email_profissional = COALESCE($7, email_profissional),
             onboarding_concluido_em = CASE WHEN $5 THEN COALESCE(onboarding_concluido_em, NOW()) ELSE onboarding_concluido_em END,
             atualizado_em = NOW()
         WHERE id = $6 AND ativo = true",
    )
    .bind(nome)
    .bind(input.avatar_icone.as_deref())
    .bind(input.avatar_cor.as_deref())
    .bind(input.tema.as_deref())
    .bind(input.concluir_onboarding)
    .bind(profile.id)
    .bind(email.as_deref())
    .execute(&pool)
    .await
    .map_err(|e| {
        let resposta = super::operator_errors::mapear_erro_sql(e);
        if resposta.starts_with("AUTOOS:23505") {
            resposta
        } else {
            super::operator_errors::trocar_frase(&resposta, "Não foi possível salvar o perfil. Tente novamente.")
        }
    })?;

    if profile.nome != nome {
        record_security_event(
            "PROFILE_RENAMED",
            Some(&profile),
            format!("Perfil {} passou a se chamar {}", profile.nome, nome),
            true,
        )
        .await;
    }
    status_snapshot().await
}

/// Registra que o tour apresentou todas as permissões atuais do perfil da sessão.
#[tauri::command]
#[instrument(skip_all)]
pub async fn registrar_tour_visto() -> Result<SensitiveAccessStatus, String> {
    let profile = require_sensitive_access()?;
    let atual = to_profile_summary(fetch_profile_record_by_id(profile.id).await?).await?;
    let vistas = serde_json::to_string(&atual.permissions).map_err(|e| e.to_string())?;

    let pool = get_pool().await.map_err(|e| e.to_string())?;
    sqlx::query("UPDATE security_profiles SET tour_permissoes_vistas = $1 WHERE id = $2")
        .bind(vistas)
        .bind(atual.id)
        .execute(&pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    status_snapshot().await
}

/// Últimos eventos de auditoria do próprio perfil (não exige gerenciar perfis).
#[tauri::command]
#[instrument(skip_all)]
pub async fn listar_minhas_acoes(limit: Option<i32>) -> Result<Vec<SecurityAuditEventRow>, String> {
    let profile = require_sensitive_access()?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let max_items = limit.unwrap_or(5).clamp(1, 20) as i64;

    sqlx::query_as::<_, SecurityAuditEventRow>(
        "SELECT id, event_type, profile_id, profile_name, details, success, created_at::text AS created_at
         FROM security_audit_log
         WHERE profile_id = $1 AND success = true
         ORDER BY created_at DESC
         LIMIT $2"
    )
    .bind(profile.id)
    .bind(max_items)
    .fetch_all(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao listar ações do perfil: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pool dos testes que precisam de banco: lê `AUTOOS_FINANCAS_TEST_DATABASE_URL` (sem a variável, o
    /// teste é ignorado) e só conecta em localhost. Ao contrário do pool de Finanças, aceita escrita
    /// porque os testes criam tabelas TEMP.
    async fn pool_de_teste() -> Option<PgPool> {
        let url = std::env::var("AUTOOS_FINANCAS_TEST_DATABASE_URL").ok()?;
        let parsed = url::Url::parse(&url).expect("URL do banco de teste");
        let host = parsed.host_str().unwrap_or("");
        assert!(
            host.is_empty() || host == "localhost" || host == "127.0.0.1" || host == "::1",
            "o teste só conecta em localhost"
        );
        Some(PgPool::connect(&url).await.expect("PostgreSQL local para os testes de auth"))
    }

    #[test]
    fn prova_de_banco_aceita_apenas_o_alvo_do_pool() {
        let options = sqlx::postgres::PgConnectOptions::new_without_pgpass()
            .host("db.example.test")
            .port(5432)
            .database("AutoOS")
            .username("operador");
        assert!(alvo_banco_confere(&options, " DB.Example.Test. ", 5432, "AutoOS", "operador"));
        for (host, port, database, user) in [
            ("outro.example.test", 5432, "AutoOS", "operador"),
            ("db.example.test", 6543, "AutoOS", "operador"),
            ("db.example.test", 5432, "autoos", "operador"),
            ("db.example.test", 5432, "AutoOS", "Operador"),
            ("db.example.test host=outro.example.test", 5432, "AutoOS", "operador"),
        ] {
            assert!(!alvo_banco_confere(&options, host, port, database, user));
        }
    }

    #[test]
    fn prova_de_banco_permite_omitir_o_destino_mas_rejeita_destino_parcial() {
        let options = sqlx::postgres::PgConnectOptions::new_without_pgpass()
            .host("db.example.test")
            .port(5432)
            .database("autoos")
            .username("operador");
        assert!(alvo_da_prova_confere(&options, "", 0, "", ""));
        assert!(!alvo_da_prova_confere(&options, "db.example.test", 0, "", ""));
        assert!(!alvo_da_prova_confere(
            &options, "outro.example.test", 5432, "autoos", "operador"
        ));
    }

    #[test]
    fn prova_de_banco_normaliza_ipv6_e_rejeita_socket() {
        let options = sqlx::postgres::PgConnectOptions::new_without_pgpass()
            .host("::1")
            .port(5432)
            .username("operador");
        // Definir o banco também torna o caso independente de PGDATABASE no ambiente do teste.
        let options = options.database("operador");
        assert!(alvo_banco_confere(&options, "0:0:0:0:0:0:0:1", 5432, "operador", "operador"));
        let socket = options.socket("/tmp");
        assert!(!alvo_banco_confere(&socket, "::1", 5432, "operador", "operador"));
    }

    #[tokio::test]
    async fn login_sem_sessao_lista_e_desbloqueia_perfis_das_empresas_ativas() {
        let Some(pool) = pool_de_teste().await else {
            return;
        };
        let mut tx = pool.begin().await.unwrap();
        for sql in [
            "CREATE TEMP TABLE empresas (id integer PRIMARY KEY, status text)",
            "CREATE TEMP TABLE security_profiles (
                id integer PRIMARY KEY, empresa_id integer, ativo boolean, pin_required boolean DEFAULT false,
                nome text DEFAULT 'Administrador', role text DEFAULT 'ADMIN', permissions text DEFAULT '[]',
                is_default boolean DEFAULT false, criado_em timestamp DEFAULT NOW(),
                avatar_icone text, avatar_cor text, tema text, onboarding_concluido_em timestamptz,
                tour_permissoes_vistas text, email_profissional text, atende_tecnico boolean DEFAULT false,
                avisos_desligados text[] DEFAULT '{}'
            )",
            "INSERT INTO empresas VALUES (1, 'ativo'), (2, 'ativo'), (3, 'pendente'), (4, 'suspenso')",
            "INSERT INTO security_profiles (id, empresa_id, ativo) VALUES
                (11, 1, true), (22, 2, true), (33, 3, true), (44, 4, true),
                (55, 1, false), (66, NULL, true)",
        ] {
            sqlx::query(sql).execute(&mut *tx).await.unwrap();
        }

        let records = query_profile_records(&mut *tx, None, false).await.unwrap();
        let mut ids: Vec<_> = records.iter().map(|profile| profile.id).collect();
        ids.sort_unstable();
        assert_eq!(ids, [11, 22]);

        let mut profiles = Vec::new();
        for (empresa_id, profile_id) in [(1, 11), (2, 22)] {
            assert_eq!(selecionar_perfil_ativo(&records, profile_id).unwrap().id, profile_id);
            let profile = query_profile_by_id(&mut *tx, None, profile_id, false).await.unwrap();
            assert_eq!(profile.empresa_id, empresa_id);
            assert_eq!(profile.role, "ADMIN");
            assert!(!profile.pin_required);
            assert!(mark_profile_pin_required(&mut tx, empresa_id, profile_id, true).await.is_ok());
            assert!(mark_profile_pin_required(&mut tx, empresa_id, profile_id, true).await.is_err());
            profiles.push(profile_summary(profile, true).unwrap());
        }

        let scoped = query_profile_records(&mut *tx, Some(1), false).await.unwrap();
        assert_eq!(scoped.iter().map(|profile| profile.id).collect::<Vec<_>>(), [11]);
        assert!(query_profile_by_id(&mut *tx, Some(1), 22, false).await.is_err());

        for (empresa_id, profile_id) in [(3, 33), (4, 44), (1, 55), (1, 66)] {
            assert!(query_profile_by_id(&mut *tx, None, profile_id, false).await.is_err());
            assert_ne!(selecionar_perfil_ativo(&records, profile_id).unwrap().id, profile_id);
            assert!(mark_profile_pin_required(&mut tx, empresa_id, profile_id, true).await.is_err());
            assert!(mark_profile_pin_required(&mut tx, empresa_id, profile_id, false).await.is_err());
        }
        assert!(mark_profile_pin_required(&mut tx, 1, 22, false).await.is_err());

        sqlx::query("UPDATE empresas SET status = 'ativo' WHERE id = 3")
            .execute(&mut *tx).await.unwrap();
        let approved = query_profile_by_id(&mut *tx, None, 33, false).await.unwrap();
        assert!(mark_profile_pin_required(&mut tx, approved.empresa_id, approved.id, true).await.is_ok());
        tx.rollback().await.unwrap();

        // Exercita a abertura em memória após a seleção e a marcação, sem gravar PIN no cofre.
        let _guard = session_test_guard();
        let selected_before = SELECTED_PROFILE_ID.load(Ordering::Relaxed);
        for profile in profiles {
            clear_session().unwrap();
            assert!(current_session_profile().unwrap().is_none());
            let id = profile.id;
            unlock_session(profile).unwrap();
            assert_eq!(current_session_profile().unwrap().unwrap().1.id, id);
        }
        clear_session().unwrap();
        SELECTED_PROFILE_ID.store(selected_before, Ordering::Relaxed);
    }

    const BACKFILL_PERFIS_LEGADOS_SQL: &str =
        include_str!("../../migrations/0067_backfill_empresa_perfis_legados.sql");

    // Tabelas temporárias ocultam as reais (a migration usa nomes sem schema) e tudo termina em
    // ROLLBACK: nada é gravado no banco de teste.
    async fn banco_de_backfill<'c>(
        pool: &PgPool,
        empresas: &str,
    ) -> sqlx::Transaction<'c, sqlx::Postgres> {
        let mut tx = pool.begin().await.unwrap();
        for sql in [
            "CREATE TEMP TABLE empresas (id integer PRIMARY KEY, status text)".to_string(),
            "CREATE TEMP TABLE security_profiles (
                id integer PRIMARY KEY, empresa_id integer, ativo boolean, pin_required boolean DEFAULT false,
                nome text DEFAULT 'Administrador', role text DEFAULT 'ADMIN', permissions text DEFAULT '[]',
                is_default boolean DEFAULT false, criado_em timestamp DEFAULT NOW(),
                atualizado_em timestamp DEFAULT '2026-01-01',
                avatar_icone text, avatar_cor text, tema text, onboarding_concluido_em timestamptz,
                tour_permissoes_vistas text, email_profissional text, atende_tecnico boolean DEFAULT false,
                avisos_desligados text[] DEFAULT '{}'
            )"
            .to_string(),
            format!("INSERT INTO empresas VALUES {empresas}"),
            // 11 = administrador legado (empresa nula); 22 já pertence à empresa 2.
            "INSERT INTO security_profiles (id, empresa_id, ativo) VALUES (11, NULL, true), (12, NULL, false), (22, 2, true)"
                .to_string(),
        ] {
            sqlx::query(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
        }
        tx
    }

    async fn empresas_dos_perfis(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>) -> Vec<(i32, Option<i32>)> {
        sqlx::query_as("SELECT id, empresa_id FROM security_profiles ORDER BY id")
            .fetch_all(&mut **tx)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn backfill_vincula_admin_legado_a_unica_empresa_ativa_e_libera_login_e_recuperacao() {
        let Some(pool) = pool_de_teste().await else {
            return;
        };

        // Uma só empresa ativa (as outras não contam): antes, o admin legado some do login e da recuperação.
        let mut tx = banco_de_backfill(&pool, "(1, 'ativo'), (2, 'pendente'), (3, 'suspenso')").await;
        let antes = query_profile_records(&mut *tx, None, false).await.unwrap();
        assert!(antes.iter().all(|perfil| perfil.id != 11));
        assert!(query_profile_by_id(&mut *tx, None, 11, false).await.is_err());
        assert!(mark_profile_pin_required(&mut tx, 1, 11, false).await.is_err());

        sqlx::query(BACKFILL_PERFIS_LEGADOS_SQL).execute(&mut *tx).await.unwrap();
        // Perfil com empresa (22, empresa pendente) fica intacto; os legados (11 e 12) vão para a empresa 1.
        assert_eq!(
            empresas_dos_perfis(&mut tx).await,
            [(11, Some(1)), (12, Some(1)), (22, Some(2))]
        );
        let depois = query_profile_records(&mut *tx, None, false).await.unwrap();
        assert_eq!(depois.iter().map(|perfil| perfil.id).collect::<Vec<_>>(), [11]);
        assert_eq!(selecionar_perfil_ativo(&depois, 11).unwrap().id, 11);
        let perfil = query_profile_by_id(&mut *tx, None, 11, false).await.unwrap();
        assert_eq!(perfil.empresa_id, 1);
        // Mesmo passo que `redefinir_pin_via_db` e a troca de perfil com PIN inicial fazem.
        assert!(mark_profile_pin_required(&mut tx, perfil.empresa_id, perfil.id, false).await.is_ok());
        let resumo = profile_summary(perfil, true).unwrap();

        // Idempotente: a segunda execução não muda nada.
        let primeira = empresas_dos_perfis(&mut tx).await;
        sqlx::query(BACKFILL_PERFIS_LEGADOS_SQL).execute(&mut *tx).await.unwrap();
        assert_eq!(empresas_dos_perfis(&mut tx).await, primeira);
        tx.rollback().await.unwrap();

        let _guard = session_test_guard();
        clear_session().unwrap();
        let id = resumo.id;
        unlock_session(resumo).unwrap();
        assert_eq!(current_session_profile().unwrap().unwrap().1.id, id);
        clear_session().unwrap();

        // Sem empresa ativa, ou com mais de uma: nada muda e a migration não falha.
        for empresas in ["(1, 'pendente'), (2, 'suspenso')", "(1, 'ativo'), (2, 'ATIVO'), (3, 'pendente')"] {
            let mut tx = banco_de_backfill(&pool, empresas).await;
            let antes = empresas_dos_perfis(&mut tx).await;
            sqlx::query(BACKFILL_PERFIS_LEGADOS_SQL).execute(&mut *tx).await.unwrap();
            assert_eq!(empresas_dos_perfis(&mut tx).await, antes, "empresas: {empresas}");
            tx.rollback().await.unwrap();
        }
    }

    #[test]
    fn configurar_pin_exige_pin_atual_gerenciar_perfis_ou_nada() {
        assert_eq!(exigencia_para_configurar_pin(true, false, true), ExigenciaDoPin::PinAtual);
        assert_eq!(exigencia_para_configurar_pin(true, true, true), ExigenciaDoPin::PinAtual);
        // Exige PIN no banco, mas sem PIN neste computador: só quem gerencia perfis.
        assert_eq!(exigencia_para_configurar_pin(false, true, true), ExigenciaDoPin::GerenciarPerfis);
        assert_eq!(exigencia_para_configurar_pin(false, true, false), ExigenciaDoPin::GerenciarPerfis);
        // Outro perfil já tem PIN aqui: o primeiro PIN deste exige gerenciar perfis.
        assert_eq!(exigencia_para_configurar_pin(false, false, true), ExigenciaDoPin::GerenciarPerfis);
        // Computador novo, ninguém com PIN: primeiro PIN do perfil escolhido.
        assert_eq!(exigencia_para_configurar_pin(false, false, false), ExigenciaDoPin::Nenhuma);
    }

    #[test]
    fn pin_atual_errado_ou_ausente_nao_confere() {
        let stored = StoredSensitivePin {
            pin_hash: hash_pin("2580").unwrap(),
            created_at: Utc::now().to_rfc3339(),
        };
        assert!(verify_pin("2580", &stored));
        assert!(!verify_pin("0852", &stored));
        assert!(!verify_pin("", &stored));
    }

    #[tokio::test]
    async fn configurar_pin_nao_cai_em_outro_perfil_nem_em_empresa_inativa() {
        let Some(pool) = pool_de_teste().await else {
            return;
        };
        let mut tx = pool.begin().await.unwrap();
        for sql in [
            "CREATE TEMP TABLE empresas (id integer PRIMARY KEY, status text)",
            "CREATE TEMP TABLE security_profiles (
                id integer PRIMARY KEY, empresa_id integer, ativo boolean, pin_required boolean DEFAULT false,
                nome text DEFAULT 'Perfil', role text DEFAULT 'ADMIN', permissions text DEFAULT '[]',
                is_default boolean DEFAULT false, criado_em timestamp DEFAULT NOW(),
                avatar_icone text, avatar_cor text, tema text, onboarding_concluido_em timestamptz,
                tour_permissoes_vistas text, email_profissional text, atende_tecnico boolean DEFAULT false,
                avisos_desligados text[] DEFAULT '{}'
            )",
            "INSERT INTO empresas VALUES (1, 'ativo'), (2, 'pendente')",
            // 10 = padrão (ADMIN); 11 = técnico escolhido; 12 = técnico desativado; 13 = empresa pendente.
            "INSERT INTO security_profiles (id, empresa_id, ativo, is_default, pin_required) VALUES
                (10, 1, true, true, false), (11, 1, true, false, true),
                (12, 1, false, false, true), (13, 2, true, false, true)",
        ] {
            sqlx::query(sql).execute(&mut *tx).await.unwrap();
        }
        let records = query_profile_records(&mut *tx, None, false).await.unwrap();

        assert_eq!(perfil_selecionado_para_pin(&records, 11).unwrap().id, 11);
        for indisponivel in [12, 13, 0, 999] {
            // `select_active_profile` cairia no padrão (10); a configuração de PIN não pode.
            assert_eq!(selecionar_perfil_ativo(&records, indisponivel).unwrap().id, 10);
            assert!(perfil_selecionado_para_pin(&records, indisponivel).is_err(), "perfil {indisponivel}");
        }
        // Mesmo com o perfil escolhido válido, a marcação só vale para ele e para empresa ativa.
        assert!(mark_profile_pin_required(&mut tx, 1, 12, false).await.is_err());
        assert!(mark_profile_pin_required(&mut tx, 2, 13, false).await.is_err());
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn exclusao_de_perfil_recusa_destino_alheio_parcial_ou_trust_e_so_apaga_na_empresa() {
        let Some(pool) = pool_de_teste().await else {
            return;
        };

        // Host alheio, destino parcial e banco/usuário trocados nunca chegam a conectar.
        for (host, port, database, usuario) in [
            ("db.invalido.example", 5470, "qa_fixo", "postgres"),
            ("127.0.0.1", 5470, "outro_banco", "postgres"),
            ("127.0.0.1", 5470, "qa_fixo", "outro_usuario"),
            ("127.0.0.1", 0, "", ""),
            ("127.0.0.1 host=db.invalido.example", 5470, "qa_fixo", "postgres"),
        ] {
            reset_unlock_attempts(TENTATIVAS_CREDENCIAIS_BANCO);
            let ok = provar_credenciais_banco(&pool, host, port, database, usuario, "qualquer").await.unwrap();
            assert!(!ok, "destino {host}:{port}/{database}@{usuario} deveria ser recusado");
        }
        // Sem senha, e senha qualquer em banco que aceita conexão sem senha (trust): recusado.
        reset_unlock_attempts(TENTATIVAS_CREDENCIAIS_BANCO);
        assert!(!provar_credenciais_banco(&pool, "", 0, "", "", "").await.unwrap());
        assert!(!provar_credenciais_banco(&pool, "", 0, "", "", "senha-qualquer").await.unwrap());
        // Cada falha conta no limite compartilhado: ao esgotá-lo, a prova é barrada.
        for _ in 0..MAX_UNLOCK_ATTEMPTS {
            let _ = provar_credenciais_banco(&pool, "", 0, "", "", "").await;
        }
        assert!(provar_credenciais_banco(&pool, "", 0, "", "", "senha-qualquer").await.is_err());
        reset_unlock_attempts(TENTATIVAS_CREDENCIAIS_BANCO);

        // A exclusão só atinge o perfil da empresa da sessão.
        let mut tx = pool.begin().await.unwrap();
        for sql in [
            "CREATE TEMP TABLE security_profiles (id integer PRIMARY KEY, empresa_id integer)",
            "INSERT INTO security_profiles VALUES (1, 10), (2, 20)",
        ] {
            sqlx::query(sql).execute(&mut *tx).await.unwrap();
        }
        assert_eq!(excluir_perfil_da_empresa(&mut *tx, 10, 2).await.unwrap(), 0);
        assert_eq!(excluir_perfil_da_empresa(&mut *tx, 10, 1).await.unwrap(), 1);
        assert_eq!(excluir_perfil_da_empresa(&mut *tx, 10, 1).await.unwrap(), 0);
        tx.rollback().await.unwrap();
    }

    #[test]
    fn empresa_do_codigo_so_mapeia_a_instalacao_de_uma_empresa() {
        use crate::commands::enrollment::DEFAULT_EMPRESA_ID;
        assert_eq!(empresa_local_do_codigo(Some(DEFAULT_EMPRESA_ID), &[7]), Ok(7));
        // Nunca adivinha: sem empresa, com várias, UUID de outra empresa ou ausente.
        assert!(empresa_local_do_codigo(Some(DEFAULT_EMPRESA_ID), &[]).is_err());
        assert!(empresa_local_do_codigo(Some(DEFAULT_EMPRESA_ID), &[1, 2]).is_err());
        assert!(empresa_local_do_codigo(Some("11111111-1111-1111-1111-111111111111"), &[7]).is_err());
        assert!(empresa_local_do_codigo(None, &[7]).is_err());
    }

    #[tokio::test]
    async fn perfil_matriculado_nasce_na_empresa_ativa_e_aparece_no_login() {
        let Some(pool) = pool_de_teste().await else {
            return;
        };
        let mut tx = pool.begin().await.unwrap();
        for sql in [
            "CREATE TEMP TABLE empresas (id integer PRIMARY KEY, status text)",
            "CREATE TEMP TABLE security_profiles (
                id serial PRIMARY KEY, empresa_id integer, ativo boolean, pin_required boolean DEFAULT false,
                nome text, role text, permissions text, atualizado_em timestamp,
                is_default boolean DEFAULT false, criado_em timestamp DEFAULT NOW(),
                avatar_icone text, avatar_cor text, tema text, onboarding_concluido_em timestamptz,
                tour_permissoes_vistas text, email_profissional text, atende_tecnico boolean DEFAULT false,
                avisos_desligados text[] DEFAULT '{}'
            )",
            "INSERT INTO empresas VALUES (1, 'ativo'), (2, 'pendente')",
        ] {
            sqlx::query(sql).execute(&mut *tx).await.unwrap();
        }
        let ativas = sqlx::query_scalar::<_, i32>("SELECT id FROM empresas WHERE LOWER(status) = 'ativo'")
            .fetch_all(&mut *tx).await.unwrap();
        assert_eq!(ativas, [1]);

        let id: i32 = sqlx::query_scalar(INSERIR_PERFIL_MATRICULADO_SQL)
            .bind("Técnico Novo").bind(1).fetch_one(&mut *tx).await.unwrap();
        // O seletor de login (só empresas ativas) enxerga o perfil criado.
        let visiveis = query_profile_records(&mut *tx, None, false).await.unwrap();
        let criado = visiveis.iter().find(|p| p.id == id).expect("perfil no login");
        assert_eq!((criado.empresa_id, criado.role.as_str()), (1, "TECNICO"));

        // Empresa inativa ou inexistente: nada é criado.
        for empresa in [2, 99] {
            let nenhum = sqlx::query_scalar::<_, i32>(INSERIR_PERFIL_MATRICULADO_SQL)
                .bind("Outro Técnico").bind(empresa).fetch_optional(&mut *tx).await.unwrap();
            assert!(nenhum.is_none());
        }
        tx.rollback().await.unwrap();
    }

    #[test]
    fn tecnicos_da_empresa_so_da_empresa_ativos_e_que_atendem() {
        let sql = TECNICOS_DA_EMPRESA_SQL;
        assert!(sql.contains("empresa_id = $1"));
        assert!(sql.contains("ativo = true"));
        assert!(sql.contains("atende_tecnico = true"));
        assert!(sql.contains("ORDER BY nome ASC, id ASC"));
    }

    /// Os testes de sessão mexem em estáticos do processo (sessão e flag de inatividade).
    static SESSION_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn session_test_guard() -> std::sync::MutexGuard<'static, ()> {
        SESSION_TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn unlocked_test_session(inactivity_lock: bool, expires_in: Duration) {
        INACTIVITY_LOCK_ENABLED.store(inactivity_lock, Ordering::Relaxed);
        unlock_session(SecurityProfileSummary {
            id: 9001,
            nome: "Sessão de teste".to_string(),
            role: "TECNICO".to_string(),
            ..Default::default()
        })
        .expect("sessão de teste");
        session_state().lock().unwrap().unlocked_until = Some(Utc::now() + expires_in);
    }

    fn session_expiry() -> DateTime<Utc> {
        session_state().lock().unwrap().unlocked_until.expect("sessão aberta")
    }

    #[test]
    fn new_pin_rejects_repeated_and_sequential_digits() {
        for pin in ["1111", "00000000", "1234", "4321", "56789", "9876", "01234567"] {
            assert!(validate_new_pin(pin).is_err(), "{pin} deveria ser recusado");
        }
        for pin in ["2580", "1357", "2468", "1243", "9012", "11112", "8642"] {
            assert!(validate_new_pin(pin).is_ok(), "{pin} deveria ser aceito");
        }
        assert!(validate_new_pin("123").is_err(), "menos de 4 dígitos continua recusado");
        assert!(validate_new_pin("").is_ok(), "PIN vazio segue a regra de perfil sem PIN");
    }

    #[test]
    fn checking_an_existing_pin_still_accepts_old_simple_pins() {
        assert!(validate_pin_format("1234").is_ok());
        assert!(validate_pin_format("1111").is_ok());
    }

    #[test]
    fn background_reads_do_not_extend_the_session_but_user_actions_do() {
        let _guard = session_test_guard();
        unlocked_test_session(true, Duration::minutes(1));
        let before = session_expiry();

        // O sino do portal consulta a cada 30 s: não pode prorrogar os 15 minutos.
        for _ in 0..3 {
            require_sensitive_access_without_touch().expect("sessão ainda aberta");
        }
        assert_eq!(session_expiry(), before);

        require_sensitive_access().expect("ação do usuário");
        assert!(session_expiry() > Utc::now() + Duration::minutes(10));

        INACTIVITY_LOCK_ENABLED.store(false, Ordering::Relaxed);
        clear_session().unwrap();
    }

    #[test]
    fn expired_session_is_locked_for_background_reads_and_user_actions_when_the_lock_is_on() {
        let _guard = session_test_guard();
        unlocked_test_session(true, -Duration::minutes(1));

        assert!(require_sensitive_access_without_touch().is_err());
        assert!(require_sensitive_access().is_err());
        assert!(current_session_profile().unwrap().is_none());

        INACTIVITY_LOCK_ENABLED.store(false, Ordering::Relaxed);
        clear_session().unwrap();
    }

    #[test]
    fn with_the_lock_off_the_session_never_expires() {
        let _guard = session_test_guard();
        unlocked_test_session(false, -Duration::minutes(1));

        assert!(require_sensitive_access_without_touch().is_ok());
        assert!(require_sensitive_access().is_ok());
        assert!(session_expiry() > Utc::now() + Duration::minutes(10));

        clear_session().unwrap();
    }

    #[test]
    fn a_session_opened_while_the_status_was_being_built_counts_as_a_new_selection() {
        let _guard = session_test_guard();
        let selected_at_start = SELECTED_PROFILE_ID.load(Ordering::Relaxed);
        assert!(!selection_changed_since(selected_at_start));

        // Ativação com código no meio da consulta periódica: o status não pode apagar esta sessão.
        unlock_session(SecurityProfileSummary {
            id: selected_at_start + 1,
            nome: "Ativado agora".to_string(),
            role: "TECNICO".to_string(),
            ..Default::default()
        })
        .expect("sessão de teste");
        assert!(selection_changed_since(selected_at_start));

        clear_session().unwrap();
    }

    #[tokio::test]
    async fn keyring_call_that_never_answers_gives_up_instead_of_holding_the_worker() {
        let started = std::time::Instant::now();
        let result: Result<(), String> = run_keyring_blocking(std::time::Duration::from_millis(50), || {
            std::thread::sleep(std::time::Duration::from_millis(600));
            Ok(())
        })
        .await;

        assert_eq!(result.unwrap_err(), KEYRING_TIMEOUT_MESSAGE);
        assert!(started.elapsed() < std::time::Duration::from_millis(400));
    }

    #[test]
    fn only_a_missing_entry_means_no_pin_and_any_other_vault_failure_is_an_error() {
        assert!(interpretar_leitura_do_cofre(Err(keyring::Error::NoEntry)).unwrap().is_none());

        let stored = r#"{"pin_hash":"$argon2id$x","created_at":"2026-01-01T00:00:00Z"}"#;
        let found = interpretar_leitura_do_cofre(Ok(stored.to_string())).unwrap().expect("PIN guardado");
        assert_eq!(found.pin_hash, "$argon2id$x");

        // Cofre travado, prompt cancelado ou serviço ausente: nunca "sem PIN".
        let platform = keyring::Error::PlatformFailure("zbus error: IsLocked".into());
        assert_eq!(interpretar_leitura_do_cofre(Err(platform)).unwrap_err(), KEYRING_UNAVAILABLE_MESSAGE);
        let no_access = keyring::Error::NoStorageAccess("locked".into());
        assert_eq!(interpretar_leitura_do_cofre(Err(no_access)).unwrap_err(), KEYRING_UNAVAILABLE_MESSAGE);

        assert!(interpretar_leitura_do_cofre(Ok("não é json".to_string())).is_err());
    }

    #[test]
    fn removing_an_orphan_pin_that_is_already_gone_is_not_a_vault_failure() {
        // Duas leituras de status simultâneas acham o mesmo PIN órfão; a segunda não encontra mais nada.
        assert!(interpretar_remocao_de_pin_orfao(Ok(())).is_ok());
        assert!(interpretar_remocao_de_pin_orfao(Err(keyring::Error::NoEntry)).is_ok());
        let travado = keyring::Error::PlatformFailure("zbus error: IsLocked".into());
        assert!(interpretar_remocao_de_pin_orfao(Err(travado)).is_err());
    }

    #[tokio::test]
    async fn write_that_finishes_after_the_timeout_is_undone_while_the_lock_is_still_held() {
        let lock = std::sync::Arc::new(tokio::sync::Mutex::new(()));
        let guard = lock.clone().try_lock_owned().expect("trava livre");
        let undone = std::sync::Arc::new(std::sync::atomic::AtomicI32::new(0));
        let lock_during_undo = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (undone_in_thread, lock_in_thread, lock_probe) = (undone.clone(), lock_during_undo.clone(), lock.clone());
        let result: Result<(i32, tokio::sync::OwnedMutexGuard<()>), String> = run_keyring_cancelable(
            std::time::Duration::from_millis(50),
            guard,
            || {
                std::thread::sleep(std::time::Duration::from_millis(300));
                Ok(7)
            },
            move |written: &i32| {
                // O desfazer roda com a trava de ativação ainda presa à thread.
                lock_in_thread.store(lock_probe.try_lock().is_err(), std::sync::atomic::Ordering::SeqCst);
                undone_in_thread.store(*written, std::sync::atomic::Ordering::SeqCst);
            },
        )
        .await;

        assert_eq!(result.err(), Some(KEYRING_TIMEOUT_MESSAGE.to_string()));
        // Entre o limite e o fim da gravação tardia, uma nova tentativa não consegue tomar a trava.
        assert!(lock.clone().try_lock_owned().is_err(), "a trava deve ficar com a thread de fundo");

        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        assert_eq!(undone.load(std::sync::atomic::Ordering::SeqCst), 7, "a gravação tardia deve ser desfeita");
        assert!(lock_during_undo.load(std::sync::atomic::Ordering::SeqCst), "o desfazer deve acontecer antes de soltar a trava");
        assert!(lock.clone().try_lock_owned().is_ok(), "a trava deve ser solta quando a thread termina");
    }

    #[tokio::test]
    async fn write_that_finishes_in_time_is_delivered_with_the_lock_and_not_undone() {
        let lock = std::sync::Arc::new(tokio::sync::Mutex::new(()));
        let undone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let undone_in_thread = undone.clone();
        let (valor, guard) = run_keyring_cancelable(
            std::time::Duration::from_secs(5),
            lock.clone().try_lock_owned().expect("trava livre"),
            || Ok(3),
            move |_: &i32| undone_in_thread.store(true, std::sync::atomic::Ordering::SeqCst),
        )
        .await
        .expect("gravação a tempo");
        assert_eq!(valor, 3);
        assert!(lock.clone().try_lock_owned().is_err(), "a trava volta ao chamador junto com o resultado");
        drop(guard);
        assert!(lock.clone().try_lock_owned().is_ok());

        let failed: Result<(i32, tokio::sync::OwnedMutexGuard<()>), String> = run_keyring_cancelable(
            std::time::Duration::from_secs(5),
            lock.clone().try_lock_owned().expect("trava livre"),
            || Err(KEYRING_UNAVAILABLE_MESSAGE.to_string()),
            |_: &i32| panic!("não há o que desfazer quando a gravação falhou"),
        )
        .await;
        assert_eq!(failed.err(), Some(KEYRING_UNAVAILABLE_MESSAGE.to_string()));

        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(!undone.load(std::sync::atomic::Ordering::SeqCst));
        assert!(lock.clone().try_lock_owned().is_ok(), "a falha libera a trava");
    }

    #[tokio::test]
    async fn keyring_call_passes_through_success_and_its_own_error() {
        let ok = run_keyring_blocking(std::time::Duration::from_secs(5), || Ok(7)).await;
        assert_eq!(ok, Ok(7));
        let failed: Result<(), String> =
            run_keyring_blocking(std::time::Duration::from_secs(5), || Err(KEYRING_UNAVAILABLE_MESSAGE.to_string())).await;
        assert_eq!(failed.unwrap_err(), KEYRING_UNAVAILABLE_MESSAGE);
    }

    #[test]
    fn keyring_messages_are_in_portuguese_and_leak_no_platform_detail() {
        for message in [KEYRING_UNAVAILABLE_MESSAGE, KEYRING_TIMEOUT_MESSAGE] {
            assert!(message.contains("cofre de senhas"));
            assert!(!message.to_lowercase().contains("zbus"));
            assert!(!message.contains("Platform"));
        }
    }

    #[tokio::test]
    async fn company_lookup_does_not_expose_database_error_details() {
        let error = sqlx::Error::Io(std::io::Error::other("private connection detail"));
        let message = active_session_company_query_error(error).await;

        assert!(message.contains("Erro ao identificar a empresa"));
        assert!(message.contains("Não foi possível alcançar o banco"));
        assert!(!message.contains("private connection detail"));
    }

    #[test]
    fn company_password_hash_requires_the_original_password() {
        let hash = hash_company_password("senha-segura-123").expect("hash deve ser criado");
        assert!(verify_company_password("senha-segura-123", &hash));
        assert!(!verify_company_password("senha-incorreta", &hash));
    }

    fn perfil_registrado() -> SecurityProfileRecord {
        SecurityProfileRecord {
            id: 1,
            empresa_id: 1,
            nome: "Administrador Local".to_string(),
            role: "ADMIN".to_string(),
            permissions: "[]".to_string(),
            pin_required: true,
            ativo: true,
            is_default: true,
            criado_em: chrono::NaiveDate::from_ymd_opt(2026, 8, 13)
                .expect("data válida")
                .and_hms_opt(12, 0, 0)
                .expect("hora válida"),
            avatar_icone: None,
            avatar_cor: None,
            tema: None,
            onboarding_concluido_em: None,
            tour_permissoes_vistas: None,
            email_profissional: None,
            atende_tecnico: false,
            avisos_desligados: Vec::new(),
        }
    }

    #[test]
    fn status_seleciona_perfil_no_mesmo_catalogo() {
        let primeiro = SecurityProfileRecord { id: 2, is_default: false, ..perfil_registrado() };
        let padrao = perfil_registrado();
        let catalogo = [primeiro, padrao];
        assert_eq!(selecionar_perfil_ativo(&catalogo, 2).unwrap().id, 2);
        assert_eq!(selecionar_perfil_ativo(&catalogo, 99).unwrap().id, 1);
        assert_eq!(selecionar_perfil_ativo(&catalogo[..1], 99).unwrap().id, 2);
        assert!(selecionar_perfil_ativo(&[], 99).is_err());
    }

    #[test]
    fn stale_keyring_pin_is_detected_when_profile_id_is_reused() {
        let profile = perfil_registrado();
        let stale = StoredSensitivePin {
            pin_hash: "$argon2id$placeholder".to_string(),
            created_at: "2026-08-12T12:00:00Z".to_string(),
        };
        let current = StoredSensitivePin {
            pin_hash: "$argon2id$placeholder".to_string(),
            created_at: "2026-08-13T12:00:01Z".to_string(),
        };

        assert!(pin_record_is_older_than_profile(&stale, &profile));
        assert!(!pin_record_is_older_than_profile(&current, &profile));
    }

    /// Cofre falso para a passagem única: conta leituras e remoções e pode simular cofre travado.
    #[derive(Default)]
    struct CofreFalso {
        entradas: HashMap<String, String>,
        travado: bool,
        remocao_ja_feita: bool,
        leituras: Vec<String>,
        removidos: Vec<String>,
    }

    impl PassagemCofre for CofreFalso {
        fn ler(&mut self, usuario: &str) -> Result<String, keyring::Error> {
            self.leituras.push(usuario.to_string());
            if self.travado {
                return Err(keyring::Error::NoStorageAccess("zbus error: IsLocked".into()));
            }
            self.entradas.get(usuario).cloned().ok_or(keyring::Error::NoEntry)
        }

        fn apagar(&mut self, usuario: &str) -> Result<(), keyring::Error> {
            if self.travado {
                return Err(keyring::Error::NoStorageAccess("zbus error: IsLocked".into()));
            }
            if self.remocao_ja_feita {
                // Outro status simultâneo removeu antes.
                self.entradas.remove(usuario);
                return Err(keyring::Error::NoEntry);
            }
            self.removidos.push(usuario.to_string());
            self.entradas.remove(usuario).map(|_| ()).ok_or(keyring::Error::NoEntry)
        }
    }

    fn pin_json(created_at: &str) -> String {
        serde_json::to_string(&StoredSensitivePin {
            pin_hash: "$argon2id$placeholder".to_string(),
            created_at: created_at.to_string(),
        })
        .unwrap()
    }

    fn perfil_com_id(id: i32) -> SecurityProfileRecord {
        SecurityProfileRecord { id, is_default: id == 1, ..perfil_registrado() }
    }

    #[test]
    fn passagem_unica_acha_pins_e_remove_o_orfao_na_mesma_passagem() {
        let mut cofre = CofreFalso::default();
        cofre.entradas.insert(profile_keyring_user(1), pin_json("2026-08-13T12:00:01Z"));
        // Perfil 2 reaproveitou um ID: o PIN é de antes do perfil e precisa sair.
        cofre.entradas.insert(profile_keyring_user(2), pin_json("2026-08-12T12:00:00Z"));
        // PIN legado sem data confiável: nunca é apagado sozinho.
        cofre.entradas.insert(profile_keyring_user(3), "{\"pin_hash\":\"x\",\"created_at\":\"\"}".to_string());
        cofre.entradas.insert(LEGACY_KEYRING_USER.to_string(), pin_json("2020-01-01T00:00:00Z"));
        let perfis = vec![perfil_com_id(1), perfil_com_id(2), perfil_com_id(3), perfil_com_id(4)];

        let consulta = consultar_cofre_na_passagem(&mut cofre, &perfis, 1).unwrap();

        assert_eq!(consulta.com_pin, [1, 3].into_iter().collect());
        assert!(!consulta.legado_pendente, "o ativo tem PIN próprio");
        assert_eq!(cofre.removidos, vec![profile_keyring_user(2)]);
        assert!(!cofre.entradas.contains_key(&profile_keyring_user(2)));
        // Só leu o que o caminho antigo lia: ativo, legado só se o ativo não tem PIN, e cada perfil.
        assert_eq!(cofre.leituras.len(), 1 + perfis.len());
    }

    #[test]
    fn passagem_unica_marca_legado_pendente_so_quando_o_ativo_nao_tem_pin() {
        let mut cofre = CofreFalso::default();
        cofre.entradas.insert(LEGACY_KEYRING_USER.to_string(), pin_json("2020-01-01T00:00:00Z"));
        let consulta = consultar_cofre_na_passagem(&mut cofre, &[perfil_com_id(1)], 1).unwrap();
        assert!(consulta.legado_pendente);
        assert!(consulta.com_pin.is_empty());

        let mut sem_legado = CofreFalso::default();
        let consulta = consultar_cofre_na_passagem(&mut sem_legado, &[perfil_com_id(1)], 1).unwrap();
        assert!(!consulta.legado_pendente);
    }

    #[test]
    fn passagem_unica_com_cofre_travado_falha_e_nunca_vira_sem_pin() {
        let mut cofre = CofreFalso { travado: true, ..Default::default() };
        cofre.entradas.insert(profile_keyring_user(1), pin_json("2026-08-13T12:00:01Z"));
        let erro = consultar_cofre_na_passagem(&mut cofre, &[perfil_com_id(1), perfil_com_id(2)], 1)
            .err()
            .expect("cofre travado é erro");
        assert_eq!(erro, KEYRING_UNAVAILABLE_MESSAGE);
        // Para na primeira falha, sem insistir (um prompt do sistema por perfil).
        assert_eq!(cofre.leituras.len(), 1);
        assert!(ler_pin_do_perfil(&mut cofre, &perfil_com_id(1)).is_err());
    }

    #[test]
    fn passagem_unica_aceita_orfao_ja_removido_por_outro_status() {
        let mut cofre = CofreFalso { remocao_ja_feita: true, ..Default::default() };
        cofre.entradas.insert(profile_keyring_user(2), pin_json("2026-08-12T12:00:00Z"));
        assert!(ler_pin_do_perfil(&mut cofre, &perfil_com_id(2)).unwrap().is_none());
    }

    #[test]
    fn leitura_para_migrar_nunca_apaga_nada_do_cofre() {
        let mut cofre = CofreFalso::default();
        cofre.entradas.insert(profile_keyring_user(1), pin_json("2026-08-13T12:00:01Z"));
        // Órfão (anterior ao perfil): ignorado, mas continua no cofre até o PR 3.
        cofre.entradas.insert(profile_keyring_user(2), pin_json("2026-08-12T12:00:00Z"));
        assert!(ler_pin_local_sem_alterar(&mut cofre, &perfil_com_id(1)).unwrap().is_some());
        assert!(ler_pin_local_sem_alterar(&mut cofre, &perfil_com_id(2)).unwrap().is_none());
        assert!(ler_pin_local_sem_alterar(&mut cofre, &perfil_com_id(3)).unwrap().is_none());
        assert!(cofre.removidos.is_empty());
        assert_eq!(cofre.entradas.len(), 2);

        let mut travado = CofreFalso { travado: true, ..Default::default() };
        assert_eq!(ler_pin_local_sem_alterar(&mut travado, &perfil_com_id(1)).unwrap_err(), KEYRING_UNAVAILABLE_MESSAGE);
    }

    #[test]
    fn mensagens_do_pin_no_banco_sao_claras_e_sem_jargao() {
        for mensagem in [CONFLITO_PIN_ENTRE_COMPUTADORES, SEM_PIN_NO_BANCO, COFRE_INDISPONIVEL_NA_MIGRACAO] {
            for termo in ["hash", "keyring", "Argon", "RPC", "flag", "migra"] {
                assert!(!mensagem.contains(termo), "{termo} em: {mensagem}");
            }
            assert!(mensagem.contains("administrador"), "toda saída aponta o código do administrador: {mensagem}");
        }
        assert!(CONFLITO_PIN_ENTRE_COMPUTADORES.contains("Esqueci meu PIN: tenho um código do administrador"));
        assert!(SEM_PIN_NO_BANCO.contains("Criar PIN com código"));
    }

    #[tokio::test]
    async fn phc_atual_vai_como_esta_e_o_legado_nao() {
        let atual = StoredSensitivePin { pin_hash: hash_pin("2580").unwrap(), created_at: Utc::now().to_rfc3339() };
        // O PHC atual vai como está. Nenhum caminho toca no cofre (PR 3): o keyring intacto depois
        // da migração do legado é coberto pelo `test_pin_no_banco`, com o keyring em memória.
        assert_eq!(phc_para_migrar("2580", &atual).await.unwrap(), atual.pin_hash);
        assert!(!pin_banco::phc_aceito_pelo_banco(&hash_pin_salted("2580")));
        assert!(!pin_banco::phc_aceito_pelo_banco(&hash_pin_unsalted("2580")));
        for legado in [hash_pin_salted("2580"), hash_pin_unsalted("2580")] {
            let stored = StoredSensitivePin { pin_hash: legado, created_at: String::new() };
            let novo = phc_para_migrar("2580", &stored).await.unwrap();
            assert!(pin_banco::phc_aceito_pelo_banco(&novo), "o legado vira um Argon2id aceito pelo banco");
            let conferido = StoredSensitivePin { pin_hash: novo, created_at: String::new() };
            assert!(verify_pin("2580", &conferido) && !verify_pin("2581", &conferido));
        }
    }

    #[tokio::test]
    async fn verify_pin_async_confere_como_verify_pin_fora_do_worker() {
        let argon = StoredSensitivePin { pin_hash: hash_pin("2580").unwrap(), created_at: Utc::now().to_rfc3339() };
        assert!(verify_pin_async("2580", &argon).await);
        assert!(verify_pin_async(" 2580 ", &argon).await);
        assert!(!verify_pin_async("2581", &argon).await);
        let salgado = StoredSensitivePin { pin_hash: hash_pin_salted("2580"), created_at: String::new() };
        assert!(verify_pin_async("2580", &salgado).await);
        assert!(!verify_pin_async("0000", &salgado).await);
        let sem_sal = StoredSensitivePin { pin_hash: hash_pin_unsalted("2580"), created_at: String::new() };
        assert!(verify_pin_async("2580", &sem_sal).await);
        let invalido = StoredSensitivePin { pin_hash: "$argon2id$quebrado".to_string(), created_at: String::new() };
        assert!(!verify_pin_async("2580", &invalido).await);
    }

    fn build_profile(role: &str, permissions: &[&str]) -> SecurityProfileSummary {
        SecurityProfileSummary {
            id: 1,
            nome: "Operador".to_string(),
            role: role.to_string(),
            permissions: permissions.iter().map(|permission| permission.to_string()).collect(),
            pin_configured: true,
            pin_required: true,
            is_default: false,
            ativo: true,
            ..Default::default()
        }
    }

    #[test]
    fn codigo_de_acesso_usa_apenas_caracteres_sem_ambiguidade() {
        for _ in 0..50 {
            let codigo = gerar_codigo_acesso();
            assert_eq!(codigo.len(), CODIGO_TAMANHO);
            assert!(codigo.bytes().all(|byte| CODIGO_ALFABETO.contains(&byte)));
        }
    }

    #[test]
    fn promocao_a_administrador_nao_depende_do_keyring_deste_computador() {
        // Ativado só em outro computador: sem PIN aqui, mas o banco diz que exige PIN.
        let outro_pc = SecurityProfileSummary { pin_configured: false, pin_required: true, ..build_profile("TECNICO", &[]) };
        assert!(profile_requires_pin(&outro_pc));
        // Perfil antigo que tem PIN neste computador continua valendo.
        let local = SecurityProfileSummary { pin_configured: true, pin_required: false, ..build_profile("TECNICO", &[]) };
        assert!(profile_requires_pin(&local));
        // Sem PIN em lugar nenhum e sem exigência: não pode virar administrador.
        let sem_pin = SecurityProfileSummary { pin_configured: false, pin_required: false, ..build_profile("TECNICO", &[]) };
        assert!(!profile_requires_pin(&sem_pin));
    }

    #[test]
    fn codigo_digitado_e_normalizado_antes_da_conferencia() {
        assert_eq!(normalizar_codigo_acesso(" k7q-42m "), "K7Q42M");
        assert_eq!(formatar_codigo_acesso("K7Q42M"), "K7Q-42M");
    }

    #[test]
    fn email_profissional_obrigatorio_e_com_formato() {
        assert!(validar_email_profissional(None).is_err());
        assert!(validar_email_profissional(Some("  ")).is_err());
        assert!(validar_email_profissional(Some("ana")).is_err());
        assert!(validar_email_profissional(Some("ana@empresa")).is_err());
        assert!(validar_email_profissional(Some("ana @empresa.com")).is_err());
        assert_eq!(validar_email_profissional(Some(" Ana@Empresa.com.br ")).unwrap(), "ana@empresa.com.br");
    }

    #[test]
    fn personalizacao_aceita_apenas_opcoes_da_interface() {
        let valida = PersonalizacaoPerfilInput {
            nome: "Juliana".to_string(),
            email_profissional: None,
            avatar_icone: Some("shape-orb".to_string()),
            avatar_cor: Some("#0F766E".to_string()),
            tema: Some("dark".to_string()),
            concluir_onboarding: true,
        };
        assert!(validar_personalizacao(&valida).is_ok());
        assert!(validar_personalizacao(&PersonalizacaoPerfilInput { nome: "Jo".to_string(), ..Default::default() }).is_err());
        assert!(validar_personalizacao(&PersonalizacaoPerfilInput { avatar_icone: Some("skull".to_string()), ..valida_clone(&valida) }).is_err());
        assert!(validar_personalizacao(&PersonalizacaoPerfilInput { avatar_icone: Some("shape-orb".to_string()), ..valida_clone(&valida) }).is_ok());
        assert!(validar_personalizacao(&PersonalizacaoPerfilInput { avatar_icone: Some("shape-block".to_string()), ..valida_clone(&valida) }).is_ok());
        assert!(validar_personalizacao(&PersonalizacaoPerfilInput { avatar_cor: Some("#123456".to_string()), ..valida_clone(&valida) }).is_err());
        // "system" segue o tema do sistema operacional (0056); valor fora da lista continua recusado.
        assert!(validar_personalizacao(&PersonalizacaoPerfilInput { tema: Some("system".to_string()), ..valida_clone(&valida) }).is_ok());
        assert!(validar_personalizacao(&PersonalizacaoPerfilInput { tema: Some("sepia".to_string()), ..valida_clone(&valida) }).is_err());
        assert!(validar_tema("light").is_ok() && validar_tema("dark").is_ok() && validar_tema("system").is_ok());
        assert!(validar_tema("auto").is_err());
    }

    #[test]
    fn garantia_aceita_de_zero_a_dez_anos() {
        assert!(validar_garantia_dias(0).is_ok());
        assert!(validar_garantia_dias(90).is_ok());
        assert!(validar_garantia_dias(3650).is_ok());
        assert!(validar_garantia_dias(-1).is_err());
        assert!(validar_garantia_dias(3651).is_err());
    }

    fn valida_clone(input: &PersonalizacaoPerfilInput) -> PersonalizacaoPerfilInput {
        PersonalizacaoPerfilInput {
            nome: input.nome.clone(),
            email_profissional: input.email_profissional.clone(),
            avatar_icone: input.avatar_icone.clone(),
            avatar_cor: input.avatar_cor.clone(),
            tema: input.tema.clone(),
            concluir_onboarding: input.concluir_onboarding,
        }
    }

    fn lista(chaves: &[&str]) -> Vec<String> {
        chaves.iter().map(|c| c.to_string()).collect()
    }

    #[test]
    fn avatares_aceitam_somente_formas() {
        for icone in ["headphones", "wrench", "printer", "coffee", "star", "zap", "leaf", "flame", "rocket", "heart", "music", "gamepad-2"] {
            assert!(validar_personalizacao(&PersonalizacaoPerfilInput {
                nome: "Ana Teste".into(), avatar_icone: Some(icone.into()), ..Default::default()
            }).is_err());
        }
    }

    #[test]
    fn compat_056_recusa_lista_vazia() {
        assert!(validar_compatibilidade_056("TECNICO", &[], true).is_err());
    }

    #[test]
    fn compat_056_recusa_permissoes_novas() {
        assert!(validar_compatibilidade_056("TECNICO", &lista(&[PERMISSION_PREPARE_QUOTES]), true).is_err());
        assert!(validar_compatibilidade_056("TECNICO", &lista(&[PERMISSION_MANAGE_STATUS_LINKS]), true).is_err());
        assert!(validar_compatibilidade_056(
            "TECNICO",
            &lista(&[PERMISSION_STOCK_CONTROL, PERMISSION_PREPARE_QUOTES]),
            true
        )
        .is_err());
    }

    #[test]
    fn compat_056_aceita_as_sete_chaves_antigas() {
        for chave in PERMISSIONS_RECONHECIDAS_056 {
            assert!(validar_compatibilidade_056("TECNICO", &lista(&[chave]), true).is_ok());
        }
        assert!(validar_compatibilidade_056("TECNICO", &lista(&PERMISSIONS_RECONHECIDAS_056), true).is_ok());
    }

    #[test]
    fn compat_056_admin_aceita_qualquer_coisa() {
        assert!(validar_compatibilidade_056("ADMIN", &[], true).is_ok());
        assert!(validar_compatibilidade_056("ADMIN", &lista(&ALL_PERMISSIONS), true).is_ok());
    }

    #[test]
    fn compat_056_desligada_mantem_comportamento_anterior() {
        assert!(validar_compatibilidade_056("TECNICO", &[], false).is_ok());
        assert!(validar_compatibilidade_056("TECNICO", &lista(&[PERMISSION_PREPARE_QUOTES, PERMISSION_MANAGE_STATUS_LINKS]), false).is_ok());
    }

    #[test]
    fn compat_056_preserva_lista_historica() {
        for chave in PERMISSIONS_RECONHECIDAS_056 {
            assert!(ALL_PERMISSIONS.contains(&chave) || matches!(chave, "CONFIG_SMTP" | "CONFIG_WHATSAPP"));
        }
    }

    #[test]
    fn compat_056_reativar_recusa_perfil_incompativel_com_a_mesma_mensagem() {
        let vazio = validar_compatibilidade_056("RECEPCAO", &[], true);
        let quotes = validar_compatibilidade_056("TECNICO", &lista(&[PERMISSION_PREPARE_QUOTES]), true);
        assert_eq!(vazio.unwrap_err(), MSG_COMPATIBILIDADE_056);
        assert_eq!(quotes.unwrap_err(), MSG_COMPATIBILIDADE_056);
        assert!(validar_compatibilidade_056("TECNICO", &lista(&[PERMISSION_STOCK_CONTROL]), true).is_ok());
        assert!(validar_compatibilidade_056("ADMIN", &[], true).is_ok());
    }

    #[test]
    fn compat_056_trava_desligada_libera_perfil_vazio_e_permissoes_novas() {
        assert!(!COMPATIBILIDADE_056_ATIVA);
        assert!(validar_perfil_ativo_056("ATENDENTE", &[]).is_ok());
        assert!(validar_perfil_ativo_056("TECNICO", &lista(&[PERMISSION_STOCK_CONTROL, PERMISSION_PREPARE_QUOTES])).is_ok());
        assert!(validar_perfil_ativo_056("FINANCEIRO", &lista(&[PERMISSION_MANAGE_STATUS_LINKS])).is_ok());
    }

    #[test]
    fn comunicacao_externa_nao_e_concedida_por_acessos_do_portal() {
        let portal = build_profile("CUSTOM", &[PERMISSION_MANAGE_STATUS_LINKS]);
        assert!(evaluate_permission_gate(Some(portal), PERMISSION_COMMUNICATION_SETTINGS).is_err());
        let comunicacao = build_profile("CUSTOM", &[PERMISSION_COMMUNICATION_SETTINGS]);
        assert!(evaluate_permission_gate(Some(comunicacao), PERMISSION_COMMUNICATION_SETTINGS).is_ok());
        assert!(normalize_permissions("CUSTOM", &lista(&["CONFIG_SMTP"])).is_err());
        assert!(normalize_permissions("CUSTOM", &lista(&["CONFIG_WHATSAPP"])).is_err());
    }

    #[test]
    fn basic_operator_does_not_need_sensitive_permissions() {
        assert_eq!(normalize_permissions("ATENDENTE", &[]).unwrap(), Vec::<String>::new());
        assert!(normalize_permissions("CUSTOM", &["UNKNOWN".to_string()]).is_err());
    }

    #[test]
    fn missing_local_pin_never_downgrades_a_required_identity() {
        for role in ["ATENDENTE", "TECNICO", "ADMIN"] {
            let mut profile = build_profile(role, &[]);
            profile.pin_configured = false;
            assert!(ensure_pinless_session_allowed(&profile).is_err());
        }
        let mut bootstrap_admin = build_profile("ADMIN", &[]);
        bootstrap_admin.pin_required = false;
        bootstrap_admin.pin_configured = false;
        assert!(ensure_pinless_session_allowed(&bootstrap_admin).is_err());
        let mut optional_operator = build_profile("CUSTOM", &[]);
        optional_operator.pin_required = false;
        optional_operator.pin_configured = false;
        assert!(ensure_pinless_session_allowed(&optional_operator).is_ok());
    }

    #[test]
    fn p0_sensitive_permission_gate_allows_each_critical_permission_when_present() {
        for permission in [
            PERMISSION_FINANCIAL_ACTIONS,
            PERMISSION_STOCK_CONTROL,
            PERMISSION_DELETE_RECORDS,
            PERMISSION_MANAGE_PROFILES,
        ] {
            let profile = build_profile("OPERADOR", &[permission]);
            assert_eq!(evaluate_permission_gate(Some(profile.clone()), permission), Ok(profile));
        }
    }

    #[test]
    fn p0_sensitive_permission_gate_denies_each_critical_permission_when_missing() {
        for permission in [
            PERMISSION_FINANCIAL_ACTIONS,
            PERMISSION_STOCK_CONTROL,
            PERMISSION_DELETE_RECORDS,
            PERMISSION_MANAGE_PROFILES,
        ] {
            let result = evaluate_permission_gate(Some(build_profile("OPERADOR", &[])), permission);
            assert!(matches!(
                result,
                Err(PermissionGateFailure::MissingPermission(profile)) if profile.nome == "Operador"
            ));
        }
    }

    #[test]
    fn p0_sensitive_permission_gate_denies_locked_session() {
        assert!(matches!(
            evaluate_permission_gate(None, PERMISSION_FINANCIAL_ACTIONS),
            Err(PermissionGateFailure::SessionLocked)
        ));
    }

    #[test]
    fn p0_sensitive_permission_gate_allows_admin_profile() {
        let admin = build_profile("ADMIN", &[]);
        assert_eq!(
            evaluate_permission_gate(Some(admin.clone()), PERMISSION_MANAGE_PROFILES),
            Ok(admin)
        );
    }

    #[test]
    fn any_permission_gate_allows_when_second_permission_present() {
        let profile = build_profile("OPERADOR", &[PERMISSION_STOCK_CONTROL]);
        assert_eq!(
            evaluate_any_permission_gate(
                Some(profile.clone()),
                &[PERMISSION_FINANCIAL_ACTIONS, PERMISSION_STOCK_CONTROL],
            ),
            Ok(profile)
        );
    }

    #[test]
    fn any_permission_gate_denies_when_no_listed_permission_present() {
        let result = evaluate_any_permission_gate(
            Some(build_profile("OPERADOR", &[])),
            &[PERMISSION_FINANCIAL_ACTIONS, PERMISSION_STOCK_CONTROL],
        );
        assert!(matches!(
            result,
            Err(PermissionGateFailure::MissingPermission(profile)) if profile.nome == "Operador"
        ));
    }

    #[test]
    fn any_permission_gate_allows_admin_profile() {
        let admin = build_profile("ADMIN", &[]);
        assert_eq!(
            evaluate_any_permission_gate(
                Some(admin.clone()),
                &[PERMISSION_FINANCIAL_ACTIONS, PERMISSION_STOCK_CONTROL],
            ),
            Ok(admin)
        );
    }

    #[test]
    fn any_permission_gate_denies_locked_session() {
        assert!(matches!(
            evaluate_any_permission_gate(None, &[PERMISSION_FINANCIAL_ACTIONS, PERMISSION_STOCK_CONTROL]),
            Err(PermissionGateFailure::SessionLocked)
        ));
    }
}
