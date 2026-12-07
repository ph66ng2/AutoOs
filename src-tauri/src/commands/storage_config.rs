//! ╔══════════════════════════════════════════════════════════════╗
//! ║  storage_config.rs — Configuração do Supabase Storage       ║
//! ╠══════════════════════════════════════════════════════════════╣
//! ║  Comandos Tauri para salvar/carregar configuração do         ║
//! ║  Supabase (URL, chave publicável, JWT, empresa_id) no keyring║
//! ║                                                              ║
//! ║  Comandos:                                                   ║
//! ║  - salvar_config_storage: Salva config no keyring            ║
//! ║  - carregar_config_storage: Carrega config do keyring        ║
//! ╚══════════════════════════════════════════════════════════════╝

use crate::commands::auth::{
    record_security_event, require_permission, PERMISSION_COMMUNICATION_SETTINGS,
};
use crate::commands::equipamento_imagens::load_storage_config;
use crate::commands::types::SupabaseStorageConfig;
use keyring::Entry;
use tracing::{error, info};

const KEYRING_SERVICE: &str = "autoos";
const KEYRING_USER: &str = "storage_config";

fn get_keyring_entry() -> Result<Entry, String> {
    Entry::new(KEYRING_SERVICE, KEYRING_USER).map_err(|e| {
        error!("Erro ao criar entrada keyring de storage config: {}", e);
        e.to_string()
    })
}

/// Salva a configuração do Supabase no keyring do sistema.
///
/// Armazena somente uma chave publicável e o JWT da sessão do usuário.
/// Chaves administrativas e senhas PostgreSQL não fazem parte deste contrato.
#[tauri::command]
pub async fn salvar_config_storage(config: SupabaseStorageConfig) -> Result<bool, String> {
    let actor = require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    let json = serde_json::to_string(&config).map_err(|e| {
        error!("Erro ao serializar config de storage: {}", e);
        format!("Erro ao preparar configuração: {}", e)
    })?;

    let entry = get_keyring_entry()?;
    entry.set_password(&json).map_err(|e| {
        error!("Erro ao salvar config de storage no keyring: {}", e);
        format!("Erro ao salvar configuração: {}", e)
    })?;

    record_security_event(
        "STORAGE_CONFIG_UPDATED",
        Some(&actor),
        "Configuração de storage atualizada no computador".to_string(),
        true,
    )
    .await;
    info!("Configuração do Supabase salva no keyring");
    Ok(true)
}

/// Carrega a configuração do Supabase do keyring.
///
/// Retorna `None` se não houver configuração salva (primeira execução).
#[tauri::command]
pub async fn carregar_config_storage() -> Result<Option<SupabaseStorageConfig>, String> {
    require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    load_storage_config()
}
