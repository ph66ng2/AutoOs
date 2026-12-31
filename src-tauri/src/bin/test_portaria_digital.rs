//! Portaria digital (migration 0074) com PostgreSQL real e descartável.
//!
//! Cobre: assuntos semeados ao criar a configuração (e idempotência); número desconhecido → NULL
//! (separação do BMIBOT); deduplicação por wamid; cliente desconhecido → saudação com atraso;
//! reconhecido (cliente, contato do cliente, com e sem o nono dígito) → menu; modo observação e
//! portaria desligada não enfileiram; eco cancela pendentes e cala o bot; eco antes da mensagem;
//! eco nas últimas 24 h; reserva cancela ação de sessão que virou humana; Flow com CNPJ válido,
//! inválido, CPF válido, CPF inválido, sem CNPJ, vazio e concorrente; botões e texto livre → OUTRO para Aline; alerta com
//! telefone mascarado; horário na Bahia (dentro, almoço, depois das 17h, fim de semana, feriado);
//! expiração e volta do bot só depois de ENCERRADA/EXPIRADA; protocolo único; isolamento entre
//! empresas; retenção de 12 meses; RLS/REVOKE (anon, authenticated e service_role são criados aqui
//! se faltarem); idempotência da migration (0074 reaplicada no mesmo banco, seguida da 0080).
//!
//! Requer `DATABASE_URL` apontando para um PostgreSQL local (localhost/127.0.0.1/::1). Aplica as
//! migrations do repositório. Cria empresas próprias e as apaga no fim. Sucesso = saída 0.
use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime, TimeZone, Utc};
// Consultas montadas só com constantes deste arquivo (papéis, tabelas e colunas fixas).
use sqlx::{migrate::Migrator, postgres::PgPoolOptions, AssertSqlSafe, PgPool, Row};
use url::Url;

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");
const MIGRATION_0074: &str = include_str!("../../migrations/0074_portaria_digital.sql");
const MIGRATION_0080: &str = include_str!("../../migrations/0080_portaria_cpf_obrigatorio.sql");
const MIGRATION_0081: &str = include_str!("../../migrations/0081_portaria_pergunta_problema.sql");
const MIGRATION_0082: &str = include_str!("../../migrations/0082_cnpj_alfanumerico.sql");
const PREFIXO_EMAIL: &str = "test-portaria-digital-";
const NUMERO_A: &str = "880100000001";
const NUMERO_B: &str = "880100000002";
const NUMERO_BMIBOT: &str = "880100000099";

type Entrada = (String, Option<i64>, Option<String>);

#[derive(Debug)]
struct Reserva {
    acao_id: i64,
    sessao_id: i64,
    tipo: String,
    destino: Option<String>,
    payload: serde_json::Value,
    flow_token: Option<String>,
}

struct Ctx {
    pool: PgPool,
    empresa_a: i32,
    empresa_b: i32,
    perfil_a: i32,
    seq: std::sync::atomic::AtomicU64,
}

impl Ctx {
    fn wamid(&self, tag: &str) -> String {
        let n = self.seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("wamid.teste.{tag}.{}.{n}", std::process::id())
    }

    async fn entrada(
        &self,
        numero: &str,
        wamid: &str,
        de: &str,
        momento: Option<DateTime<Utc>>,
    ) -> Result<Entrada> {
        let row = sqlx::query("SELECT resultado, sessao_id, acao FROM portaria_registrar_entrada($1, $2, $3, NULL, 'Perfil WA', 'text', $4)")
            .bind(numero)
            .bind(wamid)
            .bind(de)
            .bind(momento)
            .fetch_one(&self.pool)
            .await
            .context("portaria_registrar_entrada")?;
        Ok((row.get(0), row.get(1), row.get(2)))
    }

    async fn msg(&self, numero: &str, de: &str) -> Result<Entrada> {
        let w = self.wamid("m");
        self.entrada(numero, &w, de, None).await
    }

    async fn eco(
        &self,
        numero: &str,
        para: &str,
        momento: Option<DateTime<Utc>>,
    ) -> Result<(String, Option<i64>)> {
        self.eco_wamid(numero, para, &self.wamid("eco"), momento)
            .await
    }

    async fn eco_wamid(
        &self,
        numero: &str,
        para: &str,
        w: &str,
        momento: Option<DateTime<Utc>>,
    ) -> Result<(String, Option<i64>)> {
        let row = sqlx::query(
            "SELECT resultado, sessao_id FROM portaria_registrar_eco($1, $2, $3, NULL, 'text', $4)",
        )
        .bind(numero)
        .bind(w)
        .bind(para)
        .bind(momento)
        .fetch_one(&self.pool)
        .await
        .context("portaria_registrar_eco")?;
        Ok((row.get(0), row.get(1)))
    }

    async fn flow(
        &self,
        numero: &str,
        de: &str,
        token: &str,
        resposta: serde_json::Value,
    ) -> Result<Entrada> {
        self.flow_user(numero, de, None, token, resposta).await
    }

    async fn flow_user(
        &self,
        numero: &str,
        de: &str,
        user_id: Option<&str>,
        token: &str,
        resposta: serde_json::Value,
    ) -> Result<Entrada> {
        let w = self.wamid("flow");
        let row = sqlx::query("SELECT resultado, sessao_id, acao FROM portaria_registrar_resposta_flow($1, $2, $3, $4, $5, $6, NULL)")
            .bind(numero)
            .bind(&w)
            .bind(de)
            .bind(user_id)
            .bind(token)
            .bind(resposta)
            .fetch_one(&self.pool)
            .await
            .context("portaria_registrar_resposta_flow")?;
        Ok((row.get(0), row.get(1), row.get(2)))
    }

    async fn botao(&self, numero: &str, de: &str, id: &str) -> Result<Entrada> {
        self.botao_user(numero, de, None, id).await
    }

    async fn botao_user(
        &self,
        numero: &str,
        de: &str,
        user_id: Option<&str>,
        id: &str,
    ) -> Result<Entrada> {
        let w = self.wamid("btn");
        let row = sqlx::query("SELECT resultado, sessao_id, acao FROM portaria_registrar_botao($1, $2, $3, $4, $5, NULL)")
            .bind(numero)
            .bind(&w)
            .bind(de)
            .bind(user_id)
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .context("portaria_registrar_botao")?;
        Ok((row.get(0), row.get(1), row.get(2)))
    }

    async fn botao_v2(&self, numero: &str, de: &str, id: &str) -> Result<Entrada> {
        self.botao_v2_wamid(numero, de, id, &self.wamid("btn_v2"))
            .await
    }

    async fn botao_v2_wamid(&self, numero: &str, de: &str, id: &str, w: &str) -> Result<Entrada> {
        let row = sqlx::query("SELECT resultado, sessao_id, acao FROM portaria_registrar_botao_v2($1, $2, $3, NULL, $4, NULL)")
            .bind(numero).bind(w).bind(de).bind(id).fetch_one(&self.pool).await?;
        Ok((row.get(0), row.get(1), row.get(2)))
    }

    async fn entrada_texto(
        &self,
        numero: &str,
        de: &str,
        tipo: &str,
        texto: Option<&str>,
    ) -> Result<Entrada> {
        let w = self.wamid("entrada_texto");
        let row = sqlx::query("SELECT resultado, sessao_id, acao FROM portaria_registrar_entrada_texto($1,$2,$3,NULL,'Perfil WA',$4,$5,NULL)")
            .bind(numero).bind(&w).bind(de).bind(tipo).bind(texto).fetch_one(&self.pool).await?;
        Ok((row.get(0), row.get(1), row.get(2)))
    }

    /// Reserva tudo o que venceu, ignorando ações de outras execuções (sessões de outras empresas).
    async fn reservar(&self) -> Result<Vec<Reserva>> {
        let rows = sqlx::query("SELECT acao_id, sessao_id, tipo, destino, payload, flow_token, empresa_id FROM portaria_reservar_acoes(50)")
            .fetch_all(&self.pool)
            .await
            .context("portaria_reservar_acoes")?;
        Ok(rows
            .into_iter()
            .filter(|r| {
                let e: i32 = r.get(6);
                e == self.empresa_a || e == self.empresa_b
            })
            .map(|r| Reserva {
                acao_id: r.get(0),
                sessao_id: r.get(1),
                tipo: r.get(2),
                destino: r.get(3),
                payload: r.get(4),
                flow_token: r.get(5),
            })
            .collect())
    }

    async fn concluir(&self, acao: i64, estado: &str, wamid: Option<&str>) -> Result<String> {
        sqlx::query_scalar("SELECT portaria_concluir_acao($1, $2, $3)")
            .bind(acao)
            .bind(estado)
            .bind(wamid)
            .fetch_one(&self.pool)
            .await
            .context("portaria_concluir_acao")
    }

    /// Reserva e conclui como ENVIADA tudo o que venceu para a sessão; devolve o que foi entregue.
    async fn enviar_tudo(&self, sessao: i64) -> Result<Vec<Reserva>> {
        let mut entregues = Vec::new();
        for r in self.reservar().await? {
            let w = (r.tipo != "CONSULTAR_CNPJ").then(|| self.wamid("bot"));
            ensure!(
                self.concluir(r.acao_id, "ENVIADA", w.as_deref()).await? == "CONCLUIDA",
                "concluir {}",
                r.tipo
            );
            if r.sessao_id == sessao {
                entregues.push(r);
            }
        }
        Ok(entregues)
    }

    async fn acoes(&self, sessao: i64) -> Result<Vec<(String, String)>> {
        Ok(sqlx::query_as(
            "SELECT tipo, estado FROM portaria_acoes WHERE sessao_id = $1 ORDER BY id",
        )
        .bind(sessao)
        .fetch_all(&self.pool)
        .await?)
    }

    async fn pendentes(&self, sessao: i64) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar("SELECT tipo FROM portaria_acoes WHERE sessao_id = $1 AND estado = 'PENDENTE' ORDER BY id")
            .bind(sessao)
            .fetch_all(&self.pool)
            .await?)
    }

    async fn estado(&self, sessao: i64) -> Result<String> {
        Ok(
            sqlx::query_scalar("SELECT estado FROM portaria_sessoes WHERE id = $1")
                .bind(sessao)
                .fetch_one(&self.pool)
                .await?,
        )
    }

    async fn marcacoes(&self, sessao: i64) -> Result<Vec<String>> {
        Ok(
            sqlx::query_scalar("SELECT marcacoes FROM portaria_sessoes WHERE id = $1")
                .bind(sessao)
                .fetch_one(&self.pool)
                .await?,
        )
    }

    async fn configurar(
        &self,
        empresa: i32,
        ativa: bool,
        observacao: bool,
        atraso: i32,
    ) -> Result<()> {
        sqlx::query("UPDATE portaria_config SET ativa = $2, modo_observacao = $3, atraso_primeira_resposta_s = $4 WHERE empresa_id = $1")
            .bind(empresa)
            .bind(ativa)
            .bind(observacao)
            .bind(atraso)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Fecha a sessão aberta do número (para começar um cenário limpo).
    async fn encerrar(&self, sessao: i64) -> Result<String> {
        sqlx::query_scalar("SELECT portaria_encerrar_sessao($1, $2, $3)")
            .bind(self.empresa_a)
            .bind(sessao)
            .bind(self.perfil_a)
            .fetch_one(&self.pool)
            .await
            .context("portaria_encerrar_sessao")
    }

    /// Leva a sessão até o envio do Flow e devolve o token entregue.
    async fn ate_formulario(&self, de: &str) -> Result<(i64, String)> {
        let (res, sessao, acao) = self.msg(NUMERO_A, de).await?;
        ensure!(
            res == "NOVA_SESSAO" && acao.as_deref() == Some("SAUDACAO_FLOW"),
            "esperava saudação: {res} {acao:?}"
        );
        let sessao = sessao.context("sessão")?;
        let entregues = self.enviar_tudo(sessao).await?;
        let saudacao = entregues
            .iter()
            .find(|r| r.tipo == "SAUDACAO_FLOW")
            .context("saudação reservada")?;
        Ok((
            sessao,
            saudacao.flow_token.clone().context("token do Flow")?,
        ))
    }
}

fn database_url() -> Result<String> {
    let url = std::env::var("DATABASE_URL").context("DATABASE_URL não configurada")?;
    // `url` crate rejects PostgreSQL's valid empty-authority socket form. Validate a
    // localhost placeholder, but only allow that syntax when every host query parameter
    // names the local PostgreSQL socket directory.
    let autoridade_vazia = url.starts_with("postgresql://box@/")
        || url.starts_with("postgres://box@/");
    let validation_url = if url.starts_with("postgresql://box@/") {
        url.replacen("postgresql://box@/", "postgresql://box@localhost/", 1)
    } else if url.starts_with("postgres://box@/") {
        url.replacen("postgres://box@/", "postgres://box@localhost/", 1)
    } else {
        url.clone()
    };
    let parsed = Url::parse(&validation_url).context("DATABASE_URL inválida")?;
    let host = parsed.host_str().unwrap_or_default();
    let hosts: Vec<String> = parsed
        .query_pairs()
        .filter(|(key, _)| key == "host")
        .map(|(_, value)| value.into_owned())
        .collect();
    let socket_local = autoridade_vazia
        && !hosts.is_empty()
        && hosts.iter().all(|value| value == "/var/run/postgresql");
    let host_remoto = if autoridade_vazia {
        !socket_local
    } else {
        !matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]")
    };
    if host_remoto {
        bail!("test_portaria_digital só roda em PostgreSQL local descartável");
    }
    Ok(validation_url)
}

async fn limpar(pool: &PgPool) -> Result<()> {
    let empresas: Vec<i32> =
        sqlx::query_scalar("SELECT id FROM empresas WHERE email LIKE $1 || '%'")
            .bind(PREFIXO_EMAIL)
            .fetch_all(pool)
            .await?;
    for e in empresas {
        sqlx::query("DELETE FROM envio_whatsapp_config_empresa WHERE empresa_id = $1")
            .bind(e)
            .execute(pool)
            .await?;
        sqlx::query("DELETE FROM portaria_config WHERE empresa_id = $1")
            .bind(e)
            .execute(pool)
            .await?;
        sqlx::query("DELETE FROM portaria_sessoes WHERE empresa_id = $1")
            .bind(e)
            .execute(pool)
            .await?;
        sqlx::query("DELETE FROM portaria_contatos WHERE empresa_id = $1")
            .bind(e)
            .execute(pool)
            .await?;
        sqlx::query("DELETE FROM cliente_contatos WHERE empresa_id = $1")
            .bind(e)
            .execute(pool)
            .await?;
        sqlx::query("DELETE FROM clientes WHERE empresa_id = $1")
            .bind(e)
            .execute(pool)
            .await?;
        sqlx::query("DELETE FROM security_profiles WHERE empresa_id = $1")
            .bind(e)
            .execute(pool)
            .await?;
        sqlx::query("DELETE FROM empresas WHERE id = $1")
            .bind(e)
            .execute(pool)
            .await?;
    }
    sqlx::query(
        "DELETE FROM portaria_cnpj_cache WHERE cnpj IN ('11222333000181', '11444777000161')",
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn criar_empresa(pool: &PgPool, nome: &str) -> Result<i32> {
    let titulo = if nome == "a" {
        "BMI portaria a".to_string()
    } else {
        format!("Empresa portaria {nome}")
    };
    Ok(sqlx::query_scalar(
        "INSERT INTO empresas (nome, email, status) VALUES ($1, $2, 'ativo') RETURNING id",
    )
    .bind(titulo)
    .bind(format!("{PREFIXO_EMAIL}{nome}@example.test"))
    .fetch_one(pool)
    .await?)
}

#[tokio::main]
async fn main() -> Result<()> {
    let url = database_url()?;
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .context("conectar")?;
    MIGRATOR.run(&pool).await.context("aplicar migrations")?;
    // Idempotência: a 0074 de novo no mesmo banco (duas vezes), sem erro; a 0080 depois, porque
    // a 0074 recria o Flow sem CPF.
    sqlx::raw_sql(MIGRATION_0074)
        .execute(&pool)
        .await
        .context("reaplicar 0074 (1)")?;
    sqlx::raw_sql(MIGRATION_0074)
        .execute(&pool)
        .await
        .context("reaplicar 0074 (2)")?;
    sqlx::raw_sql(MIGRATION_0080)
        .execute(&pool)
        .await
        .context("reaplicar 0080")?;
    sqlx::raw_sql(MIGRATION_0080)
        .execute(&pool)
        .await
        .context("reaplicar 0080 (2)")?;
    sqlx::raw_sql(MIGRATION_0081)
        .execute(&pool)
        .await
        .context("reaplicar 0081")?;
    sqlx::raw_sql(MIGRATION_0081)
        .execute(&pool)
        .await
        .context("reaplicar 0081 (2)")?;
    for vez in 1..=2 {
        sqlx::raw_sql(MIGRATION_0082)
            .execute(&pool)
            .await
            .with_context(|| format!("reaplicar 0082 ({vez})"))?;
    }

    limpar(&pool).await?;
    let empresa_a = criar_empresa(&pool, "a").await?;
    let empresa_b = criar_empresa(&pool, "b").await?;
    let perfil_a: i32 = sqlx::query_scalar(
        "INSERT INTO security_profiles (nome, role, permissions, ativo, is_default, empresa_id) VALUES ('Portaria teste A', 'ADMIN', '[]', true, false, $1) RETURNING id",
    )
    .bind(empresa_a)
    .fetch_one(&pool)
    .await?;
    let ctx = Ctx {
        pool: pool.clone(),
        empresa_a,
        empresa_b,
        perfil_a,
        seq: Default::default(),
    };

    let resultado = async {
        cenario_seeds(&ctx).await.context("seeds")?;
        cenario_fk_cliente(&ctx)
            .await
            .context("FK cliente por empresa")?;
        cenario_numero_desconhecido(&ctx)
            .await
            .context("número desconhecido / BMIBOT")?;
        cenario_observacao(&ctx)
            .await
            .context("modo observação / desligada")?;
        ctx.configurar(empresa_a, true, false, 0).await?;
        ctx.configurar(empresa_b, true, false, 0).await?;
        cenario_dedup_e_atraso(&ctx)
            .await
            .context("dedup e atraso")?;
        cenario_reconhecido(&ctx).await.context("reconhecido")?;
        cenario_eco(&ctx).await.context("eco")?;
        cenario_restauracao_estados_eco(&ctx)
            .await
            .context("restauração dos estados de ação")?;
        cenario_eco_antes_e_24h(&ctx)
            .await
            .context("eco antes / 24 h")?;
        cenario_reserva_cancela(&ctx)
            .await
            .context("reserva cancela")?;
        cenario_flow(&ctx).await.context("Flow")?;
        cenario_botoes_e_texto(&ctx)
            .await
            .context("botões e texto livre")?;
        cenario_horario(&ctx).await.context("horário")?;
        cenario_expiracao(&ctx).await.context("expiração")?;
        cenario_eco_dispara_expiracao(&ctx)
            .await
            .context("eco que dispara a expiração")?;
        cenario_consulta_cnpj_durante_eco_provisorio(&ctx)
            .await
            .context("consulta CNPJ durante eco provisório")?;
        cenario_consulta_cnpj_conclui_por_ultimo(&ctx)
            .await
            .context("consulta CNPJ conclui depois da saudação")?;
        cenario_sessao_de_eco_sem_sessao_antes_da_conclusao(&ctx)
            .await
            .context("sessão criada por eco sem sessão")?;
        cenario_eco_preserva_tentativas_invalidas(&ctx)
            .await
            .context("eco preserva tentativas inválidas")?;
        cenario_corrigir_cnpj_durante_eco_reenvio(&ctx)
            .await
            .context("corrigir CNPJ durante eco do reenvio")?;
        cenario_lotes_nao_bloqueantes(&ctx)
            .await
            .context("lotes sem espera pelo lock")?;
        cenario_protocolo_e_isolamento(&ctx)
            .await
            .context("protocolo e isolamento")?;
        cenario_interativas_user_id(&ctx)
            .await
            .context("Flow/botão por wa_user_id")?;
        cenario_eco_duas_acoes(&ctx)
            .await
            .context("ecos de duas ações")?;
        cenario_eco_duas_acoes_buffer_e_reabertura(&ctx)
            .await
            .context("buffer e reabertura com duas ações")?;
        cenario_rodada_final(&ctx)
            .await
            .context("rodada final (locks, substituta, cota, payload)")?;
        cenario_fks_escopo_empresa(&ctx)
            .await
            .context("FKs de escopo")?;
        cenario_retencao(&ctx).await.context("retenção")?;
        cenario_permissoes(&ctx).await.context("RLS/REVOKE")?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let limpeza = limpar(&pool).await;
    resultado?;
    limpeza?;
    Ok(())
}

async fn cenario_seeds(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    // A portaria pode compartilhar o mesmo phone_number_id do BMIBOT (envio central).
    sqlx::query("INSERT INTO envio_whatsapp_config_empresa (empresa_id, provedor, cloud_phone_number_id) VALUES ($1, 'CLOUD_API', $2)")
        .bind(ctx.empresa_b)
        .bind(NUMERO_BMIBOT)
        .execute(pool)
        .await
        .context("config do envio central")?;
    sqlx::query(
        "INSERT INTO portaria_config (empresa_id, phone_number_id, waba_id) VALUES ($1, $2, $3)",
    )
    .bind(ctx.empresa_b)
    .bind(NUMERO_BMIBOT)
    .bind(format!("77{NUMERO_BMIBOT}"))
    .execute(pool)
    .await
    .context("portaria compartilhando número do BMIBOT")?;
    // Restaura NUMERO_B na empresa_b para manter os cenários seguintes isolados de NUMERO_BMIBOT (número sem portaria).
    sqlx::query(
        "UPDATE portaria_config SET phone_number_id = $2, waba_id = $3 WHERE empresa_id = $1",
    )
    .bind(ctx.empresa_b)
    .bind(NUMERO_B)
    .bind(format!("77{NUMERO_B}"))
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO portaria_config (empresa_id, phone_number_id, waba_id) VALUES ($1, $2, $3)",
    )
    .bind(ctx.empresa_a)
    .bind(NUMERO_A)
    .bind(format!("77{NUMERO_A}"))
    .execute(pool)
    .await?;
    let (ativa, obs, fuso, atraso, expira, lembrete, retencao): (bool, bool, String, i32, i32, i32, i32) = sqlx::query_as(
        "SELECT ativa, modo_observacao, fuso, atraso_primeira_resposta_s, sessao_expira_horas, lembrete_apos_min, retencao_meses FROM portaria_config WHERE empresa_id = $1",
    )
    .bind(ctx.empresa_a)
    .fetch_one(pool)
    .await?;
    ensure!(
        !ativa
            && obs
            && fuso == "America/Bahia"
            && atraso == 20
            && expira == 24
            && lembrete == 30
            && retencao == 12,
        "padrões da config"
    );

    let assuntos: Vec<(String, String, Vec<String>, i32)> =
        sqlx::query_as("SELECT codigo, rotulo, responsaveis, ordem FROM portaria_assuntos WHERE empresa_id = $1 ORDER BY ordem")
            .bind(ctx.empresa_a)
            .fetch_all(pool)
            .await?;
    let esperado: Vec<(&str, &str, Vec<&str>)> = vec![
        ("ORCAMENTO", "Orçamento", vec!["Aline"]),
        ("INSUMOS", "Compra de insumos", vec!["Aline"]),
        ("COMERCIAL", "Comercial e vendas", vec!["Aline"]),
        ("FINANCEIRO", "Financeiro", vec!["Aline"]),
        ("TECNICO", "Suporte técnico", vec!["Ivan", "Isaías"]),
        ("PROJETOS", "Projetos", vec!["Medeiros"]),
        ("OUTRO", "Outro assunto", vec!["Aline"]),
    ];
    ensure!(
        assuntos.len() == 7,
        "7 assuntos semeados, veio {}",
        assuntos.len()
    );
    for ((codigo, rotulo, resp, ordem), (c, r, rs)) in assuntos.iter().zip(esperado.iter()) {
        ensure!(codigo == c && rotulo == r && resp == rs, "assunto {codigo}");
        ensure!(
            rotulo.chars().count() <= 24,
            "rótulo cabe na lista da Meta: {rotulo}"
        );
        ensure!(*ordem >= 1, "ordem");
    }
    let descricao: Option<String> = sqlx::query_scalar(
        "SELECT descricao FROM portaria_assuntos WHERE empresa_id = $1 AND codigo = 'PROJETOS'",
    )
    .bind(ctx.empresa_a)
    .fetch_one(pool)
    .await?;
    ensure!(
        descricao.as_deref() == Some("RFID e coletor de dados"),
        "descrição de projetos"
    );

    let destinos: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT codigo, whatsapp_encaminhamento_nome, whatsapp_encaminhamento_telefone FROM portaria_assuntos WHERE empresa_id = $1 ORDER BY ordem",
    )
    .bind(ctx.empresa_a)
    .fetch_all(pool)
    .await?;
    // Empresa BMI recebe o pré-preenchimento com Aline BMI, Suporte BMI e Medeiros.
    let destinos_esperados = vec![
        ("ORCAMENTO", Some("Aline BMI"), Some("5571984214556")),
        ("INSUMOS", Some("Aline BMI"), Some("5571984214556")),
        ("COMERCIAL", Some("Aline BMI"), Some("5571984214556")),
        ("FINANCEIRO", Some("Aline BMI"), Some("5571984214556")),
        ("TECNICO", Some("Suporte BMI"), Some("5571981650801")),
        ("PROJETOS", Some("Medeiros"), Some("5571982235050")),
        ("OUTRO", Some("Aline BMI"), Some("5571984214556")),
    ];
    for ((cod, nome, tel), (ec, en, et)) in destinos.iter().zip(&destinos_esperados) {
        ensure!(
            cod == ec && nome.as_deref() == *en && tel.as_deref() == *et,
            "destino whatsapp BMI {cod}: {nome:?} {tel:?}"
        );
    }

    // Empresa genérica (não-BMI) recebe assuntos genéricos sem telefones/nomes da BMI TAG.
    sqlx::query("SELECT portaria_semear_assuntos($1)")
        .bind(ctx.empresa_b)
        .execute(pool)
        .await?;
    let destinos_b: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT codigo, whatsapp_encaminhamento_nome, whatsapp_encaminhamento_telefone FROM portaria_assuntos WHERE empresa_id = $1 ORDER BY ordem",
    )
    .bind(ctx.empresa_b)
    .fetch_all(pool)
    .await?;
    ensure!(
        destinos_b.len() == 7,
        "7 assuntos genéricos semeados na empresa B"
    );
    for (cod, nome, tel) in &destinos_b {
        ensure!(
            nome.is_none() && tel.is_none(),
            "empresa genérica deve nascer sem encaminhamento: {cod}: {nome:?} {tel:?}"
        );
    }
    sqlx::query("DELETE FROM portaria_assuntos WHERE empresa_id = $1")
        .bind(ctx.empresa_b)
        .execute(pool)
        .await?;

    // Idempotente: semear de novo não duplica nem sobrescreve edição.
    sqlx::query("UPDATE portaria_assuntos SET responsaveis = '{Paula}' WHERE empresa_id = $1 AND codigo = 'FINANCEIRO'")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    let inseridos: i32 = sqlx::query_scalar("SELECT portaria_semear_assuntos($1)")
        .bind(ctx.empresa_a)
        .fetch_one(pool)
        .await?;
    ensure!(inseridos == 0, "semear de novo não insere nada");
    let fin: Vec<String> = sqlx::query_scalar("SELECT responsaveis FROM portaria_assuntos WHERE empresa_id = $1 AND codigo = 'FINANCEIRO'")
        .bind(ctx.empresa_a)
        .fetch_one(pool)
        .await?;
    ensure!(fin == vec!["Paula".to_string()], "edição preservada");
    sqlx::query("UPDATE portaria_assuntos SET responsaveis = '{Aline}' WHERE empresa_id = $1 AND codigo = 'FINANCEIRO'")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;

    // Validação da configuração.
    for (coluna, valor) in [
        ("fuso", "'Marte/Olimpo'"),
        (
            "horario",
            "'{\"seg_sex\": [[\"12:00\", \"08:00\"]]}'::jsonb",
        ),
    ] {
        let erro = sqlx::query(AssertSqlSafe(format!(
            "UPDATE portaria_config SET {coluna} = {valor} WHERE empresa_id = $1"
        )))
        .bind(ctx.empresa_a)
        .execute(pool)
        .await
        .expect_err("configuração inválida recusada");
        ensure!(
            erro.to_string().contains("PORTARIA_"),
            "erro inesperado em {coluna}: {erro}"
        );
    }
    Ok(())
}

