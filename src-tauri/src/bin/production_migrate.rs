use anyhow::{ensure, Context, Result};
use sqlx::{
    migrate::Migrator,
    postgres::{PgPool, PgPoolOptions},
};
use std::time::Duration;
use url::Url;

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

const REQUIRED_PROMOTION_MIGRATIONS: [i64; 38] = [27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 67];
const EXPECTED_MIGRATION_COUNT: usize = 64;
// Fonte única das versões reservadas, compartilhada com check-sqlx-migrations.mjs e verify-estoque-seed.sh.
const RESERVED_MIGRATION_VERSIONS_FILE: &str = include_str!("../../../scripts/sqlx-reserved-migrations.txt");
const LAST_REQUIRED_APPLIED_MIGRATION: i64 = 28;

fn required_env(name: &str) -> Result<String> {
    std::env::var(name)
        .with_context(|| format!("variável obrigatória ausente: {name}"))
        .and_then(|value| {
            ensure!(
                !value.trim().is_empty(),
                "variável obrigatória vazia: {name}"
            );
            Ok(value)
        })
}

/// Confirmação do destino, não é segredo.
/// SHA-256 de `host|user` em hex minúsculo, sem newline — a mesma saída de
/// `printf '%s|%s' HOST USER | sha256sum`. Quem conhece o host e o usuário
/// recalcula o valor; a credencial continua somente na URL.
fn target_fingerprint(host: &str, user: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(format!("{host}|{user}").as_bytes()))
}

fn validate_production_target() -> Result<String> {
    ensure!(
        std::env::var("AUTOOS_MIGRATION_MODE").ok().as_deref() == Some("production"),
        "AUTOOS_MIGRATION_MODE=production é obrigatório"
    );
    ensure!(
        required_env("AUTOOS_PRODUCTION_MIGRATIONS_ENABLED")? == "true",
        "produção bloqueada: habilite AUTOOS_PRODUCTION_MIGRATIONS_ENABLED=true após configurar a proteção do ambiente"
    );
    ensure!(
        required_env("AUTOOS_PRODUCTION_MIGRATION_CONFIRM")? == "APLICAR EM PROD",
        "confirmação da implantação de produção ausente"
    );

    let database_url = required_env("AUTOOS_PRODUCTION_MIGRATION_DATABASE_URL")?;
    let expected_host = required_env("AUTOOS_PRODUCTION_DATABASE_HOST")?;
    let expected_user = required_env("AUTOOS_PRODUCTION_DATABASE_USER")?;
    let confirmed_sha = required_env("AUTOOS_PRODUCTION_MIGRATION_CONFIRMED_TARGET_SHA256")?
        .to_ascii_lowercase();
    ensure!(
        confirmed_sha == target_fingerprint(&expected_host, &expected_user),
        "hash de destino confirmado não corresponde ao host/usuário de produção configurados"
    );
    let parsed = Url::parse(&database_url).context("URL de migração de produção inválida")?;

    ensure!(
        matches!(parsed.scheme(), "postgres" | "postgresql"),
        "a conexão de produção precisa usar PostgreSQL"
    );
    ensure!(
        parsed.fragment().is_none(),
        "a URL de produção não pode conter fragmento"
    );
    let host = parsed.host_str().context("URL de produção sem host")?;
    ensure!(
        !host.contains('%') && !expected_host.contains('%'),
        "host de produção inválido"
    );
    ensure!(
        host.ends_with(".pooler.supabase.com") && host.eq_ignore_ascii_case(&expected_host),
        "host da URL não corresponde ao host Supavisor de produção configurado"
    );
    ensure!(
        parsed.port() == Some(5432),
        "a conexão de produção precisa usar Supavisor Session na porta 5432"
    );
    ensure!(
        parsed.path() == "/postgres" && !parsed.path().contains('%'),
        "a conexão de produção precisa apontar para o banco /postgres"
    );
    ensure!(
        !parsed.username().is_empty()
            && !parsed.username().contains('%')
            && !expected_user.contains('%')
            && parsed.username() == expected_user,
        "usuário da URL não corresponde ao usuário de produção configurado"
    );
    ensure!(
        parsed
            .password()
            .is_some_and(|password| !password.is_empty()),
        "a URL de produção precisa conter a credencial PostgreSQL"
    );
    let query_pairs = parsed.query_pairs().collect::<Vec<_>>();
    ensure!(
        query_pairs.len() == 1 && query_pairs[0].0 == "sslmode" && query_pairs[0].1 == "require",
        "a URL de produção aceita somente o parâmetro sslmode=require"
    );

    Ok(database_url)
}

