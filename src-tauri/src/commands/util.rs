//! ╔══════════════════════════════════════════════════════════════╗
//! ║  commands/util.rs — Comandos Utilitários                     ║
//! ╠══════════════════════════════════════════════════════════════╣
//! ║  - greet: Saudação de teste (debug)                          ║
//! ║  - salvar_arquivo_temp: Salva bytes em arquivo temporário    ║
//! ╚══════════════════════════════════════════════════════════════╝

use crate::commands::auth::{
    confirm_authenticated_profile_pin, record_security_event, require_active_session_company_id,
    require_permission, require_sensitive_access, SecurityProfileSummary, PERMISSION_MANAGE_PROFILES,
};
use crate::db::{get_pool, known_migrations, validate_connected_migration_history};
use base64::Engine;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
#[cfg(target_os = "windows")]
use serde_json::json;
use sqlx::FromRow;
use std::collections::BTreeMap;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};
use tracing::{debug, error, info, instrument, warn};
use url::Url;

const AUTOOS_TEMP_DIR: &str = "autoos";
const AUTOOS_BACKUP_DIR: &str = "AutoOS/backups";
const AUTOOS_ORDERS_DIR: &str = "Ordens de Servico";
const AUTOOS_QUOTES_DIR: &str = "Orcamentos";
const AUTOOS_EQUIPMENT_IMAGES_DIR: &str = "Imagens Equipamentos";
const AUTOOS_STATUS_REPORTS_DIR: &str = "Relatorios de Status";
const AUTOOS_LOCAL_DATA_DIR: &str = "AutoOS";
const AUTOOS_LOG_DIR: &str = "logs";
const AUTOOS_SUPPORT_DIR: &str = "support";
const LOCAL_TEMP_RETENTION_DAYS: u64 = 7;
const LOCAL_LOG_RETENTION_DAYS: u64 = 14;
const LOCAL_SUPPORT_RETENTION_DAYS: u64 = 30;

#[derive(Debug, Deserialize, Serialize)]
pub struct ImpressoraWindows {
    pub nome: String,
    pub padrao: bool,
}

#[derive(Debug, Deserialize)]
pub struct TesteImpressaoBmitagInput {
    pub impressora: String,
    pub logo_png: Vec<u8>,
    pub atendimento: Option<i32>,
    pub equipamento: String,
    pub serial: String,
    pub tecnico: String,
}

#[derive(Debug, Serialize, FromRow)]
struct DatabaseIdentityRow {
    database_name: String,
    schema_name: String,
}

#[derive(Debug, Clone, Serialize, FromRow)]
struct AppliedMigrationRow {
    version: i64,
    description: String,
    installed_on: Option<String>,
    success: bool,
}

#[derive(Debug, Serialize)]
pub struct DatabaseMigrationStatus {
    pub version: i64,
    pub description: String,
    pub installed_on: Option<String>,
    pub success: bool,
    pub applied: bool,
}

#[derive(Debug, Serialize)]
pub struct DatabaseSchemaStatus {
    pub database_name: String,
    pub schema_name: String,
    pub latest_known_version: Option<i64>,
    pub latest_applied_version: Option<i64>,
    pub applied_count: usize,
    pub known_count: usize,
    pub pending_count: usize,
    pub migrations: Vec<DatabaseMigrationStatus>,
}

#[derive(Debug, Serialize)]
pub struct PostgresBackupToolsStatus {
    pub database_name: String,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub backup_directory: String,
    pub exige_pin: bool,
    pub pg_dump_available: bool,
    pub pg_restore_available: bool,
    pub psql_available: bool,
}