async fn cenario_fk_cliente(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    let cliente_a: i32 = sqlx::query_scalar("INSERT INTO clientes (nome, telefone, empresa_id) VALUES ('Cliente A portaria', '557100000001', $1) RETURNING id")
        .bind(ctx.empresa_a).fetch_one(pool).await?;
    let cliente_b: i32 = sqlx::query_scalar("INSERT INTO clientes (nome, telefone, empresa_id) VALUES ('Cliente B portaria', '557100000002', $1) RETURNING id")
        .bind(ctx.empresa_b).fetch_one(pool).await?;
    let erro = sqlx::query("INSERT INTO portaria_contatos (empresa_id, telefone_chave, cliente_id) VALUES ($1, '557100000003', $2)")
        .bind(ctx.empresa_a).bind(cliente_b).execute(pool).await.expect_err("contato não pode referenciar cliente de outra empresa");
    ensure!(
        erro.to_string().contains("fk_portaria_contatos_cliente"),
        "FK de contato: {erro}"
    );
    let contato: i64 = sqlx::query_scalar("INSERT INTO portaria_contatos (empresa_id, telefone_chave, cliente_id) VALUES ($1, '557100000004', $2) RETURNING id")
        .bind(ctx.empresa_a).bind(cliente_a).fetch_one(pool).await?;
    let sessao: i64 = sqlx::query_scalar("INSERT INTO portaria_sessoes (empresa_id, telefone_chave, protocolo, contato_id, cliente_id, primeira_entrada_em, ultima_entrada_em) VALUES ($1, '557100000004', 'PT-261216-991', $2, $3, now(), now()) RETURNING id")
        .bind(ctx.empresa_a).bind(contato).bind(cliente_a).fetch_one(pool).await?;
    let erro = sqlx::query("INSERT INTO portaria_sessoes (empresa_id, telefone_chave, protocolo, cliente_id, primeira_entrada_em, ultima_entrada_em) VALUES ($1, '557100000005', 'PT-261216-992', $2, now(), now())")
        .bind(ctx.empresa_a).bind(cliente_b).execute(pool).await.expect_err("sessão não pode referenciar cliente de outra empresa");
    ensure!(
        erro.to_string().contains("fk_portaria_sessoes_cliente"),
        "FK de sessão: {erro}"
    );
    sqlx::query("DELETE FROM clientes WHERE id = $1")
        .bind(cliente_a)
        .execute(pool)
        .await?;
    let (empresa_ct, cliente_ct): (i32, Option<i32>) =
        sqlx::query_as("SELECT empresa_id, cliente_id FROM portaria_contatos WHERE id = $1")
            .bind(contato)
            .fetch_one(pool)
            .await?;
    let (empresa_s, cliente_s): (i32, Option<i32>) =
        sqlx::query_as("SELECT empresa_id, cliente_id FROM portaria_sessoes WHERE id = $1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    ensure!(
        empresa_ct == ctx.empresa_a
            && cliente_ct.is_none()
            && empresa_s == ctx.empresa_a
            && cliente_s.is_none(),
        "exclusão limpa só cliente_id"
    );
    sqlx::query("DELETE FROM portaria_sessoes WHERE id = $1")
        .bind(sessao)
        .execute(pool)
        .await?;
    sqlx::query("DELETE FROM portaria_contatos WHERE id = $1")
        .bind(contato)
        .execute(pool)
        .await?;
    sqlx::query("DELETE FROM clientes WHERE id = $1")
        .bind(cliente_b)
        .execute(pool)
        .await?;
    Ok(())
}

async fn cenario_numero_desconhecido(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    let a: Option<i32> = sqlx::query_scalar("SELECT portaria_empresa_do_numero($1)")
        .bind(NUMERO_A)
        .fetch_one(pool)
        .await?;
    ensure!(a == Some(ctx.empresa_a), "número da portaria → empresa A");
    for numero in [NUMERO_BMIBOT, "123", ""] {
        let e: Option<i32> = sqlx::query_scalar("SELECT portaria_empresa_do_numero($1)")
            .bind(numero)
            .fetch_one(pool)
            .await?;
        ensure!(e.is_none(), "número {numero} não é da portaria");
    }
    let (res, sessao, _) = ctx.msg(NUMERO_BMIBOT, "5571999990001").await?;
    ensure!(
        res == "NUMERO_DESCONHECIDO" && sessao.is_none(),
        "entrada do BMIBOT ignorada: {res}"
    );
    let (res, _) = ctx.eco(NUMERO_BMIBOT, "5571999990001", None).await?;
    ensure!(res == "NUMERO_DESCONHECIDO", "eco do BMIBOT ignorado");
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM portaria_eventos WHERE telefone_chave = '557199990001'",
    )
    .fetch_one(pool)
    .await?;
    ensure!(n == 0, "nada gravado para número desconhecido");
    Ok(())
}

async fn cenario_observacao(ctx: &Ctx) -> Result<()> {
    // Padrão: desligada + observação. Registra e classifica; nada na fila.
    let (res, sessao, acao) = ctx.msg(NUMERO_A, "5571999990002").await?;
    ensure!(
        res == "OBSERVACAO" && acao.is_none(),
        "observação: {res} {acao:?}"
    );
    let sessao = sessao.context("sessão registrada")?;
    ensure!(
        ctx.estado(sessao).await? == "NOVA",
        "sessão NOVA em observação"
    );
    let (res, _, acao) = ctx.msg(NUMERO_A, "5571999990002").await?;
    ensure!(
        res == "OBSERVACAO" && acao.is_none(),
        "segunda mensagem em observação"
    );

    // Ativa, mas ainda em observação.
    ctx.configurar(ctx.empresa_a, true, true, 0).await?;
    let (res, _, acao) = ctx.msg(NUMERO_A, "5571999990003").await?;
    ensure!(res == "OBSERVACAO" && acao.is_none(), "ativa + observação");
    // Fora da observação, mas desligada.
    ctx.configurar(ctx.empresa_a, false, false, 0).await?;
    let (res, s3, acao) = ctx.msg(NUMERO_A, "5571999990004").await?;
    ensure!(res == "OBSERVACAO" && acao.is_none(), "desligada");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM portaria_acoes WHERE empresa_id = $1")
        .bind(ctx.empresa_a)
        .fetch_one(&ctx.pool)
        .await?;
    ensure!(n == 0, "nenhuma ação enfileirada em observação/desligada");

    // Ligando de vez, a próxima mensagem de uma sessão NOVA começa a portaria.
    ctx.configurar(ctx.empresa_a, true, false, 0).await?;
    let (res, s, acao) = ctx.msg(NUMERO_A, "5571999990004").await?;
    ensure!(
        res == "NOVA_SESSAO" && s == s3 && acao.as_deref() == Some("SAUDACAO_FLOW"),
        "sessão NOVA retomada: {res} {acao:?}"
    );
    for s in [Some(sessao), s3] {
        ctx.encerrar(s.unwrap()).await?;
    }
    let s2: i64 = sqlx::query_scalar(
        "SELECT id FROM portaria_sessoes WHERE empresa_id = $1 AND telefone_chave = '557199990003'",
    )
    .bind(ctx.empresa_a)
    .fetch_one(&ctx.pool)
    .await?;
    ctx.encerrar(s2).await?;
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM portaria_acoes WHERE empresa_id = $1 AND estado = 'PENDENTE'",
    )
    .bind(ctx.empresa_a)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(n == 0, "encerrar cancela as pendentes");
    Ok(())
}

async fn cenario_dedup_e_atraso(ctx: &Ctx) -> Result<()> {
    ctx.configurar(ctx.empresa_a, true, false, 20).await?;
    let w = ctx.wamid("dup");
    let (res, sessao, acao) = ctx.entrada(NUMERO_A, &w, "5571999990010", None).await?;
    ensure!(
        res == "NOVA_SESSAO" && acao.as_deref() == Some("SAUDACAO_FLOW"),
        "desconhecido → saudação"
    );
    let sessao = sessao.unwrap();
    let (res, s, _) = ctx.entrada(NUMERO_A, &w, "5571999990010", None).await?;
    ensure!(res == "DUPLICADO" && s.is_none(), "mesmo wamid → DUPLICADO");
    let (res, _) = sqlx::query_as::<_, (String, Option<i64>)>("SELECT resultado, sessao_id FROM portaria_registrar_eco($1, $2, '5571999990010', NULL, 'text', NULL)")
        .bind(NUMERO_A)
        .bind(&w)
        .fetch_one(&ctx.pool)
        .await?;
    ensure!(res == "DUPLICADO", "wamid já visto como eco → DUPLICADO");
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_FORMULARIO",
        "eco duplicado não muda nada"
    );

    let atraso: f64 = sqlx::query_scalar(
        "SELECT EXTRACT(EPOCH FROM (enviar_apos - criada_em))::float8 FROM portaria_acoes WHERE sessao_id = $1 AND tipo = 'SAUDACAO_FLOW'",
    )
    .bind(sessao)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        (19.0..=21.0).contains(&atraso),
        "atraso de 20 s, veio {atraso}"
    );
    let lembrete: f64 = sqlx::query_scalar(
        "SELECT EXTRACT(EPOCH FROM (enviar_apos - criada_em))::float8 FROM portaria_acoes WHERE sessao_id = $1 AND tipo = 'LEMBRETE'",
    )
    .bind(sessao)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        (1819.0..=1821.0).contains(&lembrete),
        "lembrete 30 min depois da saudação, veio {lembrete}"
    );
    ensure!(
        ctx.reservar().await?.iter().all(|r| r.sessao_id != sessao),
        "nada vence antes do atraso"
    );
    // Cliente insiste durante o atraso: só registra.
    let (res, _, acao) = ctx.msg(NUMERO_A, "5571999990010").await?;
    ensure!(
        res == "REGISTRADA" && acao.is_none(),
        "mensagem durante o atraso só registra: {res} {acao:?}"
    );
    ctx.encerrar(sessao).await?;
    ctx.configurar(ctx.empresa_a, true, false, 0).await?;
    Ok(())
}

async fn cenario_reconhecido(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    // Cliente com celular cadastrado COM o nono dígito; mensagem chega SEM ele.
    let cliente: i32 = sqlx::query_scalar(
        "INSERT INTO clientes (nome, nome_fantasia, tipo_pessoa, telefone, empresa_id, ativo) VALUES ('Cliente Um', 'Gráfica Um', 'PJ', '(71) 98888-1111', $1, true) RETURNING id",
    )
    .bind(ctx.empresa_a)
    .fetch_one(pool)
    .await?;
    let (res, sessao, acao) = ctx.msg(NUMERO_A, "557188881111").await?;
    ensure!(
        res == "NOVA_SESSAO" && acao.as_deref() == Some("MENU_ASSUNTO"),
        "reconhecido sem nono dígito → menu: {res} {acao:?}"
    );
    let sessao = sessao.unwrap();
    let (por, autoos, cli, nome): (Option<String>, bool, Option<i32>, Option<String>) =
        sqlx::query_as("SELECT reconhecido_por, reconhecido_autoos, cliente_id, nome_tratamento FROM portaria_sessoes WHERE id = $1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    ensure!(
        por.as_deref() == Some("CLIENTE")
            && autoos
            && cli == Some(cliente)
            && nome.as_deref() == Some("Gráfica Um"),
        "dados do reconhecimento"
    );
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_ASSUNTO",
        "estado do reconhecido"
    );
    let entregues = ctx.enviar_tudo(sessao).await?;
    let menu = entregues
        .iter()
        .find(|r| r.tipo == "MENU_ASSUNTO")
        .context("menu reservado")?;
    let assuntos = menu.payload["assuntos"]
        .as_array()
        .context("assuntos no payload")?;
    ensure!(
        assuntos.len() == 7
            && assuntos[4]["id"] == "assunto:tecnico"
            && assuntos[5]["descricao"] == "RFID e coletor de dados",
        "menu montado: {assuntos:?}"
    );
    ensure!(
        menu.payload["reconhecido"] == true && menu.payload["nome"] == "Gráfica Um",
        "saudação do reconhecido"
    );
    ensure!(
        menu.destino.as_deref() == Some("557188881111"),
        "destino é o número como veio da Meta"
    );
    ctx.encerrar(sessao).await?;

    // Contato do cliente cadastrado SEM o nono dígito; mensagem chega COM ele.
    let outro: i32 = sqlx::query_scalar("INSERT INTO clientes (nome, tipo_pessoa, telefone, empresa_id, ativo) VALUES ('Cliente Dois', 'PJ', '7133330000', $1, true) RETURNING id")
        .bind(ctx.empresa_a)
        .fetch_one(pool)
        .await?;
    sqlx::query("INSERT INTO cliente_contatos (empresa_id, cliente_id, nome, telefone, ativo) VALUES ($1, $2, 'Joana Compras', '71 8777-2222', true)")
        .bind(ctx.empresa_a)
        .bind(outro)
        .execute(pool)
        .await?;
    let (res, sessao, acao) = ctx.msg(NUMERO_A, "+55 71 98777-2222").await?;
    ensure!(
        res == "NOVA_SESSAO" && acao.as_deref() == Some("MENU_ASSUNTO"),
        "contato reconhecido com nono dígito → menu"
    );
    let (por, cli, nome): (Option<String>, Option<i32>, Option<String>) = sqlx::query_as(
        "SELECT reconhecido_por, cliente_id, nome_tratamento FROM portaria_sessoes WHERE id = $1",
    )
    .bind(sessao.unwrap())
    .fetch_one(pool)
    .await?;
    ensure!(
        por.as_deref() == Some("CONTATO_CLIENTE")
            && cli == Some(outro)
            && nome.as_deref() == Some("Joana Compras"),
        "contato do cliente"
    );
    ctx.encerrar(sessao.unwrap()).await?;

    // Telefone secundário e cliente inativo.
    sqlx::query("INSERT INTO clientes (nome, tipo_pessoa, telefone, telefone_secundario, empresa_id, ativo) VALUES ('Cliente Três', 'PJ', '7130000000', '71 99666-3333', $1, true)")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    let (_, sessao, acao) = ctx.msg(NUMERO_A, "5571996663333").await?;
    ensure!(
        acao.as_deref() == Some("MENU_ASSUNTO"),
        "telefone secundário reconhece"
    );
    ctx.encerrar(sessao.unwrap()).await?;
    sqlx::query("INSERT INTO clientes (nome, tipo_pessoa, telefone, empresa_id, ativo) VALUES ('Inativo', 'PJ', '71 99555-4444', $1, false)")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    let (_, sessao, acao) = ctx.msg(NUMERO_A, "5571995554444").await?;
    ensure!(
        acao.as_deref() == Some("SAUDACAO_FLOW"),
        "cliente inativo não reconhece"
    );
    ctx.encerrar(sessao.unwrap()).await?;

    // Mesmo número em dois clientes: reconhecido, com marcação de conferência.
    sqlx::query("INSERT INTO clientes (nome, tipo_pessoa, telefone, empresa_id, ativo) VALUES ('Duplicado A', 'PJ', '71 99444-5555', $1, true), ('Duplicado B', 'PJ', '7194445555', $1, true)")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    let (_, sessao, acao) = ctx.msg(NUMERO_A, "5571994445555").await?;
    ensure!(
        acao.as_deref() == Some("MENU_ASSUNTO"),
        "duplicado segue reconhecido"
    );
    ensure!(
        ctx.marcacoes(sessao.unwrap()).await? == vec!["CONFERIR_CADASTRO".to_string()],
        "marcação de conferência"
    );
    ctx.encerrar(sessao.unwrap()).await?;
    Ok(())
}