fn reserved_migration_versions() -> Result<Vec<i64>> {
    RESERVED_MIGRATION_VERSIONS_FILE
        .lines()
        .map(|line| line.split('#').next().unwrap_or("").trim())
        .filter(|line| !line.is_empty())
        .map(|line| {
            line.parse::<i64>()
                .with_context(|| format!("linha inválida em sqlx-reserved-migrations.txt: {line}"))
        })
        .collect()
}

fn validate_migration_versions(mut versions: Vec<i64>, expected_count: usize) -> Result<()> {
    let reserved = reserved_migration_versions()?;
    versions.sort_unstable();

    for pair in versions.windows(2) {
        ensure!(
            pair[0] != pair[1],
            "versão SQLx {:04} duplicada no build; confira colisões de migrations entre branches",
            pair[0]
        );
    }

    ensure!(
        versions.len() == expected_count,
        "conjunto SQLx incompleto ou inesperado: esperadas {expected_count} migrations, encontradas {}",
        versions.len()
    );
    ensure!(versions.iter().all(|version| *version > 0), "versão SQLx precisa ser positiva");
    for expected in 1..=versions.last().copied().unwrap_or(0) {
        ensure!(
            versions.binary_search(&expected).is_ok() || reserved.contains(&expected),
            "sequência SQLx inválida: migration {expected:04} ausente e não reservada"
        );
    }
    Ok(())
}

fn validate_migration_set() -> Result<()> {
    validate_migration_versions(
        MIGRATOR.iter().map(|migration| migration.version).collect(),
        EXPECTED_MIGRATION_COUNT,
    )
}

fn require_expected_migrations() -> Result<()> {
    for version in REQUIRED_PROMOTION_MIGRATIONS {
        ensure!(
            MIGRATOR
                .iter()
                .any(|migration| migration.version == version),
            "migration SQLx {version:04} não está presente neste build"
        );
    }
    Ok(())
}

