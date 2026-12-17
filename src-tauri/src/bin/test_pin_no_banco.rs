//! PIN de cada perfil no banco (migration 0073, flag `configuracoes_sistema.pin_no_banco`) com
//! PostgreSQL real.
//!
//! Cobre: definir/verificar; erro conta tentativa; 5 erros bloqueiam 15 min em todas as "máquinas"
//! (dois pools independentes); sucesso zera; isolamento entre empresas; migração "primeiro vence";
//! nenhuma RPC devolve hash; reset por código de uso único (expira, vale uma vez, conta palpites);
//! recuperação com as credenciais do banco; RLS/REVOKE para anon/authenticated (os papéis são
//! criados aqui se não existirem); flag desligada = keyring como antes e tabela intocada.
//!
//! PR 2 (migração silenciosa): com a flag ligada, o PIN só deste computador vai ao banco no primeiro
//! desbloqueio ou troca de perfil certos (origem MIGRADO, keyring intacto), inclusive o SHA-256
//! legado (regravado em Argon2 antes); "o primeiro vence" com conflito entre duas "máquinas" (o
//! keyring de cada uma é simulado trocando a entrada do perfil); sem PIN em lugar nenhum leva ao
//! código do administrador; o reset por código vale nas duas máquinas; bloqueio central 5/15 min
//! somando troca do próprio PIN e PIN do administrador ao editar/excluir perfil; sem banco não há
//! desbloqueio.
//!
//! PR 3 (limpeza): com a flag ligada nenhum comando grava no keyring do PIN (nem o SHA-256 legado
//! na migração); depois de migrado, o keyring não decide nada (apagado ou com outro PIN, vale o
//! banco); excluir um perfil apaga também o PIN local dele; desligar a flag de volta encontra o
//! keyring como estava e o comportamento de antes, sem tocar na tabela.
//!
//! O keyring é o em memória (`test_support/memory_keyring.rs`), então não precisa de Secret Service
//! e roda no CI. Os cenários com a flag desligada e a migração do keyring usam esse backend.
//! Requer `DATABASE_URL` com senha (a recuperação prova as credenciais do banco). Sucesso = saída 0.
#[path = "../db.rs"]
mod db;
#[path = "../commands/mod.rs"]
mod commands;
#[path = "../test_support/memory_keyring.rs"]
mod memory_keyring;

use anyhow::{anyhow, ensure, Context, Result};
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHasher, SaltString},
    Argon2,
};
use commands::{auth, pin_banco};
use sha2::{Digest, Sha256};
use sqlx::{postgres::PgPoolOptions, PgPool};
use url::Url;

const NOME: &str = "Test Pin Banco";
const EMPRESA_A: &str = "test-pin-banco-a@example.test";
const EMPRESA_B: &str = "test-pin-banco-b@example.test";
const MIGRATION_0073: &str = include_str!("../../migrations/0073_pin_perfil_no_banco.sql");

fn tauri_result<T>(result: std::result::Result<T, String>, context: &str) -> Result<T> {
    result.map_err(|error| anyhow!("{}: {}", context, error))
}

fn database_url() -> Result<String> {
    std::env::var("DATABASE_URL")
        .or_else(|_| {
            dotenv::dotenv().ok();
            std::env::var("DATABASE_URL")
        })
        .context("DATABASE_URL não encontrada")
}

fn parse_db_url(database_url: &str) -> Result<(String, u16, String, String, String)> {
    let url = Url::parse(database_url).context("Falha ao parsear DATABASE_URL")?;
    let host = url.host_str().unwrap_or("localhost").to_string();
    let port = url.port().unwrap_or(5432);
    let database = url.path().trim_start_matches('/').to_string();
    let username = url.username().to_string();
    let password = url.password().unwrap_or("").replace("%40", "@").replace("%23", "#").replace("%25", "%");
    Ok((host, port, database, username, password))
}

fn phc(pin: &str) -> String {
    let sal = SaltString::generate(&mut OsRng);
    Argon2::default().hash_password(pin.as_bytes(), &sal).unwrap().to_string()
}

fn entrada_local(profile_id: i32) -> keyring::Entry {
    keyring::Entry::new("autoos", &format!("sensitive_access_profile_{profile_id}")).expect("entrada do keyring")
}

/// PIN guardado no keyring "deste computador" como o app grava (JSON `pin_hash` + `created_at`).
fn gravar_local(profile_id: i32, pin_hash: &str) -> Result<()> {
    let json = serde_json::json!({ "pin_hash": pin_hash, "created_at": chrono::Utc::now().to_rfc3339() }).to_string();
    entrada_local(profile_id).set_password(&json).map_err(|e| anyhow!("gravar keyring: {e}"))
}

fn hash_local(profile_id: i32) -> Option<String> {
    let json = entrada_local(profile_id).get_password().ok()?;
    serde_json::from_str::<serde_json::Value>(&json).ok()?.get("pin_hash")?.as_str().map(str::to_string)
}

fn sha256_legado(pin: &str) -> String {
    hex::encode(Sha256::digest(pin.as_bytes()))
}

fn limpar_keyring(profile_id: i32) {
    if let Ok(entry) = keyring::Entry::new("autoos", &format!("sensitive_access_profile_{profile_id}")) {
        let _ = entry.delete_password();
    }
}

async fn empresa(pool: &PgPool, email: &str) -> Result<i32> {
    sqlx::query_scalar("SELECT id FROM empresas WHERE email = $1")
        .bind(email)
        .fetch_one(pool)
        .await
        .context("empresa de teste")
}

async fn limpar(pool: &PgPool) -> Result<()> {
    let ids: Vec<i32> = sqlx::query_scalar("SELECT id FROM security_profiles WHERE nome LIKE $1 || '%'")
        .bind(NOME)
        .fetch_all(pool)
        .await?;
    for id in &ids {
        limpar_keyring(*id);
    }
    sqlx::query("DELETE FROM security_profiles WHERE nome LIKE $1 || '%'").bind(NOME).execute(pool).await?;
    sqlx::query("DELETE FROM empresas WHERE email IN ($1, $2)").bind(EMPRESA_A).bind(EMPRESA_B).execute(pool).await?;
    definir_flag(pool, false).await
}

async fn definir_flag(pool: &PgPool, ligada: bool) -> Result<()> {
    sqlx::query("UPDATE configuracoes_sistema SET pin_no_banco = $1 WHERE id = 1")
        .bind(ligada)
        .execute(pool)
        .await
        .context("flag pin_no_banco")?;
    Ok(())
}

async fn criar_perfil(pool: &PgPool, sufixo: &str, email_empresa: &str, role: &str, permissions: &[&str]) -> Result<i32> {
    let permissions = serde_json::to_string(permissions)?;
    sqlx::query_scalar(
        "INSERT INTO security_profiles (nome, role, permissions, ativo, is_default, pin_required, empresa_id, atualizado_em)
         VALUES ($1, $2, $3, true, false, true, (SELECT id FROM empresas WHERE email = $4), NOW())
         RETURNING id",
    )
    .bind(format!("{NOME} {sufixo}"))
    .bind(role)
    .bind(&permissions)
    .bind(email_empresa)
    .fetch_one(pool)
    .await
    .with_context(|| format!("perfil {sufixo}"))
}

async fn definir(pool: &PgPool, profile_id: i32, empresa_id: i32, pin: &str) -> Result<i32> {
    let mut conn = pool.acquire().await?;
    tauri_result(
        pin_banco::definir(&mut conn, profile_id, empresa_id, pin, pin_banco::OrigemDefinicao::Definido, None).await,
        "definir PIN no banco",
    )
}

async fn linha(pool: &PgPool, profile_id: i32) -> Result<Option<(String, i32, i32, bool)>> {
    sqlx::query_as(
        "SELECT origem, pin_versao, tentativas_falhas, bloqueado_ate IS NOT NULL AND bloqueado_ate > now()
           FROM autoos_privado.pins_perfil WHERE profile_id = $1",
    )
    .bind(profile_id)
    .fetch_optional(pool)
    .await
    .context("linha do PIN")
}

async fn verificar(pool: &PgPool, profile_id: i32, empresa_id: i32, pin: &str) -> Result<pin_banco::Verificacao> {
    tauri_result(pin_banco::verificar(pool, profile_id, empresa_id, pin).await, "verificar PIN")
}