async fn cenario_eco(ctx: &Ctx) -> Result<()> {
    ctx.configurar(ctx.empresa_a, true, false, 20).await?;
    let (_, sessao, acao) = ctx.msg(NUMERO_A, "5571999990020").await?;
    ensure!(acao.as_deref() == Some("SAUDACAO_FLOW"), "saudação na fila");
    let sessao = sessao.unwrap();
    // A equipe responde pelo app antes do atraso vencer.
    let (res, s) = ctx.eco(NUMERO_A, "557199990020", None).await?;
    ensure!(res == "HUMANO" && s == Some(sessao), "eco → HUMANO: {res}");
    ensure!(
        ctx.estado(sessao).await? == "EM_ATENDIMENTO_HUMANO",
        "estado humano"
    );
    ensure!(
        ctx.pendentes(sessao).await?.is_empty(),
        "eco cancela as pendentes"
    );
    let acoes = ctx.acoes(sessao).await?;
    ensure!(
        acoes.iter().all(|(_, e)| e == "CANCELADA"),
        "todas canceladas: {acoes:?}"
    );
    let acao_cancelada: i64 = sqlx::query_scalar(
        "SELECT id FROM portaria_acoes WHERE sessao_id = $1 ORDER BY id LIMIT 1",
    )
    .bind(sessao)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        ctx.concluir(acao_cancelada, "ENVIADA", Some("wamid.cancelada"))
            .await?
            == "IGNORADA",
        "eco humano não ressuscita ação cancelada"
    );
    let (assumiu, ultimo): (Option<DateTime<Utc>>, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT humano_assumiu_em, ultimo_humano_em FROM portaria_sessoes WHERE id = $1",
    )
    .bind(sessao)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        assumiu.is_some() && ultimo.is_some(),
        "momentos do humano gravados"
    );
    // Cliente escreve de novo: bot calado.
    let (res, _, acao) = ctx.msg(NUMERO_A, "5571999990020").await?;
    ensure!(
        res == "HUMANO" && acao.is_none(),
        "bot calado em atendimento humano"
    );
    // Segundo eco não muda o primeiro momento.
    ctx.eco(NUMERO_A, "5571999990020", None).await?;
    let assumiu2: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT humano_assumiu_em FROM portaria_sessoes WHERE id = $1")
            .bind(sessao)
            .fetch_one(&ctx.pool)
            .await?;
    ensure!(assumiu2 == assumiu, "humano_assumiu_em é o primeiro eco");
    // Eco do próprio bot (wamid de ação enviada) é ignorado.
    let (_, s2, _) = ctx.msg(NUMERO_A, "5571999990021").await?;
    let s2 = s2.unwrap();
    ctx.configurar(ctx.empresa_a, true, false, 0).await?;
    sqlx::query("UPDATE portaria_acoes SET enviar_apos = now() WHERE sessao_id = $1 AND tipo = 'SAUDACAO_FLOW'").bind(s2).execute(&ctx.pool).await?;
    let r = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == s2)
        .context("saudação de s2")?;
    let wamid_bot = ctx.wamid("bot");
    ctx.concluir(r.acao_id, "ENVIADA", Some(&wamid_bot)).await?;
    let (res, _): (String, Option<i64>) = sqlx::query_as("SELECT resultado, sessao_id FROM portaria_registrar_eco($1, $2, '5571999990021', NULL, 'text', NULL)")
        .bind(NUMERO_A)
        .bind(&wamid_bot)
        .fetch_one(&ctx.pool)
        .await?;
    ensure!(res == "BOT", "eco do bot ignorado: {res}");
    ensure!(
        ctx.estado(s2).await? == "AGUARDANDO_FORMULARIO",
        "eco do bot não silencia"
    );
    // Corrida: eco SMB aparece antes da confirmação do motor. Concluir reconcilia o wamid e restaura o estágio.
    let (_, s3, _) = ctx.msg(NUMERO_A, "5571999990022").await?;
    let s3 = s3.unwrap();
    let r3 = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == s3)
        .context("reserva corrida eco")?;
    let lembrete_antes: DateTime<Utc> = sqlx::query_scalar(
        "SELECT enviar_apos FROM portaria_acoes WHERE sessao_id = $1 AND tipo = 'LEMBRETE' AND payload ->> 'origem' = 'AGENDADO'",
    ).bind(s3).fetch_one(&ctx.pool).await?;
    let w3 = ctx.wamid("race_bot");
    let (race_res, _) = sqlx::query_as::<_, (String, Option<i64>)>("SELECT resultado, sessao_id FROM portaria_registrar_eco($1, $2, '5571999990022', NULL, 'text', NULL)")
        .bind(NUMERO_A).bind(&w3).fetch_one(&ctx.pool).await?;
    ensure!(
        race_res == "HUMANO" && ctx.estado(s3).await? == "EM_ATENDIMENTO_HUMANO",
        "eco antecipado inicialmente silencia"
    );
    ctx.concluir(r3.acao_id, "ENVIADA", Some(&w3)).await?;
    ensure!(
        ctx.estado(s3).await? == "AGUARDANDO_FORMULARIO",
        "conclusão reconhece eco antecipado do bot"
    );
    let origem: String = sqlx::query_scalar("SELECT origem FROM portaria_eventos WHERE wamid = $1")
        .bind(&w3)
        .fetch_one(&ctx.pool)
        .await?;
    ensure!(origem == "BOT", "evento antecipado reconciliado como BOT");
    let lembretes: Vec<(String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT estado, enviar_apos FROM portaria_acoes WHERE sessao_id = $1 AND tipo = 'LEMBRETE' AND payload ->> 'origem' = 'AGENDADO'",
    ).bind(s3).fetch_all(&ctx.pool).await?;
    ensure!(
        lembretes.len() == 1 && lembretes[0].0 == "PENDENTE" && lembretes[0].1 == lembrete_antes,
        "lembrete agendado restaurado uma única vez preservando horário: {lembretes:?}"
    );
    let marcas_s3: (Option<DateTime<Utc>>, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT humano_assumiu_em, ultimo_humano_em FROM portaria_sessoes WHERE id = $1",
    )
    .bind(s3)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        marcas_s3 == (None, None),
        "eco falso não deixa marcas humanas: {marcas_s3:?}"
    );

    // Formulário recebido durante o eco provisório é reprocessado após confirmar que era o bot.
    let (_, s6, _) = ctx.msg(NUMERO_A, "5571999990026").await?;
    let s6 = s6.unwrap();
    let r6 = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == s6)
        .context("reserva formulário antes")?;
    let token6 = r6.flow_token.clone().context("token do formulário")?;
    let w6 = ctx.wamid("race_flow");
    let (eco6, _) = sqlx::query_as::<_, (String, Option<i64>)>("SELECT resultado, sessao_id FROM portaria_registrar_eco($1, $2, '5571999990026', NULL, 'text', NULL)")
        .bind(NUMERO_A).bind(&w6).fetch_one(&ctx.pool).await?;
    ensure!(
        eco6 == "HUMANO",
        "eco antes da conclusão deixa sessão humana provisória"
    );
    let flow6: String = sqlx::query_scalar("SELECT resultado FROM portaria_registrar_resposta_flow($1, $2, $3, NULL, NULL, $4, NULL)")
        .bind(NUMERO_A).bind(ctx.wamid("flow_token_no_payload")).bind("5571999990026")
        .bind(serde_json::json!({"sem_cnpj": true, "nome_contato": "Contato recuperado", "flow_token": token6}))
        .fetch_one(&ctx.pool).await?;
    ensure!(
        flow6 == "HUMANO",
        "resposta com token no JSON aguarda reconciliação"
    );
    let (flow_hash6, flow_args6): (Option<String>, serde_json::Value) = sqlx::query_as("SELECT flow_token_hash, argumento FROM portaria_entradas_pendentes_eco WHERE sessao_id = $1 AND tipo = 'flow'").bind(s6).fetch_one(&ctx.pool).await?;
    let hashes_s6: Vec<String> =
        sqlx::query_scalar("SELECT flow_tokens_hash FROM portaria_sessoes WHERE id = $1")
            .bind(s6)
            .fetch_one(&ctx.pool)
            .await?;
    ensure!(
        flow_hash6.as_ref().is_some_and(|h| hashes_s6.contains(h))
            && !flow_args6.to_string().contains(&token6),
        "buffer guarda somente hash do token e resposta sem token em claro"
    );
    let token_em_todas_colunas: bool = sqlx::query_scalar("SELECT row_to_json(e)::text LIKE '%' || $2 || '%' FROM portaria_entradas_pendentes_eco e WHERE e.sessao_id = $1 AND e.tipo = 'flow'")
        .bind(s6).bind(&token6).fetch_one(&ctx.pool).await?;
    ensure!(
        !token_em_todas_colunas,
        "token original não aparece em nenhuma coluna do buffer"
    );
    ctx.concluir(r6.acao_id, "ENVIADA", Some(&w6)).await?;
    let estado_lembrete6: String = sqlx::query_scalar("SELECT estado FROM portaria_acoes WHERE sessao_id = $1 AND tipo = 'LEMBRETE' AND payload ->> 'origem' = 'AGENDADO'")
        .bind(s6).fetch_one(&ctx.pool).await?;
    ensure!(
        estado_lembrete6 == "CANCELADA",
        "formulário recuperado impede restauração do lembrete"
    );
    let (contato, nome, marcas): (Option<i64>, Option<String>, Vec<String>) = sqlx::query_as(
        "SELECT s.contato_id, pc.nome_contato, s.marcacoes FROM portaria_sessoes s LEFT JOIN portaria_contatos pc ON pc.id = s.contato_id WHERE s.id = $1",
    ).bind(s6).fetch_one(&ctx.pool).await?;
    ensure!(
        contato.is_some()
            && nome.as_deref() == Some("Contato recuperado")
            && marcas.contains(&"SEM_CNPJ".to_string()),
        "campos do Flow recuperados: {contato:?} {nome:?} {marcas:?}"
    );
    ensure!(
        ctx.estado(s6).await? == "AGUARDANDO_CONFIRMACAO",
        "Flow recuperado avança para confirmação"
    );
    ensure!(
        ctx.pendentes(s6).await? == vec!["CONFIRMAR_EMPRESA".to_string()],
        "próxima ação do Flow recuperado enfileirada"
    );
    let pendentes_eco: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM portaria_entradas_pendentes_eco WHERE sessao_id = $1",
    )
    .bind(s6)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        pendentes_eco == 0,
        "entrada pendente removida após processamento"
    );

    // Flow recebido antes do eco da saudação preserva a etapa de confirmação.
    let (_, s_pre_eco, _) = ctx.msg(NUMERO_A, "5571999990036").await?;
    let s_pre_eco = s_pre_eco.unwrap();
    let saudacao_pre_eco = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == s_pre_eco)
        .context("saudação pré-eco")?;
    let token_pre_eco = saudacao_pre_eco
        .flow_token
        .clone()
        .context("token pré-eco")?;
    let (flow_pre_eco, _, _) = ctx
        .flow(
            NUMERO_A,
            "5571999990036",
            &token_pre_eco,
            serde_json::json!({"sem_cnpj": true, "nome_contato": "Antes do eco"}),
        )
        .await?;
    ensure!(
        flow_pre_eco == "CONFIRMAR_EMPRESA"
            && ctx.estado(s_pre_eco).await? == "AGUARDANDO_CONFIRMACAO",
        "Flow avança antes do eco"
    );
    let w_pre_eco = ctx.wamid("eco_depois_flow");
    let (eco_pre_eco, _) = sqlx::query_as::<_, (String, Option<i64>)>("SELECT resultado, sessao_id FROM portaria_registrar_eco($1, $2, '5571999990036', NULL, 'text', NULL)")
        .bind(NUMERO_A).bind(&w_pre_eco).fetch_one(&ctx.pool).await?;
    ensure!(
        eco_pre_eco == "HUMANO",
        "eco posterior silencia provisoriamente"
    );
    ctx.concluir(saudacao_pre_eco.acao_id, "ENVIADA", Some(&w_pre_eco))
        .await?;
    ensure!(
        ctx.estado(s_pre_eco).await? == "AGUARDANDO_CONFIRMACAO",
        "restaura estado avançado antes do eco"
    );
    ensure!(
        ctx.pendentes(s_pre_eco).await? == vec!["CONFIRMAR_EMPRESA".to_string()],
        "reabre confirmação cancelada pelo eco falso"
    );

    // Texto livre e botão/lista também devem atravessar a janela falsa na ordem recebida.
    let (_, s7, _) = ctx.msg(NUMERO_A, "5571999990027").await?;
    let s7 = s7.unwrap();
    let r7 = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == s7)
        .context("reserva texto durante corrida")?;
    let w7 = ctx.wamid("race_text_bot");
    sqlx::query(
        "SELECT * FROM portaria_registrar_eco($1, $2, '5571999990027', NULL, 'text', NULL)",
    )
    .bind(NUMERO_A)
    .bind(&w7)
    .execute(&ctx.pool)
    .await?;
    let (texto7, _, _) = ctx.msg(NUMERO_A, "5571999990027").await?;
    ensure!(
        texto7 == "HUMANO",
        "texto aguarda reconciliação do eco falso"
    );
    ctx.concluir(r7.acao_id, "ENVIADA", Some(&w7)).await?;
    ensure!(
        ctx.estado(s7).await? == "AGUARDANDO_FORMULARIO",
        "texto recuperado mantém a etapa do formulário"
    );
    let lembrete_texto: i64 = sqlx::query_scalar("SELECT count(*) FROM portaria_acoes WHERE sessao_id = $1 AND tipo = 'LEMBRETE' AND payload ->> 'origem' = 'TEXTO' AND estado = 'PENDENTE'")
        .bind(s7).fetch_one(&ctx.pool).await?;
    ensure!(
        lembrete_texto == 1,
        "texto recuperado antecipa o lembrete exatamente uma vez"
    );

    let (_, s8, _) = ctx.msg(NUMERO_A, "5571999990028").await?;
    let s8 = s8.unwrap();
    let r8 = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == s8)
        .context("reserva botão durante corrida")?;
    let w8 = ctx.wamid("race_button_bot");
    sqlx::query(
        "SELECT * FROM portaria_registrar_eco($1, $2, '5571999990028', NULL, 'text', NULL)",
    )
    .bind(NUMERO_A)
    .bind(&w8)
    .execute(&ctx.pool)
    .await?;
    let (botao8, _, _) = sqlx::query_as::<_, (String, Option<i64>, Option<String>)>("SELECT resultado, sessao_id, acao FROM portaria_registrar_botao($1, $2, '5571999990028', NULL, 'confirmo', NULL)")
        .bind(NUMERO_A).bind(ctx.wamid("button_pending")).fetch_one(&ctx.pool).await?;
    ensure!(
        botao8 == "HUMANO",
        "botão aguarda reconciliação do eco falso"
    );
    ctx.concluir(r8.acao_id, "ENVIADA", Some(&w8)).await?;
    ensure!(
        ctx.estado(s8).await? == "AGUARDANDO_FORMULARIO",
        "botão fora de etapa é processado como entrada comum"
    );
    let lembrete_botao: i64 = sqlx::query_scalar("SELECT count(*) FROM portaria_acoes WHERE sessao_id = $1 AND tipo = 'LEMBRETE' AND payload ->> 'origem' = 'TEXTO' AND estado = 'PENDENTE'")
        .bind(s8).fetch_one(&ctx.pool).await?;
    ensure!(lembrete_botao == 1, "botão recuperado processado uma vez");

    // O atendente pode responder enquanto o envio está em andamento e antes do eco do bot.
    let (_, s5, _) = ctx.msg(NUMERO_A, "5571999990024").await?;
    let s5 = s5.unwrap();
    let r5 = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == s5)
        .context("reserva humano antes")?;
    let token5 = r5
        .flow_token
        .clone()
        .context("token do Flow da sessão humana")?;
    let humano_em = Utc::now() + chrono::Duration::milliseconds(1);
    let (res_humano, _) = ctx.eco(NUMERO_A, "5571999990024", Some(humano_em)).await?;
    ensure!(
        res_humano == "HUMANO",
        "eco humano enquanto envio em andamento"
    );
    let (res_bot, _) = sqlx::query_as::<_, (String, Option<i64>)>("SELECT resultado, sessao_id FROM portaria_registrar_eco($1, $2, '5571999990024', NULL, 'text', NULL)")
        .bind(NUMERO_A).bind("wamid.echo.bot.antes").fetch_one(&ctx.pool).await?;
    ensure!(res_bot == "HUMANO", "eco do bot recebido depois do humano");
    let marcas_antes: (Option<DateTime<Utc>>, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT humano_assumiu_em, ultimo_humano_em FROM portaria_sessoes WHERE id = $1",
    )
    .bind(s5)
    .fetch_one(&ctx.pool)
    .await?;
    ctx.concluir(r5.acao_id, "ENVIADA", Some("wamid.echo.bot.antes"))
        .await?;
    ensure!(
        ctx.estado(s5).await? == "EM_ATENDIMENTO_HUMANO",
        "conclusão preserva atendimento humano anterior"
    );
    let (assumiu5, ultimo5): (Option<DateTime<Utc>>, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT humano_assumiu_em, ultimo_humano_em FROM portaria_sessoes WHERE id = $1",
    )
    .bind(s5)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        assumiu5.is_some() && ultimo5.is_some(),
        "marcas humanas preservadas"
    );
    ensure!(
        (assumiu5, ultimo5) == marcas_antes,
        "timestamps humanos preservados: antes={marcas_antes:?}, depois={assumiu5:?}/{ultimo5:?}"
    );
    let (res_cliente, _, acao_cliente) = ctx.msg(NUMERO_A, "5571999990024").await?;
    ensure!(
        res_cliente == "HUMANO" && acao_cliente.is_none(),
        "mensagem seguinte continua silenciada"
    );
    let (res_flow_real, _, _) = ctx
        .flow(
            NUMERO_A,
            "5571999990024",
            &token5,
            serde_json::json!({"sem_cnpj": true}),
        )
        .await?;
    let (res_botao_real, _, _) = ctx.botao(NUMERO_A, "5571999990024", "confirmo").await?;
    let buffer_humano_real: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM portaria_entradas_pendentes_eco WHERE sessao_id = $1",
    )
    .bind(s5)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        res_flow_real == "IGNORADA" && res_botao_real == "HUMANO" && buffer_humano_real == 0,
        "Flow/texto/botão do atendimento humano real não são guardados"
    );

    // Um eco humano posterior sempre prevalece sobre a reconciliação do eco do bot.
    let (_, s4, _) = ctx.msg(NUMERO_A, "5571999990023").await?;
    let s4 = s4.unwrap();
    let r4 = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == s4)
        .context("reserva eco humano posterior")?;
    let token4 = r4.flow_token.clone().context("token de s4")?;
    let w4 = ctx.wamid("race_bot_human");
    sqlx::query(
        "SELECT * FROM portaria_registrar_eco($1, $2, '5571999990023', NULL, 'text', NULL)",
    )
    .bind(NUMERO_A)
    .bind(&w4)
    .execute(&ctx.pool)
    .await?;
    let (flow_humano, _, _) = ctx
        .flow(
            NUMERO_A,
            "5571999990023",
            &token4,
            serde_json::json!({"sem_cnpj": true}),
        )
        .await?;
    ensure!(
        flow_humano == "HUMANO",
        "Flow aguarda enquanto há eco humano real após o envio"
    );
    ctx.eco(
        NUMERO_A,
        "5571999990023",
        Some(Utc::now() + chrono::Duration::milliseconds(1)),
    )
    .await?;
    ctx.concluir(r4.acao_id, "ENVIADA", Some(&w4)).await?;
    ensure!(
        ctx.estado(s4).await? == "EM_ATENDIMENTO_HUMANO",
        "eco humano posterior mantém silêncio"
    );
    let lembrete_s4: String = sqlx::query_scalar("SELECT estado FROM portaria_acoes WHERE sessao_id = $1 AND tipo = 'LEMBRETE' AND payload ->> 'origem' = 'AGENDADO'")
        .bind(s4).fetch_one(&ctx.pool).await?;
    ensure!(
        lembrete_s4 == "CANCELADA",
        "eco humano real mantém lembrete cancelado"
    );
    ensure!(
        ctx.estado(s4).await? == "EM_ATENDIMENTO_HUMANO",
        "entrada não é recuperada após eco humano real"
    );
    let recuperadas_humano: i64 = sqlx::query_scalar("SELECT count(*) FROM portaria_contatos WHERE empresa_id = $1 AND telefone_chave = '5571999990023'").bind(ctx.empresa_a).fetch_one(&ctx.pool).await?;
    ensure!(
        recuperadas_humano == 0,
        "Flow pendente não processado após takeover real"
    );
    let pendentes_humano: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM portaria_entradas_pendentes_eco WHERE sessao_id = $1",
    )
    .bind(s4)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        pendentes_humano == 0,
        "entrada pendente apagada após takeover real"
    );
    ctx.encerrar(sessao).await?;
    ctx.encerrar(s2).await?;
    ctx.encerrar(s3).await?;
    ctx.encerrar(s4).await?;
    ctx.encerrar(s5).await?;
    ctx.encerrar(s6).await?;
    ctx.encerrar(s7).await?;
    ctx.encerrar(s8).await?;
    Ok(())
}

async fn cenario_eco_antes_e_24h(ctx: &Ctx) -> Result<()> {
    // Eco chega antes da mensagem do cliente (fora de ordem), mesmo com momento um pouco depois.
    let agora = Utc::now();
    let (res, s) = ctx.eco(NUMERO_A, "5571999990030", Some(agora)).await?;
    ensure!(
        res == "REGISTRADO" && s.is_none(),
        "eco sem sessão só registra"
    );
    let (res, sessao, acao) = ctx.msg(NUMERO_A, "5571999990030").await?;
    ensure!(
        res == "HUMANO" && acao.is_none(),
        "eco antes → bot calado: {res}"
    );
    ensure!(
        ctx.estado(sessao.unwrap()).await? == "EM_ATENDIMENTO_HUMANO",
        "sessão nasce humana"
    );
    ensure!(
        ctx.acoes(sessao.unwrap()).await?.is_empty(),
        "nada enfileirado"
    );
    ctx.encerrar(sessao.unwrap()).await?;
    // Depois do encerramento, o mesmo eco antigo não cala mais o bot.
    let (_, s, acao) = ctx.msg(NUMERO_A, "5571999990030").await?;
    ensure!(
        acao.as_deref() == Some("SAUDACAO_FLOW"),
        "bot volta depois de ENCERRADA"
    );
    ctx.encerrar(s.unwrap()).await?;

    // Eco de 20 h atrás (conversa em andamento): nova mensagem não dispara a portaria.
    ctx.eco(
        NUMERO_A,
        "5571999990031",
        Some(agora - chrono::Duration::hours(20)),
    )
    .await?;
    let (res, s, _) = ctx.msg(NUMERO_A, "5571999990031").await?;
    ensure!(res == "HUMANO", "eco nas últimas 24 h → humano");
    ctx.encerrar(s.unwrap()).await?;
    // Eco de 25 h atrás não conta.
    ctx.eco(
        NUMERO_A,
        "5571999990032",
        Some(agora - chrono::Duration::hours(25)),
    )
    .await?;
    let (res, s, acao) = ctx.msg(NUMERO_A, "5571999990032").await?;
    ensure!(
        res == "NOVA_SESSAO" && acao.as_deref() == Some("SAUDACAO_FLOW"),
        "eco de 25 h não cala: {res}"
    );
    ctx.encerrar(s.unwrap()).await?;
    Ok(())
}

async fn cenario_restauracao_estados_eco(ctx: &Ctx) -> Result<()> {
    for (i, (tipo, estado, esperado)) in [
        (
            "REPETIR_CONFIRMACAO",
            "AGUARDANDO_CONFIRMACAO",
            "AGUARDANDO_CONFIRMACAO",
        ),
        ("PASSAGEM", "ENCAMINHADA", "ENCAMINHADA"),
        ("AVISO_FORA_HORARIO", "ENCAMINHADA", "ENCAMINHADA"),
    ]
    .into_iter()
    .enumerate()
    {
        let de = format!("55719999901{i:02}");
        let (_, sessao, _) = ctx.msg(NUMERO_A, &de).await?;
        let sessao = sessao.context("sessão para restaurar")?;
        sqlx::query("UPDATE portaria_sessoes SET estado = $2 WHERE id = $1")
            .bind(sessao)
            .bind(estado)
            .execute(&ctx.pool)
            .await?;
        sqlx::query(
            "UPDATE portaria_acoes SET tipo = $2 WHERE sessao_id = $1 AND estado = 'PENDENTE'",
        )
        .bind(sessao)
        .bind(tipo)
        .execute(&ctx.pool)
        .await?;
        let acao = ctx
            .reservar()
            .await?
            .into_iter()
            .find(|a| a.sessao_id == sessao)
            .with_context(|| format!("ação {tipo} reservada"))?;
        let wamid = ctx.wamid("eco_restaurar");
        let resultado: String = sqlx::query_scalar(
            "SELECT resultado FROM portaria_registrar_eco($1, $2, $3, NULL, 'text', NULL)",
        )
        .bind(NUMERO_A)
        .bind(&wamid)
        .bind(&de)
        .fetch_one(&ctx.pool)
        .await?;
        ensure!(resultado == "HUMANO", "eco provisório para {tipo}");
        ctx.concluir(acao.acao_id, "ENVIADA", Some(&wamid)).await?;
        ensure!(
            ctx.estado(sessao).await? == esperado,
            "{tipo} restaura {esperado}"
        );
        ctx.encerrar(sessao).await?;
    }
    Ok(())
}

async fn cenario_reserva_cancela(ctx: &Ctx) -> Result<()> {
    let (_, sessao, _) = ctx.msg(NUMERO_A, "5571999990040").await?;
    let sessao = sessao.unwrap();
    // A sessão vira humana por fora do eco (ex.: estado mudou entre a criação e a reserva).
    sqlx::query("UPDATE portaria_sessoes SET estado = 'EM_ATENDIMENTO_HUMANO', ultimo_humano_em = now() WHERE id = $1").bind(sessao).execute(&ctx.pool).await?;
    let reservadas = ctx.reservar().await?;
    ensure!(
        reservadas.iter().all(|r| r.sessao_id != sessao),
        "reserva não entrega ação de sessão humana"
    );
    let acoes = ctx.acoes(sessao).await?;
    ensure!(
        acoes
            .iter()
            .any(|(t, e)| t == "SAUDACAO_FLOW" && e == "CANCELADA"),
        "cancelada na reserva: {acoes:?}"
    );
    let motivo: Option<String> = sqlx::query_scalar(
        "SELECT motivo FROM portaria_acoes WHERE sessao_id = $1 AND tipo = 'SAUDACAO_FLOW'",
    )
    .bind(sessao)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        motivo.as_deref() == Some("SESSAO_EM_ATENDIMENTO_HUMANO"),
        "motivo: {motivo:?}"
    );
    ctx.encerrar(sessao).await?;

    // Portaria desligada depois de enfileirar: a reserva cancela.
    let (_, s2, _) = ctx.msg(NUMERO_A, "5571999990041").await?;
    ctx.configurar(ctx.empresa_a, false, false, 0).await?;
    ensure!(
        ctx.reservar()
            .await?
            .iter()
            .all(|r| r.sessao_id != s2.unwrap()),
        "desligada não entrega"
    );
    ctx.configurar(ctx.empresa_a, true, false, 0).await?;
    ctx.encerrar(s2.unwrap()).await?;

    // ENVIANDO abandonada vira INCERTA e não volta para a fila.
    let (_, s3, _) = ctx.msg(NUMERO_A, "5571999990042").await?;
    let s3 = s3.unwrap();
    let r = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == s3)
        .context("reserva s3")?;
    sqlx::query(
        "UPDATE portaria_acoes SET reservada_em = now() - interval '10 minutes' WHERE id = $1",
    )
    .bind(r.acao_id)
    .execute(&ctx.pool)
    .await?;
    ctx.reservar().await?;
    let estado: String = sqlx::query_scalar("SELECT estado FROM portaria_acoes WHERE id = $1")
        .bind(r.acao_id)
        .fetch_one(&ctx.pool)
        .await?;
    ensure!(estado == "INCERTA", "abandonada → INCERTA, veio {estado}");
    ensure!(
        ctx.concluir(r.acao_id, "ENVIADA", Some("wamid.tardio"))
            .await?
            == "IGNORADA",
        "conclusão tardia ignorada"
    );
    let erro = sqlx::query("SELECT portaria_concluir_acao($1, 'PENDENTE', NULL)")
        .bind(r.acao_id)
        .execute(&ctx.pool)
        .await
        .expect_err("estado inválido");
    ensure!(erro.to_string().contains("ESTADO_INVALIDO"), "erro: {erro}");
    ctx.encerrar(s3).await?;
    Ok(())
}