async fn require_established_history(pool: &PgPool) -> Result<()> {
    let history_exists: bool =
        sqlx::query_scalar("SELECT to_regclass('public._sqlx_migrations') IS NOT NULL")
            .fetch_one(pool)
            .await
            .context("não foi possível verificar o histórico SQLx de produção")?;
    ensure!(
        history_exists,
        "banco de produção sem histórico SQLx; a implantação foi interrompida"
    );

    let expected_versions_applied: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS (
             SELECT expected.version
               FROM generate_series(1, $1) AS expected(version)
               LEFT JOIN public._sqlx_migrations AS applied
                 ON applied.version = expected.version AND applied.success = true
              WHERE applied.version IS NULL
         )",
    )
    .bind(LAST_REQUIRED_APPLIED_MIGRATION)
    .fetch_one(pool)
    .await
    .with_context(|| format!("não foi possível validar as migrations SQLx 0001–{LAST_REQUIRED_APPLIED_MIGRATION:04}"))?;
    ensure!(
        expected_versions_applied,
        "produção não tem todas as migrations SQLx 0001–{LAST_REQUIRED_APPLIED_MIGRATION:04} aplicadas com sucesso"
    );

    let failed_migrations: i64 =
        sqlx::query_scalar("SELECT count(*) FROM public._sqlx_migrations WHERE success = false")
            .fetch_one(pool)
            .await
            .context("não foi possível validar migrations SQLx com falha")?;
    ensure!(
        failed_migrations == 0,
        "histórico SQLx de produção contém migrations com falha"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn promotes_from_0028_with_the_expected_migration_set() {
        assert_eq!(LAST_REQUIRED_APPLIED_MIGRATION, 28);
        assert!(validate_migration_set().is_ok());
        assert!(require_expected_migrations().is_ok());
    }

    #[test]
    fn reserved_versions_come_from_the_shared_list() {
        let lidas = reserved_migration_versions().unwrap();
        // A lista é compartilhada com scripts/sqlx-reserved-migrations.txt: confere o essencial
        // (ordem crescente, sem repetição e com as reservas conhecidas) sem travar a cada nova reserva.
        assert!(lidas.windows(2).all(|par| par[0] < par[1]), "{lidas:?}");
        for reservada in [45, 46, 47] {
            assert!(lidas.contains(&reservada), "{reservada} deveria estar reservada: {lidas:?}");
        }
    }

    #[test]
    fn accepts_only_reserved_gaps_and_counts_actual_files() {
        let branch = (1..=44).chain([48]).collect::<Vec<_>>();
        assert!(validate_migration_versions(branch.clone(), 45).is_ok());
        assert!(validate_migration_versions(branch.clone(), 48).is_err());
        let mut synced = branch.clone();
        synced.extend([45, 46, 47]);
        assert!(validate_migration_versions(synced, 48).is_ok());
        let missing = branch.into_iter().filter(|version| *version != 44).collect();
        assert!(validate_migration_versions(missing, 44).is_err());
        let unexpected_gap = (1..=44).chain([48, 50]).collect();
        assert!(validate_migration_versions(unexpected_gap, 46).is_err());
    }

    #[test]
    fn target_fingerprint_matches_shell_printf_sha256sum() {
        // printf '%s|%s' 'example.invalid' 'postgres.exampleref' | sha256sum
        let got = target_fingerprint("example.invalid", "postgres.exampleref");
        assert_eq!(
            got,
            "2d016a5e935f7d1084e61c8451edf0aa0e5292ea12e631806ae5e9028bea323f"
        );
        assert_ne!(got, target_fingerprint("example.invalid", "postgres.otherref"));
    }

    #[test]
    fn rejects_duplicate_missing_and_out_of_order_versions() {
        let complete = (1..=30).collect::<Vec<_>>();
        assert!(validate_migration_versions(complete.clone(), 30).is_ok());

        let mut duplicate = complete.clone();
        duplicate[23] = 23;
        assert!(validate_migration_versions(duplicate, 30).is_err());
        assert!(validate_migration_versions(complete[..29].to_vec(), 30).is_err());

        let mut gap = complete;
        gap[23] = 31;
        assert!(validate_migration_versions(gap, 30).is_err());
    }
}

