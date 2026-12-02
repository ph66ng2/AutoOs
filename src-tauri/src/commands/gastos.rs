//! ╔══════════════════════════════════════════════════════════════╗
//! ║  commands/gastos.rs — CRUD de Gastos (Fixos + Variáveis)     ║
//! ╠══════════════════════════════════════════════════════════════╣
//! ║  - listar_gastos_fixos: Lista todos os gastos fixos ativos     ║
//! ║  - criar_gasto_fixo: INSERT novo gasto fixo                  ║
//! ║  - atualizar_gasto_fixo: UPDATE por ID                       ║
//! ║  - listar_gastos_variaveis: Lista gastos variáveis do mês    ║
//! ║  - criar_gasto_variavel: INSERT novo gasto variável          ║
//! ║  - resumo_financas_ano: 24 meses de Finanças numa consulta   ║
//! ║  - carregar_financas: abertura da tela numa só instrução     ║
//! ╚══════════════════════════════════════════════════════════════╝

use crate::commands::auth::{record_security_event, require_permission, PERMISSION_VIEW_EXPENSES};
use crate::commands::types::{
    f64_do_json, GastoFixoInput, GastoFixoRow, GastoVariavelInput, GastoVariavelRow,
    GASTO_FIXO_SELECT, GASTO_VARIAVEL_SELECT,
};
use crate::db::get_pool;
use sqlx::Row;
use tracing::{debug, error, info, instrument};

/// Categorias seed válidas para gastos (Aluguel, Energia, Internet, Fornecedores, Folha, Outros).
const CATEGORIAS_VALIDAS: &[&str] = &[
    "Aluguel",
    "Energia",
    "Internet",
    "Fornecedores",
    "Folha",
    "Outros",
];

fn required_text(value: &str, field: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{} é obrigatório", field));
    }
    Ok(trimmed.to_string())
}

fn validate_categoria(categoria: &str) -> Result<String, String> {
    let trimmed = categoria.trim();
    if trimmed.is_empty() {
        return Err("Categoria é obrigatória".to_string());
    }
    if !CATEGORIAS_VALIDAS.contains(&trimmed) {
        return Err(format!(
            "Categoria inválida. Válidas: {}",
            CATEGORIAS_VALIDAS.join(", ")
        ));
    }
    Ok(trimmed.to_string())
}

fn validate_valor_positivo(valor: f64) -> Result<(), String> {
    if valor <= 0.0 {
        return Err("Valor deve ser maior que zero".to_string());
    }
    Ok(())
}