async fn cenario_flow(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    sqlx::query("INSERT INTO portaria_concorrentes (empresa_id, cnpj, nome) VALUES ($1, '11444777000161', 'Concorrente X')")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;

    // CNPJ válido, sem cache → CONSULTAR_CNPJ → motor registra → CONFIRMAR_EMPRESA.
    let de = "5571999990050";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    let hash: Vec<String> =
        sqlx::query_scalar("SELECT flow_tokens_hash FROM portaria_sessoes WHERE id = $1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    ensure!(
        hash.len() == 1 && hash[0].len() == 64 && !hash[0].contains(&token),
        "só o hash do token fica na sessão"
    );
    let (hash_publico, _, _) = ctx
        .flow(
            NUMERO_A,
            de,
            &hash[0],
            serde_json::json!({"sem_cnpj": true}),
        )
        .await?;
    ensure!(
        hash_publico == "TOKEN_INVALIDO",
        "RPC pública rejeita hash em vez do token original"
    );
    let (res, _, _) = ctx
        .flow(
            NUMERO_A,
            de,
            "token-errado-123456789",
            serde_json::json!({"cnpj": "11222333000181"}),
        )
        .await?;
    ensure!(res == "TOKEN_INVALIDO", "token inválido: {res}");
    let resposta = serde_json::json!({"cnpj": "11.222.333/0001-81", "sem_cnpj": false, "nome_contato": "Carla", "whatsapp_contato": "71 99999-0050"});
    let (res, _, acao) = ctx.flow(NUMERO_A, de, &token, resposta).await?;
    ensure!(
        res == "CONSULTAR_CNPJ" && acao.as_deref() == Some("CONSULTAR_CNPJ"),
        "consulta enfileirada: {res}"
    );
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_CONFIRMACAO",
        "aguardando confirmação"
    );
    ensure!(
        ctx.pendentes(sessao).await? == vec!["CONSULTAR_CNPJ".to_string()],
        "lembrete agendado cancelado"
    );
    let consulta = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao)
        .context("consulta reservada")?;
    ensure!(
        consulta.payload["cnpj"] == "11222333000181",
        "payload da consulta"
    );
    sqlx::query("UPDATE portaria_contatos SET cnpj = '11444777000161', razao_social = 'Nome corrigido' WHERE id = (SELECT contato_id FROM portaria_sessoes WHERE id = $1)").bind(sessao).execute(pool).await?;
    let stale: String = sqlx::query_scalar("SELECT portaria_registrar_consulta_cnpj($1, '11222333000181', 'ENCONTRADO', 'Nome antigo', NULL, 'ATIVA', NULL, NULL, 'BRASILAPI')")
        .bind(sessao).fetch_one(pool).await?;
    ensure!(
        stale == "IGNORADA",
        "consulta CNPJ antiga rejeitada: {stale}"
    );
    let cache_antigo: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM portaria_cnpj_cache WHERE cnpj = '11222333000181'",
    )
    .fetch_one(pool)
    .await?;
    ensure!(cache_antigo == 0, "resposta antiga não grava cache");
    let nome_atual: Option<String> = sqlx::query_scalar("SELECT razao_social FROM portaria_contatos WHERE id = (SELECT contato_id FROM portaria_sessoes WHERE id = $1)").bind(sessao).fetch_one(pool).await?;
    ensure!(
        nome_atual.as_deref() == Some("Nome corrigido"),
        "resposta antiga não altera o contato: {nome_atual:?}"
    );
    sqlx::query("UPDATE portaria_contatos SET cnpj = '11222333000181' WHERE id = (SELECT contato_id FROM portaria_sessoes WHERE id = $1)").bind(sessao).execute(pool).await?;
    let r: String = sqlx::query_scalar("SELECT portaria_registrar_consulta_cnpj($1, '11222333000181', 'ENCONTRADO', 'Empresa Exemplo Ltda', 'Exemplo', 'ATIVA', 'Salvador', 'ba', 'BRASILAPI')")
        .bind(sessao)
        .fetch_one(pool)
        .await?;
    ensure!(r == "CONFIRMAR_EMPRESA", "consulta registrada: {r}");
    ensure!(
        ctx.concluir(consulta.acao_id, "ENVIADA", None).await? == "CONCLUIDA",
        "consulta concluída sem wamid"
    );
    let cache: Option<(String, String)> =
        sqlx::query_as("SELECT razao_social, uf FROM portaria_cnpj_cache_obter('11222333000181')")
            .fetch_optional(pool)
            .await?;
    ensure!(
        cache == Some(("Empresa Exemplo Ltda".into(), "BA".into())),
        "cache gravado: {cache:?}"
    );
    let confirmar = ctx
        .enviar_tudo(sessao)
        .await?
        .into_iter()
        .find(|r| r.tipo == "CONFIRMAR_EMPRESA")
        .context("confirmação")?;
    ensure!(
        confirmar.payload["com_empresa"] == true
            && confirmar.payload["razao_social"] == "Empresa Exemplo Ltda"
            && confirmar.payload["situacao"] == "ATIVA",
        "payload da confirmação: {}",
        confirmar.payload
    );
    ensure!(
        ctx.marcacoes(sessao).await?.is_empty(),
        "CNPJ válido e ativo sem marcação"
    );
    ctx.encerrar(sessao).await?;

    // Mesmo CNPJ com cache válido: vai direto para a confirmação.
    let de = "5571999990051";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    let (res, _, acao) = ctx.flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": "11222333000181", "nome_contato": "Davi", "whatsapp_contato": de})).await?;
    ensure!(
        res == "CONFIRMAR_EMPRESA" && acao.as_deref() == Some("CONFIRMAR_EMPRESA"),
        "cache usado: {res}"
    );
    ctx.encerrar(sessao).await?;

    // CNPJ com dígito errado → CNPJ_INVALIDO, confirmação sem empresa; WhatsApp diferente marcado.
    let de = "5571999990052";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    let (res, _, _) = ctx.flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": "11222333000182", "nome_contato": "Eva", "whatsapp_contato": "71 98888-0000"})).await?;
    ensure!(
        res == "CONFIRMAR_EMPRESA",
        "inválido segue para confirmação: {res}"
    );
    let m = ctx.marcacoes(sessao).await?;
    ensure!(
        m.contains(&"CNPJ_INVALIDO".to_string())
            && m.contains(&"NUMERO_DIFERENTE_DO_CADASTRO".to_string()),
        "marcações: {m:?}"
    );
    let conf = ctx
        .enviar_tudo(sessao)
        .await?
        .into_iter()
        .find(|r| r.tipo == "CONFIRMAR_EMPRESA")
        .context("confirmação")?;
    ensure!(
        conf.payload["com_empresa"] == false && conf.payload["nome_contato"] == "Eva",
        "confirmação sem empresa: {}",
        conf.payload
    );
    ctx.encerrar(sessao).await?;

    // CPF válido (com pontuação) → confirmação, sem CONSULTAR_CNPJ; 11 dígitos persistidos.
    let de = "5571999990056";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    let (res, _, acao) = ctx.flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": "123.456.789-09", "nome_contato": "Iara", "whatsapp_contato": de})).await?;
    ensure!(
        res == "CONFIRMAR_EMPRESA" && acao.as_deref() == Some("CONFIRMAR_EMPRESA"),
        "cpf válido: {res}"
    );
    ensure!(
        ctx.marcacoes(sessao).await?.is_empty(),
        "cpf válido sem marcação"
    );
    ensure!(
        ctx.pendentes(sessao).await? == vec!["CONFIRMAR_EMPRESA".to_string()],
        "cpf não consulta Receita: {:?}",
        ctx.pendentes(sessao).await?
    );
    let doc: Option<String> = sqlx::query_scalar("SELECT cnpj FROM portaria_contatos WHERE empresa_id = $1 AND telefone_chave = '557199990056'")
        .bind(ctx.empresa_a)
        .fetch_one(pool)
        .await?;
    ensure!(
        doc.as_deref() == Some("12345678909"),
        "cpf persistido: {doc:?}"
    );
    let conf = ctx
        .enviar_tudo(sessao)
        .await?
        .into_iter()
        .find(|r| r.tipo == "CONFIRMAR_EMPRESA")
        .context("confirmação cpf")?;
    ensure!(
        conf.payload["com_empresa"] == false
            && conf.payload["cnpj"] == "123.456.789-09"
            && conf.payload["razao_social"].is_null(),
        "payload cpf: {}",
        conf.payload
    );
    ctx.encerrar(sessao).await?;

    // CPF com dígito errado → CPF_INVALIDO, persistido, confirmação sem empresa.
    let de = "5571999990057";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    let (res, _, _) = ctx.flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": "12345678900", "nome_contato": "Jonas", "whatsapp_contato": de})).await?;
    ensure!(res == "CONFIRMAR_EMPRESA", "cpf inválido segue: {res}");
    ensure!(
        ctx.marcacoes(sessao).await? == vec!["CPF_INVALIDO".to_string()],
        "marca cpf inválido"
    );
    let doc: Option<String> = sqlx::query_scalar("SELECT cnpj FROM portaria_contatos WHERE empresa_id = $1 AND telefone_chave = '557199990057'")
        .bind(ctx.empresa_a)
        .fetch_one(pool)
        .await?;
    ensure!(
        doc.as_deref() == Some("12345678900"),
        "cpf inválido persistido: {doc:?}"
    );
    ctx.encerrar(sessao).await?;

    // Concorrente.
    let de = "5571999990053";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    ctx.flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": "11444777000161", "nome_contato": "Fábio", "whatsapp_contato": de})).await?;
    ensure!(
        ctx.marcacoes(sessao).await? == vec!["CONCORRENTE".to_string()],
        "concorrente marcado"
    );
    // Consulta: CNPJ baixado → CNPJ_INATIVO.
    let consulta = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao)
        .context("consulta concorrente")?;
    sqlx::query("SELECT portaria_registrar_consulta_cnpj($1, '11444777000161', 'ENCONTRADO', 'Concorrente X SA', NULL, 'BAIXADA', NULL, NULL, NULL)")
        .bind(sessao)
        .execute(pool)
        .await?;
    ctx.concluir(consulta.acao_id, "ENVIADA", None).await?;
    let m = ctx.marcacoes(sessao).await?;
    ensure!(m.contains(&"CNPJ_INATIVO".to_string()), "inativo: {m:?}");
    ctx.encerrar(sessao).await?;

    // CNPJ alfanumérico (0082), com máscara e minúsculas: gravado normalizado, consultado e em cache.
    // O cache é global (dado público): uma execução anterior no mesmo banco pularia a consulta.
    sqlx::query("DELETE FROM portaria_cnpj_cache WHERE cnpj = '00000000E08G12'")
        .execute(pool)
        .await?;
    let de = "5571999990058";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    let (res, _, _) = ctx.flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": "00.000.000/e08g-12", "nome_contato": "Íris", "whatsapp_contato": de})).await?;
    ensure!(res == "CONSULTAR_CNPJ", "CNPJ com letras é consultado: {res}");
    ensure!(ctx.marcacoes(sessao).await?.is_empty(), "sem marcação");
    let consulta = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao)
        .context("consulta alfanumérica")?;
    ensure!(consulta.payload["cnpj"] == "00000000E08G12", "payload: {}", consulta.payload);
    let aplicada: String = sqlx::query_scalar("SELECT portaria_registrar_consulta_cnpj($1, '00000000E08G12', 'ENCONTRADO', 'Banco Exemplo SA', NULL, 'ATIVA', NULL, NULL, 'BRASILAPI')")
        .bind(sessao)
        .fetch_one(pool)
        .await?;
    ensure!(aplicada == "CONFIRMAR_EMPRESA", "consulta aplicada: {aplicada}");
    ctx.concluir(consulta.acao_id, "ENVIADA", None).await?;
    let conf = ctx
        .enviar_tudo(sessao)
        .await?
        .into_iter()
        .find(|r| r.tipo == "CONFIRMAR_EMPRESA")
        .context("confirmação alfanumérica")?;
    ensure!(conf.payload["cnpj"] == "00.000.000/E08G-12", "máscara: {}", conf.payload);
    let em_cache: Option<String> = sqlx::query_scalar("SELECT razao_social FROM portaria_cnpj_cache_obter('00.000.000/E08G-12')")
        .fetch_optional(pool)
        .await?
        .flatten();
    ensure!(em_cache.as_deref() == Some("Banco Exemplo SA"), "cache: {em_cache:?}");
    sqlx::query("INSERT INTO portaria_concorrentes (empresa_id, cnpj) VALUES ($1, '12ABC34501DE35')")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await
        .context("concorrente com letras")?;
    ctx.encerrar(sessao).await?;

    // Letra fora do formato de CNPJ: marcado inválido, nunca vira outro documento (529.982.247-25).
    for (de, documento, marca) in [
        ("5571999980761", "529982247A25", "CNPJ_INVALIDO"),
        ("5571999980762", "529982247A2B5C", "CNPJ_INVALIDO"),
        ("5571999980763", "529.982.247-2A", "CPF_INVALIDO"),
    ] {
        let (sessao, token) = ctx.ate_formulario(de).await?;
        let (res, _, _) = ctx.flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": documento, "nome_contato": "Lia", "whatsapp_contato": de})).await?;
        ensure!(res == "CONFIRMAR_EMPRESA", "{documento} segue sem consulta: {res}");
        let m = ctx.marcacoes(sessao).await?;
        ensure!(m == vec![marca.to_string()], "{documento}: {m:?}");
        let gravado: Option<String> = sqlx::query_scalar("SELECT pc.cnpj FROM portaria_contatos pc JOIN portaria_sessoes s ON s.contato_id = pc.id WHERE s.id = $1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
        ensure!(gravado.is_none(), "{documento} gravado como {gravado:?}");
        ctx.encerrar(sessao).await?;
    }
    // Texto sem número é documento não informado, não documento inválido.
    let de = "5571999980764";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    let (res, _, _) = ctx.flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": "não tenho", "nome_contato": "Lia", "whatsapp_contato": de})).await?;
    ensure!(res == "PEDIR_CNPJ", "texto sem número pede de novo: {res}");
    ctx.encerrar(sessao).await?;
    for (entrada, esperado) in [
        ("CPF: 529.982.247-25", "52998224725"),
        ("cnpj: 00.000.000/e08g-12", "00000000E08G12"),
        ("CNPJ 11.222.333/0001-81", "11222333000181"),
        ("529982247A25", "529982247A25"),
        ("00000000E08G1A", "00000000E08G1A"),
        ("", ""),
    ] {
        let v: String = sqlx::query_scalar("SELECT autoos_documento_normalizado($1)")
            .bind(entrada)
            .fetch_one(pool)
            .await?;
        ensure!(v == esperado, "normaliza {entrada}: {v}");
    }

    // Sem CNPJ (pessoa física).
    let de = "5571999990054";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    let (res, _, _) = ctx.flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": "", "sem_cnpj": true, "nome_contato": "Gil", "whatsapp_contato": de})).await?;
    ensure!(
        res == "CONFIRMAR_EMPRESA" && ctx.marcacoes(sessao).await? == vec!["SEM_CNPJ".to_string()],
        "sem CNPJ"
    );
    ctx.encerrar(sessao).await?;

    // CNPJ vazio sem marcar "não possuo": pergunta uma vez, depois segue com CNPJ_NAO_INFORMADO.
    let de = "5571999990055";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    let (res, _, acao) = ctx
        .flow(
            NUMERO_A,
            de,
            &token,
            serde_json::json!({"cnpj": "", "nome_contato": "Hugo", "whatsapp_contato": de}),
        )
        .await?;
    ensure!(
        res == "PEDIR_CNPJ" && acao.as_deref() == Some("REENVIAR_FLOW"),
        "pede o CNPJ de novo: {res}"
    );
    let reenvio = ctx
        .enviar_tudo(sessao)
        .await?
        .into_iter()
        .find(|r| r.tipo == "REENVIAR_FLOW")
        .context("reenvio")?;
    let token2 = reenvio.flow_token.context("token novo")?;
    let (res, _, _) = ctx
        .flow(
            NUMERO_A,
            de,
            &token2,
            serde_json::json!({"cnpj": "", "nome_contato": "Hugo", "whatsapp_contato": de}),
        )
        .await?;
    ensure!(
        res == "CONFIRMAR_EMPRESA"
            && ctx.marcacoes(sessao).await? == vec!["CNPJ_NAO_INFORMADO".to_string()],
        "segue marcado: {res}"
    );
    // Formulário repetido depois de avançar: ignorado.
    let (res, _, _) = ctx
        .flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": ""}))
        .await?;
    ensure!(res == "IGNORADA", "Flow fora da etapa ignorado: {res}");
    let contato: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT nome_contato, whatsapp_contato FROM portaria_contatos WHERE empresa_id = $1 AND telefone_chave = '557199990055'")
            .bind(ctx.empresa_a)
            .fetch_one(pool)
            .await?;
    ensure!(
        contato == (Some("Hugo".into()), Some(de.into())),
        "contato gravado: {contato:?}"
    );
    ctx.encerrar(sessao).await?;

    // Quem já preencheu a portaria é reconhecido da próxima vez (pula o formulário).
    let (_, s, acao) = ctx.msg(NUMERO_A, de).await?;
    ensure!(
        acao.as_deref() == Some("MENU_ASSUNTO"),
        "contato da portaria reconhecido: {acao:?}"
    );
    let por: Option<String> =
        sqlx::query_scalar("SELECT reconhecido_por FROM portaria_sessoes WHERE id = $1")
            .bind(s.unwrap())
            .fetch_one(pool)
            .await?;
    ensure!(
        por.as_deref() == Some("PORTARIA"),
        "reconhecido pela portaria"
    );
    ctx.encerrar(s.unwrap()).await?;

    // Validação de CNPJ e CPF em SQL.
    for (cnpj, ok) in [
        ("11222333000181", true),
        ("11222333000182", false),
        ("00000000000000", false),
        ("1122233300018", false),
        ("00000000E08G12", true),
        ("12ABC34501DE35", true),
        ("00000000000191", true),
        ("00000000E08G13", false),
        ("00000000E08G22", false),
        ("00000000e08g12", false),
        ("00000000E08G1A", false),
    ] {
        let v: bool = sqlx::query_scalar("SELECT portaria_cnpj_valido($1)")
            .bind(cnpj)
            .fetch_one(pool)
            .await?;
        ensure!(v == ok, "cnpj {cnpj}");
    }
    for (cpf, ok) in [
        ("12345678909", true),
        ("12345678900", false),
        ("00000000000", false),
        ("1234567890", false),
    ] {
        let v: bool = sqlx::query_scalar("SELECT portaria_cpf_valido($1)")
            .bind(cpf)
            .fetch_one(pool)
            .await?;
        ensure!(v == ok, "cpf {cpf}");
    }
    Ok(())
}

async fn cenario_interativas_user_id(ctx: &Ctx) -> Result<()> {
    ctx.configurar(ctx.empresa_a, true, false, 0).await?;
    let uid = "bsuid.portaria.320";
    let w = ctx.wamid("entrada_uid");
    let (res, sessao, _) : (String, Option<i64>, Option<String>) = sqlx::query_as(
        "SELECT resultado, sessao_id, acao FROM portaria_registrar_entrada($1, $2, NULL, $3, 'Perfil', 'text', NULL)")
        .bind(NUMERO_A).bind(&w).bind(uid).fetch_one(&ctx.pool).await?;
    ensure!(res == "NOVA_SESSAO", "entrada sem telefone: {res}");
    let sessao = sessao.context("sessão u:")?;
    let token = ctx
        .enviar_tudo(sessao)
        .await?
        .into_iter()
        .find(|x| x.tipo == "SAUDACAO_FLOW")
        .and_then(|x| x.flow_token)
        .context("Flow reservado por wa_user_id")?;
    let (res, got, _) = ctx
        .flow_user(
            NUMERO_A,
            "",
            Some(uid),
            &token,
            serde_json::json!({"sem_cnpj": true, "nome_contato": "BSUID", "whatsapp_contato": ""}),
        )
        .await?;
    ensure!(
        res == "CONFIRMAR_EMPRESA" && got == Some(sessao),
        "resposta Flow localiza u:<id>: {res} {got:?}"
    );
    let (res, got, _) = ctx.botao_user(NUMERO_A, "", Some(uid), "confirmo").await?;
    ensure!(
        res == "MENU_ASSUNTO" && got == Some(sessao),
        "botão localiza u:<id>: {res} {got:?}"
    );
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_ASSUNTO",
        "botão avançou a sessão u:"
    );
    ctx.encerrar(sessao).await?;
    let w2 = ctx.wamid("entrada_uid_reconhecida");
    let (res, nova, acao): (String, Option<i64>, Option<String>) = sqlx::query_as(
        "SELECT resultado, sessao_id, acao FROM portaria_registrar_entrada($1, $2, NULL, $3, 'Perfil', 'text', NULL)")
        .bind(NUMERO_A).bind(&w2).bind(uid).fetch_one(&ctx.pool).await?;
    ensure!(
        res == "NOVA_SESSAO" && acao.as_deref() == Some("MENU_ASSUNTO"),
        "u:<id> reconhecido após encerramento: {res} {acao:?}"
    );
    let nova = nova.context("nova sessão reconhecida por uid")?;
    let (por, telefone_chave): (Option<String>, String) = sqlx::query_as(
        "SELECT reconhecido_por, telefone_chave FROM portaria_sessoes WHERE id = $1",
    )
    .bind(nova)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        por.as_deref() == Some("PORTARIA") && telefone_chave == format!("u:{uid}"),
        "contato ligado à nova sessão: {por:?} {telefone_chave}"
    );
    ctx.encerrar(nova).await?;
    let w3 = ctx.wamid("entrada_uid_expiracao");
    let (_, expira, acao): (String, Option<i64>, Option<String>) = sqlx::query_as(
        "SELECT resultado, sessao_id, acao FROM portaria_registrar_entrada($1, $2, NULL, $3, 'Perfil', 'text', NULL)")
        .bind(NUMERO_A).bind(&w3).bind(uid).fetch_one(&ctx.pool).await?;
    ensure!(
        acao.as_deref() == Some("MENU_ASSUNTO"),
        "contato uid reconhecido antes da expiração"
    );
    let expira = expira.context("sessão uid a expirar")?;
    sqlx::query(
        "UPDATE portaria_sessoes SET ultima_entrada_em = now() - interval '26 hours' WHERE id = $1",
    )
    .bind(expira)
    .execute(&ctx.pool)
    .await?;
    let w4 = ctx.wamid("entrada_uid_pos_expiracao");
    let (_, depois, acao): (String, Option<i64>, Option<String>) = sqlx::query_as(
        "SELECT resultado, sessao_id, acao FROM portaria_registrar_entrada($1, $2, NULL, $3, 'Perfil', 'text', NULL)")
        .bind(NUMERO_A).bind(&w4).bind(uid).fetch_one(&ctx.pool).await?;
    ensure!(
        acao.as_deref() == Some("MENU_ASSUNTO") && depois != Some(expira),
        "u:<id> reconhecido após expiração: {acao:?}"
    );
    ctx.encerrar(depois.context("sessão pós-expiração")?)
        .await?;
    Ok(())
}

async fn cenario_eco_duas_acoes(ctx: &Ctx) -> Result<()> {
    ctx.configurar(ctx.empresa_a, true, false, 0).await?;
    let (_, sessao, _) = ctx.msg(NUMERO_A, "5571999990320").await?;
    let sessao = sessao.context("sessão para ecos concorrentes")?;
    let saudacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao)
        .context("saudação reservada")?;
    let token = saudacao.flow_token.clone().context("token")?;
    let (flow, _, _) = ctx
        .flow(
            NUMERO_A,
            "5571999990320",
            &token,
            serde_json::json!({"sem_cnpj": true}),
        )
        .await?;
    ensure!(
        flow == "CONFIRMAR_EMPRESA",
        "Flow recebido antes da confirmação"
    );
    let confirmacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao && r.tipo == "CONFIRMAR_EMPRESA")
        .context("confirmação reservada")?;
    let w1 = ctx.wamid("eco_duplo_saudacao");
    let w2 = ctx.wamid("eco_duplo_confirmacao");
    for w in [&w1, &w2] {
        let r: String = sqlx::query_scalar(
            "SELECT resultado FROM portaria_registrar_eco($1, $2, $3, NULL, 'text', NULL)",
        )
        .bind(NUMERO_A)
        .bind(w)
        .bind("5571999990320")
        .fetch_one(&ctx.pool)
        .await?;
        ensure!(r == "HUMANO", "eco provisório recebido");
    }
    ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&w1)).await?;
    ctx.concluir(confirmacao.acao_id, "ENVIADA", Some(&w2))
        .await?;
    let estado = ctx.estado(sessao).await?;
    ensure!(
        estado == "AGUARDANDO_CONFIRMACAO",
        "estado restaurado após os dois ecos: {estado}"
    );
    let origens: Vec<String> =
        sqlx::query_scalar("SELECT origem FROM portaria_eventos WHERE wamid = ANY($1)")
            .bind(vec![w1.clone(), w2.clone()])
            .fetch_all(&ctx.pool)
            .await?;
    ensure!(
        origens.len() == 2 && origens.iter().all(|o| o == "BOT"),
        "dois ecos reclassificados: {origens:?}"
    );
    ensure!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM portaria_entradas_pendentes_eco WHERE sessao_id = $1"
        )
        .bind(sessao)
        .fetch_one(&ctx.pool)
        .await?
            == 0,
        "buffer liberado"
    );
    ctx.encerrar(sessao).await?;

    // Eco humano real entre os dois ecos do bot continua prevalecendo.
    let (_, humana, _) = ctx.msg(NUMERO_A, "5571999990321").await?;
    let humana = humana.context("sessão com eco humano real")?;
    let a1 = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == humana)
        .context("saudação humana")?;
    let token = a1.flow_token.clone().context("token humano")?;
    ctx.flow(
        NUMERO_A,
        "5571999990321",
        &token,
        serde_json::json!({"sem_cnpj": true}),
    )
    .await?;
    let a2 = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == humana && r.tipo == "CONFIRMAR_EMPRESA")
        .context("confirmação humana")?;
    let wh1 = ctx.wamid("eco_humano_1");
    let wh2 = ctx.wamid("eco_humano_2");
    for w in [&wh1, &wh2] {
        let _: String = sqlx::query_scalar(
            "SELECT resultado FROM portaria_registrar_eco($1, $2, $3, NULL, 'text', NULL)",
        )
        .bind(NUMERO_A)
        .bind(w)
        .bind("5571999990321")
        .fetch_one(&ctx.pool)
        .await?;
    }
    ctx.eco(NUMERO_A, "5571999990321", None).await?;
    ctx.concluir(a1.acao_id, "ENVIADA", Some(&wh1)).await?;
    ctx.concluir(a2.acao_id, "ENVIADA", Some(&wh2)).await?;
    ensure!(
        ctx.estado(humana).await? == "EM_ATENDIMENTO_HUMANO",
        "eco humano real prevalece"
    );
    ctx.encerrar(humana).await?;
    Ok(())
}

/// Saudação + confirmação ENVIANDO ao mesmo tempo; devolve (sessão, saudação, confirmação).
async fn duas_acoes_enviando(ctx: &Ctx, de: &str) -> Result<(i64, Reserva, Reserva)> {
    let (_, sessao, _) = ctx.msg(NUMERO_A, de).await?;
    let sessao = sessao.context("sessão com duas ações")?;
    let saudacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao)
        .context("saudação reservada")?;
    let token = saudacao.flow_token.clone().context("token")?;
    let (flow, _, _) = ctx
        .flow(NUMERO_A, de, &token, serde_json::json!({"sem_cnpj": true}))
        .await?;
    ensure!(
        flow == "CONFIRMAR_EMPRESA",
        "Flow antes da confirmação: {flow}"
    );
    let confirmacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao && r.tipo == "CONFIRMAR_EMPRESA")
        .context("confirmação reservada")?;
    Ok((sessao, saudacao, confirmacao))
}

async fn eco_bot_provisorio(ctx: &Ctx, de: &str, w: &str) -> Result<()> {
    let r: String = sqlx::query_scalar(
        "SELECT resultado FROM portaria_registrar_eco($1, $2, $3, NULL, 'text', NULL)",
    )
    .bind(NUMERO_A)
    .bind(w)
    .bind(de)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(r == "HUMANO", "eco provisório: {r}");
    Ok(())
}

async fn buffer_da_sessao(ctx: &Ctx, sessao: i64) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM portaria_entradas_pendentes_eco WHERE sessao_id = $1",
    )
    .bind(sessao)
    .fetch_one(&ctx.pool)
    .await?)
}