async fn preflight_migration_0027(pool: &PgPool) -> Result<()> {
    let already_applied: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM public._sqlx_migrations
              WHERE version = 27 AND success = true
         )",
    )
    .fetch_one(pool)
    .await
    .context("não foi possível consultar o status da migration SQLx 0027")?;
    if already_applied {
        return Ok(());
    }

    let schema_ready: bool = sqlx::query_scalar(
        "SELECT to_regclass('public.produtos') IS NOT NULL
             AND to_regclass('public.security_profiles') IS NOT NULL",
    )
    .fetch_one(pool)
    .await
    .context("não foi possível verificar as tabelas exigidas pela migration 0027")?;
    ensure!(
        schema_ready,
        "tabelas necessárias à migration SQLx 0027 não existem em produção"
    );

    let duplicate_products = sqlx::query_as::<_, (String, i64)>(
        "SELECT codigo, count(*)::bigint
           FROM public.produtos
          WHERE ativo = true AND empresa_id IS NULL AND codigo IS NOT NULL
          GROUP BY codigo
         HAVING count(*) > 1
          ORDER BY codigo",
    )
    .fetch_all(pool)
    .await
    .context("não foi possível conferir códigos de produtos sem empresa duplicados")?;
    let duplicate_profiles = sqlx::query_as::<_, (String, i64)>(
        "SELECT lower(btrim(nome)) AS nome_normalizado, count(*)::bigint
           FROM public.security_profiles
          GROUP BY lower(btrim(nome))
         HAVING count(*) > 1
          ORDER BY nome_normalizado",
    )
    .fetch_all(pool)
    .await
    .context("não foi possível conferir nomes de perfil duplicados")?;

    if !duplicate_products.is_empty() || !duplicate_profiles.is_empty() {
        for (code, rows) in &duplicate_products {
            eprintln!("SQLX_0027_CONFLICT product_code={code:?} active_rows={rows}");
        }
        for (name, rows) in &duplicate_profiles {
            eprintln!("SQLX_0027_CONFLICT normalized_profile_name={name:?} rows={rows}");
        }
        anyhow::bail!(
            "SQLX_0027_BLOCKED: encontrados {} grupos de produtos ativos sem empresa com código repetido e {} grupos de perfis com nomes repetidos após trim/caixa (inclui perfis inativos). Nenhuma migration foi aplicada. Corrija os grupos listados e tente novamente.",
            duplicate_products.len(),
            duplicate_profiles.len()
        );
    }

    println!("SQLX_0027_PREFLIGHT_OK: sem conflitos de produto ou perfil.");
    Ok(())
}

