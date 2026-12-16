//! PIN de cada perfil no banco (migration 0073, flag `configuracoes_sistema.pin_no_banco`) com
//! PostgreSQL real.
//!
//! Cobre: definir/verificar; erro conta tentativa; 5 erros bloqueiam 15 min em todas as "máquinas"
//! (dois pools independentes); sucesso zera; isolamento entre empresas; migração "primeiro vence";
//! nenhuma RPC devolve hash; reset por código de uso único (expira, vale uma vez, conta palpites);
//! recuperação com as credenciais do banco; RLS/REVOKE para anon/authenticated (os papéis são
//! criados aqui se não existirem); flag desligada = keyring como antes e tabela intocada.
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
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let limpeza = limpar(&pool).await;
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

    // Pelo comando do PR 2: lê o PHC do keyring deste computador.
    let local = criar_perfil(pool, "migracao keyring", EMPRESA_A, "TECNICO", &[]).await?;
    ensure!(tauri_result(auth::migrar_pin_local_para_o_banco(local).await, "sem PIN local")?.is_none(), "sem PIN local, nada a migrar");
    tauri_result(auth::store_profile_pin(local, "8642"), "PIN local")?;
    let migrado = tauri_result(auth::migrar_pin_local_para_o_banco(local).await, "migrar keyring")?;
    ensure!(migrado == Some(pin_banco::Migracao::Gravado), "o PIN local foi para o banco");
    ensure!(verificar(pool, local, empresa_a, "8642").await? == pin_banco::Verificacao::Certo, "o PIN local vale no banco");
    let de_novo = tauri_result(auth::migrar_pin_local_para_o_banco(local).await, "migrar de novo")?;
    ensure!(de_novo == Some(pin_banco::Migracao::Existente), "segunda migração não muda nada");
    limpar_keyring(local);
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