#[derive(Debug, Serialize)]
pub struct PostgresBackupResult {
    pub file_name: String,
    pub file_path: String,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
pub struct PostgresRestoreResult {
    pub file_path: String,
    pub restored_with: String,
    pub restored_at: String,
}

#[derive(Debug)]
struct ParsedDatabaseUrl {
    database_name: String,
    host: Option<String>,
    port: Option<u16>,
}

#[derive(Debug, Serialize, Clone)]
pub struct SupportFileSummary {
    pub file_name: String,
    pub file_path: String,
    pub size_bytes: u64,
    pub modified_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct LocalHousekeepingStatus {
    pub temp_files_removed: usize,
    pub log_files_removed: usize,
    pub support_files_removed: usize,
}

#[derive(Debug, Serialize)]
pub struct WindowsBundleReadiness {
    pub product_name: String,
    pub version: String,
    pub identifier: String,
    pub targets: String,
    pub has_certificate_thumbprint: bool,
    pub has_timestamp_url: bool,
    pub icon_count: usize,
    pub blockers: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct LocalSupportStatus {
    pub product_name: String,
    pub app_version: String,
    pub app_identifier: String,
    pub target_os: String,
    pub build_profile: String,
    pub log_directory: String,
    pub support_directory: String,
    pub temp_directory: String,
    pub backup_directory: String,
    pub capability_permissions: Vec<String>,
    pub capability_review: String,
    pub recent_log_files: Vec<SupportFileSummary>,
    pub recent_support_files: Vec<SupportFileSummary>,
    pub recent_temp_files: Vec<SupportFileSummary>,
    pub schema_status: Option<DatabaseSchemaStatus>,
    pub schema_error: Option<String>,
    pub backup_tools_status: Option<PostgresBackupToolsStatus>,
    pub backup_tools_error: Option<String>,
    pub windows_bundle: WindowsBundleReadiness,
    pub housekeeping: LocalHousekeepingStatus,
}

#[derive(Debug, Serialize)]
pub struct LocalSupportBundleResult {
    pub file_name: String,
    pub file_path: String,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
struct TauriConfigSnapshot {
    #[serde(rename = "productName")]
    product_name: String,
    version: String,
    identifier: String,
    bundle: TauriBundleSnapshot,
}

#[derive(Debug, Deserialize)]
struct TauriBundleSnapshot {
    active: bool,
    targets: serde_json::Value,
    icon: Option<Vec<String>>,
    windows: Option<TauriBundleWindowsSnapshot>,
}

#[derive(Debug, Deserialize)]
struct TauriBundleWindowsSnapshot {
    #[serde(rename = "certificateThumbprint")]
    certificate_thumbprint: Option<String>,
    #[serde(rename = "timestampUrl")]
    timestamp_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CapabilitySnapshot {
    permissions: Vec<CapabilityPermissionEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum CapabilityPermissionEntry {
    Simple(String),
    Scoped { identifier: String },
}

pub(crate) fn local_app_data_dir() -> Result<PathBuf, String> {
    let base_dir = if cfg!(target_os = "windows") {
        env::var("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|_| env::var("APPDATA").map(PathBuf::from))
            .or_else(|_| env::current_dir().map(|dir| dir.join(".autoos")))
            .map_err(|e| format!("Não foi possível localizar a pasta local de dados do app: {}", e))?
    } else if let Ok(home) = env::var("HOME") {
        PathBuf::from(home).join(".local").join("share")
    } else {
        env::current_dir().map_err(|e| format!("Não foi possível localizar a pasta local de dados do app: {}", e))?
    };

    let app_dir = base_dir.join(AUTOOS_LOCAL_DATA_DIR);
    fs::create_dir_all(&app_dir).map_err(|e| format!("Erro ao preparar diretório local do app: {}", e))?;
    Ok(app_dir)
}

pub(crate) fn autoos_logs_dir() -> Result<PathBuf, String> {
    let dir = local_app_data_dir()?.join(AUTOOS_LOG_DIR);
    fs::create_dir_all(&dir).map_err(|e| format!("Erro ao preparar diretório de logs: {}", e))?;
    Ok(dir)
}

fn autoos_support_dir() -> Result<PathBuf, String> {
    let dir = local_app_data_dir()?.join(AUTOOS_SUPPORT_DIR);
    fs::create_dir_all(&dir).map_err(|e| format!("Erro ao preparar diretório de suporte: {}", e))?;
    Ok(dir)
}

fn list_recent_files(directory: &Path, limit: usize) -> Result<Vec<SupportFileSummary>, String> {
    if !directory.exists() {
        return Ok(Vec::new());
    }

    let mut entries = Vec::new();
    for entry in fs::read_dir(directory).map_err(|e| format!("Erro ao listar diretório {}: {}", directory.display(), e))? {
        let entry = entry.map_err(|e| format!("Erro ao ler entrada de {}: {}", directory.display(), e))?;
        let metadata = entry
            .metadata()
            .map_err(|e| format!("Erro ao ler metadados de {}: {}", entry.path().display(), e))?;
        if !metadata.is_file() {
            continue;
        }

        let modified_at = metadata
            .modified()
            .ok()
            .map(|value| DateTime::<Utc>::from(value).to_rfc3339());
        entries.push(SupportFileSummary {
            file_name: entry.file_name().to_string_lossy().to_string(),
            file_path: entry.path().to_string_lossy().to_string(),
            size_bytes: metadata.len(),
            modified_at,
        });
    }

    entries.sort_by(|left, right| right.modified_at.cmp(&left.modified_at));
    entries.truncate(limit);
    Ok(entries)
}

fn prune_old_files(directory: &Path, max_age_days: u64) -> Result<usize, String> {
    if !directory.exists() {
        return Ok(0);
    }

    let now = SystemTime::now();
    let max_age = Duration::from_secs(max_age_days * 24 * 60 * 60);
    let mut removed = 0;

    for entry in fs::read_dir(directory).map_err(|e| format!("Erro ao listar diretório {}: {}", directory.display(), e))? {
        let entry = entry.map_err(|e| format!("Erro ao ler entrada de {}: {}", directory.display(), e))?;
        let metadata = entry
            .metadata()
            .map_err(|e| format!("Erro ao ler metadados de {}: {}", entry.path().display(), e))?;
        if !metadata.is_file() {
            continue;
        }

        if let Ok(modified_at) = metadata.modified() {
            if now.duration_since(modified_at).unwrap_or_default() > max_age {
                fs::remove_file(entry.path())
                    .map_err(|e| format!("Erro ao remover artefato antigo {}: {}", entry.path().display(), e))?;
                removed += 1;
            }
        }
    }

    Ok(removed)
}

pub(crate) fn run_local_housekeeping() -> Result<LocalHousekeepingStatus, String> {
    let temp_files_removed = prune_old_files(&autoos_temp_dir()?, LOCAL_TEMP_RETENTION_DAYS)?;
    let log_files_removed = prune_old_files(&autoos_logs_dir()?, LOCAL_LOG_RETENTION_DAYS)?;
    let support_files_removed = prune_old_files(&autoos_support_dir()?, LOCAL_SUPPORT_RETENTION_DAYS)?;

    Ok(LocalHousekeepingStatus {
        temp_files_removed,
        log_files_removed,
        support_files_removed,
    })
}

fn load_tauri_config_snapshot() -> Result<TauriConfigSnapshot, String> {
    serde_json::from_str(include_str!("../../tauri.conf.json"))
        .map_err(|e| format!("Falha ao interpretar tauri.conf.json: {}", e))
}

fn load_capability_permissions() -> Result<Vec<String>, String> {
    let capability: CapabilitySnapshot = serde_json::from_str(include_str!("../../capabilities/default.json"))
        .map_err(|e| format!("Falha ao interpretar capability principal: {}", e))?;

    Ok(capability
        .permissions
        .into_iter()
        .map(|permission| match permission {
            CapabilityPermissionEntry::Simple(value) => value,
            CapabilityPermissionEntry::Scoped { identifier } => identifier,
        })
        .collect())
}

fn build_windows_bundle_readiness(config: &TauriConfigSnapshot) -> WindowsBundleReadiness {
    let windows = config.bundle.windows.as_ref();
    let has_certificate_thumbprint = windows
        .and_then(|value| value.certificate_thumbprint.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .is_some();
    let has_timestamp_url = windows
        .and_then(|value| value.timestamp_url.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .is_some();

    let mut blockers = Vec::new();
    if !config.bundle.active {
        blockers.push("Empacotamento Tauri está desativado.".to_string());
    }
    if !has_certificate_thumbprint {
        blockers.push("Assinatura Windows pendente: certificateThumbprint não configurado em tauri.conf.json.".to_string());
    }
    if !has_timestamp_url {
        blockers.push("Timestamp Authenticode pendente: timestampUrl não configurado em tauri.conf.json.".to_string());
    }

    WindowsBundleReadiness {
        product_name: config.product_name.clone(),
        version: config.version.clone(),
        identifier: config.identifier.clone(),
        targets: config
            .bundle
            .targets
            .as_str()
            .map(|value| value.to_string())
            .unwrap_or_else(|| config.bundle.targets.to_string()),
        has_certificate_thumbprint,
        has_timestamp_url,
        icon_count: config.bundle.icon.as_ref().map(|icons| icons.len()).unwrap_or_default(),
        blockers,
    }
}

fn autoos_temp_dir() -> Result<PathBuf, String> {
    let temp_dir = env::temp_dir().join(AUTOOS_TEMP_DIR);
    fs::create_dir_all(&temp_dir).map_err(|e| {
        error!("Erro ao preparar diretório temporário do app: {}", e);
        format!("Erro ao preparar diretório temporário: {}", e)
    })?;
    Ok(temp_dir)
}

fn sanitize_temp_filename(filename: &str) -> Result<String, String> {
    let trimmed = filename.trim();
    if trimmed.is_empty() {
        return Err("Nome do arquivo temporário é obrigatório".to_string());
    }

    let path = Path::new(trimmed);
    if path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err("Nome do arquivo temporário inválido".to_string());
    }

    let leaf = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "Nome do arquivo temporário inválido".to_string())?;

    let sanitized: String = leaf
        .chars()
        .map(|character| match character {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' | '_' => character,
            _ => '_',
        })
        .collect();

    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        return Err("Nome do arquivo temporário inválido".to_string());
    }

    Ok(sanitized)
}

fn current_database_url() -> Result<String, String> {
    env::var("DATABASE_URL").map_err(|_| {
        "DATABASE_URL não configurada. Ajuste a conexão PostgreSQL antes de usar o backup.".to_string()
    })
}

fn sanitize_backup_component(value: &str) -> String {
    value
        .chars()
        .map(|character| match character {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' => character,
            _ => '_',
        })
        .collect()
}

fn default_backup_directory() -> Result<PathBuf, String> {
    let base_dir = if cfg!(target_os = "windows") {
        if let Ok(user_profile) = env::var("USERPROFILE") {
            PathBuf::from(user_profile).join("Documents")
        } else if let (Ok(home_drive), Ok(home_path)) = (env::var("HOMEDRIVE"), env::var("HOMEPATH")) {
            PathBuf::from(format!("{}{}", home_drive, home_path)).join("Documents")
        } else {
            env::current_dir().map_err(|e| format!("Não foi possível localizar a pasta Documents: {}", e))?
        }
    } else if let Ok(home) = env::var("HOME") {
        PathBuf::from(home)
    } else {
        env::current_dir().map_err(|e| format!("Não foi possível localizar a pasta de backup: {}", e))?
    };

    let backup_dir = base_dir.join(AUTOOS_BACKUP_DIR);
    fs::create_dir_all(&backup_dir).map_err(|e| {
        error!("Erro ao preparar diretório de backup: {}", e);
        format!("Erro ao preparar diretório de backup: {}", e)
    })?;

    Ok(backup_dir)
}

fn default_documents_directory() -> Result<PathBuf, String> {
    let base_dir = if cfg!(target_os = "windows") {
        if let Ok(user_profile) = env::var("USERPROFILE") {
            PathBuf::from(user_profile).join("Documents")
        } else if let (Ok(home_drive), Ok(home_path)) = (env::var("HOMEDRIVE"), env::var("HOMEPATH")) {
            PathBuf::from(format!("{}{}", home_drive, home_path)).join("Documents")
        } else {
            env::current_dir().map_err(|e| format!("Não foi possível localizar a pasta Documents: {}", e))?
        }
    } else if let Ok(home) = env::var("HOME") {
        PathBuf::from(home).join("Documents")
    } else {
        env::current_dir().map_err(|e| format!("Não foi possível localizar a pasta Documents: {}", e))?
    };

    fs::create_dir_all(&base_dir).map_err(|e| {
        error!("Erro ao preparar diretório Documents: {}", e);
        format!("Erro ao preparar diretório Documents: {}", e)
    })?;

    Ok(base_dir)
}

fn default_orders_directory() -> Result<PathBuf, String> {
    let orders_dir = default_documents_directory()?.join(AUTOOS_ORDERS_DIR);
    fs::create_dir_all(&orders_dir).map_err(|e| {
        error!("Erro ao preparar diretório de ordens de serviço: {}", e);
        format!("Erro ao preparar diretório de ordens de serviço: {}", e)
    })?;
    Ok(orders_dir)
}

fn default_quotes_directory() -> Result<PathBuf, String> {
    let quotes_dir = default_documents_directory()?.join(AUTOOS_QUOTES_DIR);
    fs::create_dir_all(&quotes_dir).map_err(|e| {
        error!("Erro ao preparar diretório de orçamentos: {}", e);
        format!("Erro ao preparar diretório de orçamentos: {}", e)
    })?;
    Ok(quotes_dir)
}

fn default_equipment_images_directory() -> Result<PathBuf, String> {
    let images_dir = default_documents_directory()?.join(AUTOOS_EQUIPMENT_IMAGES_DIR);
    fs::create_dir_all(&images_dir).map_err(|e| {
        error!("Erro ao preparar diretório de imagens de equipamentos: {}", e);
        format!("Erro ao preparar diretório de imagens de equipamentos: {}", e)
    })?;
    Ok(images_dir)
}

fn default_status_reports_directory() -> Result<PathBuf, String> {
    let reports_dir = default_documents_directory()?.join(AUTOOS_STATUS_REPORTS_DIR);
    fs::create_dir_all(&reports_dir).map_err(|e| {
        error!("Erro ao preparar diretório de relatórios de status: {}", e);
        format!("Erro ao preparar diretório de relatórios de status: {}", e)
    })?;
    Ok(reports_dir)
}

fn sanitize_filename_component(value: &str) -> String {
    let sanitized: String = value
        .trim()
        .chars()
        .map(|character| match character {
            'a'..='z' | 'A'..='Z' | '0'..='9' => character,
            _ => '_',
        })
        .collect();

    sanitized
        .trim_matches('_')
        .chars()
        .take(80)
        .collect::<String>()
}

fn reveal_file_in_manager(file_path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer")
            .arg("/select,")
            .arg(file_path)
            .spawn()
            .map_err(super::operator_errors::mapear_erro_operacional)?;
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        let file_path_string = file_path.to_string_lossy().to_string();
        let mut commands: Vec<(&str, Vec<String>)> = vec![
            ("nautilus", vec!["--select".to_string(), file_path_string.clone()]),
            ("dolphin", vec!["--select".to_string(), file_path_string.clone()]),
            ("nemo", vec!["--no-desktop".to_string(), file_path_string.clone()]),
        ];

        for (command_name, args) in commands.drain(..) {
            if Command::new(command_name).args(&args).spawn().is_ok() {
                return Ok(());
            }
        }

        let parent = file_path.parent().unwrap_or(file_path);
        Command::new("xdg-open")
            .arg(parent)
            .spawn()
            .map_err(|e| format!("Arquivo salvo, mas não foi possível abrir a pasta: {}", e))?;
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg("-R")
            .arg(file_path)
            .spawn()
            .map_err(super::operator_errors::mapear_erro_operacional)?;
        return Ok(());
    }

    #[allow(unreachable_code)]
    Ok(())
}

fn parse_database_url(database_url: &str) -> Result<ParsedDatabaseUrl, String> {
    let parsed = Url::parse(database_url).map_err(|e| format!("DATABASE_URL inválida: {}", e))?;
    let database_name = parsed
        .path_segments()
        .and_then(|segments| segments.filter(|segment| !segment.is_empty()).next_back())
        .ok_or_else(|| "Não foi possível identificar o nome do banco na DATABASE_URL.".to_string())?
        .to_string();

    Ok(ParsedDatabaseUrl {
        database_name,
        host: parsed.host_str().map(|value| value.to_string()),
        port: parsed.port(),
    })
}

fn command_available(command_name: &str) -> bool {
    Command::new(command_name)
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn normalize_restore_file_path(file_path: &str) -> Result<PathBuf, String> {
    let trimmed = file_path.trim();
    if trimmed.is_empty() {
        return Err("Informe o caminho completo do arquivo de backup a restaurar.".to_string());
    }

    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return Err("Informe um caminho absoluto para o arquivo de backup (.dump ou .sql).".to_string());
    }

    let metadata = fs::metadata(&path).map_err(|e| format!("Arquivo de backup não encontrado: {}", e))?;
    if !metadata.is_file() {
        return Err("O caminho informado não aponta para um arquivo de backup válido.".to_string());
    }

    fs::canonicalize(path).map_err(|e| format!("Não foi possível resolver o caminho do backup: {}", e))
}

fn allowed_app_document_roots() -> Result<Vec<PathBuf>, String> {
    Ok(vec![
        default_orders_directory()?,
        default_quotes_directory()?,
        default_status_reports_directory()?,
        autoos_temp_dir()?,
    ])
}

fn resolve_allowed_app_document_path(path: &str) -> Result<PathBuf, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("Caminho de origem do anexo é obrigatório".to_string());
    }

    let requested_path = PathBuf::from(trimmed);
    if !requested_path.is_absolute() {
        return Err("Caminho de origem do anexo deve ser absoluto".to_string());
    }

    let canonical = fs::canonicalize(&requested_path).map_err(|e| {
        error!("Erro ao resolver caminho de origem do anexo: {}", e);
        format!("Erro ao acessar arquivo de origem do anexo: {}", e)
    })?;

    let metadata = fs::metadata(&canonical).map_err(|e| {
        error!("Erro ao acessar arquivo de origem do anexo: {}", e);
        format!("Erro ao acessar arquivo de origem do anexo: {}", e)
    })?;
    if !metadata.is_file() {
        return Err("Origem do anexo não é um arquivo válido".to_string());
    }

    for root in allowed_app_document_roots()? {
        let canonical_root = fs::canonicalize(&root).unwrap_or(root);
        if canonical.starts_with(&canonical_root) {
            return Ok(canonical);
        }
    }

    Err("Origem do anexo deve estar em um diretório gerado pelo AutoOS".to_string())
}

fn ensure_restore_path_in_backup_directory(restore_path: &Path) -> Result<(), String> {
    let backup_root = default_backup_directory()?;
    let canonical_backup_root = fs::canonicalize(&backup_root).unwrap_or(backup_root);
    if !restore_path.starts_with(&canonical_backup_root) {
        return Err("O backup deve estar no diretório de backups do AutoOS.".to_string());
    }

    Ok(())
}

fn detect_restore_tool(file_path: &Path) -> Result<&'static str, String> {
    let extension = file_path
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase());