fn sessao(profile_id: i32, role: &str, permissions: &[&str]) -> Result<()> {
    let resumo = auth::SecurityProfileSummary {
        id: profile_id,
        nome: format!("{NOME} sessão"),
        role: role.to_string(),
        permissions: permissions.iter().map(|p| p.to_string()).collect(),
        pin_configured: true,
        pin_required: true,
        ativo: true,
        ..Default::default()
    };
    tauri_result(auth::unlock_session(resumo), "abrir sessão de teste")
}

#[tokio::main]
async fn main() -> Result<()> {
    memory_keyring::install();
    let pool = db::init_database().await.context("Falha ao inicializar PostgreSQL")?;
    // Pool próprio para a limpeza: o último cenário fecha o pool do app para simular "sem banco".
    let pool_limpeza = PgPoolOptions::new().max_connections(1).connect(&database_url()?).await?;
    limpar(&pool).await?;
    for (nome, email) in [("A", EMPRESA_A), ("B", EMPRESA_B)] {
        sqlx::query("INSERT INTO empresas (nome, email, status) VALUES ($1, $2, 'ativo')")
            .bind(format!("Empresa de teste {nome} (test_pin_no_banco)"))
            .bind(email)
            .execute(&pool)
            .await?;
    }

    // Pré-condição: o backend em memória precisa estar ativo, senão os cenários com keyring não dizem nada.
    let sonda = keyring::Entry::new("autoos", "test_pin_no_banco_sonda").map_err(|e| anyhow!("keyring indisponível: {e}"))?;
    sonda.set_password("ok").map_err(|e| anyhow!("keyring em memória indisponível: {e}"))?;
    let _ = sonda.delete_password();

    let resultado = async {
        cenario_flag_desligada(&pool).await.context("flag desligada")?;
        definir_flag(&pool, true).await?;
        cenario_definir_verificar(&pool).await.context("definir/verificar")?;
        cenario_bloqueio_entre_maquinas(&pool).await.context("bloqueio entre máquinas")?;
        cenario_isolamento(&pool).await.context("isolamento entre empresas")?;
        cenario_migracao(&pool).await.context("migração primeiro vence")?;
        cenario_hash_nunca_retornado(&pool).await.context("hash nunca retornado")?;
        cenario_reset_por_codigo(&pool).await.context("reset por código")?;
        cenario_recuperacao(&pool).await.context("recuperação")?;
        cenario_comandos(&pool).await.context("comandos com a flag ligada")?;
        cenario_rls(&pool).await.context("RLS/REVOKE")?;
        cenario_migracao_na_troca_de_perfil(&pool).await.context("migração silenciosa na troca de perfil")?;
        cenario_migracao_no_desbloqueio(&pool).await.context("migração silenciosa no desbloqueio")?;
        cenario_migracao_legado(&pool).await.context("migração do SHA-256 legado")?;
        cenario_troca_do_pin_local(&pool).await.context("troca do PIN que ainda está no keyring")?;
        cenario_conflito_e_reset(&pool).await.context("primeiro vence, conflito e reset por código")?;
        cenario_sem_pin(&pool).await.context("sem PIN em lugar nenhum")?;
        cenario_cofre_indisponivel(&pool).await.context("PIN no banco com cofre indisponível")?;
        cenario_bloqueio_nos_comandos(&pool).await.context("bloqueio central nos comandos de gestão")?;
        cenario_keyring_nao_decide_depois_de_migrar(&pool).await.context("keyring não decide depois da migração")?;
        cenario_exclusao_apaga_pin_local(&pool).await.context("excluir perfil apaga o PIN local")?;
        cenario_volta_da_flag(&pool).await.context("flag desligada de volta")?;
        cenario_sem_banco(&pool).await.context("sem banco")?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let limpeza = limpar(&pool_limpeza).await;
    resultado?;
    limpeza?;
    Ok(())
}

/// Flag desligada: o PIN continua no keyring, as conferências usam o contador em memória e a
/// tabela do banco não recebe nada.
async fn cenario_flag_desligada(pool: &PgPool) -> Result<()> {
    ensure!(!tauri_result(pin_banco::ligado(pool).await, "ler flag")?, "a flag nasce desligada");
    let admin = criar_perfil(pool, "admin local", EMPRESA_A, "ADMIN", &[auth::PERMISSION_MANAGE_PROFILES]).await?;
    tauri_result(auth::store_profile_pin(admin, "2468"), "PIN local do admin")?;

    let status = tauri_result(auth::set_active_security_profile(admin, "2468".into(), None).await, "troca com PIN local")?;
    ensure!(status.unlocked && status.pin_configured, "a troca com o PIN local abre a sessão");
    let erro = auth::set_active_security_profile(admin, "1357".into(), None).await.expect_err("PIN errado");
    ensure!(erro.contains("inválido"), "mensagem inesperada: {erro}");

    let status = tauri_result(
        auth::create_security_profile(
            auth::SecurityProfileInput {
                nome: format!("{NOME} criado local"),
                role: "TECNICO".into(),
                permissions: vec![],
                email_profissional: Some("criado.local@example.test".into()),
                atende_tecnico: false,
            },
            "4826".into(),
        )
        .await,
        "criar perfil com PIN (flag desligada)",
    )?;
    let criado = status.profiles.iter().find(|p| p.nome == format!("{NOME} criado local")).ok_or_else(|| anyhow!("perfil criado ausente"))?;
    ensure!(criado.pin_configured, "o perfil criado tem PIN neste computador");
    let local = auth::load_profile_pin(criado.id).ok().flatten().ok_or_else(|| anyhow!("PIN local ausente"))?;
    ensure!(auth::verify_pin("4826", &local), "o PIN foi para o keyring");

    let linhas: i64 = sqlx::query_scalar("SELECT count(*) FROM autoos_privado.pins_perfil p JOIN security_profiles s ON s.id = p.profile_id WHERE s.nome LIKE $1 || '%'")
        .bind(NOME)
        .fetch_one(pool)
        .await?;
    ensure!(linhas == 0, "com a flag desligada nada vai para a tabela do banco");
    tauri_result(auth::lock_sensitive_access().await, "bloquear sessão")?;
    Ok(())
}

async fn cenario_definir_verificar(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let perfil = criar_perfil(pool, "definir", EMPRESA_A, "TECNICO", &[]).await?;
    let estado = tauri_result(pin_banco::status(pool, perfil, empresa_a).await, "status vazio")?;
    ensure!(!estado.tem_pin && estado.argon2_parametros.is_none(), "sem PIN ainda");
    ensure!(verificar(pool, perfil, empresa_a, "2468").await? == pin_banco::Verificacao::SemPin, "sem PIN no banco");

    ensure!(definir(pool, perfil, empresa_a, "2468").await? == 1, "primeira versão");
    ensure!(verificar(pool, perfil, empresa_a, "2468").await? == pin_banco::Verificacao::Certo, "PIN certo");
    ensure!(verificar(pool, perfil, empresa_a, " 2468 ").await? == pin_banco::Verificacao::Certo, "PIN com espaços");

    let errado = verificar(pool, perfil, empresa_a, "1357").await?;
    ensure!(errado == pin_banco::Verificacao::Errado { tentativas_restantes: 4 }, "erro conta tentativa: {errado:?}");
    ensure!(linha(pool, perfil).await?.map(|l| l.2) == Some(1), "uma falha registrada");
    ensure!(verificar(pool, perfil, empresa_a, "2468").await? == pin_banco::Verificacao::Certo, "certo depois do erro");
    ensure!(linha(pool, perfil).await?.map(|l| l.2) == Some(0), "sucesso zera o contador");

    // Troca: o antigo deixa de valer, a versão sobe.
    ensure!(definir(pool, perfil, empresa_a, "9517").await? == 2, "segunda versão");
    ensure!(matches!(verificar(pool, perfil, empresa_a, "2468").await?, pin_banco::Verificacao::Errado { .. }), "PIN antigo");
    ensure!(verificar(pool, perfil, empresa_a, "9517").await? == pin_banco::Verificacao::Certo, "PIN novo");

    let eventos: Vec<String> = sqlx::query_scalar(
        "SELECT event_type FROM security_audit_log WHERE profile_id = $1 AND event_type LIKE 'PIN_DB_%' ORDER BY id",
    )
    .bind(perfil)
    .fetch_all(pool)
    .await?;
    ensure!(eventos.first().map(String::as_str) == Some("PIN_DB_DEFINIDO"), "auditoria da definição: {eventos:?}");
    ensure!(eventos.iter().any(|e| e == "PIN_DB_ALTERADO") && eventos.iter().any(|e| e == "PIN_DB_FALHA"), "auditoria: {eventos:?}");
    let vazou: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM security_audit_log WHERE profile_id = $1 AND (details LIKE '%$argon2%' OR details LIKE '%$2a$%' OR details ~ '[0-9]{4}')",
    )
    .bind(perfil)
    .fetch_one(pool)
    .await?;
    ensure!(vazou == 0, "a auditoria nunca leva PIN nem hash");
    Ok(())
}