async fn cenario_eco_duas_acoes_buffer_e_reabertura(ctx: &Ctx) -> Result<()> {
    // (a) Entrada guardada entre os dois ecos sobrevive à 1ª conclusão e é reprocessada na 2ª.
    let de = "5571999990340";
    let (sessao, saudacao, confirmacao) = duas_acoes_enviando(ctx, de).await?;
    let (w1, w2) = (ctx.wamid("buf_saudacao"), ctx.wamid("buf_confirmacao"));
    eco_bot_provisorio(ctx, de, &w1).await?;
    eco_bot_provisorio(ctx, de, &w2).await?;
    let (res, _, acao) = ctx.botao(NUMERO_A, de, "Confirmo").await?;
    ensure!(
        res == "HUMANO" && acao.is_none(),
        "botão durante o silêncio provisório fica guardado: {res}"
    );
    ensure!(
        buffer_da_sessao(ctx, sessao).await? == 1,
        "entrada guardada"
    );
    ensure!(
        ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&w1)).await? == "CONCLUIDA",
        "1ª conclusão"
    );
    ensure!(
        ctx.estado(sessao).await? == "EM_ATENDIMENTO_HUMANO",
        "1ª conclusão aguarda a 2ª"
    );
    ensure!(
        buffer_da_sessao(ctx, sessao).await? == 1,
        "1ª conclusão preserva o buffer"
    );
    ensure!(
        ctx.concluir(confirmacao.acao_id, "ENVIADA", Some(&w2))
            .await?
            == "CONCLUIDA",
        "2ª conclusão"
    );
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_ASSUNTO",
        "2ª conclusão reprocessa 'confirmo': {}",
        ctx.estado(sessao).await?
    );
    ensure!(
        ctx.pendentes(sessao).await? == vec!["MENU_ASSUNTO".to_string()],
        "menu enfileirado: {:?}",
        ctx.acoes(sessao).await?
    );
    ensure!(
        buffer_da_sessao(ctx, sessao).await? == 0,
        "buffer consumido"
    );
    ctx.encerrar(sessao).await?;

    // (b) 'Confirmo' antes dos ecos; o eco da saudação cancela o menu e a 2ª conclusão o reabre.
    let de = "5571999990341";
    let (sessao, saudacao, confirmacao) = duas_acoes_enviando(ctx, de).await?;
    let (res, _, acao) = ctx.botao(NUMERO_A, de, "Confirmo").await?;
    ensure!(
        res == "MENU_ASSUNTO" && acao.as_deref() == Some("MENU_ASSUNTO"),
        "confirmo antes dos ecos: {res}"
    );
    let (w1, w2) = (ctx.wamid("reab_saudacao"), ctx.wamid("reab_confirmacao"));
    eco_bot_provisorio(ctx, de, &w1).await?;
    eco_bot_provisorio(ctx, de, &w2).await?;
    ensure!(
        ctx.pendentes(sessao).await?.is_empty(),
        "ecos cancelam o menu pendente"
    );
    ensure!(
        ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&w1)).await? == "CONCLUIDA",
        "saudação conclui primeiro"
    );
    ensure!(
        ctx.estado(sessao).await? == "EM_ATENDIMENTO_HUMANO",
        "restauração adiada"
    );
    ensure!(
        ctx.concluir(confirmacao.acao_id, "ENVIADA", Some(&w2))
            .await?
            == "CONCLUIDA",
        "confirmação conclui depois"
    );
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_ASSUNTO",
        "sessão restaurada: {}",
        ctx.estado(sessao).await?
    );
    ensure!(
        ctx.pendentes(sessao).await? == vec!["MENU_ASSUNTO".to_string()],
        "menu reaberto como PENDENTE: {:?}",
        ctx.acoes(sessao).await?
    );
    ctx.encerrar(sessao).await?;

    // (c) Sessão humana sem eco provisório (nasceu humana): concluir não restaura nem apaga marcas.
    let de = "5571999990342";
    let (_, sessao, _) = ctx.msg(NUMERO_A, de).await?;
    let sessao = sessao.context("sessão humana sem eco")?;
    let saudacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao)
        .context("saudação reservada")?;
    sqlx::query("UPDATE portaria_sessoes SET estado = 'EM_ATENDIMENTO_HUMANO', estado_antes_eco = NULL, humano_assumiu_em = now() - interval '2 hours', ultimo_humano_em = now() - interval '1 hour' WHERE id = $1")
        .bind(sessao).execute(&ctx.pool).await?;
    let antes: (Option<DateTime<Utc>>, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT humano_assumiu_em, ultimo_humano_em FROM portaria_sessoes WHERE id = $1",
    )
    .bind(sessao)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        antes.0.is_some() && antes.1.is_some(),
        "marcas humanas preparadas"
    );
    let w = ctx.wamid("sem_eco_equipe");
    ensure!(
        ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&w)).await? == "CONCLUIDA",
        "conclusão normal"
    );
    ensure!(
        ctx.estado(sessao).await? == "EM_ATENDIMENTO_HUMANO",
        "sem estado_antes_eco não restaura"
    );
    let depois: (Option<DateTime<Utc>>, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT humano_assumiu_em, ultimo_humano_em FROM portaria_sessoes WHERE id = $1",
    )
    .bind(sessao)
    .fetch_one(&ctx.pool)
    .await?;
    ensure!(
        depois == antes,
        "marcas humanas intactas: {antes:?} → {depois:?}"
    );
    ctx.encerrar(sessao).await?;

    // (d) Saudação ENVIADA reclassifica o eco e adia a restauração; a confirmação FALHA:
    // a sessão é restaurada e a entrada guardada é reprocessada (não apagada).
    let de = "5571999990343";
    let (sessao, saudacao, confirmacao) = duas_acoes_enviando(ctx, de).await?;
    let w1 = ctx.wamid("falha_saudacao");
    eco_bot_provisorio(ctx, de, &w1).await?;
    let (res, _, acao) = ctx.botao(NUMERO_A, de, "Confirmo").await?;
    ensure!(res == "HUMANO" && acao.is_none(), "botão guardado: {res}");
    ensure!(
        ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&w1)).await? == "CONCLUIDA",
        "saudação conclui"
    );
    ensure!(
        ctx.estado(sessao).await? == "EM_ATENDIMENTO_HUMANO",
        "restauração adiada"
    );
    ensure!(
        buffer_da_sessao(ctx, sessao).await? == 1,
        "buffer preservado enquanto a confirmação envia"
    );
    ensure!(
        ctx.concluir(confirmacao.acao_id, "FALHOU", None).await? == "CONCLUIDA",
        "confirmação falha"
    );
    ensure!(
        ctx.estado(sessao).await? != "EM_ATENDIMENTO_HUMANO",
        "sessão restaurada após falha: {}",
        ctx.estado(sessao).await?
    );
    ensure!(
        buffer_da_sessao(ctx, sessao).await? == 0,
        "buffer reprocessado"
    );
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_ASSUNTO",
        "entrada reprocessada: {}",
        ctx.estado(sessao).await?
    );
    ctx.encerrar(sessao).await?;
    Ok(())
}

async fn cenario_rodada_final(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    ctx.configurar(ctx.empresa_a, true, false, 0).await?;

    // (a) Abertura de hoje: só antes da primeira faixa de um dia útil sem feriado.
    let horario = serde_json::json!({"seg_sex": [["08:00", "12:00"], ["13:00", "17:00"]]});
    let casos = [
        (bahia(2026, 12, 9, 7, 30), Some("08:00")),
        (bahia(2026, 12, 9, 8, 0), None),
        (bahia(2026, 12, 9, 12, 30), None),
        (bahia(2026, 12, 9, 20, 0), None),
        (bahia(2026, 12, 12, 7, 0), None),
        (bahia(2026, 12, 4, 7, 0), None),
    ];
    for (momento, esperado) in casos {
        let r: Option<String> = sqlx::query_scalar(
            "SELECT portaria_abertura_hoje($1, ARRAY['2026-12-04']::date[], 'America/Bahia', $2)",
        )
        .bind(&horario)
        .bind(momento)
        .fetch_one(pool)
        .await?;
        ensure!(
            r.as_deref() == esperado,
            "{momento}: abertura {r:?}, esperado {esperado:?}"
        );
    }

    // (b) Payload da confirmação traz whatsapp_contato; o das ações traz empresa_nome e abertura_hoje.
    let de = "5571999990400";
    let (sessao, saudacao, confirmacao) = duas_acoes_enviando(ctx, de).await?;
    let tem_chave: bool =
        sqlx::query_scalar("SELECT portaria_payload_confirmacao($1) ? 'whatsapp_contato'")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    ensure!(tem_chave, "payload de confirmação sem whatsapp_contato");
    for r in [&saudacao, &confirmacao] {
        ensure!(
            r.payload.get("empresa_nome").and_then(|v| v.as_str()) == Some("BMI portaria a"),
            "empresa_nome: {}",
            r.payload
        );
        ensure!(
            r.payload.get("abertura_hoje").is_some(),
            "abertura_hoje ausente: {}",
            r.payload
        );
    }
    ctx.encerrar(sessao).await?;

    // (c) Cota do lote: ação cancelada não consome o limite; a próxima elegível é reservada.
    ctx.reservar().await?;
    let (_, primeira, _) = ctx.msg(NUMERO_A, "5571999990401").await?;
    let primeira = primeira.context("sessão cancelada")?;
    let (_, segunda, _) = ctx.msg(NUMERO_A, "5571999990402").await?;
    let segunda = segunda.context("sessão elegível")?;
    sqlx::query(
        "UPDATE portaria_sessoes SET ultimo_humano_em = now() + interval '1 second' WHERE id = $1",
    )
    .bind(primeira)
    .execute(pool)
    .await?;
    let rows: Vec<i64> = sqlx::query_scalar("SELECT sessao_id FROM portaria_reservar_acoes(1)")
        .fetch_all(pool)
        .await?;
    ensure!(
        rows == vec![segunda],
        "o limite 1 deve alcançar a próxima elegível: {rows:?}"
    );
    // O lembrete agendado segue PENDENTE (enviar_apos no futuro, fora da rodada); só a saudação vencida é cancelada.
    let da_primeira = ctx.acoes(primeira).await?;
    ensure!(
        da_primeira
            .iter()
            .any(|(t, e)| t == "SAUDACAO_FLOW" && e == "CANCELADA"),
        "primeira cancelada: {da_primeira:?}"
    );
    ensure!(
        !da_primeira.iter().any(|(_, e)| e == "ENVIANDO"),
        "primeira sem envio: {da_primeira:?}"
    );
    ctx.encerrar(primeira).await?;
    ctx.encerrar(segunda).await?;

    // (d) Limpeza de ENVIANDO vencida respeita a ordem de locks: conversa ocupada fica para depois,
    // com o buffer intacto; livre, a ação vira INCERTA e o buffer é descartado.
    let de = "5571999990403";
    let (sessao, saudacao, confirmacao) = duas_acoes_enviando(ctx, de).await?;
    let (w1, w2) = (ctx.wamid("limpa_1"), ctx.wamid("limpa_2"));
    eco_bot_provisorio(ctx, de, &w1).await?;
    eco_bot_provisorio(ctx, de, &w2).await?;
    let (res, _, _) = ctx.botao(NUMERO_A, de, "Confirmo").await?;
    ensure!(
        res == "HUMANO" && buffer_da_sessao(ctx, sessao).await? == 1,
        "entrada guardada: {res}"
    );
    sqlx::query(
        "UPDATE portaria_acoes SET reservada_em = now() - interval '10 minutes' WHERE id = ANY($1)",
    )
    .bind(vec![saudacao.acao_id, confirmacao.acao_id])
    .execute(pool)
    .await?;
    let chave: String =
        sqlx::query_scalar("SELECT telefone_chave FROM portaria_sessoes WHERE id = $1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    let mut ocupada = pool.begin().await?;
    sqlx::query("SELECT portaria_travar_conversa($1, $2)")
        .bind(ctx.empresa_a)
        .bind(&chave)
        .execute(&mut *ocupada)
        .await?;
    let lote = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        sqlx::query("SELECT * FROM portaria_reservar_acoes(50)").execute(pool),
    )
    .await;
    ocupada.rollback().await?;
    lote.context("limpeza esperou pelo lock da conversa")??;
    ensure!(
        buffer_da_sessao(ctx, sessao).await? == 1,
        "buffer intocado com a conversa ocupada"
    );
    ensure!(
        ctx.acoes(sessao)
            .await?
            .iter()
            .any(|(_, e)| e == "ENVIANDO"),
        "ação segue ENVIANDO: {:?}",
        ctx.acoes(sessao).await?
    );
    sqlx::query("SELECT * FROM portaria_reservar_acoes(50)")
        .execute(pool)
        .await?;
    ensure!(
        buffer_da_sessao(ctx, sessao).await? == 0,
        "buffer descartado com a conversa livre"
    );
    ensure!(
        !ctx.acoes(sessao)
            .await?
            .iter()
            .any(|(_, e)| e == "ENVIANDO"),
        "ENVIANDO vencida virou INCERTA: {:?}",
        ctx.acoes(sessao).await?
    );
    ctx.encerrar(sessao).await?;

    // (e) Eco do envio antigo anexado à sessão substituta: a conclusão reclassifica como BOT e restaura a substituta.
    let de = "5571999990404";
    let (_, antiga, _) = ctx.msg(NUMERO_A, de).await?;
    let antiga = antiga.context("sessão antiga")?;
    let saudacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == antiga)
        .context("saudação reservada")?;
    ctx.encerrar(antiga).await?;
    let (_, nova, _) = ctx.msg(NUMERO_A, de).await?;
    let nova = nova.context("sessão substituta")?;
    ensure!(nova != antiga, "sessão substituta distinta");
    ensure!(
        !ctx.pendentes(nova).await?.is_empty(),
        "substituta com ação pendente"
    );
    let w = ctx.wamid("subst");
    eco_bot_provisorio(ctx, de, &w).await?;
    ensure!(
        ctx.estado(nova).await? == "EM_ATENDIMENTO_HUMANO",
        "eco antecipado põe a substituta em atendimento humano"
    );
    ensure!(
        ctx.pendentes(nova).await?.is_empty(),
        "eco cancela as ações da substituta"
    );
    ensure!(
        ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&w)).await? == "CONCLUIDA",
        "conclusão do envio antigo"
    );
    let origem: String = sqlx::query_scalar("SELECT origem FROM portaria_eventos WHERE wamid = $1")
        .bind(&w)
        .fetch_one(pool)
        .await?;
    ensure!(origem == "BOT", "evento reclassificado: {origem}");
    ensure!(
        ctx.estado(nova).await? != "EM_ATENDIMENTO_HUMANO",
        "substituta restaurada: {}",
        ctx.estado(nova).await?
    );
    ensure!(
        !ctx.pendentes(nova).await?.is_empty(),
        "ações da substituta reabertas: {:?}",
        ctx.acoes(nova).await?
    );
    ctx.encerrar(nova).await?;

    // (f) Eco humano genuíno na substituta (outro wamid) continua prevalecendo.
    let de = "5571999990405";
    let (_, antiga, _) = ctx.msg(NUMERO_A, de).await?;
    let antiga = antiga.context("sessão antiga 2")?;
    let saudacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == antiga)
        .context("saudação 2")?;
    ctx.encerrar(antiga).await?;
    let (_, nova, _) = ctx.msg(NUMERO_A, de).await?;
    let nova = nova.context("substituta 2")?;
    let (w_bot, w_humano) = (ctx.wamid("subst_bot"), ctx.wamid("subst_humano"));
    eco_bot_provisorio(ctx, de, &w_bot).await?;
    eco_bot_provisorio(ctx, de, &w_humano).await?;
    ensure!(
        ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&w_bot))
            .await?
            == "CONCLUIDA",
        "conclusão 2"
    );
    ensure!(
        ctx.estado(nova).await? == "EM_ATENDIMENTO_HUMANO",
        "eco humano real mantém a substituta humana"
    );
    ctx.encerrar(nova).await?;

    // (g) Eco do bot que chega sem nenhuma sessão aberta (sessao_id NULL) é reclassificado na conclusão;
    // a mensagem seguinte do cliente abre sessão normal, sem silêncio humano.
    let de = "5571999990406";
    let (_, antiga, _) = ctx.msg(NUMERO_A, de).await?;
    let antiga = antiga.context("sessão antiga 3")?;
    let saudacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == antiga)
        .context("saudação 3")?;
    ctx.encerrar(antiga).await?;
    let w = ctx.wamid("sem_sessao");
    let r: String = sqlx::query_scalar(
        "SELECT resultado FROM portaria_registrar_eco($1, $2, $3, NULL, 'text', NULL)",
    )
    .bind(NUMERO_A)
    .bind(&w)
    .bind(de)
    .fetch_one(pool)
    .await?;
    ensure!(r == "REGISTRADO", "eco sem sessão: {r}");
    let sessao_do_eco: Option<i64> =
        sqlx::query_scalar("SELECT sessao_id FROM portaria_eventos WHERE wamid = $1")
            .bind(&w)
            .fetch_one(pool)
            .await?;
    ensure!(sessao_do_eco.is_none(), "eco sem sessão: {sessao_do_eco:?}");
    ensure!(
        ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&w)).await? == "CONCLUIDA",
        "conclusão 3"
    );
    let origem: String = sqlx::query_scalar("SELECT origem FROM portaria_eventos WHERE wamid = $1")
        .bind(&w)
        .fetch_one(pool)
        .await?;
    ensure!(origem == "BOT", "eco sem sessão reclassificado: {origem}");
    let (_, nova, _) = ctx.msg(NUMERO_A, de).await?;
    let nova = nova.context("substituta 3")?;
    ensure!(
        ctx.estado(nova).await? != "EM_ATENDIMENTO_HUMANO",
        "sessão nova sem silêncio: {}",
        ctx.estado(nova).await?
    );
    ctx.encerrar(nova).await?;
    Ok(())
}

async fn cenario_fks_escopo_empresa(ctx: &Ctx) -> Result<()> {
    let (_, sessao_a, _) = ctx.msg(NUMERO_A, "5571999990330").await?;
    let sessao_a = sessao_a.context("sessão empresa A")?;
    let (_, sessao_b, _) = sqlx::query_as::<_, (String, Option<i64>, Option<String>)>(
        "SELECT resultado, sessao_id, acao FROM portaria_registrar_entrada($1, $2, $3, NULL, 'Perfil', 'text', NULL)")
        .bind(NUMERO_B).bind(ctx.wamid("entrada_empresa_b")).bind("5571999990331")
        .fetch_one(&ctx.pool).await?;
    let sessao_b = sessao_b.context("sessão empresa B")?;
    let evento_a: String = sqlx::query_scalar(
        "SELECT wamid FROM portaria_eventos WHERE sessao_id = $1 ORDER BY recebido_em DESC LIMIT 1",
    )
    .bind(sessao_a)
    .fetch_one(&ctx.pool)
    .await?;
    let evento_b: String = sqlx::query_scalar(
        "SELECT wamid FROM portaria_eventos WHERE sessao_id = $1 ORDER BY recebido_em DESC LIMIT 1",
    )
    .bind(sessao_b)
    .fetch_one(&ctx.pool)
    .await?;
    let base = "INSERT INTO portaria_entradas_pendentes_eco (wamid, empresa_id, sessao_id, phone_number_id, tipo, argumento, momento) VALUES ($1, $2, $3, 'test', 'entrada', '{}'::jsonb, now())";
    let mismatched_session = sqlx::query(base)
        .bind(&evento_b)
        .bind(ctx.empresa_b)
        .bind(sessao_a)
        .execute(&ctx.pool)
        .await;
    ensure!(
        mismatched_session.is_err(),
        "FK composta rejeita evento/empresa B com sessão A"
    );
    let mismatched_event = sqlx::query(base)
        .bind(&evento_a)
        .bind(ctx.empresa_b)
        .bind(sessao_b)
        .execute(&ctx.pool)
        .await;
    ensure!(
        mismatched_event.is_err(),
        "FK composta rejeita evento A com empresa/sessão B"
    );
    sqlx::query(base)
        .bind(&evento_a)
        .bind(ctx.empresa_a)
        .bind(sessao_a)
        .execute(&ctx.pool)
        .await?;
    ensure!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM portaria_entradas_pendentes_eco WHERE wamid = $1"
        )
        .bind(evento_a)
        .fetch_one(&ctx.pool)
        .await?
            == 1,
        "mesma empresa permite buffer pendente"
    );
    ctx.encerrar(sessao_a).await?;
    Ok(())
}

async fn alerta_da_sessao(ctx: &Ctx, protocolo: &str) -> Result<(String, String)> {
    Ok(sqlx::query_as("SELECT titulo, detalhe FROM portal_alertas WHERE empresa_id = $1 AND tipo = 'PORTARIA_ENCAMINHADA' AND titulo LIKE '%' || $2 ORDER BY id DESC LIMIT 1")
        .bind(ctx.empresa_a)
        .bind(protocolo)
        .fetch_one(&ctx.pool)
        .await?)
}

async fn protocolo(ctx: &Ctx, sessao: i64) -> Result<String> {
    Ok(
        sqlx::query_scalar("SELECT protocolo FROM portaria_sessoes WHERE id = $1")
            .bind(sessao)
            .fetch_one(&ctx.pool)
            .await?,
    )
}

async fn sessao_aguardando_problema(ctx: &Ctx, de: &str, enviar_pergunta: bool) -> Result<i64> {
    let (sessao, token) = ctx.ate_formulario(de).await?;
    ctx.flow(NUMERO_A,de,&token,serde_json::json!({"cnpj":"11222333000181","nome_contato":"Iara Lima","whatsapp_contato":de})).await?;
    ctx.enviar_tudo(sessao).await?;
    ctx.botao(NUMERO_A, de, "confirmo").await?;
    ctx.enviar_tudo(sessao).await?;
    let (resultado, _, _) = ctx.botao_v2(NUMERO_A, de, "assunto:tecnico").await?;
    ensure!(
        resultado == "AGUARDANDO_PROBLEMA",
        "sessão aguarda a descrição"
    );
    if enviar_pergunta {
        ctx.enviar_tudo(sessao).await?;
    }
    Ok(sessao)
}