async fn verify_promoted_schema(pool: &PgPool) -> Result<()> {
    for version in REQUIRED_PROMOTION_MIGRATIONS {
        let applied: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM public._sqlx_migrations
                  WHERE version = $1 AND success = true
             )",
        )
        .bind(version)
        .fetch_one(pool)
        .await
        .with_context(|| format!("não foi possível confirmar a migration {version:04}"))?;
        ensure!(
            applied,
            "migration SQLx {version:04} não consta como aplicada"
        );
    }

    let indexes_exist: bool = sqlx::query_scalar(
        "SELECT to_regclass('public.ux_security_profiles_nome_normalizado') IS NOT NULL
             AND to_regclass('public.ux_produtos_codigo_ativo_sem_empresa') IS NOT NULL",
    )
    .fetch_one(pool)
    .await
    .context("não foi possível confirmar os índices criados pela migration 0027")?;
    ensure!(
        indexes_exist,
        "índices da migration SQLx 0027 não foram encontrados"
    );

    let equipment_token_is_required: bool = sqlx::query_scalar(
        "SELECT attnotnull
           FROM pg_attribute
          WHERE attrelid = 'public.equipamentos'::regclass
            AND attname = 'atualizado_em'
            AND NOT attisdropped",
    )
    .fetch_optional(pool)
    .await
    .context("não foi possível confirmar equipamentos.atualizado_em")?
    .unwrap_or(false);
    ensure!(
        equipment_token_is_required,
        "equipamentos.atualizado_em continua aceitando NULL após a migration 0028"
    );

    let portal_schema_exists: bool = sqlx::query_scalar(
        "SELECT to_regclass('public.links_status_publico') IS NOT NULL
             AND to_regclass('public.status_portal_config') IS NOT NULL
             AND to_regclass('public.status_portal_rate_limits') IS NOT NULL
             AND EXISTS (
                 SELECT 1 FROM information_schema.columns
                  WHERE table_schema = 'public' AND table_name = 'equipamentos'
                    AND column_name = 'status_alterado_em'
             )",
    )
    .fetch_one(pool)
    .await
    .context("não foi possível confirmar as estruturas do portal público")?;
    ensure!(
        portal_schema_exists,
        "estruturas da migration SQLx 0029 não foram encontradas"
    );

    let profile_pin_policy_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM information_schema.columns
              WHERE table_schema = 'public' AND table_name = 'security_profiles'
                AND column_name = 'pin_required' AND udt_name = 'bool'
                AND is_nullable = 'NO'
         )",
    )
    .fetch_one(pool)
    .await
    .context("não foi possível confirmar security_profiles.pin_required")?;
    ensure!(profile_pin_policy_exists, "política de PIN da migration SQLx 0030 não foi encontrada");

    // Orçamento pelo Portal do Cliente e fila de WhatsApp (0031–0039): as mesmas tabelas que o
    // aplicativo exige ao abrir.
    let portal_cliente_schema_exists: bool = sqlx::query_scalar(
        "SELECT to_regclass('public.orcamento_versoes') IS NOT NULL
             AND to_regclass('public.orcamento_respostas') IS NOT NULL
             AND to_regclass('public.envios_whatsapp_pedidos') IS NOT NULL
             AND to_regclass('public.portal_alertas') IS NOT NULL
             AND to_regclass('public.portal_config_empresa') IS NOT NULL
             AND to_regprocedure('public.portal_entrar_senha(text,text,text)') IS NOT NULL
             AND to_regprocedure('public.portal_criar_desafio(text,text,uuid,text)') IS NULL
             -- 0039: dados ampliados do portal (assinaturas novas, sem a antiga, e as colunas novas)
             AND to_regprocedure('public.portal_registrar_resposta(text,integer,bigint,text,bigint,text)') IS NOT NULL
             AND to_regprocedure('public.portal_registrar_resposta(text,integer,bigint,text,bigint)') IS NULL
             AND to_regprocedure('public.portal_registrar_solicitacao(text,integer,bigint,text,text,text,text,boolean)') IS NOT NULL
             AND to_regprocedure('public.portal_registrar_solicitacao(text,integer,bigint,text,text)') IS NULL
             AND to_regprocedure('public.autoos_portal_ts(text)') IS NOT NULL
             AND (SELECT count(*) FROM information_schema.columns
                   WHERE table_schema = 'public'
                     AND (table_name, column_name) IN (
                         ('clientes', 'exige_ordem_compra'),
                         ('orcamento_respostas', 'ordem_compra'),
                         ('orcamento_solicitacoes', 'contato_telefone'),
                         ('orcamento_solicitacoes', 'contato_email'),
                         ('portal_contato_empresa', 'endereco'),
                         ('portal_contato_empresa', 'maps_url')
                     )) = 6",
    )
    .fetch_one(pool)
    .await
    .context("não foi possível confirmar as estruturas do Portal do Cliente")?;
    ensure!(
        portal_cliente_schema_exists,
        "estruturas das migrations SQLx 0031–0039 não foram encontradas"
    );

    // 0040: orçamento de venda avulsa de insumos (tabelas, numeração por empresa e RLS ligado).
    let orcamentos_insumos_schema_exists: bool = sqlx::query_scalar(
        "SELECT to_regclass('public.orcamentos_insumos') IS NOT NULL
             AND to_regclass('public.orcamento_insumos_itens') IS NOT NULL
             AND to_regclass('public.orcamentos_insumos_contadores') IS NOT NULL
             AND to_regclass('public.uq_orcamentos_insumos_numero') IS NOT NULL
             AND (SELECT count(*) FROM pg_class
                   WHERE relnamespace = 'public'::regnamespace
                     AND relname IN ('orcamentos_insumos', 'orcamento_insumos_itens', 'orcamentos_insumos_contadores')
                     AND relrowsecurity) = 3",
    )
    .fetch_one(pool)
    .await
    .context("não foi possível confirmar as estruturas do orçamento de insumos")?;
    ensure!(
        orcamentos_insumos_schema_exists,
        "estruturas da migration SQLx 0040 (orçamento de insumos) não foram encontradas"
    );

    // 0041: personalização do perfil, tour e códigos de primeiro acesso (um aberto por perfil, RLS ligado).
    let perfil_primeiro_acesso_schema_exists: bool = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM information_schema.columns
                  WHERE table_schema = 'public' AND table_name = 'security_profiles'
                    AND column_name IN ('avatar_icone', 'avatar_cor', 'tema',
                                        'onboarding_concluido_em', 'tour_permissoes_vistas')) = 5
             AND (SELECT count(*) FROM information_schema.columns
                   WHERE table_schema = 'public' AND table_name = 'codigos_primeiro_acesso'
                     AND column_name IN ('codigo_hash', 'expira_em', 'usado_em', 'revogado_em', 'tentativas')) = 5
             AND to_regclass('public.ux_codigos_primeiro_acesso_um_aberto') IS NOT NULL
             AND COALESCE((SELECT relrowsecurity FROM pg_class
                            WHERE relnamespace = 'public'::regnamespace
                              AND relname = 'codigos_primeiro_acesso'), false)",
    )
    .fetch_one(pool)
    .await
    .context("não foi possível confirmar as estruturas do primeiro acesso por código")?;
    ensure!(
        perfil_primeiro_acesso_schema_exists,
        "estruturas da migration SQLx 0041 (perfil e códigos de primeiro acesso) não foram encontradas"
    );

    let applied_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM public._sqlx_migrations WHERE success = true")
            .fetch_one(pool)
            .await
            .context("não foi possível conferir o histórico final SQLx")?;
    ensure!(
        applied_count == MIGRATOR.iter().count() as i64,
        "histórico SQLx final incompleto: esperado {}, encontrado {applied_count}",
        MIGRATOR.iter().count()
    );
    Ok(())
}