/// Duas "máquinas" (dois pools independentes): 5 erros somados bloqueiam o perfil nas duas, o
/// PIN certo não passa durante o bloqueio e, vencido o bloqueio, o certo zera o contador.
async fn cenario_bloqueio_entre_maquinas(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let perfil = criar_perfil(pool, "bloqueio", EMPRESA_A, "TECNICO", &[]).await?;
    definir(pool, perfil, empresa_a, "2468").await?;
    let outra_maquina = PgPoolOptions::new().max_connections(1).connect(&database_url()?).await?;

    for _ in 0..3 {
        ensure!(matches!(verificar(pool, perfil, empresa_a, "0000").await?, pin_banco::Verificacao::Errado { .. }), "erro na máquina 1");
    }
    ensure!(
        verificar(&outra_maquina, perfil, empresa_a, "0000").await? == pin_banco::Verificacao::Errado { tentativas_restantes: 1 },
        "a máquina 2 vê as tentativas da máquina 1"
    );
    let quinto = verificar(pool, perfil, empresa_a, "0000").await?;
    let pin_banco::Verificacao::Bloqueado { ate } = quinto else {
        return Err(anyhow!("o 5º erro deve bloquear: {quinto:?}"));
    };
    let minutos = (ate - chrono::Utc::now()).num_seconds();
    ensure!((14 * 60..=15 * 60).contains(&minutos), "bloqueio de 15 minutos, veio {minutos}s");
    ensure!(matches!(verificar(&outra_maquina, perfil, empresa_a, "2468").await?, pin_banco::Verificacao::Bloqueado { .. }), "bloqueado também na máquina 2, mesmo com o PIN certo");
    ensure!(matches!(verificar(pool, perfil, empresa_a, "2468").await?, pin_banco::Verificacao::Bloqueado { .. }), "bloqueado na máquina 1");
    let estado = tauri_result(pin_banco::status(&outra_maquina, perfil, empresa_a).await, "status bloqueado")?;
    ensure!(estado.bloqueado_ate.is_some(), "o status mostra o bloqueio");
    ensure!(pin_banco::mensagem_bloqueio(ate).contains("Tente novamente em"), "mensagem do bloqueio");
    let bloqueios: i64 = sqlx::query_scalar("SELECT count(*) FROM security_audit_log WHERE profile_id = $1 AND event_type = 'PIN_DB_BLOQUEADO'")
        .bind(perfil)
        .fetch_one(pool)
        .await?;
    ensure!(bloqueios == 1, "o bloqueio é auditado uma vez");

    // Vence o bloqueio: nova série de tentativas.
    sqlx::query("UPDATE autoos_privado.pins_perfil SET bloqueado_ate = now() - interval '1 second' WHERE profile_id = $1")
        .bind(perfil)
        .execute(pool)
        .await?;
    ensure!(
        verificar(&outra_maquina, perfil, empresa_a, "0000").await? == pin_banco::Verificacao::Errado { tentativas_restantes: 4 },
        "vencido o bloqueio, a contagem recomeça"
    );
    ensure!(verificar(pool, perfil, empresa_a, "2468").await? == pin_banco::Verificacao::Certo, "certo após o bloqueio");
    ensure!(linha(pool, perfil).await? .map(|l| (l.2, l.3)) == Some((0, false)), "sucesso zera tentativas e bloqueio");

    // Concorrência: 10 palpites simultâneos das duas máquinas nunca passam de 5 contados.
    let mut tarefas = Vec::new();
    for i in 0..10 {
        let p = if i % 2 == 0 { pool.clone() } else { outra_maquina.clone() };
        tarefas.push(tokio::spawn(async move { pin_banco::verificar(&p, perfil, empresa_a, "0000").await }));
    }
    let mut bloqueados = 0;
    for tarefa in tarefas {
        if matches!(tarefa.await?, Ok(pin_banco::Verificacao::Bloqueado { .. })) {
            bloqueados += 1;
        }
    }
    ensure!(bloqueados >= 5, "com 10 palpites, ao menos 5 encontram o perfil bloqueado ({bloqueados})");
    ensure!(linha(pool, perfil).await?.map(|l| (l.2, l.3)) == Some((5, true)), "o contador para em 5 e bloqueia");
    outra_maquina.close().await;
    Ok(())
}

async fn cenario_isolamento(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let empresa_b = empresa(pool, EMPRESA_B).await?;
    let perfil_a = criar_perfil(pool, "isolamento A", EMPRESA_A, "TECNICO", &[]).await?;
    let perfil_b = criar_perfil(pool, "isolamento B", EMPRESA_B, "TECNICO", &[]).await?;
    definir(pool, perfil_a, empresa_a, "2468").await?;

    let visto_de_b = tauri_result(pin_banco::status(pool, perfil_a, empresa_b).await, "status de outra empresa")?;
    ensure!(!visto_de_b.tem_pin && visto_de_b.argon2_parametros.is_none(), "outra empresa não vê o PIN");
    ensure!(verificar(pool, perfil_a, empresa_b, "2468").await? == pin_banco::Verificacao::SemPin, "outra empresa não verifica");
    ensure!(linha(pool, perfil_a).await?.map(|l| l.2) == Some(0), "nem conta tentativa");

    let mut conn = pool.acquire().await?;
    let erro = pin_banco::definir(&mut conn, perfil_a, empresa_b, "1357", pin_banco::OrigemDefinicao::Definido, None)
        .await
        .expect_err("definir o PIN de um perfil por outra empresa");
    ensure!(erro.contains("Perfil indisponível"), "mensagem sem dizer se o perfil existe: {erro}");
    let erro = pin_banco::definir(&mut conn, perfil_a, empresa_a, "1357", pin_banco::OrigemDefinicao::Definido, Some(perfil_b))
        .await
        .expect_err("ator de outra empresa");
    ensure!(erro.contains("Perfil indisponível"), "ator de outra empresa: {erro}");
    let erro = pin_banco::definir(&mut conn, 999_999_999, empresa_a, "1357", pin_banco::OrigemDefinicao::Definido, None)
        .await
        .expect_err("perfil inexistente");
    ensure!(erro.contains("Perfil indisponível"), "mesma mensagem para perfil inexistente: {erro}");
    drop(conn);

    let de_b = tauri_result(pin_banco::perfis_com_pin(pool, &[empresa_b]).await, "perfis de B")?;
    ensure!(!de_b.contains(&perfil_a), "a lista de B não traz perfis de A");
    let de_a = tauri_result(pin_banco::perfis_com_pin(pool, &[empresa_a, empresa_a]).await, "perfis de A")?;
    ensure!(de_a.contains(&perfil_a), "a lista de A traz o perfil");
    let erro = pin_banco::migrar_hash(pool, perfil_a, empresa_b, &phc("1357")).await.expect_err("migrar por outra empresa");
    ensure!(erro.contains("Perfil indisponível"), "migração por outra empresa: {erro}");
    Ok(())
}

async fn cenario_migracao(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let perfil = criar_perfil(pool, "migracao", EMPRESA_A, "TECNICO", &[]).await?;

    let primeira = tauri_result(pin_banco::migrar_hash(pool, perfil, empresa_a, &phc("2468")).await, "1ª máquina")?;
    ensure!(primeira == pin_banco::Migracao::Gravado, "o primeiro hash vence");
    let segunda = tauri_result(pin_banco::migrar_hash(pool, perfil, empresa_a, &phc("1357")).await, "2ª máquina")?;
    ensure!(segunda == pin_banco::Migracao::Existente, "o segundo não substitui");
    ensure!(verificar(pool, perfil, empresa_a, "2468").await? == pin_banco::Verificacao::Certo, "vale o PIN da 1ª máquina");
    ensure!(matches!(verificar(pool, perfil, empresa_a, "1357").await?, pin_banco::Verificacao::Errado { .. }), "o da 2ª não vale");
    ensure!(linha(pool, perfil).await?.map(|l| l.0) == Some("MIGRADO".into()), "origem MIGRADO");

    // Formatos recusados: SHA-256 legado, Argon2i, custos baixos, PHC sem hash.
    let outro = criar_perfil(pool, "migracao recusada", EMPRESA_A, "TECNICO", &[]).await?;
    for invalido in [
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_string(),
        "$argon2i$v=19$m=19456,t=2,p=1$c2FsdHNhbHRzYWx0c2FsdA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
        "$argon2id$v=19$m=1024,t=1,p=1$c2FsdHNhbHRzYWx0c2FsdA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_string(),
        "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHRzYWx0c2FsdA".to_string(),
    ] {
        let erro = pin_banco::migrar_hash(pool, outro, empresa_a, &invalido).await.expect_err("formato recusado");
        ensure!(erro.contains("formato antigo"), "mensagem: {erro}");
    }
    ensure!(linha(pool, outro).await?.is_none(), "nada gravado com formato recusado");

    Ok(())
}