async fn cenario_botoes_e_texto(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    // Confirmo → menu → assunto TECNICO → passagem para Ivan e Isaías + alerta mascarado.
    let de = "5571999990060";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    // Texto livre esperando o formulário: um lembrete (antecipa o agendado), depois silêncio.
    let (res, _, acao) = ctx.msg(NUMERO_A, de).await?;
    ensure!(
        res == "REGISTRADA" && acao.as_deref() == Some("LEMBRETE"),
        "texto livre → lembrete: {res} {acao:?}"
    );
    let lembretes = ctx.enviar_tudo(sessao).await?;
    ensure!(
        lembretes.iter().filter(|r| r.tipo == "LEMBRETE").count() == 1,
        "um lembrete"
    );
    let (_, _, acao) = ctx.msg(NUMERO_A, de).await?;
    ensure!(acao.is_none(), "segundo texto livre: silêncio");
    let acoes = ctx.acoes(sessao).await?;
    ensure!(
        acoes
            .iter()
            .filter(|(t, e)| t == "LEMBRETE" && e == "ENVIADA")
            .count()
            == 1,
        "só um lembrete enviado: {acoes:?}"
    );

    ctx.flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": "11222333000181", "nome_contato": "Iara Lima", "whatsapp_contato": de})).await?;
    ctx.enviar_tudo(sessao).await?;
    let (res, _, acao) = ctx.botao(NUMERO_A, de, "Confirmo").await?;
    ensure!(
        res == "MENU_ASSUNTO" && acao.as_deref() == Some("MENU_ASSUNTO"),
        "confirmo → menu: {res}"
    );
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_ASSUNTO",
        "aguardando assunto"
    );
    ctx.enviar_tudo(sessao).await?;
    let (res, _, acao) = ctx.botao_v2(NUMERO_A, de, "assunto:tecnico").await?;
    ensure!(
        res == "AGUARDANDO_PROBLEMA" && acao.as_deref() == Some("PERGUNTA_PROBLEMA"),
        "assunto suporte → pergunta: {res}"
    );
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_PROBLEMA",
        "aguardando descrição"
    );
    let pergunta = ctx
        .enviar_tudo(sessao)
        .await?
        .into_iter()
        .find(|r| r.tipo == "PERGUNTA_PROBLEMA")
        .context("pergunta do problema")?;
    ensure!(
        pergunta.payload["repetir"].is_null(),
        "primeira pergunta sem marcador de repetição"
    );
    let (res, _, acao) = ctx
        .entrada_texto(NUMERO_A, de, "text", Some("  Impressora não liga.  "))
        .await?;
    ensure!(
        res == "ENCAMINHADA" && acao.as_deref() == Some("PASSAGEM"),
        "descrição → passagem: {res}"
    );
    let (estado, assunto, resp, descricao): (String, Option<String>, Option<Vec<String>>, Option<String>) =
        sqlx::query_as("SELECT estado, assunto_codigo, responsaveis, problema_descricao FROM portaria_sessoes WHERE id = $1").bind(sessao).fetch_one(pool).await?;
    ensure!(
        estado == "ENCAMINHADA"
            && assunto.as_deref() == Some("TECNICO")
            && resp == Some(vec!["Ivan".into(), "Isaías".into()])
            && descricao.as_deref() == Some("Impressora não liga."),
        "encaminhada ao técnico com descrição"
    );
    let passagem = ctx
        .enviar_tudo(sessao)
        .await?
        .into_iter()
        .find(|r| r.tipo == "PASSAGEM")
        .context("passagem")?;
    let prot = protocolo(ctx, sessao).await?;
    ensure!(
        passagem.payload["protocolo"] == prot.as_str()
            && passagem.payload["nome_contato"] == "Iara Lima",
        "payload da passagem: {}",
        passagem.payload
    );
    let (titulo, detalhe) = alerta_da_sessao(ctx, &prot).await?;
    ensure!(
        titulo == format!("Portaria: Suporte técnico → Ivan, Isaías · {prot}"),
        "título: {titulo}"
    );
    ensure!(
        detalhe.contains("5571****0060")
            && !detalhe.contains(de)
            && !detalhe.contains("557199990060"),
        "telefone mascarado: {detalhe}"
    );
    ensure!(
        detalhe.contains("11.222.333/0001-81")
            && detalhe.contains("Empresa Exemplo Ltda")
            && detalhe.contains("Iara Lima")
            && detalhe.contains("Reconhecido no AutoOS: não"),
        "detalhe: {detalhe}"
    );
    let contato_id: i64 = sqlx::query_scalar("SELECT contato_id FROM portaria_sessoes WHERE id=$1")
        .bind(sessao)
        .fetch_one(pool)
        .await?;
    let chave: String =
        sqlx::query_scalar("SELECT telefone_chave FROM portaria_sessoes WHERE id=$1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    // Mesma limpeza feita por portaria_excluir_contato, antes de remover a linha do contato.
    sqlx::query("UPDATE portaria_sessoes SET nome_tratamento=NULL, problema_descricao=NULL WHERE empresa_id=$1 AND (contato_id=$2 OR telefone_chave=$3)")
        .bind(ctx.empresa_a).bind(contato_id).bind(chave).execute(pool).await?;
    let apagada: Option<String> =
        sqlx::query_scalar("SELECT problema_descricao FROM portaria_sessoes WHERE id=$1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    ensure!(
        apagada.is_none(),
        "exclusão LGPD apaga descrição do problema"
    );
    // Encaminhada: cliente insiste → só registra (no máximo um aviso fora do horário).
    let (res, _, _) = ctx.msg(NUMERO_A, de).await?;
    ensure!(res == "REGISTRADA", "encaminhada registra");
    ctx.encerrar(sessao).await?;

    // A própria pergunta estar ENVIANDO não segura o texto no buffer de eco.
    let de = "558888888081";
    let sessao = sessao_aguardando_problema(ctx, de, false).await?;
    let reservas = ctx.reservar().await?;
    let pergunta = reservas
        .iter()
        .find(|a| a.sessao_id == sessao && a.tipo == "PERGUNTA_PROBLEMA")
        .context("PERGUNTA_PROBLEMA reservada")?;
    let acao = pergunta.acao_id;
    let (res, _, passagem) = ctx
        .entrada_texto(NUMERO_A, de, "text", Some("Falha de alimentação"))
        .await?;
    ensure!(
        res == "ENCAMINHADA" && passagem.as_deref() == Some("PASSAGEM"),
        "resposta durante envio da pergunta processada"
    );
    let descr: Option<String> =
        sqlx::query_scalar("SELECT problema_descricao FROM portaria_sessoes WHERE id=$1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    let buffers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM portaria_entradas_pendentes_eco WHERE sessao_id=$1",
    )
    .bind(sessao)
    .fetch_one(pool)
    .await?;
    ensure!(
        descr.as_deref() == Some("Falha de alimentação") && buffers == 0,
        "texto não fica preso no buffer"
    );
    ctx.concluir(acao, "FALHOU", None).await?;
    ctx.encerrar(sessao).await?;

    // Eco provisório do próprio envio: a resposta vai ao buffer com o texto e reaparece ao confirmar o wamid do bot.
    let de = "558888888087";
    let sessao = sessao_aguardando_problema(ctx, de, false).await?;
    let reservas = ctx.reservar().await?;
    let pergunta = reservas
        .iter()
        .find(|a| a.sessao_id == sessao && a.tipo == "PERGUNTA_PROBLEMA")
        .context("pergunta para corrida do eco")?;
    let acao = pergunta.acao_id;
    let wamid_bot = ctx.wamid("eco_pergunta_bot");
    let (eco, eco_sessao) = ctx.eco_wamid(NUMERO_A, de, &wamid_bot, None).await?;
    ensure!(
        eco == "HUMANO" && eco_sessao == Some(sessao),
        "eco provisório silencia antes da conclusão do envio"
    );
    let (res, _, _) = ctx
        .entrada_texto(NUMERO_A, de, "text", Some("Descrição preservada no buffer"))
        .await?;
    ensure!(
        res == "HUMANO",
        "resposta fica temporariamente no buffer de eco"
    );
    let argumento: serde_json::Value = sqlx::query_scalar(
        "SELECT argumento FROM portaria_entradas_pendentes_eco WHERE sessao_id=$1",
    )
    .bind(sessao)
    .fetch_one(pool)
    .await?;
    ensure!(
        argumento["texto"] == "Descrição preservada no buffer",
        "buffer conserva a descrição"
    );
    ctx.concluir(acao, "ENVIADA", Some(&wamid_bot)).await?;
    let (estado, descricao): (String, Option<String>) =
        sqlx::query_as("SELECT estado,problema_descricao FROM portaria_sessoes WHERE id=$1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    ensure!(
        estado == "ENCAMINHADA" && descricao.as_deref() == Some("Descrição preservada no buffer"),
        "reprocessamento entrega a descrição após eco provisório"
    );
    ctx.encerrar(sessao).await?;

    // A mesma regra de portaria_sessao_aberta expira antes de processar botão ou texto.
    let de = "558888888082";
    let sessao = sessao_aguardando_problema(ctx, de, true).await?;
    sqlx::query(
        "UPDATE portaria_sessoes SET ultima_entrada_em=now()-interval '25 hours' WHERE id=$1",
    )
    .bind(sessao)
    .execute(pool)
    .await?;
    let (res, novo, acao) = ctx.botao_v2(NUMERO_A, de, "assunto:tecnico").await?;
    let estado_antigo = ctx.estado(sessao).await?;
    let nova_acao_ok = matches!(
        acao.as_deref(),
        Some("SAUDACAO_FLOW") | Some("MENU_ASSUNTO")
    );
    ensure!(res=="NOVA_SESSAO" && novo!=Some(sessao) && nova_acao_ok && estado_antigo=="EXPIRADA","botão expira sessão parada antes de abrir outra: resultado={res} nova={novo:?} ação={acao:?} antiga={estado_antigo}");
    if let Some(novo) = novo {
        ctx.encerrar(novo).await?;
    }

    let de = "558888888083";
    let sessao = sessao_aguardando_problema(ctx, de, true).await?;
    sqlx::query(
        "UPDATE portaria_sessoes SET ultima_entrada_em=now()-interval '25 hours' WHERE id=$1",
    )
    .bind(sessao)
    .execute(pool)
    .await?;
    let (res, novo, acao) = ctx
        .entrada_texto(NUMERO_A, de, "text", Some("Resposta atrasada"))
        .await?;
    let descr: Option<String> =
        sqlx::query_scalar("SELECT problema_descricao FROM portaria_sessoes WHERE id=$1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    let nova_acao_ok = matches!(
        acao.as_deref(),
        Some("SAUDACAO_FLOW") | Some("MENU_ASSUNTO")
    );
    ensure!(res=="NOVA_SESSAO" && novo!=Some(sessao) && nova_acao_ok && descr.is_none() && ctx.estado(sessao).await?=="EXPIRADA","texto expira sessão parada antes de virar descrição: resultado={res} nova={novo:?} ação={acao:?}");
    if let Some(novo) = novo {
        ctx.encerrar(novo).await?;
    }

    // O prazo curto não ganha da expiração total da sessão (24 h padrão).
    let de = "558888888084";
    let sessao = sessao_aguardando_problema(ctx, de, true).await?;
    sqlx::query("UPDATE portaria_sessoes SET ultima_entrada_em=now()-interval '25 hours', problema_prazo_em=now()-interval '1 minute' WHERE id=$1").bind(sessao).execute(pool).await?;
    sqlx::query("SELECT * FROM portaria_expirar_sessoes()")
        .execute(pool)
        .await?;
    let encaminhadas: i32 = sqlx::query_scalar("SELECT portaria_encaminhar_problemas_expirados()")
        .fetch_one(pool)
        .await?;
    ensure!(
        encaminhadas == 0 && ctx.estado(sessao).await? == "EXPIRADA",
        "sessão antiga expira sem passagem"
    );

    // Eco durante a espera cancela a pergunta PENDENTE; a reserva não a entrega e o prazo não encaminha.
    let de = "558888888085";
    let sessao = sessao_aguardando_problema(ctx, de, false).await?;
    let (resultado, _) = ctx.eco(NUMERO_A, de, None).await?;
    ensure!(
        resultado == "HUMANO" && ctx.estado(sessao).await? == "EM_ATENDIMENTO_HUMANO",
        "eco assume enquanto aguarda problema"
    );
    let estados = ctx.acoes(sessao).await?;
    ensure!(
        estados.contains(&("PERGUNTA_PROBLEMA".to_string(), "CANCELADA".to_string())),
        "eco cancela pergunta pendente: {estados:?}"
    );
    sqlx::query(
        "UPDATE portaria_sessoes SET problema_prazo_em=now()-interval '1 minute' WHERE id=$1",
    )
    .bind(sessao)
    .execute(pool)
    .await?;
    let encaminhadas: i32 = sqlx::query_scalar("SELECT portaria_encaminhar_problemas_expirados()")
        .fetch_one(pool)
        .await?;
    let reservas = ctx.reservar().await?;
    ensure!(
        encaminhadas == 0
            && !reservas
                .iter()
                .any(|a| a.sessao_id == sessao && a.tipo == "PERGUNTA_PROBLEMA"),
        "eco bloqueia timeout e reserva"
    );
    ctx.encerrar(sessao).await?;

    // Mesmo se o estado mudar sem cancelar diretamente a ação, a reserva aplica a compatibilidade do novo tipo.
    let de = "558888888086";
    let sessao = sessao_aguardando_problema(ctx, de, false).await?;
    sqlx::query("UPDATE portaria_sessoes SET estado='ENCAMINHADA' WHERE id=$1")
        .bind(sessao)
        .execute(pool)
        .await?;
    let reservas = ctx.reservar().await?;
    let estado_acao: String = sqlx::query_scalar(
        "SELECT estado FROM portaria_acoes WHERE sessao_id=$1 AND tipo='PERGUNTA_PROBLEMA'",
    )
    .bind(sessao)
    .fetch_one(pool)
    .await?;
    ensure!(
        estado_acao == "CANCELADA"
            && !reservas
                .iter()
                .any(|a| a.sessao_id == sessao && a.tipo == "PERGUNTA_PROBLEMA"),
        "reserva cancela pergunta quando estado muda"
    );
    ctx.encerrar(sessao).await?;

    // Um assunto ativo fora de suporte pode substituir a pergunta e encaminhar pela RPC v2.
    // A mensagem desse botão também renova os dois timestamps da sessão.
    let de = "558888888088";
    let sessao = sessao_aguardando_problema(ctx, de, false).await?;
    sqlx::query("UPDATE portaria_sessoes SET ultima_entrada_em=now()-interval '1 hour', atualizado_em=now()-interval '1 hour' WHERE id=$1")
        .bind(sessao)
        .execute(pool)
        .await?;
    let (resultado, _, acao) = ctx.botao_v2(NUMERO_A, de, "assunto:financeiro").await?;
    let timestamps_ok: bool = sqlx::query_scalar(
        "SELECT ultima_entrada_em > now()-interval '1 minute' AND atualizado_em > now()-interval '1 minute' FROM portaria_sessoes WHERE id=$1",
    )
    .bind(sessao)
    .fetch_one(pool)
    .await?;
    ensure!(
        resultado == "ENCAMINHADA" && acao.as_deref() == Some("PASSAGEM") && timestamps_ok,
        "botão de assunto ativo em AGUARDANDO_PROBLEMA atualiza entrada e encaminha"
    );
    ctx.encerrar(sessao).await?;

    // EQUIPAMENTOS também pergunta; duas entradas inválidas encaminham ao mesmo assunto.
    sqlx::query("INSERT INTO portaria_assuntos(empresa_id,codigo,rotulo,responsaveis,ordem) VALUES($1,'EQUIPAMENTOS','Equipamentos',ARRAY['Ivan','Isaías'],8) ON CONFLICT(empresa_id,codigo) DO NOTHING")
        .bind(ctx.empresa_a).execute(pool).await?;
    let de = "558888888063";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    ctx.flow(NUMERO_A,de,&token,serde_json::json!({"cnpj":"11222333000181","nome_contato":"Iara Lima","whatsapp_contato":de})).await?;
    ctx.enviar_tudo(sessao).await?;
    ctx.botao(NUMERO_A, de, "confirmo").await?;
    ctx.enviar_tudo(sessao).await?;
    let wamid = ctx.wamid("equipamentos_dup");
    let (res, _, _) = ctx
        .botao_v2_wamid(NUMERO_A, de, "assunto:equipamentos", &wamid)
        .await?;
    ensure!(res == "AGUARDANDO_PROBLEMA", "EQUIPAMENTOS pergunta");
    ctx.enviar_tudo(sessao).await?;
    let (duplicado, _, _) = ctx
        .botao_v2_wamid(NUMERO_A, de, "assunto:equipamentos", &wamid)
        .await?;
    ensure!(duplicado == "DUPLICADO", "wamid repetido deduplicado");
    let (res, _, acao) = ctx.botao_v2(NUMERO_A, de, "confirmo").await?;
    ensure!(
        res == "REGISTRADA" && acao.as_deref() == Some("PERGUNTA_PROBLEMA"),
        "botão fora de contexto repete a pergunta"
    );
    ctx.enviar_tudo(sessao).await?;
    let (res, _, acao) = ctx.entrada_texto(NUMERO_A, de, "image", None).await?;
    ensure!(
        res == "ENCAMINHADA" && acao.as_deref() == Some("PASSAGEM"),
        "segunda inválida encaminha"
    );
    let assunto: String =
        sqlx::query_scalar("SELECT assunto_codigo FROM portaria_sessoes WHERE id=$1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    ensure!(
        assunto == "EQUIPAMENTOS",
        "inválidas mantêm assunto suporte"
    );
    ctx.encerrar(sessao).await?;

    // Silêncio de 30 minutos encaminha pelo mesmo mecanismo chamado pelo motor periódico.
    let de = "558888888064";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    ctx.flow(NUMERO_A,de,&token,serde_json::json!({"cnpj":"11222333000181","nome_contato":"Iara Lima","whatsapp_contato":de})).await?;
    ctx.enviar_tudo(sessao).await?;
    ctx.botao(NUMERO_A, de, "confirmo").await?;
    ctx.enviar_tudo(sessao).await?;
    ctx.botao_v2(NUMERO_A, de, "assunto:tecnico").await?;
    ctx.enviar_tudo(sessao).await?;
    sqlx::query(
        "UPDATE portaria_sessoes SET problema_prazo_em=now()-interval '1 second' WHERE id=$1",
    )
    .bind(sessao)
    .execute(pool)
    .await?;
    let expirados: i32 = sqlx::query_scalar("SELECT portaria_encaminhar_problemas_expirados()")
        .fetch_one(pool)
        .await?;
    let (estado, marca, descricao): (String, Vec<String>, Option<String>) = sqlx::query_as(
        "SELECT estado,marcacoes,problema_descricao FROM portaria_sessoes WHERE id=$1",
    )
    .bind(sessao)
    .fetch_one(pool)
    .await?;
    ensure!(
        expirados == 1
            && estado == "ENCAMINHADA"
            && marca.contains(&"PROBLEMA_NAO_DESCRITO".to_string())
            && descricao.is_none(),
        "timeout encaminha sem descrição"
    );
    ctx.encerrar(sessao).await?;

    // Os assuntos fora do suporte continuam indo à passagem na seleção do menu.
    for (i, codigo) in ["comercial", "projetos", "outro"].iter().enumerate() {
        let de = format!("55888888807{i}");
        let (sessao, token) = ctx.ate_formulario(&de).await?;
        ctx.flow(NUMERO_A,&de,&token,serde_json::json!({"cnpj":"11222333000181","nome_contato":"Iara Lima","whatsapp_contato":de})).await?;
        ctx.enviar_tudo(sessao).await?;
        ctx.botao(NUMERO_A, &de, "confirmo").await?;
        ctx.enviar_tudo(sessao).await?;
        let antes: DateTime<Utc> = sqlx::query_scalar("UPDATE portaria_sessoes SET ultima_entrada_em=now()-interval '1 hour' WHERE id=$1 RETURNING ultima_entrada_em")
            .bind(sessao).fetch_one(pool).await?;
        let (res, _, acao) = ctx
            .botao_v2(NUMERO_A, &de, &format!("assunto:{codigo}"))
            .await?;
        let depois: DateTime<Utc> =
            sqlx::query_scalar("SELECT ultima_entrada_em FROM portaria_sessoes WHERE id=$1")
                .bind(sessao)
                .fetch_one(pool)
                .await?;
        ensure!(
            res == "ENCAMINHADA" && acao.as_deref() == Some("PASSAGEM"),
            "{codigo} encaminha na hora"
        );
        ensure!(
            depois > antes,
            "{codigo} atualiza ultima_entrada_em antes de encaminhar"
        );
        ctx.encerrar(sessao).await?;
    }

    // Assunto ausente/inativo em v2 mantém o resultado inválido do RPC antigo, sem duplicar wamid.
    sqlx::query(
        "UPDATE portaria_assuntos SET ativo=false WHERE empresa_id=$1 AND codigo='PROJETOS'",
    )
    .bind(ctx.empresa_a)
    .execute(pool)
    .await?;
    for (i, id) in ["assunto:inexistente", "assunto:projetos"]
        .iter()
        .enumerate()
    {
        let de_v2 = format!("55888888809{i}");
        let (sessao_v2, token_v2) = ctx.ate_formulario(&de_v2).await?;
        ctx.flow(NUMERO_A,&de_v2,&token_v2,serde_json::json!({"cnpj":"11222333000181","nome_contato":"Iara Lima","whatsapp_contato":de_v2})).await?;
        ctx.enviar_tudo(sessao_v2).await?;
        ctx.botao(NUMERO_A, &de_v2, "confirmo").await?;
        ctx.enviar_tudo(sessao_v2).await?;
        let wamid = ctx.wamid("assunto_invalido_v2");
        let v2 = ctx.botao_v2_wamid(NUMERO_A, &de_v2, id, &wamid).await?;

        let de_antigo = format!("55888888810{i}");
        let (sessao_antigo, token_antigo) = ctx.ate_formulario(&de_antigo).await?;
        ctx.flow(NUMERO_A,&de_antigo,&token_antigo,serde_json::json!({"cnpj":"11222333000181","nome_contato":"Iara Lima","whatsapp_contato":de_antigo})).await?;
        ctx.enviar_tudo(sessao_antigo).await?;
        ctx.botao(NUMERO_A, &de_antigo, "confirmo").await?;
        ctx.enviar_tudo(sessao_antigo).await?;
        let antigo = ctx.botao(NUMERO_A, &de_antigo, id).await?;
        ensure!(
            v2.0 == antigo.0
                && v2.2 == antigo.2
                && v2.0 == "REGISTRADA"
                && v2.2.as_deref() == Some("REPETIR_MENU"),
            "{id}: v2 mantém resultado do RPC antigo; v2={v2:?}, antigo={antigo:?}"
        );
        let eventos: i64 =
            sqlx::query_scalar("SELECT count(*) FROM portaria_eventos WHERE wamid=$1")
                .bind(&wamid)
                .fetch_one(pool)
                .await?;
        ensure!(eventos == 1, "{id}: wamid tratado uma vez, não duplicado");
        ctx.encerrar(sessao_v2).await?;
        ctx.encerrar(sessao_antigo).await?;
    }
    sqlx::query(
        "UPDATE portaria_assuntos SET ativo=true WHERE empresa_id=$1 AND codigo='PROJETOS'",
    )
    .bind(ctx.empresa_a)
    .execute(pool)
    .await?;

    // Eco humano depois da pergunta impede também a passagem agendada por silêncio.
    let de = "558888888080";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    ctx.flow(NUMERO_A,de,&token,serde_json::json!({"cnpj":"11222333000181","nome_contato":"Iara Lima","whatsapp_contato":de})).await?;
    ctx.enviar_tudo(sessao).await?;
    ctx.botao(NUMERO_A, de, "confirmo").await?;
    ctx.enviar_tudo(sessao).await?;
    ctx.botao_v2(NUMERO_A, de, "assunto:tecnico").await?;
    ctx.enviar_tudo(sessao).await?;
    ctx.eco(NUMERO_A, de, None).await?;
    sqlx::query(
        "UPDATE portaria_sessoes SET problema_prazo_em=now()-interval '1 second' WHERE id=$1",
    )
    .bind(sessao)
    .execute(pool)
    .await?;
    let expirados: i32 = sqlx::query_scalar("SELECT portaria_encaminhar_problemas_expirados()")
        .fetch_one(pool)
        .await?;
    ensure!(
        expirados == 0 && ctx.estado(sessao).await? == "EM_ATENDIMENTO_HUMANO",
        "eco humano cancela timeout"
    );
    ctx.encerrar(sessao).await?;

    // Corrigir → reenvia o Flow (até 2 vezes) → na terceira, OUTRO.
    let de = "5571999990061";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    let mut token = token;
    for i in 0..2 {
        ctx.flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": "", "sem_cnpj": true, "nome_contato": "João", "whatsapp_contato": de})).await?;
        ctx.enviar_tudo(sessao).await?;
        let (res, _, _) = ctx.botao(NUMERO_A, de, "corrigir").await?;
        ensure!(res == "REENVIAR_FLOW", "corrigir {i} → reenvia: {res}");
        let reenvio = ctx
            .enviar_tudo(sessao)
            .await?
            .into_iter()
            .find(|r| r.tipo == "REENVIAR_FLOW")
            .context("reenvio")?;
        token = reenvio.flow_token.context("token")?;
    }
    ctx.flow(NUMERO_A, de, &token, serde_json::json!({"cnpj": "", "sem_cnpj": true, "nome_contato": "João", "whatsapp_contato": de})).await?;
    ctx.enviar_tudo(sessao).await?;
    let (res, _, acao) = ctx.botao(NUMERO_A, de, "corrigir").await?;
    ensure!(
        res == "ENCAMINHADA" && acao.as_deref() == Some("PASSAGEM"),
        "limite de correções → OUTRO: {res}"
    );
    let (assunto, resp): (Option<String>, Option<Vec<String>>) =
        sqlx::query_as("SELECT assunto_codigo, responsaveis FROM portaria_sessoes WHERE id = $1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    ensure!(
        assunto.as_deref() == Some("OUTRO") && resp == Some(vec!["Aline".into()]),
        "OUTRO para Aline"
    );
    ctx.encerrar(sessao).await?;

    // Texto livre no menu: repete o menu uma vez; na segunda, OUTRO para Aline (triagem).
    sqlx::query("INSERT INTO clientes (nome, tipo_pessoa, telefone, empresa_id, ativo) VALUES ('Cliente Menu', 'PJ', '71 99999-0062', $1, true)")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    let de = "5571999990062";
    let (_, sessao, acao) = ctx.msg(NUMERO_A, de).await?;
    ensure!(acao.as_deref() == Some("MENU_ASSUNTO"), "reconhecido");
    let sessao = sessao.unwrap();
    ctx.enviar_tudo(sessao).await?;
    let (res, _, acao) = ctx.msg(NUMERO_A, de).await?;
    ensure!(
        res == "REGISTRADA" && acao.as_deref() == Some("REPETIR_MENU"),
        "repete o menu: {res}"
    );
    let repetido = ctx
        .enviar_tudo(sessao)
        .await?
        .into_iter()
        .find(|r| r.tipo == "REPETIR_MENU")
        .context("menu repetido")?;
    ensure!(
        repetido.payload["assuntos"].as_array().map(|a| a.len()) == Some(8),
        "menu repetido inclui o assunto EQUIPAMENTOS criado explicitamente no teste"
    );
    // Botão inexistente conta como texto livre.
    let (res, _, acao) = ctx.botao(NUMERO_A, de, "assunto:inexistente").await?;
    ensure!(
        res == "ENCAMINHADA" && acao.as_deref() == Some("PASSAGEM"),
        "segunda vez → OUTRO: {res}"
    );
    let (assunto, resp, marcas): (Option<String>, Option<Vec<String>>, Vec<String>) =
        sqlx::query_as(
            "SELECT assunto_codigo, responsaveis, marcacoes FROM portaria_sessoes WHERE id = $1",
        )
        .bind(sessao)
        .fetch_one(pool)
        .await?;
    ensure!(
        assunto.as_deref() == Some("OUTRO")
            && resp == Some(vec!["Aline".into()])
            && marcas.contains(&"ASSUNTO_NAO_ESCOLHIDO".to_string()),
        "triagem da Aline"
    );
    let prot = protocolo(ctx, sessao).await?;
    let (titulo, detalhe) = alerta_da_sessao(ctx, &prot).await?;
    ensure!(
        titulo == format!("Portaria: Outro assunto → Aline · {prot}")
            && detalhe.contains("Reconhecido no AutoOS: sim"),
        "alerta do OUTRO: {titulo} / {detalhe}"
    );
    ctx.encerrar(sessao).await?;

    // Confirmação: texto livre repete os botões uma vez, depois OUTRO.
    let de = "5571999990063";
    let (sessao, token) = ctx.ate_formulario(de).await?;
    ctx.flow(
        NUMERO_A,
        de,
        &token,
        serde_json::json!({"sem_cnpj": "true", "nome_contato": "Kátia", "whatsapp_contato": de}),
    )
    .await?;
    ctx.enviar_tudo(sessao).await?;
    let (_, _, acao) = ctx.msg(NUMERO_A, de).await?;
    ensure!(
        acao.as_deref() == Some("REPETIR_CONFIRMACAO"),
        "repete os botões"
    );
    ctx.enviar_tudo(sessao).await?;
    let (res, _, _) = ctx.msg(NUMERO_A, de).await?;
    ensure!(res == "ENCAMINHADA", "depois encaminha como OUTRO");
    ctx.encerrar(sessao).await?;
    Ok(())
}

fn bahia(ano: i32, mes: u32, dia: u32, hora: u32, min: u32) -> DateTime<Utc> {
    // America/Bahia = UTC-3 o ano todo.
    Utc.with_ymd_and_hms(ano, mes, dia, hora + 3, min, 0)
        .unwrap()
}