    match extension.as_deref() {
        Some("dump") => Ok("pg_restore"),
        Some("sql") => Ok("psql"),
        _ => Err("Formato de backup não suportado. Use um arquivo .dump ou .sql.".to_string()),
    }
}

/// Salvar bytes em arquivo temporário.
/// Útil para salvar PDFs gerados no frontend para anexar a emails.
#[tauri::command]
#[instrument(skip_all, fields(bytes_len = bytes.len()))]
pub async fn salvar_arquivo_temp(filename: String, bytes: Vec<u8>) -> Result<String, String> {
    let safe_filename = sanitize_temp_filename(&filename)?;
    debug!("Salvando arquivo temporário seguro ({} bytes)", bytes.len());

    let file_path: PathBuf = autoos_temp_dir()?.join(&safe_filename);

    fs::write(&file_path, &bytes).map_err(|e| {
        error!("Erro ao salvar arquivo temporário seguro: {}", e);
        format!("Erro ao salvar arquivo: {}", e)
    })?;

    let path_str = file_path.to_string_lossy().to_string();
    info!("Arquivo temporário salvo com sucesso");
    Ok(path_str)
}

/// Salva um CSV em Documents/AutoOS/Exportacoes e o mostra no gerenciador de arquivos.
#[tauri::command]
pub async fn salvar_exportacao_csv(filename: String, bytes: Vec<u8>) -> Result<String, String> {
    let path = gravar_exportacao_csv(&default_documents_directory()?, &filename, &bytes)?;
    if let Err(reveal_error) = reveal_file_in_manager(&path) {
        error!("CSV salvo, mas não foi possível mostrar o arquivo: {}", reveal_error);
    }
    Ok(path.to_string_lossy().into_owned())
}

fn recusar_link_exportacao(metadata: &fs::Metadata) -> Result<(), String> {
    #[cfg(windows)]
    use std::os::windows::fs::MetadataExt;

    let link = metadata.file_type().is_symlink();
    // Junções e outros pontos de reanálise também podem redirecionar o caminho.
    #[cfg(windows)]
    let link = link || metadata.file_attributes() & 0x400 != 0;
    if link {
        return Err("O caminho de exportação contém um link simbólico.".to_string());
    }
    Ok(())
}

fn gravar_exportacao_csv(documents: &Path, filename: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    gravar_exportacao_csv_com(documents, filename, |file| file.write_all(bytes))
}

fn gravar_exportacao_csv_com(
    documents: &Path,
    filename: &str,
    escrever: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> Result<PathBuf, String> {
    gravar_em_documentos_autoos(documents, "Exportacoes", filename, "csv", escrever)
}

/// Salva o arquivo de uma nota fiscal em Documents/AutoOS/NotasFiscais (sem sobrescrever nada)
/// e o mostra no gerenciador de arquivos.
pub(crate) fn salvar_arquivo_nota_fiscal(filename: &str, extensao: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let path = gravar_em_documentos_autoos(
        &default_documents_directory()?,
        "NotasFiscais",
        filename,
        extensao,
        |file| file.write_all(bytes),
    )?;
    if let Err(reveal_error) = reveal_file_in_manager(&path) {
        error!("Nota fiscal salva, mas não foi possível mostrar o arquivo: {}", reveal_error);
    }
    Ok(path)
}

/// Grava em Documents/AutoOS/<subpasta>, recusando links simbólicos no caminho e sem substituir
/// arquivo existente (`nome.ext`, `nome (2).ext`…).
fn gravar_em_documentos_autoos(
    documents: &Path,
    subpasta: &str,
    filename: &str,
    extensao: &str,
    escrever: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> Result<PathBuf, String> {
    let filename = sanitize_temp_filename(filename)?;
    let Some(stem) = filename.strip_suffix(&format!(".{extensao}")) else {
        return Err(format!("A exportação deve ter a extensão .{extensao}."));
    };
    let erro_pasta = |e| format!("Erro ao preparar pasta de exportações: {e}");
    let erro_arquivo = |e| format!("Erro ao salvar exportação: {e}");
    recusar_link_exportacao(&fs::symlink_metadata(documents).map_err(erro_pasta)?)?;
    let mut directory = documents.to_path_buf();
    for component in [AUTOOS_LOCAL_DATA_DIR, subpasta] {
        directory.push(component);
        if let Err(e) = fs::create_dir(&directory) {
            if e.kind() != ErrorKind::AlreadyExists {
                return Err(erro_pasta(e));
            }
        }
        let metadata = fs::symlink_metadata(&directory).map_err(erro_pasta)?;
        recusar_link_exportacao(&metadata)?;
        if !metadata.is_dir() {
            return Err(format!("O caminho {} não é uma pasta.", directory.display()));
        }
    }

    // Grava primeiro num arquivo temporário da mesma pasta: um CSV incompleto (disco cheio,
    // falha de escrita) nunca aparece com o nome definitivo.
    let temp = directory.join(format!(".{stem}.{}.{extensao}.tmp", uuid::Uuid::new_v4()));
    let gravado = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .and_then(|mut file| {
            escrever(&mut file)?;
            file.flush()?;
            file.sync_all()
        });
    if let Err(e) = gravado {
        let _ = fs::remove_file(&temp);
        return Err(erro_arquivo(e));
    }
    let publicado = publicar_exportacao(&temp, &directory, &filename, stem, extensao);
    let _ = fs::remove_file(&temp);
    publicado
}

/// Dá ao temporário completo o primeiro nome livre (`lista.csv`, `lista (2).csv`…) sem
/// substituir nenhum arquivo existente.
fn publicar_exportacao(temp: &Path, directory: &Path, filename: &str, stem: &str, extension: &str) -> Result<PathBuf, String> {
    let erro_arquivo = |e| format!("Erro ao salvar exportação: {e}");
    let mut path = directory.join(filename);
    let mut numero = 2u64;
    loop {
        // O link físico falha se o nome existe, então nada é sobrescrito.
        let resultado = fs::hard_link(temp, &path).or_else(|e| {
            if e.kind() == ErrorKind::AlreadyExists {
                return Err(e);
            }
            // Sistema de arquivos sem links físicos: reserva o nome e troca pelo conteúdo.
            OpenOptions::new().write(true).create_new(true).open(&path)?;
            fs::rename(temp, &path).inspect_err(|_| {
                let _ = fs::remove_file(&path);
            })
        });
        match resultado {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                match fs::symlink_metadata(&path) {
                    Ok(metadata) => recusar_link_exportacao(&metadata)?,
                    Err(e) if e.kind() == ErrorKind::NotFound => {}
                    Err(e) => return Err(erro_arquivo(e)),
                }
                path.set_file_name(format!("{stem} ({numero}).{extension}"));
                numero += 1;
            }
            Err(e) => return Err(erro_arquivo(e)),
        }
    }
}

#[cfg(test)]
mod testes_exportacao_csv {
    use super::*;

    struct PastaTeste(PathBuf);

    impl PastaTeste {
        fn nova() -> Self {
            let path = env::temp_dir().join(format!("autoos-export-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for PastaTeste {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn nomes_pdf_confinam_unix_e_windows_e_preservam_acentos() {
        for invalido in [
            "", "../fora.pdf", "sub/arquivo.pdf", "/tmp/fora.pdf", "C:fora.pdf",
            r"C:\fora.pdf", r"\\servidor\arquivo.pdf", r"sub\arquivo.pdf",
            "arquivo.pdf:fluxo", "CON.pdf", "nul .pdf", "LPT².pdf", "arquivo.pdf.", "a\nb.pdf",
        ] {
            assert!(nome_pdf(invalido).is_err(), "{invalido:?}");
        }
        assert_eq!(nome_pdf("Orçamento São João").unwrap(), "Orçamento São João.pdf");
        assert_eq!(nome_pdf("Orçamento São João.PDF").unwrap(), "Orçamento São João.PDF");
        assert_eq!(nome_pdf("arquivo.txt").unwrap(), "arquivo.txt.pdf");
    }

    #[test]
    fn exportacao_pdf_preserva_arquivos_alheios_e_atualiza_pdf_do_autoos() {
        let documents = PastaTeste::nova();
        let directory = documents.0.join(AUTOOS_ORDERS_DIR);
        fs::create_dir(&directory).unwrap();
        let nome = "OrdemServico_7_São João.pdf";
        let fixture = b"%PDF-1.3\nxref\nstartxref\n9\n%%EOF";
        let novo = b"%PDF-1.3\n% versao nova\nxref\nstartxref\n22\n%%EOF";
        let path = gravar_pdf(&documents.0, &directory, nome, fixture).unwrap();
        assert_eq!(path, directory.join(nome));
        assert_eq!(gravar_pdf(&documents.0, &directory, nome, novo).unwrap(), path);
        assert!(fs::read(&path).unwrap().starts_with(b"%PDF-1.3\n% vers"));
        fs::write(&path, fixture).unwrap();
        let renomeado = gravar_pdf(&documents.0, &directory, nome, novo).unwrap();
        assert_eq!(renomeado, directory.join("OrdemServico_7_São João (2).pdf"));
        assert_eq!(fs::read(&path).unwrap(), fixture);
    }

    #[cfg(unix)]
    #[test]
    fn exportacao_pdf_recusa_diretorio_e_arquivo_redirecionados() {
        use std::os::unix::fs::symlink;
        let documents = PastaTeste::nova();
        let fora = PastaTeste::nova();
        let directory = documents.0.join(AUTOOS_ORDERS_DIR);
        let externo = fora.0.join("arquivo.pdf");
        fs::write(&externo, b"original").unwrap();
        symlink(&fora.0, &directory).unwrap();
        assert!(gravar_pdf(&documents.0, &directory, "arquivo.pdf", b"novo").is_err());
        fs::remove_file(&directory).unwrap();
        fs::create_dir(&directory).unwrap();
        symlink(&externo, directory.join("arquivo.pdf")).unwrap();
        assert!(pdf_existente(&directory.join("arquivo.pdf")).is_err());
        assert!(gravar_pdf(&documents.0, &directory, "arquivo.pdf", b"novo").is_err());
        assert_eq!(fs::read(&externo).unwrap(), b"original");
    }

    #[test]
    fn exportacoes_repetidas_preservam_os_arquivos_anteriores() {
        let documents = PastaTeste::nova();
        for (nome, bytes) in [
            ("lista.csv", b"primeira".as_slice()),
            ("lista (2).csv", b"segunda".as_slice()),
            ("lista (3).csv", b"terceira".as_slice()),
        ] {
            let path = gravar_exportacao_csv(&documents.0, "lista.csv", bytes).unwrap();
            assert_eq!(path.file_name().unwrap(), nome);
        }
        let exportacoes = documents.0.join("AutoOS/Exportacoes");
        assert_eq!(fs::read(exportacoes.join("lista.csv")).unwrap(), b"primeira");
        assert_eq!(fs::read(exportacoes.join("lista (2).csv")).unwrap(), b"segunda");
        assert_eq!(fs::read(exportacoes.join("lista (3).csv")).unwrap(), b"terceira");
        assert_eq!(fs::read_dir(&exportacoes).unwrap().count(), 3);
    }

    #[test]
    fn falha_de_escrita_nao_deixa_csv_incompleto() {
        let documents = PastaTeste::nova();
        let erro = gravar_exportacao_csv_com(&documents.0, "lista.csv", |file| {
            file.write_all(b"metade")?;
            Err(std::io::Error::other("disco cheio"))
        })
        .unwrap_err();
        assert!(erro.contains("disco cheio"));
        let exportacoes = documents.0.join("AutoOS/Exportacoes");
        assert_eq!(fs::read_dir(&exportacoes).unwrap().count(), 0);

        let path = gravar_exportacao_csv(&documents.0, "lista.csv", b"completa").unwrap();
        assert_eq!(path.file_name().unwrap(), "lista.csv");
        assert_eq!(fs::read(&path).unwrap(), b"completa");
        assert_eq!(fs::read_dir(&exportacoes).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn exportacao_recusa_links_nos_diretorios_e_no_arquivo() {
        use std::os::unix::fs::symlink;

        let documents = PastaTeste::nova();
        let externo = PastaTeste::nova();
        let autoos = documents.0.join("AutoOS");
        let exportacoes = autoos.join("Exportacoes");
        let fora = externo.0.join("lista.csv");
        fs::write(&fora, b"original").unwrap();

        symlink(&externo.0, &autoos).unwrap();
        assert!(gravar_exportacao_csv(&documents.0, "lista.csv", b"nova").is_err());
        assert!(!externo.0.join("Exportacoes").exists());
        fs::remove_file(&autoos).unwrap();
        fs::create_dir(&autoos).unwrap();

        symlink(&externo.0, &exportacoes).unwrap();
        assert!(gravar_exportacao_csv(&documents.0, "lista.csv", b"nova").is_err());
        fs::remove_file(&exportacoes).unwrap();
        fs::create_dir(&exportacoes).unwrap();

        symlink(&fora, exportacoes.join("lista.csv")).unwrap();
        assert!(gravar_exportacao_csv(&documents.0, "lista.csv", b"nova").is_err());
        assert_eq!(fs::read(&fora).unwrap(), b"original");
    }
}

/// Copia um arquivo já gerado pelo app (ex.: PDF do orçamento salvo em
/// `Documents/Orcamentos`) para o diretório temporário do AutoOS, devolvendo
/// o caminho temporário. Esse caminho é o único aceito como anexo pelo
/// comando `enviar_email` (ver `resolve_allowed_attachment_path` em smtp.rs).
#[tauri::command]
#[instrument(skip_all)]
pub async fn copiar_anexo_email_para_temp(
    origem: String,
    filename: String,
) -> Result<String, String> {
    let _actor = require_sensitive_access()?;
    let origem_path = resolve_allowed_app_document_path(&origem)?;

    let safe_filename = sanitize_temp_filename(&filename)?;
    let destino = autoos_temp_dir()?.join(&safe_filename);

    fs::copy(&origem_path, &destino).map_err(|e| {
        error!("Erro ao copiar anexo para diretório temporário: {}", e);
        format!("Erro ao copiar anexo para diretório temporário: {}", e)
    })?;

    let destino_str = destino.to_string_lossy().to_string();
    debug!("Anexo copiado para temporário: {}", destino_str);
    Ok(destino_str)
}

/// Remove um arquivo previamente salvo no diretório temporário do AutoOS.
/// Usado para apagar anexos de email após o envio. Apenas caminhos dentro
/// do diretório temporário do app são aceitos.
#[tauri::command]
#[instrument(skip_all)]
pub async fn remover_anexo_email_temp(path: String) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("Caminho do anexo temporário é obrigatório".to_string());
    }

    let allowed_root = autoos_temp_dir()?;
    let allowed_root = fs::canonicalize(&allowed_root).map_err(|e| {
        error!("Erro ao resolver diretório temporário seguro: {}", e);
        "Diretório temporário seguro indisponível".to_string()
    })?;

    let requested = PathBuf::from(trimmed);
    if !requested.is_absolute() {
        return Err("Caminho do anexo temporário deve ser absoluto".to_string());
    }

    if !requested.exists() {
        debug!("Anexo temporário já foi removido: {}", trimmed);
        return Ok(());
    }

    let canonical = fs::canonicalize(&requested).map_err(|e| {
        error!("Erro ao resolver caminho do anexo temporário: {}", e);
        format!("Erro ao acessar anexo temporário: {}", e)
    })?;

    if !canonical.starts_with(&allowed_root) {
        return Err("Anexo fora do diretório temporário permitido".to_string());
    }

    fs::remove_file(&canonical).map_err(|e| {
        error!("Erro ao remover anexo temporário: {}", e);
        format!("Erro ao remover anexo temporário: {}", e)
    })?;

    debug!("Anexo temporário removido: {}", canonical.display());
    Ok(())
}

fn nome_pdf(nome: &str) -> Result<String, String> {
    let invalido = || "Informe apenas um nome de arquivo PDF válido, sem diretórios.".to_string();
    if nome.is_empty()
        || nome.contains("..")
        || nome.starts_with(' ')
        || nome.ends_with([' ', '.'])
        || nome.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err(invalido());
    }
    let base = nome.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let porta_reservada = base.strip_prefix("COM").or_else(|| base.strip_prefix("LPT"))
        .is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"));
    if base.is_empty() || porta_reservada
        || matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
    {
        return Err(invalido());
    }
    if Path::new(nome).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pdf")) {
        Ok(nome.to_string())
    } else {
        Ok(format!("{nome}.pdf"))
    }
}

fn pasta_pdf_confinada(documents: &Path, directory: &Path) -> Result<PathBuf, String> {
    let erro = |e| format!("Não foi possível acessar a pasta do PDF: {e}");
    recusar_link_exportacao(&fs::symlink_metadata(directory).map_err(erro)?)?;
    let root = fs::canonicalize(documents).map_err(erro)?;
    let parent = fs::canonicalize(directory).map_err(erro)?;
    if parent.parent() != Some(root.as_path()) || !parent.is_dir() {
        return Err("A pasta do PDF está fora da pasta de documentos.".to_string());
    }
    Ok(parent)
}

fn pdf_existente(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            recusar_link_exportacao(&metadata)?;
            Ok(metadata.is_file())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("Erro ao consultar PDF: {e}")),
    }
}

// O comentário fica após a tabela de referências, preservando os offsets e o %%EOF.
const MARCA_EXPORTACAO_PDF: &[u8] = b"% AutoOS export\n";

fn inicio_rodape_pdf(bytes: &[u8]) -> Option<usize> {
    if !bytes.trim_ascii_end().ends_with(b"%%EOF") {
        return None;
    }
    let inicio = bytes.len().saturating_sub(128);
    bytes[inicio..].windows(b"\nstartxref".len()).rposition(|janela| janela == b"\nstartxref")
        .map(|pos| inicio + pos + 1)
}

fn pdf_exportado_pelo_autoos(path: &Path) -> std::io::Result<bool> {
    let mut file = fs::File::open(path)?;
    let tamanho = file.metadata()?.len();
    let mut header = [0; 5];
    if tamanho < header.len() as u64 {
        return Ok(false);
    }
    file.read_exact(&mut header)?;
    if &header != b"%PDF-" {
        return Ok(false);
    }
    file.seek(SeekFrom::Start(tamanho.saturating_sub(128)))?;
    let mut rodape = Vec::new();
    file.take(128).read_to_end(&mut rodape)?;
    Ok(inicio_rodape_pdf(&rodape).is_some_and(|pos| rodape[..pos].ends_with(MARCA_EXPORTACAO_PDF)))
}

fn gravar_pdf(documents: &Path, directory: &Path, nome: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let nome = nome_pdf(nome)?;
    let parent = pasta_pdf_confinada(documents, directory)?;
    let path = parent.join(&nome);
    let erro = |e| format!("Erro ao salvar PDF: {e}");
    let rodape = inicio_rodape_pdf(bytes).filter(|_| bytes.starts_with(b"%PDF-"));
    let substituir = rodape.is_some() && pdf_existente(&path)? && pdf_exportado_pelo_autoos(&path).map_err(erro)?;
    let temp = parent.join(format!(".{}.pdf.tmp", uuid::Uuid::new_v4()));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&temp).map_err(erro)?;
    let gravado = (|| {
        if let Some(pos) = rodape {
            file.write_all(&bytes[..pos])?;
            file.write_all(MARCA_EXPORTACAO_PDF)?;
            file.write_all(&bytes[pos..])?;
        } else {
            file.write_all(bytes)?;
        }
        file.sync_all()
    })();
    drop(file);
    let publicado = gravado.map_err(erro).and_then(|()| {
        if substituir {
            fs::rename(&temp, &path).map_err(erro)?;
            return Ok(path);
        }
        publicar_exportacao(&temp, &parent, &nome, &nome[..nome.len() - 4], "pdf")
    });
    let _ = fs::remove_file(&temp);
    publicado.map(|path| directory.join(path.file_name().expect("PDF publicado com nome de arquivo")))
}