/// Nenhuma função devolve o bcrypt guardado nem o hash Argon2; as assinaturas também não têm
/// coluna de hash.
async fn cenario_hash_nunca_retornado(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let perfil = criar_perfil(pool, "sem hash", EMPRESA_A, "TECNICO", &[]).await?;
    let completo = phc("2468");
    let hash_argon = completo.rsplit_once('$').map(|(_, h)| h.to_string()).unwrap();
    pin_banco::migrar_hash(pool, perfil, empresa_a, &completo).await.map_err(|e| anyhow!(e))?;
    let bcrypt: String = sqlx::query_scalar("SELECT pin_hash FROM autoos_privado.pins_perfil WHERE profile_id = $1")
        .bind(perfil)
        .fetch_one(pool)
        .await?;
    ensure!(!bcrypt.contains(&hash_argon), "o hash Argon2 não é guardado");

    let saidas: Vec<String> = sqlx::query_scalar(
        "SELECT x FROM (
             SELECT row_to_json(s)::text AS x FROM autoos_privado.autoos_pin_status($1, $2) s
             UNION ALL SELECT row_to_json(v)::text FROM autoos_privado.autoos_pin_verificar($1, $2, 1, $3) v
             UNION ALL SELECT row_to_json(v)::text FROM autoos_privado.autoos_pin_verificar($1, $2, 1, 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA') v
             UNION ALL SELECT string_agg(p::text, ',') FROM autoos_privado.autoos_pin_perfis_com_pin($2) p
             UNION ALL SELECT autoos_privado.autoos_pin_migrar_hash($1, $2, $4)
             UNION ALL SELECT autoos_privado.autoos_pin_definir($1, $2, $4, 'DEFINIDO', NULL)::text
         ) t",
    )
    .bind(perfil)
    .bind(empresa_a)
    .bind(&hash_argon)
    .bind(phc("1357"))
    .fetch_all(pool)
    .await?;
    ensure!(saidas.len() == 6, "todas as RPCs responderam");
    for saida in &saidas {
        ensure!(!saida.contains(&bcrypt) && !saida.contains("$2a$") && !saida.contains(&hash_argon), "RPC devolveu hash: {saida}");
    }
    ensure!(saidas[1].contains("CERTO"), "a prova certa passa: {}", saidas[1]);

    let assinaturas: Vec<String> = sqlx::query_scalar(
        "SELECT pg_get_function_result(p.oid) FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
          WHERE n.nspname = 'autoos_privado' AND p.proname LIKE 'autoos_pin_%' AND p.prosecdef",
    )
    .fetch_all(pool)
    .await?;
    ensure!(assinaturas.len() == 6, "seis RPCs SECURITY DEFINER: {assinaturas:?}");
    ensure!(assinaturas.iter().all(|a| !a.contains("pin_hash")), "nenhuma assinatura expõe pin_hash: {assinaturas:?}");
    let sem_search_path: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
          WHERE n.nspname = 'autoos_privado' AND p.proname LIKE 'autoos_pin_%'
            AND NOT coalesce(p.proconfig::text LIKE '%search_path=pg_catalog%', false)",
    )
    .fetch_one(pool)
    .await?;
    ensure!(sem_search_path == 0, "toda função fixa search_path começando por pg_catalog");
    Ok(())
}

/// Código de uso único: o PIN novo vale em todas as máquinas e zera o bloqueio; o código vale uma
/// vez, expira e é revogado depois de 5 palpites errados.
async fn cenario_reset_por_codigo(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let admin = criar_perfil(pool, "admin reset", EMPRESA_A, "ADMIN", &[auth::PERMISSION_MANAGE_PROFILES]).await?;
    let perfil = criar_perfil(pool, "reset", EMPRESA_A, "TECNICO", &[]).await?;
    definir(pool, perfil, empresa_a, "2468").await?;
    for _ in 0..5 {
        verificar(pool, perfil, empresa_a, "0000").await?;
    }
    ensure!(linha(pool, perfil).await?.map(|l| l.3) == Some(true), "perfil bloqueado antes do reset");

    let emitir = |pool: PgPool| async move {
        let mut tx = pool.begin().await?;
        let (codigo, _) = tauri_result(auth::emitir_codigo_primeiro_acesso(&mut tx, perfil, admin).await, "emitir código")?;
        tx.commit().await?;
        Ok::<String, anyhow::Error>(codigo)
    };

    let codigo = emitir(pool.clone()).await?;
    let status = tauri_result(
        auth::ativar_perfil_com_codigo(perfil, codigo.clone(), "9517".into(), "9517".into()).await,
        "ativar com código (flag ligada)",
    )?;
    ensure!(status.unlocked, "a sessão abre após o reset");
    ensure!(auth::load_profile_pin(perfil).ok().flatten().is_none(), "nada vai para o keyring com a flag ligada");
    let (origem, _, tentativas, bloqueado) = linha(pool, perfil).await?.ok_or_else(|| anyhow!("PIN sumiu"))?;
    ensure!(origem == "RESET" && tentativas == 0 && !bloqueado, "reset zera bloqueio: {origem} {tentativas} {bloqueado}");
    ensure!(verificar(pool, perfil, empresa_a, "9517").await? == pin_banco::Verificacao::Certo, "PIN novo vale");
    ensure!(matches!(verificar(pool, perfil, empresa_a, "2468").await?, pin_banco::Verificacao::Errado { .. }), "PIN antigo não vale");

    let erro = auth::ativar_perfil_com_codigo(perfil, codigo, "1593".into(), "1593".into()).await.expect_err("código usado");
    ensure!(erro.contains("Código inválido"), "segundo uso: {erro}");
    ensure!(verificar(pool, perfil, empresa_a, "9517").await? == pin_banco::Verificacao::Certo, "segundo uso não troca o PIN");

    // Expirado.
    let expirado = emitir(pool.clone()).await?;
    sqlx::query("UPDATE codigos_primeiro_acesso SET expira_em = now() - interval '1 minute' WHERE profile_id = $1 AND usado_em IS NULL AND revogado_em IS NULL")
        .bind(perfil)
        .execute(pool)
        .await?;
    let erro = auth::ativar_perfil_com_codigo(perfil, expirado, "1593".into(), "1593".into()).await.expect_err("código expirado");
    ensure!(erro.contains("Código inválido"), "expirado: {erro}");

    // Palpites errados: o 5º revoga o código, que deixa de valer mesmo certo.
    let bom = emitir(pool.clone()).await?;
    for _ in 0..4 {
        auth::ativar_perfil_com_codigo(perfil, "ZZZ-ZZZ".into(), "1593".into(), "1593".into()).await.expect_err("palpite errado");
    }
    let erro = auth::ativar_perfil_com_codigo(perfil, "ZZZ-ZZZ".into(), "1593".into(), "1593".into()).await.expect_err("5º palpite");
    ensure!(erro.contains("Muitas tentativas"), "5º palpite revoga: {erro}");
    auth::ativar_perfil_com_codigo(perfil, bom, "1593".into(), "1593".into()).await.expect_err("código revogado");
    ensure!(verificar(pool, perfil, empresa_a, "9517").await? == pin_banco::Verificacao::Certo, "o PIN não mudou");

    // A RPC sozinha também recusa código usado ou de outro perfil.
    let usado: i32 = sqlx::query_scalar("SELECT id FROM codigos_primeiro_acesso WHERE profile_id = $1 AND usado_em IS NOT NULL LIMIT 1")
        .bind(perfil)
        .fetch_one(pool)
        .await?;
    let mut conn = pool.acquire().await?;
    ensure!(!tauri_result(pin_banco::redefinir_com_codigo(&mut conn, perfil, empresa_a, usado, "1593").await, "RPC")?, "código usado");
    ensure!(!tauri_result(pin_banco::redefinir_com_codigo(&mut conn, admin, empresa_a, usado, "1593").await, "RPC")?, "código de outro perfil");
    drop(conn);
    tauri_result(auth::lock_sensitive_access().await, "bloquear sessão")?;
    Ok(())
}

