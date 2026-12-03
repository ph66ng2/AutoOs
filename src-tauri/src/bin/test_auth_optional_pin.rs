#[path = "../db.rs"]
mod db;
#[path = "../commands/mod.rs"]
mod commands;

use anyhow::{anyhow, Context, Result};
use commands::auth;
use commands::auth::SecurityProfileInput;
use keyring::Entry;

const KEYRING_SERVICE: &str = "autoos";
const PROFILE_KEYRING_PREFIX: &str = "sensitive_access_profile_";

fn tauri_result<T>(result: std::result::Result<T, String>, context: &str) -> Result<T> {
    result.map_err(|error| anyhow!("{}: {}", context, error))
}

const EMPRESA_EMAIL: &str = "test-auth-optional-pin@example.test";

/// Empresa ativa dedicada ao teste: perfis sem empresa ativa não aparecem no login nem abrem sessão.
/// Idempotente (reaproveita a de uma execução interrompida); removida no fim.
async fn empresa_de_teste(pool: &sqlx::PgPool) -> Result<i32> {
    sqlx::query_scalar(
        "INSERT INTO empresas (nome, email, status) VALUES ($1, $2, 'ativo')
         ON CONFLICT (email) DO UPDATE SET status = 'ativo' RETURNING id",
    )
    .bind("Teste test-auth-optional-pin")
    .bind(EMPRESA_EMAIL)
    .fetch_one(pool)
    .await
    .context("Falha ao criar a empresa ativa de teste")
}

async fn remover_empresa_de_teste(pool: &sqlx::PgPool) -> Result<()> {
    sqlx::query("DELETE FROM empresas WHERE email = $1")
        .bind(EMPRESA_EMAIL)
        .execute(pool)
        .await
        .context("Falha ao remover a empresa de teste")?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let pool = db::init_database().await.context("Falha ao inicializar PostgreSQL")?;

    // Cleanup any previous test data
    let _ = sqlx::query("DELETE FROM security_profiles WHERE nome LIKE 'Test Optional PIN%'")
        .execute(&pool)
        .await;

    // Create an admin profile with MANAGE_PROFILES permission
    let permissions =
        serde_json::to_string(&vec![auth::PERMISSION_MANAGE_PROFILES.to_string()])?;
    let empresa_id = empresa_de_teste(&pool).await?;
    let admin_id: i32 = sqlx::query_scalar(
        "INSERT INTO security_profiles (nome, role, permissions, ativo, is_default, empresa_id, atualizado_em)
         VALUES ('Test Optional PIN Admin', 'ADMIN', $1, true, false, $2, NOW())
         RETURNING id",
    )
    .bind(&permissions)
    .bind(empresa_id)
    .fetch_one(&pool)
    .await
    .context("Falha ao criar perfil admin de teste")?;

    // A manager must authenticate before creating another identity.
    auth::store_profile_pin(admin_id, "1234").map_err(|e| anyhow!(e))?;
    tauri_result(auth::set_active_security_profile(admin_id, "1234".into(), None).await, "Falha ao autenticar administrador")?;

    // Create profile with empty PIN
    let input = SecurityProfileInput {
        nome: "Test Optional PIN".to_string(),
        role: "CUSTOM".to_string(),
        permissions: vec![auth::PERMISSION_STOCK_CONTROL.to_string()],
    };
    let _status = tauri_result(
        auth::create_security_profile(input, "".to_string()).await,
        "Falha ao criar perfil com PIN vazio",
    )?;

    // Verify profile was created and has no PIN configured
    let profiles = tauri_result(auth::list_security_profiles(Some(true)).await, "Falha ao listar perfis")?;
    let created = profiles
        .iter()
        .find(|p| p.nome == "Test Optional PIN")
        .context("Perfil criado não encontrado")?;

    assert_eq!(created.role, "CUSTOM", "Papel deve ser CUSTOM");
    assert!(
        !created.pin_configured,
        "Perfil sem PIN deve ter pin_configured=false"
    );

    // Verify no keyring entry exists for the created profile
    let entry = Entry::new(
        KEYRING_SERVICE,
        &format!("{}{}", PROFILE_KEYRING_PREFIX, created.id),
    )?;
    let has_pin = entry.get_password().is_ok();
    assert!(
        !has_pin,
        "Não deve haver entrada no keyring para perfil criado sem PIN"
    );

    // Set the new profile as active and unlock without PIN
    tauri_result(auth::set_active_security_profile(created.id, "".to_string(), None).await, "Falha ao definir perfil ativo")?;
    let status = tauri_result(auth::unlock_session_without_pin().await, "Falha ao desbloquear sessão sem PIN")?;
    assert!(
        status.unlocked,
        "Deve desbloquear sem PIN para perfil sem PIN configurado"
    );

    // Cleanup: delete keyring entry for admin if it exists
    if let Ok(entry) = Entry::new(
        KEYRING_SERVICE,
        &format!("{}{}", PROFILE_KEYRING_PREFIX, admin_id),
    ) {
        let _ = entry.delete_password();
    }

    sqlx::query("DELETE FROM security_profiles WHERE nome LIKE 'Test Optional PIN%'")
        .execute(&pool)
        .await
        .context("Falha ao limpar dados de teste")?;
    remover_empresa_de_teste(&pool).await?;

    println!("TEST_AUTH_OPTIONAL_PIN_OK");
    Ok(())
}