fn caminho_documento_pdf(nome: &str) -> Result<PathBuf, String> {
    let nome = nome_pdf(nome)?;
    let directory = resolve_document_directory(&nome)?;
    pasta_pdf_confinada(&default_documents_directory()?, &directory)?;
    // O Explorer recebe o caminho normal, sem o prefixo de caminho estendido.
    Ok(directory.join(nome))
}

/// Salva PDF da Ordem de Serviço em Documents/Ordens de Servico
/// e tenta abrir o gerenciador de arquivos com o arquivo selecionado.
/// Se `nome_arquivo` for fornecido, usa esse nome em vez de gerar um timestamped.
#[tauri::command]
#[instrument(skip_all, fields(bytes_len = bytes.len()))]
pub async fn salvar_ordem_servico_pdf(bytes: Vec<u8>, empresa_nome: Option<String>, nome_arquivo: Option<String>) -> Result<String, String> {
    debug!("Salvando ordem de serviço ({} bytes)", bytes.len());

    let file_name = if let Some(nome) = nome_arquivo.filter(|n| !n.is_empty()) {
        nome
    } else {
        let empresa = sanitize_filename_component(empresa_nome.as_deref().unwrap_or("Empresa"));
        let empresa = if empresa.is_empty() {
            "Empresa".to_string()
        } else {
            empresa
        };
        let created_at = Utc::now();
        format!(
            "OrdemServico_{}_{}.pdf",
            empresa,
            created_at.format("%Y-%m-%d_%H-%M-%S")
        )
    };

    let file_path = gravar_pdf(&default_documents_directory()?, &default_orders_directory()?, &file_name, &bytes)?;

    if let Err(reveal_error) = reveal_file_in_manager(&file_path) {
        error!("{}", reveal_error);
        return Err(reveal_error);
    }

    let path_str = file_path.to_string_lossy().to_string();
    info!("Ordem de serviço salva com sucesso em {}", path_str);
    Ok(path_str)
}

/// Salva PDF do Orçamento em Documents/Orcamentos
/// e tenta abrir o gerenciador de arquivos com o arquivo selecionado.
/// Se `nome_arquivo` for fornecido, usa esse nome em vez de gerar um timestamped.
#[tauri::command]
#[instrument(skip_all, fields(bytes_len = bytes.len()))]
pub async fn salvar_orcamento_pdf(bytes: Vec<u8>, empresa_nome: Option<String>, nome_arquivo: Option<String>) -> Result<String, String> {
    debug!("Salvando orçamento ({} bytes)", bytes.len());

    let file_name = if let Some(nome) = nome_arquivo.filter(|n| !n.is_empty()) {
        nome
    } else {
        let empresa = sanitize_filename_component(empresa_nome.as_deref().unwrap_or("Cliente"));
        let empresa = if empresa.is_empty() {
            "Cliente".to_string()
        } else {
            empresa
        };
        let created_at = Utc::now();
        format!(
            "Orcamento_{}_{}.pdf",
            empresa,
            created_at.format("%Y-%m-%d_%H-%M-%S")
        )
    };

    let file_path = gravar_pdf(&default_documents_directory()?, &default_quotes_directory()?, &file_name, &bytes)?;

    if let Err(reveal_error) = reveal_file_in_manager(&file_path) {
        error!("{}", reveal_error);
        return Err(reveal_error);
    }

    let path_str = file_path.to_string_lossy().to_string();
    info!("Orçamento salvo com sucesso em {}", path_str);
    Ok(path_str)
}