async fn cenario_recuperacao(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let (host, port, database, username, password) = parse_db_url(&database_url()?)?;
    let perfil = criar_perfil(pool, "recuperacao", EMPRESA_A, "ADMIN", &[auth::PERMISSION_MANAGE_PROFILES]).await?;
    definir(pool, perfil, empresa_a, "2468").await?;

    auth::redefinir_pin_via_db(host.clone(), port, database.clone(), username.clone(), "senha_errada".into(), perfil, "5862".into())
        .await
        .expect_err("credenciais erradas");
    ensure!(verificar(pool, perfil, empresa_a, "2468").await? == pin_banco::Verificacao::Certo, "credencial errada não troca o PIN");

    tauri_result(
        auth::redefinir_pin_via_db(host, port, database, username, password, perfil, "5862".into()).await,
        "recuperação com credenciais válidas",
    )?;
    ensure!(auth::load_profile_pin(perfil).ok().flatten().is_none(), "nada vai para o keyring");
    ensure!(linha(pool, perfil).await?.map(|l| l.0) == Some("RECUPERACAO".into()), "origem RECUPERACAO");
    ensure!(verificar(pool, perfil, empresa_a, "5862").await? == pin_banco::Verificacao::Certo, "PIN recuperado vale");
    let auditado: i64 = sqlx::query_scalar("SELECT count(*) FROM security_audit_log WHERE profile_id = $1 AND event_type = 'PIN_DB_RECUPERADO'")
        .bind(perfil)
        .fetch_one(pool)
        .await?;
    ensure!(auditado == 1, "recuperação auditada");
    Ok(())
}

/// Os comandos do app com a flag ligada: criar perfil com PIN, trocar de perfil, desbloquear,
/// confirmar o PIN do administrador e trocar o próprio PIN, tudo pelo banco e sem keyring.
async fn cenario_comandos(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let admin = criar_perfil(pool, "admin comandos", EMPRESA_A, "ADMIN", &[auth::PERMISSION_MANAGE_PROFILES]).await?;
    definir(pool, admin, empresa_a, "2468").await?;
    sessao(admin, "ADMIN", &[auth::PERMISSION_MANAGE_PROFILES])?;

    let resumo_admin = auth::SecurityProfileSummary { id: admin, nome: format!("{NOME} admin comandos"), role: "ADMIN".into(), ..Default::default() };
    tauri_result(auth::confirm_authenticated_profile_pin(&resumo_admin, "2468").await, "confirmação do admin")?;
    let erro = auth::confirm_authenticated_profile_pin(&resumo_admin, "1357").await.expect_err("confirmação errada");
    ensure!(erro.contains("inválido"), "confirmação errada: {erro}");
    ensure!(linha(pool, admin).await?.map(|l| l.2) == Some(1), "a confirmação errada conta no banco");

    let status = tauri_result(
        auth::create_security_profile(
            auth::SecurityProfileInput {
                nome: format!("{NOME} criado banco"),
                role: "TECNICO".into(),
                permissions: vec![],
                email_profissional: Some("criado.banco@example.test".into()),
                atende_tecnico: false,
            },
            "4826".into(),
        )
        .await,
        "criar perfil com PIN (flag ligada)",
    )?;
    let criado = status.profiles.iter().find(|p| p.nome == format!("{NOME} criado banco")).ok_or_else(|| anyhow!("perfil criado ausente"))?.id;
    ensure!(status.profiles.iter().any(|p| p.id == criado && p.pin_configured), "o status lê o PIN do banco");
    ensure!(auth::load_profile_pin(criado).ok().flatten().is_none(), "nada no keyring");
    ensure!(linha(pool, criado).await?.map(|l| l.0) == Some("DEFINIDO".into()), "PIN no banco");
    let atualizado_por: Option<i32> = sqlx::query_scalar("SELECT atualizado_por_profile_id FROM autoos_privado.pins_perfil WHERE profile_id = $1")
        .bind(criado)
        .fetch_one(pool)
        .await?;
    ensure!(atualizado_por == Some(admin), "ator registrado");

    let erro = auth::set_active_security_profile(criado, "1357".into(), None).await.expect_err("troca com PIN errado");
    ensure!(erro.contains("inválido"), "troca errada: {erro}");
    let status = tauri_result(auth::set_active_security_profile(criado, "4826".into(), None).await, "troca com PIN do banco")?;
    ensure!(status.unlocked && status.active_profile_id == Some(criado) && status.pin_configured, "troca abre a sessão");

    let preparo = tauri_result(auth::preparar_desbloqueio().await, "preparar desbloqueio")?;
    ensure!(preparo.pin_configured && !preparo.keyring_bloqueado, "preparo lê o banco");

    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    auth::unlock_sensitive_access("1357".into()).await.expect_err("desbloqueio errado");
    let status = tauri_result(auth::unlock_sensitive_access("4826".into()).await, "desbloqueio certo")?;
    ensure!(status.unlocked, "desbloqueio pelo banco");
    ensure!(linha(pool, criado).await?.map(|l| l.2) == Some(0), "sucesso zera");
    auth::unlock_session_without_pin().await.expect_err("perfil com PIN no banco não entra sem PIN");

    // Troca do próprio PIN pedindo o atual.
    auth::configure_sensitive_pin("7391".into(), Some("1357".into())).await.expect_err("PIN atual errado");
    tauri_result(auth::configure_sensitive_pin("7391".into(), Some("4826".into())).await, "troca do próprio PIN")?;
    ensure!(verificar(pool, criado, empresa_a, "7391").await? == pin_banco::Verificacao::Certo, "PIN trocado");
    ensure!(linha(pool, criado).await?.map(|l| l.1) == Some(2), "versão 2");
    ensure!(auth::load_profile_pin(criado).ok().flatten().is_none(), "a troca não vai para o keyring");

    // Bloqueio central vale nos comandos.
    for _ in 0..5 {
        let _ = auth::unlock_sensitive_access("0000".into()).await;
    }
    let erro = auth::unlock_sensitive_access("7391".into()).await.expect_err("bloqueado");
    ensure!(erro.contains("Muitas tentativas"), "bloqueio no comando: {erro}");
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    Ok(())
}

/// anon/authenticated (criados aqui se faltarem) não leem a tabela nem executam as RPCs, mesmo se
/// alguém lhes der USAGE no schema por engano.
async fn cenario_rls(pool: &PgPool) -> Result<()> {
    sqlx::raw_sql(
        "DO $$ BEGIN
             IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN CREATE ROLE anon NOLOGIN; END IF;
             IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN CREATE ROLE authenticated NOLOGIN; END IF;
         END $$;",
    )
    .execute(pool)
    .await?;
    // Reaplica o SQL da 0073 com os papéis existindo (idempotente): cobre o caminho dos REVOKE.
    sqlx::raw_sql(MIGRATION_0073).execute(pool).await.context("reaplicar 0073")?;

    for (papel, conceder_usage, assumir_papel) in [
        ("anon", "GRANT USAGE ON SCHEMA autoos_privado TO anon", "SET LOCAL ROLE anon"),
        ("authenticated", "GRANT USAGE ON SCHEMA autoos_privado TO authenticated", "SET LOCAL ROLE authenticated"),
    ] {
        for usage in [false, true] {
            let mut tx = pool.begin().await?;
            if usage {
                sqlx::raw_sql(conceder_usage).execute(&mut *tx).await?;
            }
            sqlx::raw_sql(assumir_papel).execute(&mut *tx).await?;
            for consulta in [
                "SELECT count(*) FROM autoos_privado.pins_perfil",
                "SELECT * FROM autoos_privado.autoos_pin_status(1, 1)",
                "SELECT * FROM autoos_privado.autoos_pin_verificar(1, 1, 1, 'x')",
                "SELECT autoos_privado.autoos_pin_definir(1, 1, 'x', 'DEFINIDO', NULL)",
                "SELECT autoos_privado.autoos_pin_migrar_hash(1, 1, 'x')",
                "SELECT autoos_privado.autoos_pin_redefinir_com_codigo(1, 1, 1, 'x')",
                "SELECT * FROM autoos_privado.autoos_pin_perfis_com_pin(1)",
            ] {
                sqlx::raw_sql("SAVEPOINT s").execute(&mut *tx).await?;
                let erro = sqlx::raw_sql(consulta).execute(&mut *tx).await.err();
                let negado = matches!(&erro, Some(sqlx::Error::Database(e)) if e.code().as_deref() == Some("42501"));
                ensure!(negado, "{papel} (usage={usage}) não pode: {consulta} → {erro:?}");
                sqlx::raw_sql("ROLLBACK TO SAVEPOINT s").execute(&mut *tx).await?;
            }
            tx.rollback().await?;
        }
    }
    let rls: bool = sqlx::query_scalar("SELECT relrowsecurity FROM pg_class WHERE oid = 'autoos_privado.pins_perfil'::regclass")
        .fetch_one(pool)
        .await?;
    ensure!(rls, "RLS ligado na tabela");
    let politicas: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_policies WHERE schemaname = 'autoos_privado' AND tablename = 'pins_perfil'")
        .fetch_one(pool)
        .await?;
    ensure!(politicas == 0, "nenhuma política: só o dono passa");
    Ok(())
}