async fn cenario_horario(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    let horario = serde_json::json!({"seg_sex": [["08:00", "12:00"], ["13:00", "17:00"]]});
    // 09/12/2026 é quarta-feira; 12/12 sábado; 13/12 domingo; 04/12 sexta (feriado da lista).
    let casos = [
        (bahia(2026, 12, 9, 8, 0), "DENTRO"),
        (bahia(2026, 12, 9, 11, 59), "DENTRO"),
        (bahia(2026, 12, 9, 12, 0), "ALMOCO"),
        (bahia(2026, 12, 9, 12, 30), "ALMOCO"),
        (bahia(2026, 12, 9, 13, 0), "DENTRO"),
        (bahia(2026, 12, 9, 16, 59), "DENTRO"),
        (bahia(2026, 12, 9, 17, 0), "FORA"),
        (bahia(2026, 12, 9, 7, 59), "FORA"),
        (bahia(2026, 12, 9, 20, 0), "FORA"),
        (bahia(2026, 12, 12, 10, 0), "FORA"),
        (bahia(2026, 12, 13, 10, 0), "FORA"),
        (bahia(2026, 12, 4, 10, 0), "FORA"),
    ];
    for (momento, esperado) in casos {
        let s: String = sqlx::query_scalar("SELECT portaria_situacao_horario($1, ARRAY['2026-12-04']::date[], 'America/Bahia', $2)")
            .bind(&horario)
            .bind(momento)
            .fetch_one(pool)
            .await?;
        ensure!(s == esperado, "{momento}: esperado {esperado}, veio {s}");
    }
    // Pela empresa (feriado gravado na config).
    sqlx::query(
        "UPDATE portaria_config SET feriados = ARRAY['2026-12-04']::date[] WHERE empresa_id = $1",
    )
    .bind(ctx.empresa_a)
    .execute(pool)
    .await?;
    for (momento, esperado) in [
        (bahia(2026, 12, 9, 9, 0), true),
        (bahia(2026, 12, 4, 9, 0), false),
        (bahia(2026, 12, 9, 12, 15), false),
    ] {
        let d: bool = sqlx::query_scalar("SELECT portaria_dentro_do_horario($1, $2)")
            .bind(ctx.empresa_a)
            .bind(momento)
            .fetch_one(pool)
            .await?;
        ensure!(d == esperado, "dentro_do_horario {momento}");
    }

    // Passagem fora do horário: momento da escolha num sábado.
    sqlx::query("INSERT INTO clientes (nome, tipo_pessoa, telefone, empresa_id, ativo) VALUES ('Cliente Sábado', 'PJ', '71 99999-0070', $1, true)")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    let de = "5571999990070";
    let (_, sessao, _) = ctx.msg(NUMERO_A, de).await?;
    let sessao = sessao.unwrap();
    ctx.enviar_tudo(sessao).await?;
    let w = ctx.wamid("btn");
    sqlx::query("SELECT * FROM portaria_registrar_botao($1, $2, $3, $4, $5, $6)")
        .bind(NUMERO_A)
        .bind(&w)
        .bind(de)
        .bind(Option::<&str>::None)
        .bind("assunto:projetos")
        .bind(bahia(2026, 12, 12, 10, 0))
        .execute(pool)
        .await?;
    let (fora, situacao): (bool, Option<String>) = sqlx::query_as(
        "SELECT fora_do_horario, situacao_horario FROM portaria_sessoes WHERE id = $1",
    )
    .bind(sessao)
    .fetch_one(pool)
    .await?;
    ensure!(
        fora && situacao.as_deref() == Some("FORA"),
        "fora do horário calculado no banco"
    );
    let passagem = ctx
        .enviar_tudo(sessao)
        .await?
        .into_iter()
        .find(|r| r.tipo == "PASSAGEM")
        .context("passagem")?;
    ensure!(
        passagem.payload["horario"] == "FORA"
            && passagem.payload["responsaveis"] == serde_json::json!(["Medeiros"]),
        "payload: {}",
        passagem.payload
    );
    let prot = protocolo(ctx, sessao).await?;
    let (_, detalhe) = alerta_da_sessao(ctx, &prot).await?;
    ensure!(
        detalhe.contains("fora do expediente"),
        "detalhe com horário: {detalhe}"
    );
    // A passagem já levou o aviso: cliente insistindo não gera outro.
    let w = ctx.wamid("m");
    let (_, _, acao) = ctx
        .entrada(NUMERO_A, &w, de, Some(bahia(2026, 12, 12, 10, 5)))
        .await?;
    ensure!(acao.is_none(), "sem segundo aviso fora do horário");
    let w_buffer_close = ctx.wamid("buffer_encerrar");
    sqlx::query("INSERT INTO portaria_eventos (wamid, empresa_id, sessao_id, telefone_chave, origem, tipo, momento) SELECT $1, empresa_id, id, telefone_chave, 'CLIENTE', 'text', now() FROM portaria_sessoes WHERE id = $2")
        .bind(&w_buffer_close).bind(sessao).execute(pool).await?;
    sqlx::query("INSERT INTO portaria_entradas_pendentes_eco (wamid, empresa_id, sessao_id, phone_number_id, tipo, argumento, momento) SELECT $1, empresa_id, id, $3, 'entrada', '{}'::jsonb, now() FROM portaria_sessoes WHERE id = $2")
        .bind(&w_buffer_close).bind(sessao).bind(NUMERO_A).execute(pool).await?;
    ctx.encerrar(sessao).await?;
    let buffer_fechado: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM portaria_entradas_pendentes_eco WHERE sessao_id = $1",
    )
    .bind(sessao)
    .fetch_one(pool)
    .await?;
    ensure!(
        buffer_fechado == 0,
        "encerrar sessão limpa entradas pendentes do eco"
    );
    sqlx::query("UPDATE portaria_config SET feriados = '{}' WHERE empresa_id = $1")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    Ok(())
}

async fn cenario_expiracao(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    // O corte deve considerar a hora da EXPIRADA mesmo quando a janela de expiração é menor que 24 h.
    sqlx::query("UPDATE portaria_config SET sessao_expira_horas = 1 WHERE empresa_id = $1")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    let de_corte = "5571999990086";
    let (_, sessao_corte, _) = ctx.msg(NUMERO_A, de_corte).await?;
    let sessao_corte = sessao_corte.context("sessão para testar corte após expiração")?;
    ctx.eco(NUMERO_A, de_corte, None).await?;
    sqlx::query("UPDATE portaria_sessoes SET ultima_entrada_em = now() - interval '2 hours', ultimo_humano_em = now() - interval '2 hours' WHERE id = $1").bind(sessao_corte).execute(pool).await?;
    let w_expira_direta = ctx.wamid("buffer_expira_direta");
    sqlx::query("INSERT INTO portaria_eventos (wamid, empresa_id, sessao_id, telefone_chave, origem, tipo, momento) SELECT $1, empresa_id, id, telefone_chave, 'CLIENTE', 'text', now() FROM portaria_sessoes WHERE id = $2")
        .bind(&w_expira_direta).bind(sessao_corte).execute(pool).await?;
    sqlx::query("INSERT INTO portaria_entradas_pendentes_eco (wamid, empresa_id, sessao_id, phone_number_id, tipo, argumento, momento) SELECT $1, empresa_id, id, $3, 'entrada', '{}'::jsonb, now() FROM portaria_sessoes WHERE id = $2")
        .bind(&w_expira_direta).bind(sessao_corte).bind(NUMERO_A).execute(pool).await?;
    sqlx::query("SELECT portaria_expirar_sessao($1)")
        .bind(sessao_corte)
        .execute(pool)
        .await?;
    ensure!(
        ctx.estado(sessao_corte).await? == "EXPIRADA",
        "sessão humana expira com limite de uma hora"
    );
    let buffer_expirado_direto: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM portaria_entradas_pendentes_eco WHERE sessao_id = $1",
    )
    .bind(sessao_corte)
    .fetch_one(pool)
    .await?;
    ensure!(
        buffer_expirado_direto == 0,
        "portaria_expirar_sessao limpa entradas pendentes"
    );
    let (depois_corte, nova_corte, _) = ctx.msg(NUMERO_A, de_corte).await?;
    ensure!(
        depois_corte == "NOVA_SESSAO" && nova_corte != Some(sessao_corte),
        "eco anterior à expiração não mantém a nova conversa humana com janela menor que 24 h"
    );
    ctx.encerrar(nova_corte.unwrap()).await?;

    let de_eco_novo = "5571999990087";
    let (_, sessao_eco_novo, _) = ctx.msg(NUMERO_A, de_eco_novo).await?;
    let sessao_eco_novo = sessao_eco_novo.context("sessão para eco após expiração")?;
    ctx.eco(NUMERO_A, de_eco_novo, None).await?;
    sqlx::query("UPDATE portaria_sessoes SET ultima_entrada_em = now() - interval '2 hours', ultimo_humano_em = now() - interval '2 hours' WHERE id = $1").bind(sessao_eco_novo).execute(pool).await?;
    let w_expira_lote = ctx.wamid("buffer_expira_lote");
    sqlx::query("INSERT INTO portaria_eventos (wamid, empresa_id, sessao_id, telefone_chave, origem, tipo, momento) SELECT $1, empresa_id, id, telefone_chave, 'CLIENTE', 'text', now() FROM portaria_sessoes WHERE id = $2")
        .bind(&w_expira_lote).bind(sessao_eco_novo).execute(pool).await?;
    sqlx::query("INSERT INTO portaria_entradas_pendentes_eco (wamid, empresa_id, sessao_id, phone_number_id, tipo, argumento, momento) SELECT $1, empresa_id, id, $3, 'entrada', '{}'::jsonb, now() FROM portaria_sessoes WHERE id = $2")
        .bind(&w_expira_lote).bind(sessao_eco_novo).bind(NUMERO_A).execute(pool).await?;
    sqlx::query("SELECT * FROM portaria_expirar_sessoes()")
        .execute(pool)
        .await?;
    ctx.eco(NUMERO_A, de_eco_novo, None).await?;
    let buffer_expirado_lote: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM portaria_entradas_pendentes_eco WHERE sessao_id = $1",
    )
    .bind(sessao_eco_novo)
    .fetch_one(pool)
    .await?;
    ensure!(
        buffer_expirado_lote == 0,
        "portaria_expirar_sessoes limpa entradas pendentes"
    );
    let (eco_pos_expiracao, sessao_pos_expiracao, _) = ctx.msg(NUMERO_A, de_eco_novo).await?;
    ensure!(
        eco_pos_expiracao == "HUMANO" && sessao_pos_expiracao != Some(sessao_eco_novo),
        "eco novo após expiração assume a nova conversa"
    );
    ctx.encerrar(sessao_pos_expiracao.unwrap()).await?;
    sqlx::query("UPDATE portaria_config SET sessao_expira_horas = 24 WHERE empresa_id = $1")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;

    // Formulário parado: marca FORMULARIO_ABANDONADO + alerta, sem expirar ainda.
    let de = "5571999990080";
    let (sessao, _) = ctx.ate_formulario(de).await?;
    sqlx::query("UPDATE portaria_acoes SET estado = 'CANCELADA' WHERE sessao_id = $1 AND estado = 'PENDENTE'").bind(sessao).execute(pool).await?;
    sqlx::query("UPDATE portaria_sessoes SET ultima_entrada_em = now() - interval '2 hours', primeira_entrada_em = now() - interval '2 hours' WHERE id = $1")
        .bind(sessao)
        .execute(pool)
        .await?;
    sqlx::query("SELECT * FROM portaria_expirar_sessoes()")
        .execute(pool)
        .await?;
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_FORMULARIO",
        "ainda aberta"
    );
    ensure!(
        ctx.marcacoes(sessao)
            .await?
            .contains(&"FORMULARIO_ABANDONADO".to_string()),
        "marcada como abandonada"
    );
    let prot = protocolo(ctx, sessao).await?;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM portal_alertas WHERE empresa_id = $1 AND tipo = 'PORTARIA_ABANDONADA' AND titulo LIKE '%' || $2")
        .bind(ctx.empresa_a)
        .bind(&prot)
        .fetch_one(pool)
        .await?;
    ensure!(n == 1, "um alerta de abandono");
    sqlx::query("SELECT * FROM portaria_expirar_sessoes()")
        .execute(pool)
        .await?;
    let n2: i64 = sqlx::query_scalar("SELECT count(*) FROM portal_alertas WHERE empresa_id = $1 AND tipo = 'PORTARIA_ABANDONADA' AND titulo LIKE '%' || $2")
        .bind(ctx.empresa_a)
        .bind(&prot)
        .fetch_one(pool)
        .await?;
    ensure!(n2 == 1, "alerta de abandono não se repete");

    // 25 h sem mensagem do cliente nem eco: expira e cancela pendentes.
    sqlx::query(
        "INSERT INTO portaria_acoes (empresa_id, sessao_id, tipo) VALUES ($1, $2, 'LEMBRETE')",
    )
    .bind(ctx.empresa_a)
    .bind(sessao)
    .execute(pool)
    .await?;
    sqlx::query(
        "UPDATE portaria_sessoes SET ultima_entrada_em = now() - interval '25 hours' WHERE id = $1",
    )
    .bind(sessao)
    .execute(pool)
    .await?;
    sqlx::query("SELECT * FROM portaria_expirar_sessoes()")
        .execute(pool)
        .await?;
    ensure!(ctx.estado(sessao).await? == "EXPIRADA", "expirada");
    ensure!(
        ctx.pendentes(sessao).await?.is_empty(),
        "pendentes canceladas na expiração"
    );
    // Volta do bot só depois de fechada: nova mensagem → sessão nova com portaria.
    let (res, nova, acao) = ctx.msg(NUMERO_A, de).await?;
    ensure!(
        res == "NOVA_SESSAO" && nova != Some(sessao) && acao.as_deref() == Some("SAUDACAO_FLOW"),
        "nova portaria depois da expiração"
    );

    // Em atendimento humano o bot não volta enquanto a sessão estiver aberta (eco recente)...
    let nova = nova.unwrap();
    ctx.eco(NUMERO_A, de, None).await?;
    sqlx::query("UPDATE portaria_sessoes SET ultima_entrada_em = now() - interval '30 hours', ultimo_humano_em = now() - interval '2 hours' WHERE id = $1")
        .bind(nova)
        .execute(pool)
        .await?;
    sqlx::query("SELECT * FROM portaria_expirar_sessoes()")
        .execute(pool)
        .await?;
    ensure!(
        ctx.estado(nova).await? == "EM_ATENDIMENTO_HUMANO",
        "eco recente segura a sessão"
    );
    let (res, _, _) = ctx.msg(NUMERO_A, de).await?;
    ensure!(res == "HUMANO", "bot calado");
    // ...e expira sozinha na próxima entrada se já passou 24 h de tudo (sem esperar a varredura).
    sqlx::query("UPDATE portaria_sessoes SET ultima_entrada_em = now() - interval '30 hours', ultimo_humano_em = now() - interval '26 hours' WHERE id = $1")
        .bind(nova)
        .execute(pool)
        .await?;
    sqlx::query("UPDATE portaria_eventos SET momento = now() - interval '26 hours' WHERE sessao_id = $1 AND origem = 'EQUIPE_APP'")
        .bind(nova)
        .execute(pool)
        .await?;
    let (res, terceira, _) = ctx.msg(NUMERO_A, de).await?;
    ensure!(
        ctx.estado(nova).await? == "EXPIRADA" && terceira != Some(nova),
        "expiração na entrada: {res}"
    );
    ensure!(res == "NOVA_SESSAO", "bot volta depois de EXPIRADA: {res}");
    ctx.encerrar(terceira.unwrap()).await?;
    let r = ctx.encerrar(terceira.unwrap()).await?;
    ensure!(r == "JA_FECHADA", "encerrar duas vezes");
    let (encerrada_por, encerrada_em): (Option<i32>, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT encerrada_por_profile_id, encerrada_em FROM portaria_sessoes WHERE id = $1",
    )
    .bind(terceira.unwrap())
    .fetch_one(pool)
    .await?;
    ensure!(
        encerrada_por == Some(ctx.perfil_a) && encerrada_em.is_some(),
        "quem encerrou"
    );
    Ok(())
}

async fn cenario_protocolo_e_isolamento(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    let protocolos: Vec<String> =
        sqlx::query_scalar("SELECT protocolo FROM portaria_sessoes WHERE empresa_id = $1")
            .bind(ctx.empresa_a)
            .fetch_all(pool)
            .await?;
    let unicos: std::collections::HashSet<&String> = protocolos.iter().collect();
    ensure!(
        unicos.len() == protocolos.len() && protocolos.len() > 10,
        "protocolos únicos"
    );
    let hoje: String =
        sqlx::query_scalar("SELECT to_char(now() AT TIME ZONE 'America/Bahia', 'YYMMDD')")
            .fetch_one(pool)
            .await?;
    ensure!(
        protocolos
            .iter()
            .all(|p| p.starts_with(&format!("PT-{hoje}-")) && p.len() >= 13),
        "formato PT-AAMMDD-NNN: {protocolos:?}"
    );
    ensure!(
        protocolos.contains(&format!("PT-{hoje}-001")),
        "a numeração começa em 001"
    );

    // Empresa B: o mesmo cliente cadastrado só na A não é reconhecido na B; o protocolo da B começa em 001.
    let (res, sessao_b, acao) = ctx.msg(NUMERO_B, "557188881111").await?;
    ensure!(
        res == "NOVA_SESSAO" && acao.as_deref() == Some("SAUDACAO_FLOW"),
        "cliente da A é desconhecido na B: {res} {acao:?}"
    );
    let sessao_b = sessao_b.unwrap();
    ensure!(
        protocolo(ctx, sessao_b).await? == format!("PT-{hoje}-001"),
        "protocolo por empresa"
    );
    let empresa: i32 = sqlx::query_scalar("SELECT empresa_id FROM portaria_sessoes WHERE id = $1")
        .bind(sessao_b)
        .fetch_one(pool)
        .await?;
    ensure!(empresa == ctx.empresa_b, "sessão na empresa B");
    // Eco no número da A não mexe na sessão da B.
    ctx.eco(NUMERO_A, "557188881111", None).await?;
    ensure!(
        ctx.estado(sessao_b).await? == "AGUARDANDO_FORMULARIO",
        "eco de outra empresa não silencia"
    );
    // Encerrar pela empresa A uma sessão da B: erro genérico.
    let erro = sqlx::query("SELECT portaria_encerrar_sessao($1, $2, $3)")
        .bind(ctx.empresa_a)
        .bind(sessao_b)
        .bind(ctx.perfil_a)
        .execute(pool)
        .await
        .expect_err("sessão de outra empresa");
    ensure!(
        erro.to_string().contains("SESSAO_NAO_ENCONTRADA"),
        "erro: {erro}"
    );
    let erro = sqlx::query("SELECT portaria_encerrar_sessao($1, $2, $3)")
        .bind(ctx.empresa_b)
        .bind(sessao_b)
        .bind(ctx.perfil_a)
        .execute(pool)
        .await
        .expect_err("perfil de outra empresa");
    ensure!(erro.to_string().contains("PERFIL_INVALIDO"), "erro: {erro}");
    // Concorrente da A não marca na B.
    let token = ctx
        .enviar_tudo(sessao_b)
        .await?
        .into_iter()
        .find(|r| r.tipo == "SAUDACAO_FLOW")
        .and_then(|r| r.flow_token)
        .context("token B")?;
    ctx.flow(NUMERO_B, "557188881111", &token, serde_json::json!({"cnpj": "11444777000161", "nome_contato": "Zé", "whatsapp_contato": "557188881111"})).await?;
    ensure!(
        !ctx.marcacoes(sessao_b)
            .await?
            .contains(&"CONCORRENTE".to_string()),
        "lista de concorrentes é por empresa"
    );
    // Token da sessão da B não vale para outro número.
    let (res, _, _) = ctx
        .flow(
            NUMERO_B,
            "557188889999",
            &token,
            serde_json::json!({"cnpj": ""}),
        )
        .await?;
    ensure!(res == "SEM_SESSAO", "token de outra conversa: {res}");
    sqlx::query(
        "UPDATE portaria_sessoes SET estado = 'ENCERRADA', encerrada_em = now() WHERE id = $1",
    )
    .bind(sessao_b)
    .execute(pool)
    .await?;

    // Offboarding: desliga só a empresa do número e avisa.
    let n: i32 = sqlx::query_scalar("SELECT portaria_marcar_offboarded($1, 'ACCOUNT_OFFBOARDED')")
        .bind(format!("77{NUMERO_B}"))
        .fetch_one(pool)
        .await?;
    ensure!(n == 1, "uma config desligada");
    let (a, b): (bool, bool) = sqlx::query_as("SELECT (SELECT ativa FROM portaria_config WHERE empresa_id = $1), (SELECT ativa FROM portaria_config WHERE empresa_id = $2)")
        .bind(ctx.empresa_a)
        .bind(ctx.empresa_b)
        .fetch_one(pool)
        .await?;
    ensure!(a && !b, "só a B desligada");
    let alerta: i64 = sqlx::query_scalar("SELECT count(*) FROM portal_alertas WHERE empresa_id = $1 AND tipo = 'PORTARIA_DESCONECTADA'").bind(ctx.empresa_b).fetch_one(pool).await?;
    ensure!(alerta == 1, "alerta de desconexão");
    Ok(())
}

async fn cenario_retencao(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    // O protocolo antigo continua ocupado enquanto a sessão estiver retida; uma
    // entrada atrasada no mesmo dia deve avançar além do maior sufixo existente.
    let dia_atrasado: DateTime<Utc> = Utc::now() - chrono::Duration::days(10);
    let dia_txt: String = sqlx::query_scalar(
        "SELECT to_char($1::timestamptz AT TIME ZONE 'America/Bahia', 'YYMMDD')",
    )
    .bind(dia_atrasado)
    .fetch_one(pool)
    .await?;
    sqlx::query("INSERT INTO portaria_sessoes (empresa_id, telefone_chave, protocolo, estado, primeira_entrada_em, ultima_entrada_em) VALUES ($1, '557199990088', 'PT-' || $2 || '-007', 'NOVA', now(), now())")
        .bind(ctx.empresa_a).bind(&dia_txt).execute(pool).await?;
    sqlx::query("INSERT INTO portaria_protocolos (empresa_id, dia, ultimo) VALUES ($1, ($2::timestamptz AT TIME ZONE 'America/Bahia')::date, 7) ON CONFLICT (empresa_id, dia) DO UPDATE SET ultimo = 7")
        .bind(ctx.empresa_a).bind(dia_atrasado).execute(pool).await?;
    let antiga: i64 = sqlx::query_scalar(
        "INSERT INTO portaria_sessoes (empresa_id, telefone_chave, protocolo, estado, primeira_entrada_em, ultima_entrada_em, encerrada_em)
         VALUES ($1, '557199990090', 'PT-250101-900', 'EXPIRADA', now() - interval '13 months', now() - interval '13 months', now() - interval '13 months')
         RETURNING id",
    )
    .bind(ctx.empresa_a)
    .fetch_one(pool)
    .await?;
    let recente: i64 = sqlx::query_scalar(
        "INSERT INTO portaria_sessoes (empresa_id, telefone_chave, protocolo, estado, primeira_entrada_em, ultima_entrada_em, encerrada_em)
         VALUES ($1, '557199990091', 'PT-260101-901', 'EXPIRADA', now() - interval '11 months', now() - interval '11 months', now() - interval '11 months')
         RETURNING id",
    )
    .bind(ctx.empresa_a)
    .fetch_one(pool)
    .await?;
    sqlx::query("INSERT INTO portaria_acoes (empresa_id, sessao_id, tipo, estado, criada_em) VALUES ($1, $2, 'LEMBRETE', 'ENVIADA', now() - interval '13 months')")
        .bind(ctx.empresa_a)
        .bind(antiga)
        .execute(pool)
        .await?;
    let w_antigo = ctx.wamid("antigo");
    let w_recente = ctx.wamid("recente");
    sqlx::query("INSERT INTO portaria_eventos (wamid, empresa_id, telefone_chave, origem, tipo, momento, recebido_em) VALUES ($1, $3, '557199990090', 'CLIENTE', 'text', now() - interval '13 months', now() - interval '13 months'), ($2, $3, '557199990091', 'CLIENTE', 'text', now() - interval '11 months', now() - interval '11 months')")
        .bind(&w_antigo)
        .bind(&w_recente)
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    sqlx::query("INSERT INTO portaria_cnpj_cache (cnpj, razao_social, fonte, consultado_em) VALUES ('11444777000161', 'Velho', 'RECEITAWS', now() - interval '31 days')")
        .execute(pool)
        .await?;
    let velho: Option<String> =
        sqlx::query_scalar("SELECT razao_social FROM portaria_cnpj_cache_obter('11444777000161')")
            .fetch_optional(pool)
            .await?;
    ensure!(velho.is_none(), "cache com mais de 30 dias não vale");

    let (sessoes, eventos, _acoes, cache): (i32, i32, i32, i32) = sqlx::query_as(
        "SELECT sessoes, eventos, acoes, cache_cnpj FROM portaria_limpar_retencao()",
    )
    .fetch_one(pool)
    .await?;
    ensure!(
        sessoes >= 1 && eventos >= 1 && cache >= 1,
        "limpeza: {sessoes} {eventos} {cache}"
    );
    let entrada_atrasada = ctx
        .entrada(
            NUMERO_A,
            &ctx.wamid("atrasada"),
            "557199990089",
            Some(dia_atrasado),
        )
        .await?;
    ensure!(
        entrada_atrasada.0 == "NOVA_SESSAO",
        "entrada atrasada após limpeza: {:?}",
        entrada_atrasada.0
    );
    let protocolo_novo: String =
        sqlx::query_scalar("SELECT protocolo FROM portaria_sessoes WHERE id = $1")
            .bind(entrada_atrasada.1.context("sessão da entrada atrasada")?)
            .fetch_one(pool)
            .await?;
    ensure!(
        protocolo_novo == format!("PT-{dia_txt}-008"),
        "contador reconstituído: {protocolo_novo}"
    );
    let existe = |id: i64| async move {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM portaria_sessoes WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await?;
        anyhow::Ok(n)
    };
    ensure!(
        existe(antiga).await? == 0 && existe(recente).await? == 1,
        "13 meses apagada, 11 meses mantida"
    );
    let ev: Vec<String> =
        sqlx::query_scalar("SELECT wamid FROM portaria_eventos WHERE wamid IN ($1, $2)")
            .bind(&w_antigo)
            .bind(&w_recente)
            .fetch_all(pool)
            .await?;
    ensure!(ev == vec![w_recente.clone()], "eventos: {ev:?}");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM portaria_acoes WHERE sessao_id = $1")
        .bind(antiga)
        .fetch_one(pool)
        .await?;
    ensure!(n == 0, "ações da sessão antiga apagadas");
    // Retenção configurável por empresa.
    sqlx::query("UPDATE portaria_config SET retencao_meses = 6 WHERE empresa_id = $1")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    sqlx::query("SELECT * FROM portaria_limpar_retencao()")
        .execute(pool)
        .await?;
    ensure!(
        existe(recente).await? == 0,
        "retenção de 6 meses apaga a de 11"
    );
    sqlx::query("UPDATE portaria_config SET retencao_meses = 12 WHERE empresa_id = $1")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    Ok(())
}