fn resolve_document_directory(nome_arquivo: &str) -> Result<PathBuf, String> {
    if nome_arquivo.starts_with("Orcamento_") || nome_arquivo.starts_with("orcamento_") {
        default_quotes_directory()
    } else if nome_arquivo.starts_with("OrdemServico_") || nome_arquivo.starts_with("ordemservico_") {
        default_orders_directory()
    } else if nome_arquivo.starts_with("RelatorioStatus_") || nome_arquivo.starts_with("relatoriostatus_") {
        default_status_reports_directory()
    } else {
        default_orders_directory()
    }
}

/// Check if a document exists in the appropriate Documents subdirectory.
#[tauri::command]
pub async fn verificar_documento_existe(nome_arquivo: String) -> Result<bool, String> {
    pdf_existente(&caminho_documento_pdf(&nome_arquivo)?)
}

/// Open an existing document in the file manager.
#[tauri::command]
pub async fn abrir_documento(nome_arquivo: String) -> Result<String, String> {
    let path = caminho_documento_pdf(&nome_arquivo)?;
    if !pdf_existente(&path)? {
        return Err("Documento não encontrado".to_string());
    }
    reveal_file_in_manager(&path).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

/// Abre a página clássica de Impressoras e Faxes do Painel de Controle.
/// Não abre preferências de driver nem altera qualquer configuração da máquina.
#[tauri::command]
pub async fn abrir_painel_impressoras_windows() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        Command::new("control.exe")
            .arg("printers")
            .spawn()
            .map_err(super::operator_errors::mapear_erro_operacional)?;
        return Ok(());
    }

    #[cfg(not(target_os = "windows"))]
    Err("O Painel de Controle de impressoras está disponível somente no Windows.".to_string())
}

#[tauri::command]
pub async fn listar_impressoras_windows() -> Result<Vec<ImpressoraWindows>, String> {
    #[cfg(target_os = "windows")]
    {
        let output = tokio::task::spawn_blocking(|| {
            Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "@((Get-CimInstance -ClassName Win32_Printer | Select-Object @{n='nome';e={$_.Name}}, @{n='padrao';e={$_.Default}}) | ConvertTo-Json -Compress)",
                ])
                .output()
        })
        .await
        .map_err(super::operator_errors::mapear_erro_operacional)?
        .map_err(super::operator_errors::mapear_erro_operacional)?;

        if !output.status.success() {
            return Err(format!(
                "Não foi possível listar as impressoras: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }

        let json = String::from_utf8_lossy(&output.stdout);
        if json.trim().is_empty() {
            return Ok(Vec::new());
        }
        serde_json::from_str(json.trim())
            .map_err(super::operator_errors::mapear_erro_operacional)
    }

    #[cfg(not(target_os = "windows"))]
    Err("A listagem de impressoras está disponível somente no Windows.".to_string())
}

#[tauri::command]
pub async fn imprimir_teste_bmitag(input: TesteImpressaoBmitagInput) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        if input.impressora.trim().is_empty() {
            return Err("Selecione uma impressora antes de enviar o teste.".to_string());
        }
        if input.logo_png.len() < 8 || input.logo_png.len() > 2_000_000 {
            return Err("A logo usada no teste de impressão é inválida.".to_string());
        }

        let image_path = autoos_temp_dir()?.join(format!("teste-bmitag-{}.png", uuid::Uuid::new_v4()));
        fs::write(&image_path, &input.logo_png)
            .map_err(super::operator_errors::mapear_erro_operacional)?;

        let payload = json!({
            "impressora": input.impressora.trim(),
            "imagem": image_path.to_string_lossy(),
            "atendimento": input.atendimento.map(|value| value.to_string()).unwrap_or_else(|| "—".to_string()),
            "equipamento": input.equipamento.trim(),
            "serial": input.serial.trim(),
            "tecnico": input.tecnico.trim(),
        });
        let payload_base64 = base64::engine::general_purpose::STANDARD
            .encode(serde_json::to_vec(&payload).map_err(super::operator_errors::mapear_erro_operacional)?);
        let script = format!(r#"
Add-Type -AssemblyName System.Drawing
$data = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{payload_base64}')) | ConvertFrom-Json
$documento = New-Object System.Drawing.Printing.PrintDocument
$documento.DocumentName = 'Teste BMITAG'
$documento.PrinterSettings.PrinterName = [string]$data.impressora
if (-not $documento.PrinterSettings.IsValid) {{ throw "Impressora não encontrada: $($data.impressora)" }}
$logo = [System.Drawing.Image]::FromFile([string]$data.imagem)
$documento.add_PrintPage({{
  param($sender, $evento)
  $g = $evento.Graphics
  $x = $evento.MarginBounds.Left
  $y = $evento.MarginBounds.Top
  $g.DrawImage($logo, $x, $y, 180, 180)
  $titulo = New-Object System.Drawing.Font('Arial', 18, [System.Drawing.FontStyle]::Bold)
  $texto = New-Object System.Drawing.Font('Arial', 11)
  $g.DrawString('TESTE DE IMPRESSÃO BMITAG', $titulo, [System.Drawing.Brushes]::Black, $x, $y + 200)
  $linhas = @(
    "Atendimento: $($data.atendimento)",
    "Equipamento: $($data.equipamento)",
    "Serial: $($data.serial)",
    "Técnico: $($data.tecnico)",
    "Enviado em: $(Get-Date -Format 'dd/MM/yyyy HH:mm')"
  )
  $linhaY = $y + 240
  foreach ($linha in $linhas) {{ $g.DrawString($linha, $texto, [System.Drawing.Brushes]::Black, $x, $linhaY); $linhaY += 24 }}
  $g.DrawLine([System.Drawing.Pens]::Black, $x, $linhaY + 12, $x + 500, $linhaY + 12)
  $g.DrawString('Confirme visualmente o resultado no AutoOS.', $texto, [System.Drawing.Brushes]::Black, $x, $linhaY + 28)
  $titulo.Dispose(); $texto.Dispose()
}})
$documento.Print()
$logo.Dispose()
"#);
        let encoded_command = base64::engine::general_purpose::STANDARD.encode(
            script
                .encode_utf16()
                .flat_map(|unit| unit.to_le_bytes())
                .collect::<Vec<u8>>(),
        );
        let output = tokio::task::spawn_blocking(move || {
            Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded_command])
                .output()
        })
        .await
        .map_err(super::operator_errors::mapear_erro_operacional)?
        .map_err(super::operator_errors::mapear_erro_operacional);
        let _ = fs::remove_file(&image_path);
        let output = output?;
        if !output.status.success() {
            return Err(format!(
                "Não foi possível enviar o teste à fila: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (
            input.impressora,
            input.logo_png,
            input.atendimento,
            input.equipamento,
            input.serial,
            input.tecnico,
        );
        Err("O teste BMITAG está disponível somente no Windows.".to_string())
    }
}

#[tauri::command]
pub async fn abrir_url(url: String) -> Result<(), String> {
    let url_trimmed = url.trim().to_string();
    // `mailto:` abre o cliente de e-mail padrão (contato direto com o cliente no orçamento).
    let esquema_permitido = url_trimmed.starts_with("http://")
        || url_trimmed.starts_with("https://")
        || url_trimmed.starts_with("mailto:");
    if url_trimmed.is_empty() || !esquema_permitido {
        return Err("URL inválida".to_string());
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(&url_trimmed)
            .spawn()
            .map_err(|e| format!("Erro ao abrir navegador: {}", e))?;
    }
    #[cfg(target_os = "windows")]
    {
        // Sem `cmd /c start`: o cmd interpreta `&`, `%` e `^` da URL (ex.: mensagem do wa.me).
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", &url_trimmed])
            .spawn()
            .map_err(super::operator_errors::mapear_erro_operacional)?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&url_trimmed)
            .spawn()
            .map_err(super::operator_errors::mapear_erro_operacional)?;
    }
    Ok(())
}

/// Salva imagem de equipamento em Documents/Imagens Equipamentos
/// e tenta abrir o gerenciador de arquivos com o arquivo selecionado.
/// Aceita storage_path como data URL (base64) ou caminho de arquivo.
#[tauri::command]
#[instrument(skip_all)]
pub async fn salvar_imagem_equipamento(
    storage_path: String,
    file_name: Option<String>,
    mime_type: Option<String>,
) -> Result<String, String> {
    let bytes = if storage_path.starts_with("data:") {
        let base64_part = storage_path.split(',').last()
            .ok_or("Data URL inválido: sem conteúdo base64")?;
        base64::engine::general_purpose::STANDARD.decode(base64_part)
            .map_err(|e| format!("Erro ao decodificar base64: {}", e))?
    } else {
        return Err("Formato de storage_path não suportado para exportação".to_string());
    };

    debug!("Salvando imagem de equipamento ({} bytes)", bytes.len());

    let base_name = sanitize_filename_component(file_name.as_deref().unwrap_or("imagem_equipamento"));
    let base_name = if base_name.is_empty() {
        "imagem_equipamento".to_string()
    } else {
        base_name
    };
    let extension = match mime_type.as_deref().unwrap_or("image/jpeg") {
        "image/png" => "png",
        "image/webp" => "webp",
        _ => "jpg",
    };

    let created_at = Utc::now();
    let file_name = format!(
        "{}_{}.{}",
        base_name,
        created_at.format("%Y-%m-%d_%H-%M-%S"),
        extension
    );

    let file_path = default_equipment_images_directory()?.join(file_name);
    fs::write(&file_path, &bytes).map_err(|e| {
        error!("Erro ao salvar imagem do equipamento: {}", e);
        format!("Erro ao salvar imagem do equipamento: {}", e)
    })?;

    if let Err(reveal_error) = reveal_file_in_manager(&file_path) {
        error!("{}", reveal_error);
        return Err(reveal_error);
    }

    let path_str = file_path.to_string_lossy().to_string();
    info!("Imagem de equipamento salva com sucesso em {}", path_str);
    Ok(path_str)
}

/// Salva PDF de relatório de status em Documents/Relatorios de Status
/// e tenta abrir o gerenciador de arquivos com o arquivo selecionado.
#[tauri::command]
#[instrument(skip_all, fields(bytes_len = bytes.len()))]
pub async fn salvar_relatorio_status_pdf(bytes: Vec<u8>, empresa_nome: Option<String>) -> Result<String, String> {
    debug!("Salvando relatório de status ({} bytes)", bytes.len());

    let empresa = sanitize_filename_component(empresa_nome.as_deref().unwrap_or("Cliente"));
    let empresa = if empresa.is_empty() {
        "Cliente".to_string()
    } else {
        empresa
    };

    let created_at = Utc::now();
    let file_name = format!(
        "RelatorioStatus_{}_{}.pdf",
        empresa,
        created_at.format("%Y-%m-%d_%H-%M-%S")
    );

    let file_path = gravar_pdf(&default_documents_directory()?, &default_status_reports_directory()?, &file_name, &bytes)?;

    if let Err(reveal_error) = reveal_file_in_manager(&file_path) {
        error!("{}", reveal_error);
        return Err(reveal_error);
    }

    let path_str = file_path.to_string_lossy().to_string();
    info!("Relatório de status salvo com sucesso em {}", path_str);
    Ok(path_str)
}

const ERRO_ADMIN_PLATAFORMA: &str =
    "Backup e restauração completos do banco compartilhado exigem o administrador da plataforma.";
const ERRO_ESCOPO_BACKUP: &str =
    "Não foi possível confirmar o escopo do banco para backup e restauração.";