fn input_perfil(sufixo: &str) -> auth::SecurityProfileInput {
    auth::SecurityProfileInput {
        nome: format!("{NOME} {sufixo}"),
        role: "TECNICO".into(),
        permissions: vec![],
        email_profissional: Some(format!("{}@example.test", sufixo.replace(' ', "."))),
        atende_tecnico: false,
    }
}

/// Deixa o perfil selecionado e bloqueado, como na tela de entrar depois do bloqueio.
async fn selecionar_bloqueado(profile_id: i32) -> Result<()> {
    sessao(profile_id, "TECNICO", &[])?;
    tauri_result(auth::lock_sensitive_access().await, "bloquear sessão")?;
    Ok(())
}

/// Troca de perfil: o PIN que está só neste computador vai ao banco no primeiro uso certo. PIN
/// errado não migra nada (conta no contador em memória). O keyring fica intacto.
async fn cenario_migracao_na_troca_de_perfil(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let perfil = criar_perfil(pool, "migra troca", EMPRESA_A, "TECNICO", &[]).await?;
    let local = phc("8642");
    gravar_local(perfil, &local)?;

    let status = tauri_result(auth::get_sensitive_access_status().await, "status")?;
    ensure!(
        status.profiles.iter().any(|p| p.id == perfil && p.pin_configured),
        "o perfil com PIN só neste computador aparece com PIN (vai migrar)"
    );

    let erro = auth::set_active_security_profile(perfil, "1357".into(), None).await.expect_err("PIN errado");
    ensure!(erro.contains("inválido"), "PIN errado na troca: {erro}");
    ensure!(linha(pool, perfil).await?.is_none(), "PIN errado não migra");

    let status = tauri_result(auth::set_active_security_profile(perfil, "8642".into(), None).await, "troca com o PIN local")?;
    ensure!(status.unlocked && status.active_profile_id == Some(perfil), "a troca abre a sessão como antes");
    let (origem, versao, tentativas, bloqueado) = linha(pool, perfil).await?.ok_or_else(|| anyhow!("não migrou"))?;
    ensure!(origem == "MIGRADO" && versao == 1 && tentativas == 0 && !bloqueado, "linha migrada: {origem} {versao} {tentativas} {bloqueado}");
    ensure!(verificar(pool, perfil, empresa_a, "8642").await? == pin_banco::Verificacao::Certo, "o PIN local vale no banco");
    ensure!(hash_local(perfil).as_deref() == Some(local.as_str()), "o keyring fica intacto");
    let auditado: i64 = sqlx::query_scalar("SELECT count(*) FROM security_audit_log WHERE profile_id = $1 AND event_type = 'PIN_DB_MIGRADO'")
        .bind(perfil)
        .fetch_one(pool)
        .await?;
    ensure!(auditado == 1, "migração auditada pela RPC");

    // Depois de migrado, o banco decide: trocar o PIN no banco faz o local deixar de valer.
    definir(pool, perfil, empresa_a, "7391").await?;
    let status = tauri_result(auth::set_active_security_profile(perfil, "7391".into(), None).await, "troca com o PIN do banco")?;
    ensure!(status.unlocked, "PIN do banco vale");
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    Ok(())
}

/// Desbloqueio do perfil já selecionado: mesma migração, e o preparo da tela de entrar mostra o
/// perfil com PIN (para pedir o PIN, não criar um).
async fn cenario_migracao_no_desbloqueio(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let perfil = criar_perfil(pool, "migra desbloqueio", EMPRESA_A, "TECNICO", &[]).await?;
    let local = phc("5274");
    gravar_local(perfil, &local)?;
    selecionar_bloqueado(perfil).await?;

    let preparo = tauri_result(auth::preparar_desbloqueio().await, "preparar desbloqueio")?;
    ensure!(preparo.active_profile_id == perfil && preparo.pin_configured && !preparo.keyring_bloqueado, "preparo com PIN pendente: {preparo:?}");
    auth::unlock_session_without_pin().await.expect_err("PIN só neste computador não entra sem PIN");

    auth::unlock_sensitive_access("1357".into()).await.expect_err("desbloqueio errado");
    ensure!(linha(pool, perfil).await?.is_none(), "PIN errado não migra");
    let status = tauri_result(auth::unlock_sensitive_access("5274".into()).await, "desbloqueio certo")?;
    ensure!(status.unlocked && status.pin_configured, "desbloqueio abre a sessão");
    ensure!(linha(pool, perfil).await?.map(|l| (l.0, l.2)) == Some(("MIGRADO".into(), 0)), "migrado com contador zerado");
    ensure!(verificar(pool, perfil, empresa_a, "5274").await? == pin_banco::Verificacao::Certo, "vale no banco");
    ensure!(hash_local(perfil).as_deref() == Some(local.as_str()), "o keyring fica intacto");

    // Já no banco: o próximo desbloqueio confere só no servidor e o erro conta no banco.
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    auth::unlock_sensitive_access("1357".into()).await.expect_err("errado no banco");
    ensure!(linha(pool, perfil).await?.map(|l| l.2) == Some(1), "erro contado no banco");
    tauri_result(auth::unlock_sensitive_access("5274".into()).await, "certo no banco")?;
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    Ok(())
}

/// SHA-256 legado no keyring: confere localmente, é regravado em Argon2 e o Argon2 vai ao banco.
async fn cenario_migracao_legado(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let perfil = criar_perfil(pool, "migra legado", EMPRESA_A, "TECNICO", &[]).await?;
    gravar_local(perfil, &sha256_legado("3859"))?;

    tauri_result(auth::set_active_security_profile(perfil, "3859".into(), None).await, "troca com PIN legado")?;
    ensure!(linha(pool, perfil).await?.map(|l| l.0) == Some("MIGRADO".into()), "o legado migrou");
    ensure!(verificar(pool, perfil, empresa_a, "3859").await? == pin_banco::Verificacao::Certo, "o PIN legado vale no banco");
    // PR 3: com a flag ligada o keyring não recebe gravação nenhuma; o legado fica como estava.
    ensure!(hash_local(perfil) == Some(sha256_legado("3859")), "o keyring fica intacto (sem regravar o legado)");
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    Ok(())
}

async fn cenario_troca_do_pin_local(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let perfil = criar_perfil(pool, "troca pin local", EMPRESA_A, "TECNICO", &[]).await?;
    let local = phc("7942");
    gravar_local(perfil, &local)?;
    sessao(perfil, "TECNICO", &[])?;

    auth::configure_sensitive_pin("5239".into(), Some("0000".into())).await.expect_err("PIN local errado");
    ensure!(linha(pool, perfil).await?.is_none(), "PIN errado não migra");
    tauri_result(auth::configure_sensitive_pin("5239".into(), Some("7942".into())).await, "troca com PIN local certo")?;
    ensure!(verificar(pool, perfil, empresa_a, "5239").await? == pin_banco::Verificacao::Certo, "novo PIN vale no banco");
    ensure!(linha(pool, perfil).await?.map(|l| l.1) == Some(2), "a troca sucedeu a migração");
    ensure!(hash_local(perfil).as_deref() == Some(local.as_str()), "keyring intacto depois da troca");
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    Ok(())
}

