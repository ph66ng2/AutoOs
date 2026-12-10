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

#[tokio::main]
async fn main() -> Result<()> {
    let pool = db::init_database().await.context("Falha ao inicializar PostgreSQL")?;
    criar_empresa_de_teste(&pool).await?;

    // Cleanup any previous test data
    let _ = sqlx::query("DELETE FROM security_profiles WHERE nome LIKE 'Test Optional PIN%'")
        .execute(&pool)
        .await;

    // Create an admin profile with MANAGE_PROFILES permission
    let permissions =
        serde_json::to_string(&vec![auth::PERMISSION_MANAGE_PROFILES.to_string()])?;
    let admin_id: i32 = sqlx::query_scalar(
        "INSERT INTO security_profiles (nome, role, permissions, ativo, is_default, empresa_id, atualizado_em)
         VALUES ('Test Optional PIN Admin', 'ADMIN', $1, true, false, (SELECT id FROM empresas WHERE email = $2), NOW())
         RETURNING id",
    )
    .bind(&permissions)
    .bind(EMPRESA_EMAIL)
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
        email_profissional: Some("optional-pin@teste.local".to_string()),
        ..Default::default()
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

const EMPRESA_EMAIL: &str = "test-auth-optional-pin@example.test";

/// Perfis só entram no login e na recuperação se a empresa estiver ativa: o perfil temporário
/// nasce nesta empresa, removida na limpeza (e antes de cada execução, caso a anterior tenha caído).
async fn remover_empresa_de_teste(pool: &sqlx::PgPool) -> Result<()> {
    sqlx::query("DELETE FROM empresas WHERE email = $1")
        .bind(EMPRESA_EMAIL)
        .execute(pool)
        .await
        .context("Falha ao remover a empresa de teste")?;
    Ok(())
}

async fn criar_empresa_de_teste(pool: &sqlx::PgPool) -> Result<()> {
    remover_empresa_de_teste(pool).await?;
    sqlx::query("INSERT INTO empresas (nome, email, status) VALUES ($1, $2, 'ativo')")
        .bind("Empresa de teste (test_auth_optional_pin)")
        .bind(EMPRESA_EMAIL)
        .execute(pool)
        .await
        .context("Falha ao criar a empresa de teste")?;
    Ok(())
}