async fn required_promotion_migrations_already_applied(pool: &PgPool) -> Result<bool> {
    let applied_count: i64 = sqlx::query_scalar(
        "SELECT count(*)
           FROM public._sqlx_migrations
          WHERE version = ANY($1) AND success = true",
    )
    .bind(REQUIRED_PROMOTION_MIGRATIONS.as_slice())
    .fetch_one(pool)
    .await
    .context("não foi possível consultar o status inicial das migrations 0027–0044 e 0047–0050")?;
    Ok(applied_count == REQUIRED_PROMOTION_MIGRATIONS.len() as i64)
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let preflight_only = args.first().map(String::as_str) == Some("--preflight-only");
    ensure!(
        args.is_empty() || (args.len() == 1 && preflight_only),
        "uso: production_migrate [--preflight-only]"
    );

    validate_migration_set()?;
    require_expected_migrations()?;
    let database_url = validate_production_target()?;
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(15))
        .connect(&database_url)
        .await
        .context("falha ao conectar ao banco configurado para migrações de produção")?;

    let result = async {
        require_established_history(&pool).await?;
        preflight_migration_0027(&pool).await?;
        if preflight_only {
            return Ok::<(), anyhow::Error>(());
        }
        let required_were_already_applied =
            required_promotion_migrations_already_applied(&pool).await?;
        tokio::time::timeout(Duration::from_secs(600), MIGRATOR.run(&pool))
            .await
            .context("aplicação de migrations excedeu 10 minutos")?
            .context("SQLx não conseguiu aplicar as migrations pendentes")?;
        verify_promoted_schema(&pool).await?;
        println!(
            "PRODUCTION_MIGRATIONS_OK status={}",
            if required_were_already_applied {
                "already_applied"
            } else {
                "applied_and_verified"
            }
        );
        Ok::<(), anyhow::Error>(())
    }
    .await;

    pool.close().await;
    result?;
    if preflight_only {
        println!("PRODUCTION_MIGRATIONS_PREFLIGHT_OK: nenhuma migration foi aplicada.");
    }
    Ok(())
}