/// O primeiro vence: a "máquina 1" migra o PIN dela; na "máquina 2" (outro PIN no keyring) o PIN
/// antigo é recusado com a mensagem de conflito e a tentativa conta. O reset por código vale nas
/// duas máquinas.
async fn cenario_conflito_e_reset(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let admin = criar_perfil(pool, "admin conflito", EMPRESA_A, "ADMIN", &[auth::PERMISSION_MANAGE_PROFILES]).await?;
    let perfil = criar_perfil(pool, "conflito", EMPRESA_A, "TECNICO", &[]).await?;
    let maquina_1 = phc("2468");
    let maquina_2 = phc("1593");

    gravar_local(perfil, &maquina_1)?;
    tauri_result(auth::set_active_security_profile(perfil, "2468".into(), None).await, "máquina 1 migra")?;
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    ensure!(linha(pool, perfil).await?.map(|l| l.0) == Some("MIGRADO".into()), "máquina 1 migrou");

    // Máquina 2: o keyring dela tem outro PIN para o mesmo perfil.
    gravar_local(perfil, &maquina_2)?;
    let erro = auth::set_active_security_profile(perfil, "1593".into(), None).await.expect_err("PIN da máquina 2");
    ensure!(erro.contains("O seu PIN mudou") && erro.contains("código"), "mensagem de conflito: {erro}");
    ensure!(!erro.contains("hash") && !erro.contains("keyring") && !erro.contains("banco"), "sem jargão: {erro}");
    ensure!(linha(pool, perfil).await?.map(|l| l.2) == Some(1), "a tentativa de conflito conta no bloqueio");
    ensure!(linha(pool, perfil).await?.map(|l| l.1) == Some(1), "o segundo não substitui o primeiro");
    let conflito: i64 = sqlx::query_scalar("SELECT count(*) FROM security_audit_log WHERE profile_id = $1 AND event_type = 'PIN_DB_CONFLITO_LOCAL'")
        .bind(perfil)
        .fetch_one(pool)
        .await?;
    ensure!(conflito == 1, "conflito auditado");
    // Mesmo conflito no desbloqueio.
    selecionar_bloqueado(perfil).await?;
    let erro = auth::unlock_sensitive_access("1593".into()).await.expect_err("PIN da máquina 2 no desbloqueio");
    ensure!(erro.contains("O seu PIN mudou"), "conflito no desbloqueio: {erro}");
    // PIN qualquer errado continua sendo "inválido", não conflito.
    let erro = auth::unlock_sensitive_access("7777".into()).await.expect_err("PIN errado comum");
    ensure!(!erro.contains("O seu PIN mudou"), "erro comum não é conflito: {erro}");
    // Na máquina 2, o PIN da máquina 1 entra; o keyring dela fica como estava.
    let status = tauri_result(auth::unlock_sensitive_access("2468".into()).await, "máquina 2 com o PIN do banco")?;
    ensure!(status.unlocked, "o PIN que venceu entra na máquina 2");
    ensure!(hash_local(perfil).as_deref() == Some(maquina_2.as_str()), "keyring da máquina 2 intacto");
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;

    // Reset por código (feito na máquina 2): o PIN novo vale nas duas.
    let pin_admin_local = phc("6824");
    gravar_local(admin, &pin_admin_local)?;
    sessao(admin, "ADMIN", &[auth::PERMISSION_MANAGE_PROFILES])?;
    let codigo = tauri_result(auth::gerar_codigo_primeiro_acesso(perfil, "6824".into()).await, "emitir código")?.codigo;
    ensure!(linha(pool, admin).await?.map(|l| l.0) == Some("MIGRADO".into()), "PIN do admin migra na confirmação");
    ensure!(hash_local(admin).as_deref() == Some(pin_admin_local.as_str()), "keyring do admin intacto");
    tauri_result(auth::ativar_perfil_com_codigo(perfil, codigo, "8264".into(), "8264".into()).await, "reset por código")?;
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    ensure!(hash_local(perfil).as_deref() == Some(maquina_2.as_str()), "o reset não mexe no keyring");
    for (nome, local) in [("máquina 1", &maquina_1), ("máquina 2", &maquina_2)] {
        gravar_local(perfil, local)?;
        let status = tauri_result(auth::set_active_security_profile(perfil, "8264".into(), None).await, nome)?;
        ensure!(status.unlocked, "PIN do reset vale na {nome}");
        tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    }
    ensure!(verificar(pool, perfil, empresa_a, "8264").await? == pin_banco::Verificacao::Certo, "PIN do reset no banco");
    Ok(())
}

/// Sem PIN no banco nem neste computador: a mensagem leva ao código do administrador; perfil sem
/// exigência continua entrando sem PIN.
async fn cenario_sem_pin(pool: &PgPool) -> Result<()> {
    let perfil = criar_perfil(pool, "sem pin", EMPRESA_A, "TECNICO", &[]).await?;
    let status = tauri_result(auth::get_sensitive_access_status().await, "status")?;
    ensure!(status.profiles.iter().any(|p| p.id == perfil && !p.pin_configured), "sem PIN em lugar nenhum");
    let erro = auth::set_active_security_profile(perfil, "2468".into(), None).await.expect_err("sem PIN");
    ensure!(erro.contains("código de acesso") && erro.contains("administrador"), "mensagem do código: {erro}");
    selecionar_bloqueado(perfil).await?;
    let erro = auth::unlock_sensitive_access("2468".into()).await.expect_err("desbloqueio sem PIN");
    ensure!(erro.contains("código de acesso"), "desbloqueio sem PIN: {erro}");
    ensure!(linha(pool, perfil).await?.is_none(), "nada gravado");

    let livre = criar_perfil(pool, "sem pin livre", EMPRESA_A, "TECNICO", &[]).await?;
    sqlx::query("UPDATE security_profiles SET pin_required = false WHERE id = $1").bind(livre).execute(pool).await?;
    selecionar_bloqueado(livre).await?;
    let status = tauri_result(auth::unlock_session_without_pin().await, "perfil sem exigência")?;
    ensure!(status.unlocked, "perfil sem exigência entra sem PIN como antes");
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    Ok(())
}

async fn cenario_cofre_indisponivel(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let pendente = criar_perfil(pool, "cofre indisponivel", EMPRESA_A, "TECNICO", &[]).await?;
    let com_pin = criar_perfil(pool, "usa pin do banco", EMPRESA_A, "TECNICO", &[]).await?;
    // Uma entrada ilegível faz a passagem pelo cofre falhar, em vez de indicar ausência de PIN.
    entrada_local(pendente).set_password("entrada ilegível")?;
    definir(pool, com_pin, empresa_a, "5937").await?;
    selecionar_bloqueado(pendente).await?;
    let preparo = tauri_result(auth::preparar_desbloqueio().await, "preparo do perfil sem PIN no banco")?;
    ensure!(preparo.keyring_bloqueado, "perfil sem PIN no banco depende do cofre");
    let erro = auth::unlock_sensitive_access("5937".into()).await.expect_err("cofre indisponível");
    ensure!(erro.contains("código de acesso"), "saída pelo código do administrador: {erro}");

    let status = tauri_result(auth::set_active_security_profile(com_pin, "5937".into(), None).await, "trocar para PIN do banco")?;
    ensure!(status.unlocked && status.keyring_bloqueado, "o cofre indisponível não impede o acesso pelo banco");
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    let preparo = tauri_result(auth::preparar_desbloqueio().await, "preparo do perfil com PIN no banco")?;
    ensure!(preparo.pin_configured && !preparo.keyring_bloqueado, "perfil com PIN no banco dispensa o cofre");
    tauri_result(auth::unlock_sensitive_access("5937".into()).await, "desbloquear pelo banco")?;
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    limpar_keyring(pendente);
    Ok(())
}