/// Listar todos os gastos fixos ordenados por categoria, nome.
#[tauri::command]
#[instrument(skip_all)]
pub async fn listar_gastos_fixos(segundo_plano: Option<bool>) -> Result<Vec<GastoFixoRow>, String> {
    super::auth::require_permission_para_leitura(PERMISSION_VIEW_EXPENSES, segundo_plano)?;
    debug!("Listando gastos fixos");
    let pool = get_pool().await.map_err(|e| {
        error!("Erro ao obter pool: {}", e);
        e.to_string()
    })?;

    let query = format!("{} {} ORDER BY {}", GASTO_FIXO_SELECT, SQL_FIXOS_FILTRO, SQL_FIXOS_ORDEM);
    let rows = sqlx::query_as::<_, GastoFixoRow>(sqlx::AssertSqlSafe(&*query))
        .fetch_all(&pool)
        .await
        .map_err(|e| {
            error!("Erro ao listar gastos fixos: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    info!("Gastos fixos listados: {} itens", rows.len());
    Ok(rows)
}

/// Criar novo gasto fixo.
#[tauri::command]
#[instrument(skip_all, fields(nome = %input.nome))]
pub async fn criar_gasto_fixo(input: GastoFixoInput) -> Result<GastoFixoRow, String> {
    let actor = require_permission(PERMISSION_VIEW_EXPENSES)?;
    debug!("Criando gasto fixo: {}", input.nome);
    let pool = get_pool().await.map_err(|e| e.to_string())?;

    let nome = required_text(&input.nome, "Nome")?;
    validate_valor_positivo(input.valor)?;
    let categoria = validate_categoria(&input.categoria)?;

    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM gastos_fixos WHERE nome = $1 AND ativo = true)",
    )
    .bind(&nome)
    .fetch_one(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao verificar unicidade do nome: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    if exists {
        return Err(format!("Já existe um gasto fixo com o nome '{}'", nome));
    }

    let row = sqlx::query(
        r#"
        INSERT INTO gastos_fixos (nome, valor, vencimento_dia, categoria, ativo)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id
        "#,
    )
    .bind(&nome)
    .bind(input.valor)
    .bind(input.vencimento_dia)
    .bind(&categoria)
    .bind(input.ativo.unwrap_or(true))
    .fetch_one(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao criar gasto fixo: {}", e);
        super::operator_errors::erro_sql_para_operador(&e)
    })?;

    let id: i32 = row.get("id");
    record_security_event(
        "FIXED_EXPENSE_CREATED",
        Some(&actor),
        format!("gasto_fixo_id={}; nome={}", id, nome),
        true,
    )
    .await;
    info!("Gasto fixo criado: id={}", id);
    buscar_gasto_fixo(id).await
}

/// Atualizar gasto fixo por ID.
#[tauri::command]
#[instrument(skip_all, fields(id = id))]
pub async fn atualizar_gasto_fixo(id: i32, input: GastoFixoInput) -> Result<GastoFixoRow, String> {
    let actor = require_permission(PERMISSION_VIEW_EXPENSES)?;
    debug!("Atualizando gasto fixo {}", id);
    let pool = get_pool().await.map_err(|e| e.to_string())?;

    let nome = required_text(&input.nome, "Nome")?;
    validate_valor_positivo(input.valor)?;
    let categoria = validate_categoria(&input.categoria)?;

    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM gastos_fixos WHERE nome = $1 AND ativo = true AND id != $2)",
    )
    .bind(&nome)
    .bind(id)
    .fetch_one(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao verificar unicidade do nome: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    if exists {
        return Err(format!("Já existe um gasto fixo com o nome '{}'", nome));
    }

    let updated_rows = sqlx::query(
        r#"
        UPDATE gastos_fixos SET
            nome = $1, valor = $2, vencimento_dia = $3, categoria = $4, ativo = $5,
            atualizado_em = NOW()
        WHERE id = $6
        "#,
    )
    .bind(&nome)
    .bind(input.valor)
    .bind(input.vencimento_dia)
    .bind(&categoria)
    .bind(input.ativo.unwrap_or(true))
    .bind(id)
    .execute(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao atualizar gasto fixo {}: {}", id, e);
        super::operator_errors::erro_sql_para_operador(&e)
    })?
    .rows_affected();

    if updated_rows == 0 {
        return Err("Gasto fixo não encontrado".to_string());
    }

    record_security_event(
        "FIXED_EXPENSE_UPDATED",
        Some(&actor),
        format!("gasto_fixo_id={}; nome={}", id, nome),
        true,
    )
    .await;

    info!("Gasto fixo {} atualizado", id);
    buscar_gasto_fixo(id).await
}

/// Buscar gasto fixo por ID (função auxiliar interna).
async fn buscar_gasto_fixo(id: i32) -> Result<GastoFixoRow, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let query = format!("{} WHERE id = $1", GASTO_FIXO_SELECT);
    let row = sqlx::query_as::<_, GastoFixoRow>(sqlx::AssertSqlSafe(&*query))
        .bind(id)
        .fetch_one(&pool)
        .await
        .map_err(|e| {
            error!("Gasto fixo {} não encontrado: {}", id, e);
            super::operator_errors::mapear_erro_sql(e)
        })?;
    Ok(row)
}