async fn cenario_eco_dispara_expiracao(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    sqlx::query("UPDATE portaria_config SET sessao_expira_horas = 1 WHERE empresa_id = $1")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    let resultado = async {
        let de = "5571999990088";
        let (_, antiga, _) = ctx.msg(NUMERO_A, de).await?;
        let antiga = antiga.context("sessão inativa")?;
        // Vencida (1 h) e ainda não varrida.
        sqlx::query("UPDATE portaria_sessoes SET ultima_entrada_em = now() - interval '2 hours' WHERE id = $1").bind(antiga).execute(pool).await?;
        // O eco da equipe expira a sessão antiga e fica registrado sem sessão.
        let (res, s) = ctx.eco(NUMERO_A, de, None).await?;
        ensure!(res == "REGISTRADO" && s.is_none(), "eco que expira a sessão fica sem sessão: {res}");
        ensure!(ctx.estado(antiga).await? == "EXPIRADA", "sessão antiga expirada pelo eco");
        // A próxima mensagem do cliente já encontra a equipe conversando.
        let (res, nova, acao) = ctx.msg(NUMERO_A, de).await?;
        let nova = nova.context("nova sessão")?;
        ensure!(res == "HUMANO" && acao.is_none() && nova != antiga, "eco que expirou a sessão cala o bot: {res}");
        ensure!(ctx.estado(nova).await? == "EM_ATENDIMENTO_HUMANO", "nova sessão nasce humana");
        ensure!(ctx.acoes(nova).await?.is_empty(), "nada enfileirado");
        ctx.encerrar(nova).await?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    sqlx::query("UPDATE portaria_config SET sessao_expira_horas = 24 WHERE empresa_id = $1")
        .bind(ctx.empresa_a)
        .execute(pool)
        .await?;
    resultado
}

async fn cenario_consulta_cnpj_durante_eco_provisorio(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    let de = "5571999990089";
    sqlx::query("DELETE FROM portaria_cnpj_cache WHERE cnpj = '00000000000191'")
        .execute(pool)
        .await?;
    let (_, sessao, _) = ctx.msg(NUMERO_A, de).await?;
    let sessao = sessao.context("sessão")?;
    // Saudação reservada (ENVIANDO).
    let saudacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao && r.tipo == "SAUDACAO_FLOW")
        .context("saudação reservada")?;
    let token = saudacao.flow_token.clone().context("token")?;
    // Flow com CNPJ sem cache enfileira a consulta, que também é reservada.
    let resposta = serde_json::json!({"cnpj": "00000000000191", "nome_contato": "Fabio", "whatsapp_contato": de});
    let (res, _, _) = ctx.flow(NUMERO_A, de, &token, resposta).await?;
    ensure!(res == "CONSULTAR_CNPJ", "consulta enfileirada: {res}");
    let consulta = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao && r.tipo == "CONSULTAR_CNPJ")
        .context("consulta reservada")?;
    // Eco da saudação chega antes da confirmação: sessão humana provisória.
    let w_saudacao = ctx.wamid("saudacao_bot");
    eco_bot_provisorio(ctx, de, &w_saudacao).await?;
    ensure!(
        ctx.estado(sessao).await? == "EM_ATENDIMENTO_HUMANO",
        "humana provisória"
    );
    // A consulta conclui enquanto a sessão está humana: atualiza o contato, sem confirmação.
    let r: String = sqlx::query_scalar("SELECT portaria_registrar_consulta_cnpj($1, '00000000000191', 'ENCONTRADO', 'Empresa Teste SA', NULL, 'ATIVA', 'Salvador', 'BA', 'BRASILAPI')")
        .bind(sessao).fetch_one(pool).await?;
    ensure!(r == "IGNORADA", "consulta com sessão humana: {r}");
    ensure!(
        ctx.concluir(consulta.acao_id, "ENVIADA", None).await? == "CONCLUIDA",
        "consulta concluída"
    );
    // A saudação conclui e restaura a sessão: a confirmação nasce aqui.
    ensure!(
        ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&w_saudacao))
            .await?
            == "CONCLUIDA",
        "saudação concluída"
    );
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_CONFIRMACAO",
        "sessão restaurada"
    );
    ensure!(
        ctx.pendentes(sessao).await? == vec!["CONFIRMAR_EMPRESA".to_string()],
        "confirmação enfileirada: {:?}",
        ctx.acoes(sessao).await?
    );
    let conf = ctx
        .enviar_tudo(sessao)
        .await?
        .into_iter()
        .find(|r| r.tipo == "CONFIRMAR_EMPRESA")
        .context("confirmação entregue")?;
    ensure!(
        conf.payload["razao_social"] == "Empresa Teste SA",
        "payload com a empresa consultada: {}",
        conf.payload
    );
    ctx.encerrar(sessao).await?;
    Ok(())
}

async fn cenario_consulta_cnpj_conclui_por_ultimo(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    let de = "5571999990091";
    sqlx::query("DELETE FROM portaria_cnpj_cache WHERE cnpj = '00000000000191'")
        .execute(pool)
        .await?;
    let (_, sessao, _) = ctx.msg(NUMERO_A, de).await?;
    let sessao = sessao.context("sessão")?;
    let saudacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao && r.tipo == "SAUDACAO_FLOW")
        .context("saudação reservada")?;
    let token = saudacao.flow_token.clone().context("token")?;
    let resposta = serde_json::json!({"cnpj": "00000000000191", "nome_contato": "Fabio", "whatsapp_contato": de});
    let (res, _, _) = ctx.flow(NUMERO_A, de, &token, resposta).await?;
    ensure!(res == "CONSULTAR_CNPJ", "consulta enfileirada: {res}");
    let consulta = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao && r.tipo == "CONSULTAR_CNPJ")
        .context("consulta reservada")?;
    let w_saudacao = ctx.wamid("saudacao_bot");
    eco_bot_provisorio(ctx, de, &w_saudacao).await?;
    // O resultado chega com a sessão humana provisória: o contato é atualizado, sem confirmação.
    let r: String = sqlx::query_scalar("SELECT portaria_registrar_consulta_cnpj($1, '00000000000191', 'ENCONTRADO', 'Empresa Teste SA', NULL, 'ATIVA', 'Salvador', 'BA', 'BRASILAPI')")
        .bind(sessao).fetch_one(pool).await?;
    ensure!(r == "IGNORADA", "consulta com sessão humana: {r}");
    // A saudação conclui primeiro: restaura a sessão, mas a consulta ainda está ENVIANDO.
    ensure!(
        ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&w_saudacao))
            .await?
            == "CONCLUIDA",
        "saudação concluída"
    );
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_CONFIRMACAO",
        "sessão restaurada"
    );
    ensure!(
        ctx.pendentes(sessao).await?.is_empty(),
        "sem confirmação enquanto a consulta está ENVIANDO: {:?}",
        ctx.acoes(sessao).await?
    );
    // A consulta conclui por último: a confirmação nasce aqui.
    ensure!(
        ctx.concluir(consulta.acao_id, "ENVIADA", None).await? == "CONCLUIDA",
        "consulta concluída"
    );
    ensure!(
        ctx.pendentes(sessao).await? == vec!["CONFIRMAR_EMPRESA".to_string()],
        "confirmação recuperada: {:?}",
        ctx.acoes(sessao).await?
    );
    let conf = ctx
        .enviar_tudo(sessao)
        .await?
        .into_iter()
        .find(|r| r.tipo == "CONFIRMAR_EMPRESA")
        .context("confirmação entregue")?;
    ensure!(
        conf.payload["razao_social"] == "Empresa Teste SA",
        "payload com a empresa consultada: {}",
        conf.payload
    );
    ctx.encerrar(sessao).await?;
    Ok(())
}

async fn cenario_sessao_de_eco_sem_sessao_antes_da_conclusao(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    // (a) Eco do bot sem sessão aberta + mensagem do cliente ANTES da conclusão: a sessão substituta
    // nasce humana provisória e a conclusão a restaura e reprocessa a mensagem (saudação enfileirada).
    let de = "5571999990092";
    let (_, antiga, _) = ctx.msg(NUMERO_A, de).await?;
    let antiga = antiga.context("sessão antiga")?;
    let saudacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == antiga)
        .context("saudação")?;
    ctx.encerrar(antiga).await?;
    let w = ctx.wamid("eco_sem_sessao");
    let r: String = sqlx::query_scalar(
        "SELECT resultado FROM portaria_registrar_eco($1, $2, $3, NULL, 'text', NULL)",
    )
    .bind(NUMERO_A)
    .bind(&w)
    .bind(de)
    .fetch_one(pool)
    .await?;
    ensure!(r == "REGISTRADO", "eco sem sessão: {r}");
    let (res, nova, acao) = ctx.msg(NUMERO_A, de).await?;
    let nova = nova.context("substituta")?;
    ensure!(
        res == "HUMANO" && acao.is_none() && nova != antiga,
        "substituta nasce humana: {res}"
    );
    ensure!(
        ctx.estado(nova).await? == "EM_ATENDIMENTO_HUMANO",
        "substituta humana até a conclusão"
    );
    ensure!(
        buffer_da_sessao(ctx, nova).await? == 1,
        "mensagem guardada na substituta"
    );
    ensure!(
        ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&w)).await? == "CONCLUIDA",
        "conclusão"
    );
    let origem: String = sqlx::query_scalar("SELECT origem FROM portaria_eventos WHERE wamid = $1")
        .bind(&w)
        .fetch_one(pool)
        .await?;
    ensure!(origem == "BOT", "eco reclassificado: {origem}");
    ensure!(
        ctx.estado(nova).await? != "EM_ATENDIMENTO_HUMANO",
        "substituta restaurada: {}",
        ctx.estado(nova).await?
    );
    ensure!(
        ctx.pendentes(nova).await? == vec!["SAUDACAO_FLOW".to_string(), "LEMBRETE".to_string()],
        "mensagem reprocessada inicia a conversa: {:?}",
        ctx.acoes(nova).await?
    );
    ensure!(buffer_da_sessao(ctx, nova).await? == 0, "buffer vazio");
    ctx.encerrar(nova).await?;

    // (b) Eco humano de verdade (outro wamid): a substituta continua humana e o buffer é descartado.
    let de = "5571999990093";
    let (_, antiga, _) = ctx.msg(NUMERO_A, de).await?;
    let antiga = antiga.context("sessão antiga b")?;
    let saudacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == antiga)
        .context("saudação b")?;
    ctx.encerrar(antiga).await?;
    let (w_bot, w_humano) = (ctx.wamid("bot_b"), ctx.wamid("humano_b"));
    for w in [&w_bot, &w_humano] {
        let r: String = sqlx::query_scalar(
            "SELECT resultado FROM portaria_registrar_eco($1, $2, $3, NULL, 'text', NULL)",
        )
        .bind(NUMERO_A)
        .bind(w)
        .bind(de)
        .fetch_one(pool)
        .await?;
        ensure!(r == "REGISTRADO", "eco sem sessão b: {r}");
    }
    let (_, nova, _) = ctx.msg(NUMERO_A, de).await?;
    let nova = nova.context("substituta b")?;
    ensure!(
        ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&w_bot))
            .await?
            == "CONCLUIDA",
        "conclusão b"
    );
    ensure!(
        ctx.estado(nova).await? == "EM_ATENDIMENTO_HUMANO",
        "eco humano mantém a substituta humana"
    );
    ensure!(ctx.acoes(nova).await?.is_empty(), "nada enfileirado");
    ensure!(buffer_da_sessao(ctx, nova).await? == 0, "buffer descartado");
    ctx.encerrar(nova).await?;
    Ok(())
}

async fn cenario_eco_preserva_tentativas_invalidas(ctx: &Ctx) -> Result<()> {
    let de = "5571999990350";
    let (_, sessao, _) = ctx.msg(NUMERO_A, de).await?;
    let sessao = sessao.context("sessão")?;
    let saudacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao)
        .context("saudação")?;
    let token = saudacao.flow_token.clone().context("token")?;
    ctx.flow(NUMERO_A, de, &token, serde_json::json!({"sem_cnpj": true}))
        .await?;
    ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&ctx.wamid("bot")))
        .await?;
    ctx.enviar_tudo(sessao).await?;
    let (res, _, _) = ctx.botao(NUMERO_A, de, "Confirmo").await?;
    ensure!(res == "MENU_ASSUNTO", "confirmo: {res}");
    ctx.enviar_tudo(sessao).await?;
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_ASSUNTO",
        "aguarda assunto"
    );
    let (res, _, acao) = ctx.msg(NUMERO_A, de).await?;
    ensure!(
        res == "REGISTRADA" && acao.as_deref() == Some("REPETIR_MENU"),
        "1ª resposta inválida repete o menu: {res} {acao:?}"
    );
    let repetir = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao && r.tipo == "REPETIR_MENU")
        .context("repetição reservada")?;
    let w = ctx.wamid("eco_repetir_menu");
    eco_bot_provisorio(ctx, de, &w).await?;
    ensure!(
        ctx.concluir(repetir.acao_id, "ENVIADA", Some(&w)).await? == "CONCLUIDA",
        "repetição concluída"
    );
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_ASSUNTO",
        "estado restaurado"
    );
    let t: i16 =
        sqlx::query_scalar("SELECT tentativas_invalidas FROM portaria_sessoes WHERE id = $1")
            .bind(sessao)
            .fetch_one(&ctx.pool)
            .await?;
    ensure!(t == 1, "contador preservado: {t}");
    let (res, _, _) = ctx.msg(NUMERO_A, de).await?;
    ensure!(
        res == "ENCAMINHADA",
        "2ª resposta inválida encaminha: {res}"
    );
    ensure!(
        ctx.marcacoes(sessao)
            .await?
            .contains(&"ASSUNTO_NAO_ESCOLHIDO".to_string()),
        "marca ASSUNTO_NAO_ESCOLHIDO"
    );
    ctx.encerrar(sessao).await?;
    Ok(())
}

async fn cenario_corrigir_cnpj_durante_eco_reenvio(ctx: &Ctx) -> Result<()> {
    let de = "5571999990351";
    sqlx::query("DELETE FROM portaria_cnpj_cache WHERE cnpj = '00000000000191'")
        .execute(&ctx.pool)
        .await?;
    let (_, sessao, _) = ctx.msg(NUMERO_A, de).await?;
    let sessao = sessao.context("sessão")?;
    let saudacao = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao)
        .context("saudação")?;
    let token = saudacao.flow_token.clone().context("token")?;
    ctx.flow(NUMERO_A, de, &token, serde_json::json!({"sem_cnpj": true}))
        .await?;
    ctx.concluir(saudacao.acao_id, "ENVIADA", Some(&ctx.wamid("bot")))
        .await?;
    ctx.enviar_tudo(sessao).await?;
    let (res, _, acao) = ctx.botao(NUMERO_A, de, "corrigir").await?;
    ensure!(
        res == "REENVIAR_FLOW" && acao.as_deref() == Some("REENVIAR_FLOW"),
        "corrigir: {res}"
    );
    let reenvio = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao && r.tipo == "REENVIAR_FLOW")
        .context("reenvio reservado")?;
    let token = reenvio.flow_token.clone().context("token do reenvio")?;
    let resposta = serde_json::json!({"cnpj": "00000000000191", "nome_contato": "Fabio", "whatsapp_contato": de});
    let (res, _, _) = ctx.flow(NUMERO_A, de, &token, resposta).await?;
    ensure!(res == "CONSULTAR_CNPJ", "nova consulta: {res}");
    let consulta = ctx
        .reservar()
        .await?
        .into_iter()
        .find(|r| r.sessao_id == sessao && r.tipo == "CONSULTAR_CNPJ")
        .context("consulta reservada")?;
    let w = ctx.wamid("eco_reenvio");
    eco_bot_provisorio(ctx, de, &w).await?;
    let r: String = sqlx::query_scalar("SELECT portaria_registrar_consulta_cnpj($1, '00000000000191', 'ENCONTRADO', 'Empresa Teste SA', NULL, 'ATIVA', 'Salvador', 'BA', 'BRASILAPI')")
        .bind(sessao).fetch_one(&ctx.pool).await?;
    ensure!(r == "IGNORADA", "consulta com sessão humana: {r}");
    ensure!(
        ctx.concluir(consulta.acao_id, "ENVIADA", None).await? == "CONCLUIDA",
        "consulta concluída"
    );
    ensure!(
        ctx.concluir(reenvio.acao_id, "ENVIADA", Some(&w)).await? == "CONCLUIDA",
        "reenvio concluído"
    );
    ensure!(
        ctx.estado(sessao).await? == "AGUARDANDO_CONFIRMACAO",
        "restaurada"
    );
    ensure!(
        ctx.pendentes(sessao).await? == vec!["CONFIRMAR_EMPRESA".to_string()],
        "nova confirmação: {:?}",
        ctx.acoes(sessao).await?
    );
    ctx.encerrar(sessao).await?;
    Ok(())
}

async fn cenario_lotes_nao_bloqueantes(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    // Conversa travada por outra transação: os dois lotes a pulam sem esperar e sem deadlock.
    let de = "5571999990090";
    let (_, sessao, _) = ctx.msg(NUMERO_A, de).await?;
    let sessao = sessao.context("sessão")?;
    sqlx::query(
        "UPDATE portaria_sessoes SET ultima_entrada_em = now() - interval '30 hours' WHERE id = $1",
    )
    .bind(sessao)
    .execute(pool)
    .await?;
    let chave: String =
        sqlx::query_scalar("SELECT telefone_chave FROM portaria_sessoes WHERE id = $1")
            .bind(sessao)
            .fetch_one(pool)
            .await?;
    let mut ocupada = pool.begin().await?;
    sqlx::query("SELECT portaria_travar_conversa($1, $2)")
        .bind(ctx.empresa_a)
        .bind(&chave)
        .execute(&mut *ocupada)
        .await?;
    let tentou: bool = sqlx::query_scalar("SELECT portaria_tentar_travar_conversa($1, $2)")
        .bind(ctx.empresa_a)
        .bind(&chave)
        .fetch_one(pool)
        .await?;
    ensure!(
        !tentou,
        "conversa travada não é obtida pelo helper não bloqueante"
    );
    let lote = async {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            sqlx::query("SELECT * FROM portaria_expirar_sessoes()")
                .execute(pool)
                .await?;
            sqlx::query("SELECT * FROM portaria_reservar_acoes(50)")
                .execute(pool)
                .await?;
            Ok::<(), anyhow::Error>(())
        })
        .await
        .context("lote esperou pelo lock da conversa")?
    }
    .await;
    ocupada.rollback().await?;
    lote?;
    ensure!(
        ctx.estado(sessao).await? != "EXPIRADA",
        "conversa ocupada ficou para a próxima rodada"
    );
    let tentou: bool = {
        let mut tx = pool.begin().await?;
        let r = sqlx::query_scalar("SELECT portaria_tentar_travar_conversa($1, $2)")
            .bind(ctx.empresa_a)
            .bind(&chave)
            .fetch_one(&mut *tx)
            .await?;
        tx.rollback().await?;
        r
    };
    ensure!(tentou, "livre, o helper obtém o lock");
    sqlx::query("SELECT * FROM portaria_expirar_sessoes()")
        .execute(pool)
        .await?;
    ensure!(
        ctx.estado(sessao).await? == "EXPIRADA",
        "livre, o lote expira normalmente"
    );
    Ok(())
}

async fn cenario_permissoes(ctx: &Ctx) -> Result<()> {
    let pool = &ctx.pool;
    let service_role_criado: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'service_role')",
    )
    .fetch_one(pool)
    .await?;
    sqlx::raw_sql(
        "DO $$ BEGIN
             IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN CREATE ROLE anon NOLOGIN; END IF;
             IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN CREATE ROLE authenticated NOLOGIN; END IF;
             IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'service_role') THEN CREATE ROLE service_role NOLOGIN; END IF;
         END $$;",
    )
    .execute(pool)
    .await?;
    // Simula a concessão padrão do Supabase (ALL nas tabelas novas) antes de reaplicar a 0074,
    // que precisa retirá-la.
    // A 0074 ainda não conhece PERGUNTA_PROBLEMA; remove só esse fixture para poder exercitar a
    // idempotência histórica antes de reaplicar a 0081 abaixo.
    sqlx::query("DELETE FROM portaria_acoes WHERE tipo='PERGUNTA_PROBLEMA'")
        .execute(pool)
        .await?;
    sqlx::query("DELETE FROM portaria_assuntos WHERE codigo='EQUIPAMENTOS'")
        .execute(pool)
        .await?;
    // A 0080 só aceita CNPJ numérico; a 0082 volta a aceitar letras logo abaixo.
    sqlx::query("UPDATE portaria_contatos SET cnpj = NULL WHERE cnpj ~ '[A-Z]'")
        .execute(pool)
        .await?;
    sqlx::raw_sql("GRANT ALL ON portaria_sessoes, portaria_eventos, portaria_entradas_pendentes_eco TO anon, authenticated, service_role").execute(pool).await?;
    sqlx::raw_sql(MIGRATION_0074)
        .execute(pool)
        .await
        .context("reaplicar 0074 com os papéis")?;
    sqlx::raw_sql(MIGRATION_0080)
        .execute(pool)
        .await
        .context("reaplicar 0080 com os papéis")?;
    sqlx::raw_sql(MIGRATION_0081)
        .execute(pool)
        .await
        .context("reaplicar 0081 com os papéis")?;
    sqlx::raw_sql(MIGRATION_0082)
        .execute(pool)
        .await
        .context("reaplicar 0082 com os papéis")?;

    let resultado = async {
        let tabelas = [
            "portaria_config", "portaria_assuntos", "portaria_concorrentes", "portaria_contatos", "portaria_sessoes",
            "portaria_protocolos", "portaria_eventos", "portaria_acoes", "portaria_cnpj_cache", "portaria_entradas_pendentes_eco",
        ];
        for tabela in tabelas {
            let rls: bool = sqlx::query_scalar("SELECT relrowsecurity FROM pg_class WHERE oid = $1::regclass").bind(tabela).fetch_one(pool).await?;
            ensure!(rls, "RLS ligado em {tabela}");
        }
        let todas_rls: bool = sqlx::query_scalar("SELECT bool_and(c.relrowsecurity) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = 'public' AND c.relname LIKE 'portaria\\_%' ESCAPE '\\' AND c.relkind = 'r'").fetch_one(pool).await?;
        ensure!(todas_rls, "RLS ligado em todas as tabelas portaria_*");
        let rpcs_servico = [
            format!("SELECT portaria_empresa_do_numero('{NUMERO_A}')"),
            format!("SELECT * FROM portaria_registrar_entrada('{NUMERO_A}', 'wamid.rls', '5571999990099', NULL, NULL, 'text', NULL)"),
            format!("SELECT * FROM portaria_registrar_entrada_texto('{NUMERO_A}', 'wamid.rls_texto', '5571999990099', NULL, NULL, 'text', 'x', NULL)"),
            format!("SELECT * FROM portaria_registrar_botao_v2('{NUMERO_A}', 'wamid.rls_botao', '5571999990099', NULL, 'assunto:tecnico', NULL)"),
            "SELECT * FROM portaria_reservar_acoes(1)".to_string(),
            "SELECT * FROM portaria_expirar_sessoes()".to_string(),
            "SELECT portaria_encaminhar_problemas_expirados()".to_string(),
            "SELECT * FROM portaria_limpar_retencao()".to_string(),
        ];
        let so_dono = [
            format!("SELECT portaria_encerrar_sessao({}, 1, {})", ctx.empresa_a, ctx.perfil_a),
            format!("SELECT * FROM portaria_registrar_resposta_flow_interno('{NUMERO_A}', 'wamid.interno', '5571999990099', NULL, 'hash', '{{}}'::jsonb, NULL, true)"),
            "SELECT portaria_semear_assuntos(1)".to_string(),
            "SELECT portaria_tentar_travar_conversa(1, 'x')".to_string(),
            "SELECT portaria_travar_conversa(1, 'x')".to_string(),
            "SELECT * FROM portaria_reconhecer(1, '557199990099')".to_string(),
            "SELECT portaria_situacao_horario('{}'::jsonb, '{}', 'America/Bahia', now())".to_string(),
            "SELECT portaria_cpf_valido('12345678909')".to_string(),
            "SELECT autoos_documento_normalizado('00.000.000/E08G-12')".to_string(),
        ];
        for papel in ["anon", "authenticated", "service_role"] {
            let mut negadas = Vec::new();
            for tabela in tabelas {
                negadas.push(format!("SELECT 1 FROM {tabela} LIMIT 1"));
                negadas.push(format!("DELETE FROM {tabela}"));
            }
            negadas.extend(so_dono.iter().cloned());
            if papel != "service_role" {
                negadas.extend(rpcs_servico.iter().cloned());
            }
            for consulta in &negadas {
                let mut tx = pool.begin().await?;
                sqlx::raw_sql(AssertSqlSafe(format!("SET LOCAL ROLE {papel}"))).execute(&mut *tx).await?;
                let erro = sqlx::raw_sql(AssertSqlSafe(consulta.clone())).execute(&mut *tx).await.err();
                tx.rollback().await?;
                let erro = erro.with_context(|| format!("{papel} conseguiu: {consulta}"))?;
                ensure!(erro.to_string().contains("permission denied"), "{papel} / {consulta}: erro inesperado {erro}");
            }
            if papel == "service_role" {
                for consulta in &rpcs_servico {
                    let mut tx = pool.begin().await?;
                    sqlx::raw_sql("SET LOCAL ROLE service_role").execute(&mut *tx).await?;
                    sqlx::raw_sql(AssertSqlSafe(consulta.clone())).execute(&mut *tx).await.with_context(|| format!("service_role executa: {consulta}"))?;
                    tx.rollback().await?;
                }
            }
        }
        Ok::<(), anyhow::Error>(())
    }
    .await;
    if service_role_criado {
        sqlx::raw_sql("DROP OWNED BY service_role; DROP ROLE service_role")
            .execute(pool)
            .await?;
    }
    resultado
}