/// Bloqueio central: o PIN atual errado na troca do próprio PIN, o PIN do administrador errado ao
/// editar e ao excluir perfil e a confirmação em lote somam no mesmo contador do banco.
async fn cenario_bloqueio_nos_comandos(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let admin = criar_perfil(pool, "admin bloqueio", EMPRESA_A, "ADMIN", &[auth::PERMISSION_MANAGE_PROFILES]).await?;
    let alvo = criar_perfil(pool, "alvo bloqueio", EMPRESA_A, "TECNICO", &[]).await?;
    definir(pool, admin, empresa_a, "2468").await?;
    sessao(admin, "ADMIN", &[auth::PERMISSION_MANAGE_PROFILES])?;
    let (host, port, database, username, password) = parse_db_url(&database_url()?)?;

    auth::configure_sensitive_pin("7391".into(), Some("0000".into())).await.expect_err("PIN atual errado 1");
    auth::configure_sensitive_pin("7391".into(), Some("0001".into())).await.expect_err("PIN atual errado 2");
    ensure!(linha(pool, admin).await?.map(|l| l.2) == Some(2), "troca do próprio PIN conta no banco");
    let erro = auth::update_security_profile(alvo, input_perfil("alvo bloqueio"), "0000".into()).await.expect_err("admin errado ao editar");
    ensure!(erro.contains("inválido"), "editar: {erro}");
    let erro = auth::deletar_perfil(alvo, "0000".into(), username, password, host, port, database).await.expect_err("admin errado ao excluir");
    ensure!(erro.contains("inválido"), "excluir: {erro}");
    ensure!(linha(pool, admin).await?.map(|l| l.2) == Some(4), "editar e excluir contam no banco");
    let resumo_admin = auth::SecurityProfileSummary { id: admin, nome: format!("{NOME} admin bloqueio"), role: "ADMIN".into(), ..Default::default() };
    let erro = auth::confirm_authenticated_profile_pin(&resumo_admin, "0000").await.expect_err("5º erro");
    ensure!(linha(pool, admin).await?.map(|l| l.3) == Some(true), "o 5º erro bloqueia ({erro})");

    let erro = auth::update_security_profile(alvo, input_perfil("alvo bloqueio"), "2468".into()).await.expect_err("bloqueado");
    ensure!(erro.contains("Muitas tentativas") && erro.contains(" às "), "bloqueio com horário: {erro}");
    let erro = auth::configure_sensitive_pin("7391".into(), Some("2468".into())).await.expect_err("bloqueado na troca");
    ensure!(erro.contains("Muitas tentativas"), "troca bloqueada: {erro}");
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    let erro = auth::set_active_security_profile(admin, "2468".into(), None).await.expect_err("bloqueado na troca de perfil");
    ensure!(erro.contains("Muitas tentativas"), "troca de perfil bloqueada: {erro}");
    Ok(())
}

/// PR 3: depois de migrado, o keyring deixa de ser a fonte. Com a entrada apagada o perfil continua
/// com PIN e entra pelo banco; com outro PIN gravado nela, esse PIN não abre nada (conflito).
async fn cenario_keyring_nao_decide_depois_de_migrar(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let perfil = criar_perfil(pool, "keyring nao decide", EMPRESA_A, "TECNICO", &[]).await?;
    gravar_local(perfil, &phc("6158"))?;
    selecionar_bloqueado(perfil).await?;
    tauri_result(auth::unlock_sensitive_access("6158".into()).await, "desbloqueio que migra")?;
    ensure!(linha(pool, perfil).await?.map(|l| l.0) == Some("MIGRADO".into()), "migrou");
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;

    limpar_keyring(perfil);
    let status = tauri_result(auth::get_sensitive_access_status().await, "status sem PIN local")?;
    ensure!(status.profiles.iter().any(|p| p.id == perfil && p.pin_configured), "sem PIN local o perfil continua com PIN (banco)");
    let preparo = tauri_result(auth::preparar_desbloqueio().await, "preparo sem PIN local")?;
    ensure!(preparo.pin_configured && !preparo.keyring_bloqueado, "preparo lê o banco: {preparo:?}");
    tauri_result(auth::unlock_sensitive_access("6158".into()).await, "desbloqueio sem PIN local")?;
    ensure!(hash_local(perfil).is_none(), "o desbloqueio não regrava o keyring");
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;

    gravar_local(perfil, &phc("9417"))?;
    let erro = auth::unlock_sensitive_access("9417".into()).await.expect_err("o PIN do keyring não vale");
    ensure!(erro.contains("O seu PIN mudou"), "conflito com o keyring: {erro}");
    ensure!(linha(pool, perfil).await?.map(|l| l.2) == Some(1), "a tentativa conta no banco");
    ensure!(verificar(pool, perfil, empresa_a, "6158").await? == pin_banco::Verificacao::Certo, "o banco continua com o PIN migrado");
    tauri_result(auth::unlock_sensitive_access("6158".into()).await, "PIN do banco")?;
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    limpar_keyring(perfil);
    Ok(())
}

/// PR 3: com a flag ligada, excluir um perfil apaga a linha do banco (cascata) e o PIN local dele.
async fn cenario_exclusao_apaga_pin_local(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let admin = criar_perfil(pool, "admin exclusao", EMPRESA_A, "ADMIN", &[auth::PERMISSION_MANAGE_PROFILES]).await?;
    let alvo = criar_perfil(pool, "alvo exclusao", EMPRESA_A, "TECNICO", &[]).await?;
    definir(pool, admin, empresa_a, "2468").await?;
    definir(pool, alvo, empresa_a, "5937").await?;
    gravar_local(alvo, &phc("5937"))?;
    sessao(admin, "ADMIN", &[auth::PERMISSION_MANAGE_PROFILES])?;
    let (host, port, database, username, password) = parse_db_url(&database_url()?)?;

    ensure!(
        tauri_result(auth::deletar_perfil(alvo, "2468".into(), username, password, host, port, database).await, "excluir perfil")?,
        "perfil excluído"
    );
    ensure!(linha(pool, alvo).await?.is_none(), "a linha do PIN saiu em cascata");
    ensure!(hash_local(alvo).is_none(), "o PIN local do perfil excluído saiu do keyring");
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    Ok(())
}

/// PR 3: por que o keyring não é apagado depois da migração. Desligar a flag de volta encontra o
/// keyring como estava (o PIN de antes vale, contador em memória) e não mexe na tabela; ao religar,
/// vale de novo o banco.
async fn cenario_volta_da_flag(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let perfil = criar_perfil(pool, "volta da flag", EMPRESA_A, "TECNICO", &[]).await?;
    let local = phc("3826");
    gravar_local(perfil, &local)?;
    tauri_result(auth::set_active_security_profile(perfil, "3826".into(), None).await, "troca que migra")?;
    ensure!(linha(pool, perfil).await?.map(|l| l.0) == Some("MIGRADO".into()), "migrou");
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;

    definir_flag(pool, false).await?;
    let resultado = async {
        let antes = linha(pool, perfil).await?;
        let preparo = tauri_result(auth::preparar_desbloqueio().await, "preparo com a flag desligada")?;
        ensure!(preparo.pin_configured, "com a flag desligada o PIN vem do keyring");
        auth::unlock_sensitive_access("1357".into()).await.expect_err("PIN errado com a flag desligada");
        tauri_result(auth::unlock_sensitive_access("3826".into()).await, "desbloqueio pelo keyring")?;
        ensure!(hash_local(perfil).as_deref() == Some(local.as_str()), "keyring intacto");
        ensure!(linha(pool, perfil).await? == antes, "com a flag desligada a tabela não muda (nem o contador)");
        tauri_result(auth::lock_sensitive_access().await, "bloquear")
    }
    .await;
    definir_flag(pool, true).await?;
    resultado?;

    definir(pool, perfil, empresa_a, "7154").await?;
    auth::unlock_sensitive_access("3826".into()).await.expect_err("religada, o PIN antigo do keyring não vale");
    tauri_result(auth::unlock_sensitive_access("7154".into()).await, "religada, vale o banco")?;
    tauri_result(auth::lock_sensitive_access().await, "bloquear")?;
    limpar_keyring(perfil);
    Ok(())
}

/// Sem banco, nada desbloqueia, mesmo com o PIN certo guardado neste computador. Fecha o pool do
/// app: tem de ser o último cenário.
async fn cenario_sem_banco(pool: &PgPool) -> Result<()> {
    let empresa_a = empresa(pool, EMPRESA_A).await?;
    let perfil = criar_perfil(pool, "sem banco", EMPRESA_A, "TECNICO", &[]).await?;
    gravar_local(perfil, &phc("4826"))?;
    definir(pool, perfil, empresa_a, "4826").await?;
    selecionar_bloqueado(perfil).await?;

    // Banco inalcançável: a mensagem diz que o PIN local não vale.
    let inalcancavel = PgPoolOptions::new()
        .acquire_timeout(std::time::Duration::from_secs(2))
        .connect_lazy_with(sqlx::postgres::PgConnectOptions::new().host("127.0.0.1").port(1).username("ninguem").database("nada"));
    let erro = pin_banco::verificar(&inalcancavel, perfil, empresa_a, "4826").await.expect_err("sem banco");
    ensure!(erro.contains("Sem conexão com o banco"), "mensagem sem banco: {erro}");

    db::get_pool().await.map_err(|e| anyhow!(e))?.close().await;
    auth::unlock_sensitive_access("4826".into()).await.expect_err("sem banco não desbloqueia");
    auth::set_active_security_profile(perfil, "4826".into(), None).await.expect_err("sem banco não troca de perfil");
    auth::unlock_session_without_pin().await.expect_err("sem banco não entra sem PIN");
    ensure!(auth::current_session_profile().map_err(|e| anyhow!(e))?.is_none(), "nenhuma sessão aberta");
    Ok(())
}