async fn consultar_autorizacao_backup(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    profile_id: i32,
    empresa_id: i32,
) -> Result<bool, String> {
    use sqlx::Acquire;

    // O savepoint permite consultar a concessão mesmo se a contagem falhar.
    let mut contagem = tx.begin().await.map_err(|_| ERRO_ESCOPO_BACKUP)?;
    let empresas = match sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM empresas")
        .fetch_one(&mut *contagem)
        .await
    {
        Ok(total) => {
            contagem.commit().await.map_err(|_| ERRO_ESCOPO_BACKUP)?;
            Some(total)
        }
        Err(_) => {
            contagem.rollback().await.map_err(|_| ERRO_ESCOPO_BACKUP)?;
            None
        }
    };
    let administrador_da_empresa: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM security_profiles p
            JOIN empresas e ON e.id = p.empresa_id
            WHERE p.id = $1 AND p.ativo AND p.role = 'ADMIN'
              AND e.id = $2 AND LOWER(e.status) = 'ativo'
        )",
    )
    .bind(profile_id)
    .bind(empresa_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| ERRO_ESCOPO_BACKUP)?;

    if !administrador_da_empresa {
        return Err("Backup e restauração completos exigem um perfil Administrador ativo da empresa da sessão.".into());
    }
    if empresas == Some(1) {
        return Ok(false);
    }

    let concedido = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (
            SELECT 1 FROM autoos_privado.administradores_plataforma a
            JOIN security_profiles p ON p.id = a.profile_id
            WHERE a.profile_id = $1 AND a.empresa_id = $2 AND p.pin_required
        )",
    )
    .bind(profile_id)
    .bind(empresa_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|erro| {
        if erro.as_database_error().and_then(|e| e.code()).as_deref() == Some("42P01") {
            format!("{ERRO_ADMIN_PLATAFORMA} A autorização da plataforma ainda não foi instalada.")
        } else {
            format!("{ERRO_ADMIN_PLATAFORMA} Não foi possível verificar a concessão.")
        }
    })?;
    if !concedido {
        return Err(ERRO_ADMIN_PLATAFORMA.into());
    }
    Ok(true)
}

/// Compara o destino do pool com o da URL entregue ao pg_dump/pg_restore:
/// host (sem diferenciar maiúsculas nem ponto final), porta, banco e usuário.
/// Conexão por socket Unix nunca confere (fail-closed).
fn destino_confere(
    url: &sqlx::postgres::PgConnectOptions,
    pool: &sqlx::postgres::PgConnectOptions,
) -> bool {
    fn host(valor: &str) -> String {
        valor.trim_end_matches('.').to_ascii_lowercase()
    }
    fn banco(opcoes: &sqlx::postgres::PgConnectOptions) -> &str {
        opcoes.get_database().unwrap_or_else(|| opcoes.get_username())
    }
    url.get_socket().is_none()
        && pool.get_socket().is_none()
        && !url.get_host().is_empty()
        && host(url.get_host()) == host(pool.get_host())
        && url.get_port() == pool.get_port()
        && banco(url) == banco(pool)
        && url.get_username() == pool.get_username()
}

async fn autorizar_backup_integral(actor: &SecurityProfileSummary) -> Result<(String, bool), String> {
    use sqlx::postgres::PgConnectOptions;
    use std::str::FromStr;

    if actor.role != "ADMIN" {
        return Err("Backup e restauração completos exigem um perfil Administrador.".into());
    }
    let pool = get_pool().await?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let database_url = current_database_url()?;
    // O pool precisa falar com o mesmo destino entregue ao pg_dump/pg_restore.
    let opcoes_url = PgConnectOptions::from_str(&database_url).map_err(|_| ERRO_ESCOPO_BACKUP)?;
    if !destino_confere(&opcoes_url, &pool.connect_options()) {
        return Err(ERRO_ESCOPO_BACKUP.into());
    }
    let exige_pin = tokio::time::timeout(Duration::from_secs(6), async {
        // A transação nunca é confirmada: termina sempre em rollback (ou drop),
        // então os SET LOCAL não chegam à conexão devolvida ao pool.
        let mut tx = pool.begin().await.map_err(|_| ERRO_ESCOPO_BACKUP)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx).await.map_err(|_| ERRO_ESCOPO_BACKUP)?;
        // Uma política que oculte outras empresas deve causar erro, nunca liberar a operação.
        sqlx::raw_sql("SET LOCAL row_security = off; SET LOCAL search_path = pg_catalog, public, pg_temp")
            .execute(&mut *tx).await.map_err(|_| ERRO_ESCOPO_BACKUP)?;
        let exige_pin = consultar_autorizacao_backup(&mut tx, actor.id, empresa_id).await?;
        tx.rollback().await.map_err(|_| ERRO_ESCOPO_BACKUP)?;
        Ok::<_, String>(exige_pin)
    })
    .await
    .map_err(|_| "Tempo esgotado ao confirmar o escopo do banco para backup e restauração.".to_string())??;
    conferir_sessao_backup(actor)?;
    Ok((database_url, exige_pin))
}

fn conferir_sessao_backup(actor: &SecurityProfileSummary) -> Result<(), String> {
    if require_permission(PERMISSION_MANAGE_PROFILES)?.id != actor.id {
        return Err("O perfil ativo mudou. Inicie a operação novamente.".into());
    }
    Ok(())
}

fn pin_para_backup(exige_pin: bool, admin_pin: Option<&str>) -> Result<Option<&str>, String> {
    if !exige_pin {
        return Ok(None);
    }
    admin_pin.filter(|pin| !pin.trim().is_empty()).map(Some)
        .ok_or_else(|| "Confirme o PIN do administrador para continuar.".into())
}