/// Listar gastos variáveis de um mês/ano específico.
#[tauri::command]
#[instrument(skip_all, fields(mes = mes, ano = ano))]
pub async fn listar_gastos_variaveis(
    mes: i32,
    ano: i32,
    segundo_plano: Option<bool>,
) -> Result<Vec<GastoVariavelRow>, String> {
    super::auth::require_permission_para_leitura(PERMISSION_VIEW_EXPENSES, segundo_plano)?;
    debug!("Listando gastos variáveis para {}/{}", mes, ano);
    let pool = get_pool().await.map_err(|e| {
        error!("Erro ao obter pool: {}", e);
        e.to_string()
    })?;

    let query = format!(
        "{} {} ORDER BY {}",
        GASTO_VARIAVEL_SELECT,
        sql_variaveis_do_mes("$1", "$2"),
        SQL_VARIAVEIS_ORDEM,
    );
    let rows = sqlx::query_as::<_, GastoVariavelRow>(sqlx::AssertSqlSafe(&*query))
        .bind(mes)
        .bind(ano)
        .fetch_all(&pool)
        .await
        .map_err(|e| {
            error!("Erro ao listar gastos variáveis: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    info!("Gastos variáveis listados: {} itens para {}/{}", rows.len(), mes, ano);
    Ok(rows)
}

/// Criar novo gasto variável.
#[tauri::command]
#[instrument(skip_all, fields(descricao = %input.descricao))]
pub async fn criar_gasto_variavel(input: GastoVariavelInput) -> Result<GastoVariavelRow, String> {
    let actor = require_permission(PERMISSION_VIEW_EXPENSES)?;
    debug!("Criando gasto variável: {}", input.descricao);
    let pool = get_pool().await.map_err(|e| e.to_string())?;

    let descricao = required_text(&input.descricao, "Descrição")?;
    validate_valor_positivo(input.valor)?;
    let categoria = validate_categoria(&input.categoria)?;
    let data = required_text(&input.data, "Data")?;

    let row = sqlx::query(
        r#"
        INSERT INTO gastos_variaveis (descricao, valor, data, categoria, nota, referencia_id)
        VALUES ($1, $2, $3::DATE, $4, $5, $6)
        RETURNING id
        "#,
    )
    .bind(&descricao)
    .bind(input.valor)
    .bind(&data)
    .bind(&categoria)
    .bind(input.nota.as_deref().map(str::trim).filter(|v| !v.is_empty()))
    .bind(input.referencia_id)
    .fetch_one(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao criar gasto variável: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    let id: i32 = row.get("id");
    record_security_event(
        "VARIABLE_EXPENSE_CREATED",
        Some(&actor),
        format!("gasto_variavel_id={}; descricao={}", id, descricao),
        true,
    )
    .await;
    info!("Gasto variável criado: id={}", id);
    buscar_gasto_variavel(id).await
}

/// Buscar gasto variável por ID (função auxiliar interna).
async fn buscar_gasto_variavel(id: i32) -> Result<GastoVariavelRow, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let query = format!("{} WHERE id = $1", GASTO_VARIAVEL_SELECT);
    let row = sqlx::query_as::<_, GastoVariavelRow>(sqlx::AssertSqlSafe(&*query))
        .bind(id)
        .fetch_one(&pool)
        .await
        .map_err(|e| {
            error!("Gasto variável {} não encontrado: {}", id, e);
            super::operator_errors::mapear_erro_sql(e)
        })?;
    Ok(row)
}

/// Um mês do gráfico de Finanças: faturado (OS entregues + vendas de consumíveis entregues) e
/// total dos gastos variáveis. `faturado` é nulo quando o perfil da sessão não tem empresa ativa
/// (o faturado é da empresa; os variáveis seguem a regra de sempre da tabela).
#[derive(Debug, serde::Serialize, serde::Deserialize, sqlx::FromRow)]
pub struct MesFinancasRow {
    pub ano: i32,
    pub mes: i32,
    pub faturado: Option<f64>,
    #[serde(deserialize_with = "f64_do_json")]
    pub variavel: f64,
}

/// Primeiro dia do mês (DATE) em que cai a `data_saida` (coluna `v.s`, já sem espaços nas
/// pontas) de uma OS, ou NULL quando o texto não é uma data reconhecida. Mesma regra que o
/// frontend usava (`new Date()` no fuso da operação):
/// - só a data (`AAAA-MM-DD`) ou data e hora sem fuso (`AAAA-MM-DD[T ]HH:MM[:SS[.f]]`): o mês
///   como está escrito;
/// - com `Z` ou deslocamento (`+00`, `-03:00`, `+0000`, o `NOW()::TEXT` gravado pelo app):
///   convertido para America/Sao_Paulo, o mesmo fuso das vendas de consumíveis;
/// - qualquer outra coisa (`31/12/2026`, mês 13, 30 de fevereiro, hora 25, fuso fora de ±15h)
///   fica de fora. O CASE aninhado garante que nenhum cast roda sobre texto não validado, então
///   um valor legado estranho nunca derruba a consulta.
macro_rules! sql_mes_da_saida {
    () => {
        r"CASE WHEN v.s ~ '^[1-9][0-9]{3}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])([T ]([01][0-9]|2[0-3]):[0-5][0-9](:[0-5][0-9](\.[0-9]+)?)?)?$'
               OR v.s ~ '^[1-9][0-9]{3}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])[T ]([01][0-9]|2[0-3]):[0-5][0-9](:[0-5][0-9](\.[0-9]+)?)? ?(Z|[+-](0[0-9]|1[0-5])(:?[0-5][0-9])?)$'
          THEN CASE
                 WHEN SUBSTR(v.s, 9, 2)::INT > EXTRACT(DAY FROM make_date(LEFT(v.s, 4)::INT, SUBSTR(v.s, 6, 2)::INT, 1) + INTERVAL '1 month - 1 day')
                   THEN NULL
                 WHEN v.s ~ '^[1-9][0-9]{3}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])([T ]([01][0-9]|2[0-3]):[0-5][0-9](:[0-5][0-9](\.[0-9]+)?)?)?$'
                   THEN make_date(LEFT(v.s, 4)::INT, SUBSTR(v.s, 6, 2)::INT, 1)
                 ELSE date_trunc('month', v.s::TIMESTAMPTZ AT TIME ZONE 'America/Sao_Paulo')::DATE
               END
        END"
    };
}

/// Valor que entra numa soma: não nulo e finito. O frontend antigo descartava NaN/infinito
/// (viravam `null` no JSON); aqui a comparação por texto funciona em qualquer versão do PostgreSQL.
macro_rules! sql_valor_finito {
    ($coluna:literal) => {
        concat!($coluna, " IS NOT NULL AND ", $coluna, "::TEXT NOT IN ('NaN', 'Infinity', '-Infinity')")
    };
}

/// Os 24 meses de Finanças (ano anterior e o escolhido) numa só instrução e numa só ida ao banco:
/// a empresa sai do perfil da sessão ($1) dentro da própria consulta, e as somas já vêm por mês.
/// - Faturado das OS: só `ENTREGUE`, pela `data_saida` (ver `sql_mes_da_saida!`), valor
///   `COALESCE(valor_final, valor_orcamento)`; zero continua zero, nulo não soma. O prefilter
///   por prefixo de ano (de ano-2 a ano+1) não converte nada e deixa a conversão de fuso mover a
///   OS de ano.
/// - Faturado das vendas de consumíveis: só `ENTREGUE` com `entregue_em`, pelo dia da entrega em
///   America/Sao_Paulo (faixa de instantes, usa índice se houver).
/// - Variáveis: todos os lançamentos visíveis da tabela no mês de `data` (mesma regra da lista
///   do mês e do antigo `total_variavel_por_mes`), por faixa de datas.
pub(crate) const SQL_RESUMO_FINANCAS_ANO: &str = concat!(
    r"WITH empresa AS (
    SELECT e.id
      FROM security_profiles p
      JOIN empresas e ON e.id = p.empresa_id AND LOWER(e.status) = 'ativo'
     WHERE p.id = $1 AND p.ativo = true
),
meses AS (
    SELECT m::DATE AS inicio
      FROM generate_series(make_date($2 - 1, 1, 1), make_date($2, 12, 1), INTERVAL '1 month') AS m
),
os AS (
    SELECT ",
    sql_mes_da_saida!(),
    r" AS inicio, v.valor
      FROM (SELECT BTRIM(eq.data_saida) AS s, COALESCE(eq.valor_final, eq.valor_orcamento) AS valor
              FROM equipamentos eq
              JOIN empresa ON eq.empresa_id = empresa.id
             WHERE eq.status = 'ENTREGUE'
               AND eq.data_saida IS NOT NULL
               AND LEFT(BTRIM(eq.data_saida), 4) BETWEEN ($2 - 2)::TEXT AND ($2 + 1)::TEXT) v
     WHERE ",
    sql_valor_finito!("v.valor"),
    r"
),
consumiveis AS (
    SELECT date_trunc('month', o.entregue_em AT TIME ZONE 'America/Sao_Paulo')::DATE AS inicio, o.valor_total AS valor
      FROM orcamentos_insumos o
      JOIN empresa ON o.empresa_id = empresa.id
     WHERE o.status = 'ENTREGUE'
       AND o.entregue_em >= (make_date($2 - 1, 1, 1)::TIMESTAMP AT TIME ZONE 'America/Sao_Paulo')
       AND o.entregue_em < (make_date($2 + 1, 1, 1)::TIMESTAMP AT TIME ZONE 'America/Sao_Paulo')
       AND ",
    sql_valor_finito!("o.valor_total"),
    r"
),
receita AS (
    SELECT r.inicio, SUM(r.valor) AS total
      FROM (SELECT inicio, valor FROM os UNION ALL SELECT inicio, valor FROM consumiveis) r
     GROUP BY r.inicio
),
variaveis AS (
    SELECT date_trunc('month', g.data)::DATE AS inicio, SUM(g.valor) AS total
      FROM gastos_variaveis g
     WHERE g.data >= make_date($2 - 1, 1, 1) AND g.data < make_date($2 + 1, 1, 1)
     GROUP BY 1
)
SELECT EXTRACT(YEAR FROM meses.inicio)::INT4 AS ano,
       EXTRACT(MONTH FROM meses.inicio)::INT4 AS mes,
       CASE WHEN EXISTS (SELECT 1 FROM empresa) THEN COALESCE(receita.total, 0)::FLOAT8 END AS faturado,
       COALESCE(variaveis.total, 0)::FLOAT8 AS variavel
  FROM meses
  LEFT JOIN receita ON receita.inicio = meses.inicio
  LEFT JOIN variaveis ON variaveis.inicio = meses.inicio
 ORDER BY meses.inicio"
);

/// Finanças do ano escolhido e do anterior, mês a mês, numa só chamada. Substitui
/// `listar_receita_os_entregue` + `listar_receita_consumiveis_entregues` + `total_variavel_por_mes`
/// (7 consultas, cada uma esperando uma conexão do pool, e ~6 mil linhas pelo IPC) por uma
/// instrução com 24 linhas. `segundo_plano` = recarga automática: exige a sessão, sem renová-la.
#[tauri::command]
#[instrument(skip_all, fields(ano = ano))]
pub async fn resumo_financas_ano(ano: i32, segundo_plano: Option<bool>) -> Result<Vec<MesFinancasRow>, String> {
    let perfil = super::auth::require_permission_para_leitura(PERMISSION_VIEW_EXPENSES, segundo_plano)?;
    validar_ano_financas(ano)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    sqlx::query_as::<_, MesFinancasRow>(SQL_RESUMO_FINANCAS_ANO)
        .bind(perfil.id)
        .bind(ano)
        .fetch_all(&pool)
        .await
        .map_err(|e| {
            error!("Erro ao montar as finanças do ano: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })
}

/// Filtro e ordem dos gastos fixos listados (`listar_gastos_fixos` e `carregar_financas`).
const SQL_FIXOS_FILTRO: &str = "WHERE ativo = true";
const SQL_FIXOS_ORDEM: &str = "categoria ASC, nome ASC";

/// Filtro dos variáveis de um mês por faixa semiaberta de datas (usa o índice em `data`;
/// DATE_TRUNC na coluna obrigava a ler a tabela toda). `mes` e `ano` são os parâmetros ($n).
fn sql_variaveis_do_mes(mes: &str, ano: &str) -> String {
    format!("WHERE data >= make_date({ano}, {mes}, 1) AND data < (make_date({ano}, {mes}, 1) + INTERVAL '1 month')::DATE")
}
const SQL_VARIAVEIS_ORDEM: &str = "data DESC";

/// Tudo que a tela de Finanças mostra ao abrir (ou ao trocar de ano) numa só instrução: os fixos
/// ativos, os variáveis do mês ($3) e os 24 meses do ano ($2) e do anterior. Cada parte usa
/// exatamente o SQL do comando avulso dela (`listar_gastos_fixos`, `listar_gastos_variaveis`,
/// `resumo_financas_ano`), agregado em JSON; nenhuma regra de empresa muda.
pub(crate) fn sql_carregar_financas() -> String {
    format!(
        r"WITH resumo AS (
{resumo}
)
SELECT
  (SELECT COALESCE(json_agg(f ORDER BY {fixos_ordem}), '[]'::json) FROM ({fixos} {fixos_where}) f) AS fixos,
  (SELECT COALESCE(json_agg(v ORDER BY {variaveis_ordem}), '[]'::json) FROM ({variaveis} {variaveis_where}) v) AS variaveis,
  (SELECT COALESCE(json_agg(r ORDER BY r.ano, r.mes), '[]'::json) FROM resumo r) AS meses",
        resumo = SQL_RESUMO_FINANCAS_ANO,
        fixos = GASTO_FIXO_SELECT,
        fixos_where = SQL_FIXOS_FILTRO,
        fixos_ordem = SQL_FIXOS_ORDEM,
        variaveis = GASTO_VARIAVEL_SELECT,
        variaveis_where = sql_variaveis_do_mes("$3", "$2"),
        variaveis_ordem = SQL_VARIAVEIS_ORDEM,
    )
}

/// Resposta de `carregar_financas`.
#[derive(Debug, serde::Serialize)]
pub struct CargaFinancas {
    pub fixos: Vec<GastoFixoRow>,
    pub variaveis: Vec<GastoVariavelRow>,
    pub meses: Vec<MesFinancasRow>,
}

/// Abertura de Finanças numa só ida ao banco: antes eram 3 comandos (fixos, variáveis do mês e o
/// ano), cada um esperando uma conexão do pool junto com os do menu. Mesma permissão e mesma regra
/// de `segundo_plano` (recarga automática exige a sessão sem renová-la).
#[tauri::command]
#[instrument(skip_all, fields(mes = mes, ano = ano))]
pub async fn carregar_financas(mes: i32, ano: i32, segundo_plano: Option<bool>) -> Result<CargaFinancas, String> {
    let perfil = super::auth::require_permission_para_leitura(PERMISSION_VIEW_EXPENSES, segundo_plano)?;
    validar_ano_financas(ano)?;
    if !(1..=12).contains(&mes) {
        return Err("Período inválido para as finanças.".to_string());
    }
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let sql = sql_carregar_financas();
    let (fixos, variaveis, meses): (
        sqlx::types::Json<Vec<GastoFixoRow>>,
        sqlx::types::Json<Vec<GastoVariavelRow>>,
        sqlx::types::Json<Vec<MesFinancasRow>>,
    ) = sqlx::query_as(sqlx::AssertSqlSafe(&*sql))
        .bind(perfil.id)
        .bind(ano)
        .bind(mes)
        .fetch_one(&pool)
        .await
        .map_err(|e| {
            error!("Erro ao carregar as finanças: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })?;
    debug!("Finanças carregadas: {} fixos, {} variáveis, {} meses", fixos.0.len(), variaveis.0.len(), meses.0.len());
    Ok(CargaFinancas { fixos: fixos.0, variaveis: variaveis.0, meses: meses.0 })
}

/// O ano anterior e o seguinte também precisam ser datas válidas (o prefilter usa ano-2..ano+1).
fn validar_ano_financas(ano: i32) -> Result<(), String> {
    if (1902..=9998).contains(&ano) {
        Ok(())
    } else {
        Err("Período inválido para as finanças.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `data_saida` → mês (AAAA-MM) no fuso da operação, ou None quando fica de fora.
    /// Mesmos casos que o `new Date()` do frontend antigo resolvia no Brasil (-03).
    const CASOS_MES_DA_SAIDA: &[(&str, Option<&str>)] = &[
        // Só a data: o mês como está escrito (espaços nas pontas não importam).
        ("2026-11-05", Some("2026-11")),
        (" 2026-11-05 ", Some("2026-11")),
        ("2024-02-29", Some("2024-02")),
        // Data e hora sem fuso: como está escrito, mesmo perto da virada do mês.
        ("2026-11-30T23:30:00", Some("2026-11")),
        ("2026-11-30 23:30:00.123456", Some("2026-11")),
        ("2026-11-30T23:30", Some("2026-11")),
        // Com Z ou deslocamento: convertido para o horário de Brasília.
        ("2026-12-01T02:00:00Z", Some("2026-11")),
        ("2026-12-01T02:00Z", Some("2026-11")),
        ("2026-12-01T02:00:00.123Z", Some("2026-11")),
        ("2026-12-01 02:00:00.123456+00", Some("2026-11")),
        ("2026-12-01T02:00:00+0000", Some("2026-11")),
        ("2026-12-01T02:00:00+00:00", Some("2026-11")),
        ("2026-12-01 02:00:00 +00", Some("2026-11")),
        ("2026-11-28 10:00:00.123456-03", Some("2026-11")),
        ("2026-12-01T00:30:00-03:00", Some("2026-12")),
        ("2026-11-30T23:30:00-05:00", Some("2026-12")),
        ("2027-01-01T01:00:00Z", Some("2026-12")),
        ("2026-11-05T03:00:00Z", Some("2026-11")),
        // O que não é data reconhecida fica de fora e não derruba a consulta.
        ("", None),
        ("nao-e-data", None),
        ("31/12/2026", None),
        ("2026-13-01", None),
        ("2026-00-10", None),
        ("2023-02-29", None),
        ("2026-04-31", None),
        ("2026-11-05T25:00:00", None),
        ("2026-11-05T10:60:00", None),
        ("2026-11-05Tfoo", None),
        ("2026-11-05T10:00:00+16:00", None),
        ("0000-01-01", None),
        ("2026-11", None),
        ("2026", None),
        ("20261105", None),
    ];

    #[test]
    fn ano_das_financas_precisa_ter_vizinhos_validos() {
        assert!(validar_ano_financas(2026).is_ok());
        assert!(validar_ano_financas(1902).is_ok());
        assert!(validar_ano_financas(1901).is_err());
        assert!(validar_ano_financas(9999).is_err());
        assert!(validar_ano_financas(0).is_err());
    }

    #[test]
    fn resumo_do_ano_mantem_as_regras_do_faturado() {
        let sql = SQL_RESUMO_FINANCAS_ANO;
        // Empresa do perfil da sessão, resolvida na própria consulta.
        assert!(sql.contains("WHERE p.id = $1 AND p.ativo = true"), "{sql}");
        assert!(sql.contains("LOWER(e.status) = 'ativo'"), "{sql}");
        assert!(sql.contains("JOIN empresa ON eq.empresa_id = empresa.id"), "{sql}");
        assert!(sql.contains("JOIN empresa ON o.empresa_id = empresa.id"), "{sql}");
        // OS: só entregues, pela saída, valor final antes do orçamento, sem custo de verificação.
        assert!(sql.contains("eq.status = 'ENTREGUE'"), "{sql}");
        assert!(sql.contains("COALESCE(eq.valor_final, eq.valor_orcamento)"), "{sql}");
        assert!(!sql.contains("data_aprovacao"), "aprovada não entra no faturado: {sql}");
        assert!(!sql.contains("verificacoes"), "sem fallback para o custo de verificação: {sql}");
        // Consumíveis: só entregues, pelo dia da entrega em Brasília.
        assert!(sql.contains("o.status = 'ENTREGUE'"), "{sql}");
        assert!(sql.contains("o.entregue_em AT TIME ZONE 'America/Sao_Paulo'"), "{sql}");
        assert!(!sql.contains("decidido_em"), "aprovação não é entrega: {sql}");
        assert!(!sql.contains("CANCELADO"), "cancelada nunca entra: {sql}");
        // Variáveis por faixa de datas (índice), sem DATE_TRUNC na coluna do filtro.
        assert!(sql.contains("g.data >= make_date($2 - 1, 1, 1) AND g.data < make_date($2 + 1, 1, 1)"), "{sql}");
        // Nulo e não finito não somam; zero soma zero.
        assert!(sql.contains("v.valor IS NOT NULL AND v.valor::TEXT NOT IN ('NaN', 'Infinity', '-Infinity')"), "{sql}");
        // Sempre os 24 meses, faturado nulo só sem empresa.
        assert!(sql.contains("generate_series(make_date($2 - 1, 1, 1), make_date($2, 12, 1), INTERVAL '1 month')"), "{sql}");
        assert!(sql.contains("CASE WHEN EXISTS (SELECT 1 FROM empresa) THEN COALESCE(receita.total, 0)::FLOAT8 END"), "{sql}");
    }

    #[test]
    fn casos_do_mes_da_saida_cobrem_os_formatos_gravados() {
        // O formato do NOW()::TEXT da sessão UTC e as variações aceitas pelo frontend antigo.
        for formato in ["2026-12-01 02:00:00.123456+00", "2026-12-01T02:00:00Z", "2026-11-05", "2026-11-30T23:30:00"] {
            assert!(CASOS_MES_DA_SAIDA.iter().any(|(texto, _)| *texto == formato), "{formato}");
        }
        assert!(sql_mes_da_saida!().contains("AT TIME ZONE 'America/Sao_Paulo'"));
    }

    /// Pool somente leitura no PostgreSQL de `AUTOOS_FINANCAS_TEST_DATABASE_URL` (só localhost).
    async fn pool_de_teste() -> Option<sqlx::PgPool> {
        let url = std::env::var("AUTOOS_FINANCAS_TEST_DATABASE_URL").ok()?;
        let parsed = url::Url::parse(&url).expect("URL do banco de teste");
        let host = parsed.host_str().unwrap_or("");
        assert!(
            host.is_empty() || host == "localhost" || host == "127.0.0.1" || host == "::1",
            "o teste só conecta em localhost"
        );
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .after_connect(|conn, _| {
                Box::pin(async move {
                    // Mesmo fuso de sessão do app; o resultado não pode depender dele.
                    sqlx::query("SET TIME ZONE 'UTC'").execute(&mut *conn).await?;
                    sqlx::query("SET default_transaction_read_only = on").execute(&mut *conn).await?;
                    Ok(())
                })
            })
            .connect(&url)
            .await
            .expect("PostgreSQL local para os testes de Finanças");
        Some(pool)
    }

    /// Só roda com `AUTOOS_FINANCAS_TEST_DATABASE_URL` apontando para um PostgreSQL em localhost.
    /// A consulta não lê nem grava tabela (só avalia a expressão sobre os textos dos casos) e
    /// roda em transação somente leitura.
    #[tokio::test]
    async fn mes_da_saida_no_postgres() {
        // Sem a variável não há banco para conferir os casos; roda no PostgreSQL local de QA/CI.
        let Some(pool) = pool_de_teste().await else {
            return;
        };
        let textos: Vec<String> = CASOS_MES_DA_SAIDA.iter().map(|(t, _)| t.to_string()).collect();
        let sql = concat!(
            "SELECT to_char(",
            sql_mes_da_saida!(),
            ", 'YYYY-MM') FROM unnest($1::TEXT[]) WITH ORDINALITY AS c(texto, n) CROSS JOIN LATERAL (SELECT BTRIM(c.texto) AS s) v ORDER BY c.n"
        );
        let meses: Vec<Option<String>> = sqlx::query_scalar(sql).bind(&textos).fetch_all(&pool).await.expect("consulta do mês");
        for ((texto, esperado), obtido) in CASOS_MES_DA_SAIDA.iter().zip(meses) {
            assert_eq!(obtido.as_deref(), *esperado, "data_saida {texto:?}");
        }
    }

    #[test]
    fn carga_das_financas_reusa_o_sql_de_cada_parte() {
        let sql = sql_carregar_financas();
        assert!(sql.contains(SQL_RESUMO_FINANCAS_ANO), "{sql}");
        assert!(sql.contains(&format!("FROM ({} WHERE ativo = true) f", GASTO_FIXO_SELECT)), "{sql}");
        assert!(sql.contains("json_agg(f ORDER BY categoria ASC, nome ASC)"), "{sql}");
        assert!(sql.contains("make_date($2, $3, 1)"), "variáveis do mês $3 do ano $2: {sql}");
        assert!(sql.contains("json_agg(v ORDER BY data DESC)"), "{sql}");
        assert!(sql.contains("json_agg(r ORDER BY r.ano, r.mes)"), "{sql}");
    }

    #[test]
    fn valores_do_json_do_postgres_viram_f64() {
        let fixo: GastoFixoRow = serde_json::from_str(
            r#"{"id":1,"nome":"a","valor":"NaN","vencimento_dia":null,"categoria":"Outros","ativo":true,"criado_em":null,"atualizado_em":null}"#,
        )
        .expect("fixo");
        assert!(fixo.valor.is_nan());
        // Igual à leitura linha a linha: não finito vai ao frontend como null.
        assert_eq!(serde_json::to_value(&fixo).unwrap()["valor"], serde_json::Value::Null);
        let mes: MesFinancasRow = serde_json::from_str(r#"{"ano":2026,"mes":1,"faturado":null,"variavel":12.5}"#).expect("mês");
        assert_eq!((mes.faturado, mes.variavel), (None, 12.5));
        let mes: MesFinancasRow = serde_json::from_str(r#"{"ano":2026,"mes":1,"faturado":0.30000000000000004,"variavel":"Infinity"}"#).expect("mês");
        assert_eq!(mes.faturado, Some(0.1 + 0.2));
        assert!(mes.variavel.is_infinite());
    }

    fn json<T: serde::Serialize>(valor: &T) -> serde_json::Value {
        serde_json::to_value(valor).expect("json")
    }

    /// A carga única devolve exatamente o que os três comandos avulsos devolvem (somente leitura).
    #[tokio::test]
    async fn carga_unica_igual_aos_comandos_avulsos_no_postgres() {
        let Some(pool) = pool_de_teste().await else {
            return;
        };
        // Um perfil com empresa ativa, se houver, e um inexistente (faturado nulo).
        let perfil: Option<i32> = sqlx::query_scalar(
            "SELECT p.id FROM security_profiles p JOIN empresas e ON e.id = p.empresa_id AND LOWER(e.status) = 'ativo' WHERE p.ativo = true ORDER BY p.id LIMIT 1",
        )
        .fetch_optional(&pool)
        .await
        .expect("perfil");
        let carga = sql_carregar_financas();
        let fixos_sql = format!("{} {} ORDER BY {}", GASTO_FIXO_SELECT, SQL_FIXOS_FILTRO, SQL_FIXOS_ORDEM);
        let variaveis_sql = format!("{} {} ORDER BY {}, id", GASTO_VARIAVEL_SELECT, sql_variaveis_do_mes("$1", "$2"), SQL_VARIAVEIS_ORDEM);
        for perfil_id in [perfil.unwrap_or(-1), -1] {
            for (mes, ano) in [(12, 2026), (1, 2026), (6, 2025)] {
                let (fixos, variaveis, meses): (
                    sqlx::types::Json<Vec<GastoFixoRow>>,
                    sqlx::types::Json<Vec<GastoVariavelRow>>,
                    sqlx::types::Json<Vec<MesFinancasRow>>,
                ) = sqlx::query_as(sqlx::AssertSqlSafe(&*carga))
                    .bind(perfil_id)
                    .bind(ano)
                    .bind(mes)
                    .fetch_one(&pool)
                    .await
                    .expect("carga única");
                let fixos_avulsos: Vec<GastoFixoRow> = sqlx::query_as(sqlx::AssertSqlSafe(&*fixos_sql)).fetch_all(&pool).await.expect("fixos");
                let mut variaveis_avulsos: Vec<GastoVariavelRow> = sqlx::query_as(sqlx::AssertSqlSafe(&*variaveis_sql))
                    .bind(mes)
                    .bind(ano)
                    .fetch_all(&pool)
                    .await
                    .expect("variáveis");
                let meses_avulsos: Vec<MesFinancasRow> = sqlx::query_as(SQL_RESUMO_FINANCAS_ANO)
                    .bind(perfil_id)
                    .bind(ano)
                    .fetch_all(&pool)
                    .await
                    .expect("ano");
                assert_eq!(json(&fixos.0), json(&fixos_avulsos), "fixos {mes}/{ano}");
                // Mesma data pode vir em qualquer ordem nos dois lados: compara ordenado por id dentro da data.
                let mut variaveis_unica = variaveis.0;
                variaveis_unica.sort_by(|a, b| b.data.cmp(&a.data).then(a.id.cmp(&b.id)));
                variaveis_avulsos.sort_by(|a, b| b.data.cmp(&a.data).then(a.id.cmp(&b.id)));
                assert_eq!(json(&variaveis_unica), json(&variaveis_avulsos), "variáveis {mes}/{ano}");
                assert_eq!(json(&meses.0), json(&meses_avulsos), "meses {mes}/{ano} perfil {perfil_id}");
                assert_eq!(meses.0.len(), 24);
            }
        }
    }
}
