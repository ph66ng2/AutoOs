// Caso (e) da migration 0067: o administrador legado (empresa_id NULL, vindo da 0001) volta a
// aparecer no login e a abrir sessão depois do backfill. Roda num banco DESCARTÁVEL criado só
// para o teste (cópia migrada do zero); o banco informado em DATABASE_URL só hospeda o
// CREATE/DROP DATABASE e nunca recebe migration nem linha.
#[path = "../db.rs"]
mod db;
#[path = "../commands/mod.rs"]
mod commands;

use anyhow::{anyhow, bail, Context, Result};
use commands::auth;
use sqlx::{Connection, PgConnection};
use url::Url;

const MIGRATION_0067: &str = include_str!("../../migrations/0067_backfill_empresa_perfis_legados.sql");
const PIN: &str = "2846";
const NOVO_ID: i32 = 900_001; // longe dos ids reais: o keyring do sistema usa o id do perfil.

fn url_para(base: &str, banco: &str) -> Result<String> {
    let mut url = Url::parse(base).context("DATABASE_URL inválida")?;
    url.set_path(banco);
    Ok(url.to_string())
}

fn limpar_keyring(id: i32) {
    if let Ok(entry) = keyring::Entry::new("autoos", &format!("sensitive_access_profile_{id}")) {
        let _ = entry.delete_password();
    }
}

async fn cenario(scratch_url: &str) -> Result<()> {
    // Banco novo: o init_database exige o schema já promovido, então migra antes.
    let bootstrap = sqlx::postgres::PgPoolOptions::new().max_connections(2).connect(scratch_url).await?;
    sqlx::migrate!("./migrations").run(&bootstrap).await.context("migrations do banco descartável")?;
    bootstrap.close().await;
    std::env::set_var("DATABASE_URL", scratch_url);
    let pool = db::init_database().await.context("init_database no banco descartável")?;

    // Estado herdado: o administrador da 0001 sem empresa, e nenhuma empresa ainda.
    let admin_id: i32 = sqlx::query_scalar("SELECT id FROM security_profiles WHERE role = 'ADMIN' AND empresa_id IS NULL ORDER BY id LIMIT 1")
        .fetch_one(&pool)
        .await
        .context("administrador legado da 0001 não encontrado")?;
    sqlx::query("UPDATE security_profiles SET id = $1 WHERE id = $2")
        .bind(NOVO_ID)
        .bind(admin_id)
        .execute(&pool)
        .await?;
    let admin_id = NOVO_ID;
    limpar_keyring(admin_id);

    let empresa_id: i32 = sqlx::query_scalar("INSERT INTO empresas (nome, email, status) VALUES ('Empresa única', 'unica@example.test', 'ativo') RETURNING id")
        .fetch_one(&pool)
        .await?;

    // Antes do backfill: invisível no login e sem sessão (o bug apontado pela revisão).
    // Sem nenhum perfil visível o status chega a falhar ("Nenhum perfil ... encontrado").
    match auth::get_sensitive_access_status().await {
        Ok(antes) if antes.profiles.iter().any(|p| p.id == admin_id) => {
            bail!("administrador sem empresa não deveria aparecer no login antes do backfill")
        }
        Ok(_) => {}
        Err(motivo) if motivo.contains("Nenhum perfil") => {}
        Err(motivo) => bail!("status antes do backfill falhou por outro motivo: {motivo}"),
    }
    if auth::set_active_security_profile(admin_id, PIN.into(), Some(PIN.into())).await.is_ok() {
        bail!("administrador sem empresa abriu sessão antes do backfill");
    }

    // A migration roda sobre o estado herdado.
    sqlx::raw_sql(MIGRATION_0067).execute(&pool).await.context("0067")?;
    let vinculada: Option<i32> = sqlx::query_scalar("SELECT empresa_id FROM security_profiles WHERE id = $1")
        .bind(admin_id)
        .fetch_one(&pool)
        .await?;
    if vinculada != Some(empresa_id) {
        bail!("backfill não vinculou o administrador à empresa ativa: {vinculada:?}");
    }

    // Recuperação de PIN: o perfil agora é alcançável. Sem senha de banco válida o comando
    // nega pela credencial, nunca por "Perfil de segurança indisponível".
    let recuperacao = auth::redefinir_pin_via_db("127.0.0.1".into(), 1, "x".into(), "x".into(), "senha-errada".into(), admin_id, "5862".into()).await;
    match recuperacao {
        Err(motivo) if motivo.contains("indisponível") => bail!("perfil legado ainda inalcançável na recuperação: {motivo}"),
        Err(_) => {}
        Ok(_) => bail!("recuperação com credencial inválida não pode concluir"),
    }

    // Depois: aparece no login e abre sessão criando o primeiro PIN.
    let depois = auth::get_sensitive_access_status().await.map_err(|e| anyhow!(e))?;
    if !depois.profiles.iter().any(|p| p.id == admin_id) {
        bail!("administrador legado não aparece no login depois do backfill");
    }
    let status = auth::set_active_security_profile(admin_id, PIN.into(), Some(PIN.into()))
        .await
        .map_err(|e| anyhow!("set_active_security_profile após backfill: {e}"))?;
    if status.active_profile_id != Some(admin_id) || !status.unlocked {
        bail!("sessão do administrador legado não abriu");
    }
    auth::lock_sensitive_access().await.map_err(|e| anyhow!(e))?;
    limpar_keyring(admin_id);
    pool.close().await;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let base = std::env::var("DATABASE_URL").context("DATABASE_URL não encontrada")?;
    let scratch = format!("autoos_backfill_{}", std::process::id());
    let mut admin = PgConnection::connect(&url_para(&base, "postgres")?).await.context("conexão administrativa")?;
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {scratch}"))).execute(&mut admin).await.context("CREATE DATABASE descartável")?;

    let resultado = cenario(&url_para(&base, &scratch)?).await;

    limpar_keyring(NOVO_ID);
    let drop = sqlx::query(sqlx::AssertSqlSafe(format!("DROP DATABASE IF EXISTS {scratch} WITH (FORCE)"))).execute(&mut admin).await;
    resultado?;
    drop.context("DROP DATABASE descartável")?;
    std::io::Write::write_all(&mut std::io::stdout(), b"TEST_BACKFILL_EMPRESA_LEGADO_OK\n")?;
    Ok(())
}