async fn autorizar_operacao_backup(
    evento: &str,
    admin_pin: Option<&str>,
    confirmacao_restore: Option<&str>,
) -> Result<(SecurityProfileSummary, String), String> {
    let sessao = require_permission(PERMISSION_MANAGE_PROFILES);
    let resultado = async {
        let actor = sessao.as_ref().map_err(Clone::clone)?;
        let (database_url, exige_pin) = autorizar_backup_integral(actor).await?;
        if confirmacao_restore.is_some_and(|texto| !texto.trim().eq_ignore_ascii_case("RESTAURAR")) {
            return Err("Digite RESTAURAR para confirmar a substituição da base atual.".into());
        }
        if let Some(pin) = pin_para_backup(exige_pin || confirmacao_restore.is_some(), admin_pin)? {
            confirm_authenticated_profile_pin(actor, pin).await?;
        }
        conferir_sessao_backup(actor)?;
        Ok((actor.clone(), database_url))
    }
    .await;
    record_security_event(
        evento,
        sessao.as_ref().ok(),
        if resultado.is_ok() { "Operação autorizada" } else { "Operação negada" },
        resultado.is_ok(),
    ).await;
    if let Ok((actor, _)) = &resultado {
        if let Err(erro) = conferir_sessao_backup(actor) {
            record_security_event(evento, Some(actor), "Sessão mudou antes da execução", false).await;
            return Err(erro);
        }
    }
    resultado
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn obter_status_ferramentas_backup_postgres() -> Result<PostgresBackupToolsStatus, String> {
    let actor = require_permission(PERMISSION_MANAGE_PROFILES)?;
    let (_, exige_pin) = autorizar_backup_integral(&actor).await?;
    build_backup_tools_status(exige_pin).await
}

async fn build_backup_tools_status(exige_pin: bool) -> Result<PostgresBackupToolsStatus, String> {
    let database_url = current_database_url()?;
    let parsed = parse_database_url(&database_url)?;
    let backup_directory = default_backup_directory()?;

    Ok(PostgresBackupToolsStatus {
        database_name: parsed.database_name,
        host: parsed.host,
        port: parsed.port,
        backup_directory: backup_directory.to_string_lossy().to_string(),
        exige_pin,
        pg_dump_available: command_available("pg_dump"),
        pg_restore_available: command_available("pg_restore"),
        psql_available: command_available("psql"),
    })
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn gerar_backup_postgres(admin_pin: Option<String>) -> Result<PostgresBackupResult, String> {
    let (actor, database_url) = autorizar_operacao_backup(
        "BACKUP_GENERATE_ATTEMPT", admin_pin.as_deref(), None,
    ).await?;
    let parsed = parse_database_url(&database_url)?;
    let backup_directory = default_backup_directory()?;

    if !command_available("pg_dump") {
        let details = "pg_dump não encontrado no PATH do sistema";
        record_security_event("BACKUP_GENERATE_FAILED", Some(&actor), details, false).await;
        return Err("O utilitário pg_dump não foi encontrado. Instale o PostgreSQL ou adicione a pasta bin ao PATH desta máquina.".to_string());
    }

    let created_at = Utc::now();
    let file_name = format!(
        "autoos-{}-{}.dump",
        sanitize_backup_component(&parsed.database_name),
        created_at.format("%Y%m%d-%H%M%S")
    );
    let file_path = backup_directory.join(&file_name);

    let status = Command::new("pg_dump")
        .arg("--format=custom")
        .arg("--exclude-table-data=autoos_privado.administradores_plataforma")
        .arg("--no-owner")
        .arg("--no-privileges")
        .arg("--file")
        .arg(&file_path)
        .arg("--dbname")
        .arg(&database_url)
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("Falha ao iniciar pg_dump: {}", e))?;

    if !status.status.success() {
        let details = format!("pg_dump falhou com status {}", status.status);
        record_security_event("BACKUP_GENERATE_FAILED", Some(&actor), details.clone(), false).await;
        return Err(format!("Falha ao gerar backup PostgreSQL. {details}."));
    }

    let details = format!("Backup PostgreSQL gerado em {}", file_path.to_string_lossy());
    record_security_event("BACKUP_GENERATED", Some(&actor), details, true).await;

    Ok(PostgresBackupResult {
        file_name,
        file_path: file_path.to_string_lossy().to_string(),
        created_at: created_at.to_rfc3339(),
    })
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn restaurar_backup_postgres(file_path: String, confirmacao: String, admin_pin: String) -> Result<PostgresRestoreResult, String> {
    let (actor, database_url) = autorizar_operacao_backup(
        "BACKUP_RESTORE_ATTEMPT", Some(&admin_pin), Some(&confirmacao),
    ).await?;
    parse_database_url(&database_url)?;
    let restore_path = normalize_restore_file_path(&file_path)?;
    ensure_restore_path_in_backup_directory(&restore_path)?;
    let restore_tool = detect_restore_tool(&restore_path)?;

    if !command_available(restore_tool) {
        let details = format!("{} não encontrado no PATH durante restore", restore_tool);
        record_security_event("BACKUP_RESTORE_FAILED", Some(&actor), details, false).await;
        return Err(format!(
            "O utilitário {} não foi encontrado. Instale o PostgreSQL ou ajuste o PATH desta máquina.",
            restore_tool
        ));
    }

    let status = if restore_tool == "pg_restore" {
        Command::new("pg_restore")
            .arg("--single-transaction")
            .arg("--clean")
            .arg("--if-exists")
            .arg("--no-owner")
            .arg("--no-privileges")
            .arg("--exit-on-error")
            .arg("--dbname")
            .arg(&database_url)
            .arg(&restore_path)
            .stderr(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("Falha ao iniciar pg_restore: {}", e))?
    } else {
        Command::new("psql")
            .arg("--no-psqlrc")
            .arg("--single-transaction")
            .arg("--set")
            .arg("ON_ERROR_STOP=1")
            .arg("--dbname")
            .arg(&database_url)
            .arg("--file")
            .arg(&restore_path)
            .stderr(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("Falha ao iniciar psql: {}", e))?
    };

    if !status.status.success() {
        let details = format!("{} falhou com status {}", restore_tool, status.status);
        record_security_event("BACKUP_RESTORE_FAILED", Some(&actor), details.clone(), false).await;
        return Err(format!("Falha ao restaurar backup PostgreSQL. {details}."));
    }

    if let Err(error_value) = validate_connected_migration_history().await {
        let details = "Restore concluído, mas o schema restaurado é incompatível.";
        record_security_event("BACKUP_RESTORE_FAILED", Some(&actor), details, false).await;
        return Err(format!(
            "Restore concluído, mas o schema restaurado é incompatível: {}",
            error_value
        ));
    }

    let restored_at = Utc::now().to_rfc3339();
    let details = format!(
        "Restore PostgreSQL executado via {} a partir de {}",
        restore_tool,
        restore_path.to_string_lossy()
    );
    record_security_event("BACKUP_RESTORED", Some(&actor), details, true).await;

    Ok(PostgresRestoreResult {
        file_path: restore_path.to_string_lossy().to_string(),
        restored_with: restore_tool.to_string(),
        restored_at,
    })
}

/// Retorna o estado atual do schema do banco e das migrações conhecidas pelo app.
#[tauri::command]
#[instrument(skip_all)]
pub async fn obter_status_schema_banco() -> Result<DatabaseSchemaStatus, String> {
    let _actor = require_permission(PERMISSION_MANAGE_PROFILES)?;
    let pool = get_pool().await.map_err(|e| {
        error!("Erro ao obter pool para status do schema: {}", e);
        e
    })?;

    let identity = sqlx::query_as::<_, DatabaseIdentityRow>(
        "SELECT current_database() AS database_name, current_schema() AS schema_name"
    )
    .fetch_one(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao consultar identidade do banco: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    let applied_rows = sqlx::query_as::<_, AppliedMigrationRow>(
        "SELECT version, description, installed_on::TEXT AS installed_on, success
         FROM _sqlx_migrations
         ORDER BY version ASC"
    )
    .fetch_all(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao consultar migrações aplicadas: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    let mut applied_by_version = BTreeMap::new();
    for migration in applied_rows {
        applied_by_version.insert(migration.version, migration);
    }

    let known = known_migrations();
    let mut migrations = Vec::new();
    for migration in &known {
        if let Some(applied) = applied_by_version.remove(&migration.version) {
            migrations.push(DatabaseMigrationStatus {
                version: migration.version,
                description: migration.description.clone(),
                installed_on: applied.installed_on,
                success: applied.success,
                applied: true,
            });
        } else {
            migrations.push(DatabaseMigrationStatus {
                version: migration.version,
                description: migration.description.clone(),
                installed_on: None,
                success: false,
                applied: false,
            });
        }
    }

    for (_, applied) in applied_by_version {
        migrations.push(DatabaseMigrationStatus {
            version: applied.version,
            description: applied.description,
            installed_on: applied.installed_on,
            success: applied.success,
            applied: true,
        });
    }

    migrations.sort_by_key(|migration| migration.version);

    let latest_known_version = known.iter().map(|migration| migration.version).max();
    let latest_applied_version = migrations
        .iter()
        .filter(|migration| migration.applied && migration.success)
        .map(|migration| migration.version)
        .max();
    let applied_count = migrations.iter().filter(|migration| migration.applied && migration.success).count();
    let known_count = known.len();
    let pending_count = migrations.iter().filter(|migration| !migration.applied).count();

    Ok(DatabaseSchemaStatus {
        database_name: identity.database_name,
        schema_name: identity.schema_name,
        latest_known_version,
        latest_applied_version,
        applied_count,
        known_count,
        pending_count,
        migrations,
    })
}

pub(crate) async fn collect_local_support_status() -> Result<LocalSupportStatus, String> {
    let config = load_tauri_config_snapshot()?;
    let housekeeping = run_local_housekeeping()?;
    let log_directory = autoos_logs_dir()?;
    let support_directory = autoos_support_dir()?;
    let temp_directory = autoos_temp_dir()?;
    let backup_directory = default_backup_directory()?;
    let capability_permissions = load_capability_permissions()?;
    let capability_review = if capability_permissions.len() == 1 && capability_permissions[0] == "core:default" {
        "Capability principal reduzida ao baseline `core:default`; nenhuma permissão extra de shell permanece ativa.".to_string()
    } else {
        format!("Capability principal expõe permissões adicionais: {}", capability_permissions.join(", "))
    };

    let schema_snapshot = obter_status_schema_banco().await;
    let schema_error = schema_snapshot.as_ref().err().cloned();
    let schema_status = schema_snapshot.ok();

    let backup_snapshot = build_backup_tools_status(false).await;
    let backup_tools_error = backup_snapshot.as_ref().err().cloned();
    let backup_tools_status = backup_snapshot.ok();

    Ok(LocalSupportStatus {
        product_name: config.product_name.clone(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        app_identifier: config.identifier.clone(),
        target_os: env::consts::OS.to_string(),
        build_profile: if cfg!(debug_assertions) { "debug" } else { "release" }.to_string(),
        log_directory: log_directory.to_string_lossy().to_string(),
        support_directory: support_directory.to_string_lossy().to_string(),
        temp_directory: temp_directory.to_string_lossy().to_string(),
        backup_directory: backup_directory.to_string_lossy().to_string(),
        capability_permissions,
        capability_review,
        recent_log_files: list_recent_files(&log_directory, 5)?,
        recent_support_files: list_recent_files(&support_directory, 5)?,
        recent_temp_files: list_recent_files(&temp_directory, 5)?,
        schema_status,
        schema_error,
        backup_tools_status,
        backup_tools_error,
        windows_bundle: build_windows_bundle_readiness(&config),
        housekeeping,
    })
}

pub(crate) async fn export_local_support_bundle() -> Result<LocalSupportBundleResult, String> {
    let support_status = collect_local_support_status().await?;
    let support_directory = autoos_support_dir()?;
    let created_at = Utc::now();
    let file_name = format!("autoos-support-{}.json", created_at.format("%Y%m%d-%H%M%S"));
    let file_path = support_directory.join(&file_name);
    let payload = serde_json::to_vec_pretty(&support_status)
        .map_err(|e| format!("Falha ao serializar o pacote de suporte local: {}", e))?;

    fs::write(&file_path, payload).map_err(|e| {
        error!("Erro ao salvar pacote de suporte local: {}", e);
        format!("Erro ao salvar pacote de suporte local: {}", e)
    })?;

    Ok(LocalSupportBundleResult {
        file_name,
        file_path: file_path.to_string_lossy().to_string(),
        created_at: created_at.to_rfc3339(),
    })
}

pub(crate) const DATABASE_CONFIG_FILE: &str = "database-config.json";

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct DatabaseConnectionConfig {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub connection_url: Option<String>,
}

impl DatabaseConnectionConfig {
    pub fn to_database_url(&self) -> Result<String, String> {
        if let Some(connection_url) = self
            .connection_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            let parsed = Url::parse(connection_url)
                .map_err(|_| "URL de conexão PostgreSQL inválida".to_string())?;
            if !matches!(parsed.scheme(), "postgres" | "postgresql") {
                return Err("URL deve usar postgres:// ou postgresql://".to_string());
            }
            return Ok(parsed.to_string());
        }

        let mut url = Url::parse("postgresql://localhost/postgres")
            .map_err(|e| format!("Falha ao preparar URL PostgreSQL: {}", e))?;
        url.set_username(&self.username)
            .map_err(|_| "Usuário PostgreSQL inválido".to_string())?;
        url.set_password(Some(&self.password))
            .map_err(|_| "Senha PostgreSQL inválida".to_string())?;
        url.set_host(Some(&self.host))
            .map_err(|_| "Host PostgreSQL inválido".to_string())?;
        url.set_port(Some(self.port))
            .map_err(|_| "Porta PostgreSQL inválida".to_string())?;
        // Versões antigas salvaram `postgres?sslmode=require` inteiro no campo
        // `database`. Se esse valor for usado como path, `url` escapa o `?` e o
        // PostgreSQL procura literalmente um database com esse nome (erro 3D000).
        let raw_database = self.database.trim().trim_start_matches('/');
        let (database, legacy_query) = raw_database
            .split_once('?')
            .map_or((raw_database, None), |(database, query)| {
                (database, (!query.is_empty()).then_some(query))
            });
        if database.is_empty() || database.contains('/') {
            return Err("Nome do banco de dados PostgreSQL inválido".to_string());
        }
        url.set_path(&format!("/{database}"));
        if let Some(query) = legacy_query {
            url.set_query(Some(query));
        }
        Ok(url.to_string())
    }
}

#[cfg(test)]
mod database_connection_config_tests {
    use super::DatabaseConnectionConfig;

    #[test]
    fn converts_legacy_database_query_without_encoding_it_as_database_name() {
        let config = DatabaseConnectionConfig {
            host: "db.example.supabase.co".to_string(),
            port: 5432,
            database: "postgres?sslmode=require".to_string(),
            username: "postgres".to_string(),
            password: "secret".to_string(),
            connection_url: None,
        };

        let url = config.to_database_url().expect("legacy config should work");

        assert!(url.contains("/postgres?sslmode=require"));
        assert!(!url.contains("postgres%3Fsslmode"));
    }
}

pub(crate) fn database_config_path() -> Result<PathBuf, String> {
    let dir = local_app_data_dir()?;
    Ok(dir.join(DATABASE_CONFIG_FILE))
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn carregar_config_banco() -> Result<Option<DatabaseConnectionConfig>, String> {
    let path = database_config_path()?;
    if !path.is_file() {
        return Ok(None);
    }
    let contents = fs::read_to_string(&path).map_err(|e| {
        error!("Erro ao ler configuração de banco: {}", e);
        format!("Erro ao ler configuração de banco: {}", e)
    })?;
    let config: DatabaseConnectionConfig = serde_json::from_str(&contents).map_err(|e| {
        error!("Erro ao parsear configuração de banco: {}", e);
        format!("Erro ao parsear configuração de banco: {}", e)
    })?;
    Ok(Some(config))
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn salvar_config_banco(config: DatabaseConnectionConfig) -> Result<(), String> {
    let path = database_config_path()?;
    let payload = serde_json::to_vec_pretty(&config)
        .map_err(|e| format!("Falha ao serializar configuração de banco: {}", e))?;
    fs::write(&path, payload).map_err(|e| {
        error!("Erro ao salvar configuração de banco: {}", e);
        format!("Erro ao salvar configuração de banco: {}", e)
    })?;
    info!("Configuração de banco salva em: {}", path.display());
    Ok(())
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn verificar_status_banco() -> Result<bool, String> {
    Ok(crate::db::is_database_initialized())
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn obter_erro_inicializacao_banco() -> Result<Option<crate::db::DatabaseInitError>, String> {
    Ok(crate::db::database_init_error())
}

/// Checagem rápida com o app aberto (`SELECT 1`). `None` quando o banco respondeu.
#[tauri::command]
#[instrument(skip_all)]
pub async fn verificar_saude_banco() -> Result<Option<crate::db::DatabaseInitError>, String> {
    Ok(crate::db::check_database_health().await)
}

/// Tenta de novo a conexão com a configuração já resolvida (env, build ou
/// arquivo salvo), sem pedir URL. Devolve `None` quando conectou.
#[tauri::command]
#[instrument(skip_all)]
pub async fn tentar_reconectar_banco() -> Result<Option<crate::db::DatabaseInitError>, String> {
    match crate::db::init_database().await {
        Ok(_) => {
            info!("Reconexão com o banco concluída");
            Ok(None)
        }
        Err(error) => {
            warn!("Reconexão com o banco falhou: {}", crate::db::database_error_message(&error));
            Ok(crate::db::database_init_error())
        }
    }
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn reiniciar_banco_com_config(config: DatabaseConnectionConfig) -> Result<bool, String> {
    let database_url = config.to_database_url()?;
    crate::db::init_database_with_url(&database_url)
        .await
        .map_err(|error| crate::db::database_error_message(&error))?;
    salvar_config_banco(config).await?;
    Ok(true)
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn testar_config_banco(config: DatabaseConnectionConfig) -> Result<bool, String> {
    use sqlx::postgres::PgPoolOptions;
    use std::time::Duration;
    let database_url = config.to_database_url()?;
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(6))
        .connect(&database_url)
        .await
        .map_err(|error| crate::db::database_error_message(&error))?;
    let result = sqlx::query("SELECT 1").fetch_one(&pool).await;
    // Sempre fecha o pool auxiliar, inclusive em erro, para liberar a vaga no pooler.
    pool.close().await;
    result.map_err(|error| crate::db::database_error_message(&error))?;
    Ok(true)
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn obter_config_banco_atual() -> Result<DatabaseConnectionConfig, String> {
    let path = database_config_path()?;
    if path.is_file() {
        let contents = fs::read_to_string(&path).map_err(|e| {
            error!("Erro ao ler configuração de banco: {}", e);
            format!("Erro ao ler configuração de banco: {}", e)
        })?;
        let mut config: DatabaseConnectionConfig = serde_json::from_str(&contents).map_err(|e| {
            error!("Erro ao parsear configuração de banco: {}", e);
            format!("Erro ao parsear configuração de banco: {}", e)
        })?;
        config.password = String::new();
        config.connection_url = None;
        return Ok(config);
    }

    let database_url = env::var("DATABASE_URL").map_err(|_| {
        "Não foi possível determinar a configuração do banco de dados".to_string()
    })?;

    let parsed = Url::parse(&database_url).map_err(|e| {
        format!("DATABASE_URL inválida: {}", e)
    })?;

    let scheme = parsed.scheme();
    if scheme != "postgres" && scheme != "postgresql" {
        return Err("DATABASE_URL deve usar o esquema postgres:// ou postgresql://".to_string());
    }

    let host = parsed.host_str()
        .ok_or_else(|| "DATABASE_URL sem host".to_string())?
        .to_string();

    let port = parsed.port().unwrap_or(5432);

    let database = parsed.path()
        .trim_start_matches('/')
        .to_string();

    if database.is_empty() {
        return Err("DATABASE_URL sem nome do banco de dados".to_string());
    }

    let username = parsed.username()
        .to_string();

    if username.is_empty() {
        return Err("DATABASE_URL sem usuário".to_string());
    }

    Ok(DatabaseConnectionConfig {
        host,
        port,
        database,
        username,
        password: String::new(),
        connection_url: None,
    })
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn obter_diagnostico_suporte_local() -> Result<LocalSupportStatus, String> {
    require_permission(PERMISSION_MANAGE_PROFILES)?;
    collect_local_support_status().await
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn exportar_pacote_suporte_local() -> Result<LocalSupportBundleResult, String> {
    let actor = require_permission(PERMISSION_MANAGE_PROFILES)?;
    let result = export_local_support_bundle().await?;
    record_security_event(
        "SUPPORT_BUNDLE_EXPORTED",
        Some(&actor),
        format!("arquivo={}", result.file_path),
        true,
    )
    .await;
    Ok(result)
}

#[cfg(test)]
mod testes_autorizacao_backup {
    use super::{consultar_autorizacao_backup, destino_confere, pin_para_backup, ERRO_ADMIN_PLATAFORMA};
    use sqlx::postgres::PgConnectOptions;
    use sqlx::{Acquire, Connection, PgConnection};
    use std::str::FromStr;

    fn opcoes(url: &str) -> PgConnectOptions {
        PgConnectOptions::from_str(url).unwrap()
    }

    #[test]
    fn destino_do_pool_precisa_ser_o_da_url() {
        let base = opcoes("postgres://u@db.exemplo.com:5432/app");
        assert!(destino_confere(&base, &opcoes("postgres://u@db.exemplo.com:5432/app")));
        assert!(!destino_confere(&base, &opcoes("postgres://u@outro.exemplo.com:5432/app")));
        assert!(!destino_confere(&base, &opcoes("postgres://u@db.exemplo.com:6543/app")));
        assert!(!destino_confere(&base, &opcoes("postgres://u@db.exemplo.com:5432/outro")));
        assert!(!destino_confere(&base, &opcoes("postgres://v@db.exemplo.com:5432/app")));
        assert!(destino_confere(&base, &opcoes("postgres://u@DB.Exemplo.COM./app")));
        assert!(destino_confere(&base, &opcoes("postgres://u@db.exemplo.com/app")));
        assert!(!destino_confere(&base, &opcoes("postgres://u@db.exemplo.com/app?host=/tmp")));
    }

    #[test]
    fn backup_compartilhado_rejeita_pin_ausente() {
        assert!(pin_para_backup(true, None).is_err());
        assert!(pin_para_backup(true, Some(" ")).is_err());
        assert_eq!(pin_para_backup(false, None), Ok(None));
    }

    #[test]
    fn nenhum_comando_escreve_na_lista_de_administradores() {
        fn verificar(diretorio: &std::path::Path) {
            for entrada in std::fs::read_dir(diretorio).unwrap() {
                let caminho = entrada.unwrap().path();
                if caminho.is_dir() {
                    verificar(&caminho);
                } else if caminho.extension().is_some_and(|ext| ext == "rs") {
                    let fonte = std::fs::read_to_string(&caminho).unwrap();
                    // O SQL de preparação do teste abaixo não é código do aplicativo.
                    let codigo = fonte.split("#[cfg(test)]\nmod testes_autorizacao_backup").next().unwrap();
                    let sql = codigo.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
                    for acao in ["insert into", "update", "delete from", "truncate", "merge into"] {
                        for esquema in ["", "public.", "autoos_privado."] {
                            assert!(
                                !sql.contains(&format!("{acao} {esquema}administradores_plataforma")),
                                "Operação de escrita em {}",
                                caminho.display(),
                            );
                        }
                    }
                }
            }
        }
        verificar(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
    }

    #[tokio::test]
    async fn escopo_e_concessao_do_backup_integral() {
        let Ok(url) = std::env::var("AUTOOS_FINANCAS_TEST_DATABASE_URL") else { return; };
        assert!(url == "postgres://postgres@127.0.0.1:5470/qa_fixo", "Banco de teste não autorizado");
        let mut connection = PgConnection::connect(&url).await.expect("Conexão local de QA");
        let mut tx = Connection::begin(&mut connection).await.unwrap();
        sqlx::raw_sql(
            "CREATE SCHEMA qa_autorizacao_backup_integral;
             SET LOCAL search_path = pg_catalog, qa_autorizacao_backup_integral, pg_temp;
             SET LOCAL row_security = off;
             CREATE TABLE qa_autorizacao_backup_integral.empresas (id integer PRIMARY KEY, status text);
             CREATE TABLE qa_autorizacao_backup_integral.security_profiles (
                id integer PRIMARY KEY, empresa_id integer, role text, ativo boolean, pin_required boolean
             );
             CREATE TABLE qa_autorizacao_backup_integral.codigos_primeiro_acesso (
                profile_id integer, usado_em timestamptz, revogado_em timestamptz
             );
             INSERT INTO empresas VALUES (1, 'ativo');
             INSERT INTO security_profiles VALUES (1, 1, 'ADMIN', true, true), (2, 1, 'ADMIN', true, true),
                (3, 2, 'ADMIN', true, true), (4, 1, 'CUSTOM', true, true), (5, 1, 'ADMIN', true, false);
             INSERT INTO codigos_primeiro_acesso (profile_id) VALUES (1);",
        ).execute(&mut *tx).await.unwrap();

        assert_eq!(consultar_autorizacao_backup(&mut tx, 1, 1).await, Ok(false));
        assert!(consultar_autorizacao_backup(&mut tx, 4, 1).await.is_err());
        sqlx::query("INSERT INTO empresas VALUES (2, 'ativo')").execute(&mut *tx).await.unwrap();
        let mut savepoint = tx.begin().await.unwrap();
        let erro = consultar_autorizacao_backup(&mut savepoint, 1, 1).await.unwrap_err();
        assert!(erro.contains("ainda não foi instalada"));
        savepoint.rollback().await.unwrap();

        let migracao = include_str!("../../migrations/0066_administradores_plataforma.sql")
            .replace("public.", "qa_autorizacao_backup_integral.");
        for _ in 0..2 {
            sqlx::raw_sql(sqlx::AssertSqlSafe(migracao.as_str())).execute(&mut *tx).await.unwrap();
        }
        assert_eq!(consultar_autorizacao_backup(&mut tx, 1, 1).await, Err(ERRO_ADMIN_PLATAFORMA.into()));

        for perfil in [3, 4, 5] {
            let mut savepoint = tx.begin().await.unwrap();
            assert!(sqlx::query("INSERT INTO autoos_privado.administradores_plataforma (profile_id, empresa_id) VALUES ($1, 1)")
                .bind(perfil).execute(&mut *savepoint).await.is_err());
            savepoint.rollback().await.unwrap();
        }

        sqlx::query("INSERT INTO autoos_privado.administradores_plataforma (profile_id, empresa_id) VALUES (1, 1), (3, 2)")
            .execute(&mut *tx).await.unwrap();
        assert_eq!(consultar_autorizacao_backup(&mut tx, 1, 1).await, Ok(true));
        assert_eq!(consultar_autorizacao_backup(&mut tx, 2, 1).await, Err(ERRO_ADMIN_PLATAFORMA.into()));
        assert!(consultar_autorizacao_backup(&mut tx, 3, 1).await.is_err());
        assert!(sqlx::query_scalar::<_, bool>("SELECT revogado_em IS NOT NULL FROM codigos_primeiro_acesso WHERE profile_id = 1")
            .fetch_one(&mut *tx).await.unwrap());

        let mut savepoint = tx.begin().await.unwrap();
        assert!(sqlx::query("INSERT INTO codigos_primeiro_acesso (profile_id) VALUES (1)")
            .execute(&mut *savepoint).await.is_err());
        savepoint.rollback().await.unwrap();

        // (a) Empresa da concessão diferente da do perfil: recusada.
        let mut savepoint = tx.begin().await.unwrap();
        assert!(sqlx::query("INSERT INTO autoos_privado.administradores_plataforma (profile_id, empresa_id) VALUES (2, 2)")
            .execute(&mut *savepoint).await.is_err());
        savepoint.rollback().await.unwrap();

        // (b) Mudar a empresa de um perfil concedido é recusado (RESTRICT), não seguido.
        let mut savepoint = tx.begin().await.unwrap();
        let erro = sqlx::query("UPDATE security_profiles SET empresa_id = 2 WHERE id = 1")
            .execute(&mut *savepoint).await.unwrap_err();
        assert_eq!(erro.as_database_error().and_then(|e| e.code()).as_deref(), Some("23503"));
        savepoint.rollback().await.unwrap();
        assert_eq!(consultar_autorizacao_backup(&mut tx, 1, 1).await, Ok(true));

        // (c) Excluir o perfil remove a concessão (CASCADE).
        sqlx::query("DELETE FROM security_profiles WHERE id = 3").execute(&mut *tx).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM autoos_privado.administradores_plataforma WHERE profile_id = 3")
                .fetch_one(&mut *tx).await.unwrap(),
            0
        );

        sqlx::query("UPDATE security_profiles SET ativo = false WHERE id = 1").execute(&mut *tx).await.unwrap();
        assert!(consultar_autorizacao_backup(&mut tx, 1, 1).await.is_err());
        tx.rollback().await.unwrap();
    }
}
