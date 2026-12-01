//! ╔══════════════════════════════════════════════════════════════╗
//! ║  commands/gastos.rs — CRUD de Gastos (Fixos + Variáveis)     ║
//! ╠══════════════════════════════════════════════════════════════╣
//! ║  - listar_gastos_fixos: Lista todos os gastos fixos ativos     ║
//! ║  - criar_gasto_fixo: INSERT novo gasto fixo                  ║
//! ║  - atualizar_gasto_fixo: UPDATE por ID                       ║
//! ║  - listar_gastos_variaveis: Lista gastos variáveis do mês    ║
//! ║  - criar_gasto_variavel: INSERT novo gasto variável          ║
//! ║  - resumo_mensal: Resumo agregado fixo + variável + categ.   ║
//! ╚══════════════════════════════════════════════════════════════╝

use crate::commands::auth::{record_security_event, require_permission, PERMISSION_VIEW_EXPENSES};
use crate::commands::types::{
    CategoriaValor, GastoFixoInput, GastoFixoRow, GastoResumoMensal, GastoVariavelInput,
    GastoVariavelRow, GASTO_FIXO_SELECT, GASTO_VARIAVEL_SELECT,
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

    let query = format!(
        "{} WHERE ativo = true ORDER BY categoria ASC, nome ASC",
        GASTO_FIXO_SELECT,
    );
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
        // Faixa semiaberta: usa o índice em `data` (DATE_TRUNC na coluna obrigava a ler a tabela toda).
        "{} WHERE data >= make_date($2, $1, 1) AND data < (make_date($2, $1, 1) + INTERVAL '1 month')::DATE ORDER BY data DESC",
        GASTO_VARIAVEL_SELECT,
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

/// Total de gastos variáveis de um mês (Finanças, gráfico do ano).
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct TotalVariavelMes {
    pub ano: i32,
    pub mes: i32,
    pub total_variavel: f64,
}

/// Total de gastos variáveis por mês entre `ano_inicio` e `ano_fim` (inclusive), numa só leitura.
/// Substitui 24 chamadas de `resumo_mensal` do gráfico de Finanças; o critério de mês é o mesmo
/// (`data` do lançamento), mas por faixa de datas, que usa o índice em `data`. Meses sem
/// lançamento não vêm na lista (o total é zero).
#[tauri::command]
#[instrument(skip_all, fields(ano_inicio = ano_inicio, ano_fim = ano_fim))]
pub async fn total_variavel_por_mes(
    ano_inicio: i32,
    ano_fim: i32,
    segundo_plano: Option<bool>,
) -> Result<Vec<TotalVariavelMes>, String> {
    super::auth::require_permission_para_leitura(PERMISSION_VIEW_EXPENSES, segundo_plano)?;
    if !(1900..=9998).contains(&ano_inicio) || !(1900..=9998).contains(&ano_fim) || ano_inicio > ano_fim {
        return Err("Período inválido para os gastos.".to_string());
    }
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    sqlx::query_as::<_, TotalVariavelMes>(
        r#"
        SELECT EXTRACT(YEAR FROM data)::INT4 AS ano,
               EXTRACT(MONTH FROM data)::INT4 AS mes,
               SUM(valor)::FLOAT8 AS total_variavel
          FROM gastos_variaveis
         WHERE data >= make_date($1, 1, 1) AND data < make_date($2 + 1, 1, 1)
         GROUP BY 1, 2
         ORDER BY 1, 2
        "#,
    )
    .bind(ano_inicio)
    .bind(ano_fim)
    .fetch_all(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao somar variáveis por mês: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })
}

/// Resumo mensal de gastos (fixos + variáveis + por categoria).
#[tauri::command]
#[instrument(skip_all, fields(mes = mes, ano = ano))]
pub async fn resumo_mensal(
    mes: i32,
    ano: i32,
    segundo_plano: Option<bool>,
) -> Result<GastoResumoMensal, String> {
    super::auth::require_permission_para_leitura(PERMISSION_VIEW_EXPENSES, segundo_plano)?;
    debug!("Calculando resumo mensal para {}/{}", mes, ano);
    let pool = get_pool().await.map_err(|e| {
        error!("Erro ao obter pool: {}", e);
        e.to_string()
    })?;

    let total_fixo: f64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(valor), 0.0)::FLOAT8 FROM gastos_fixos WHERE ativo = true",
    )
    .fetch_one(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao calcular total fixo: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    let total_variavel: f64 = sqlx::query_scalar(
        r#"
        SELECT COALESCE(SUM(valor), 0.0)::FLOAT8
        FROM gastos_variaveis
        WHERE DATE_TRUNC('month', data) = DATE_TRUNC('month', make_date($2, $1, 1))
        "#,
    )
    .bind(mes)
    .bind(ano)
    .fetch_one(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao calcular total variável: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    let por_categoria: Vec<CategoriaValor> = sqlx::query_as::<_, CategoriaValor>(
        r#"
        SELECT categoria, SUM(valor)::FLOAT8 as valor
        FROM (
            SELECT categoria, valor FROM gastos_fixos WHERE ativo = true
            UNION ALL
            SELECT categoria, valor FROM gastos_variaveis
            WHERE DATE_TRUNC('month', data) = DATE_TRUNC('month', make_date($2, $1, 1))
        ) combined
        GROUP BY categoria
        ORDER BY categoria ASC
        "#,
    )
    .bind(mes)
    .bind(ano)
    .fetch_all(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao calcular por categoria: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    let total_geral = total_fixo + total_variavel;

    info!(
        "Resumo mensal {}/{}: fixo={:.2}, variavel={:.2}, geral={:.2}, categorias={}",
        mes,
        ano,
        total_fixo,
        total_variavel,
        total_geral,
        por_categoria.len()
    );

    Ok(GastoResumoMensal {
        total_fixo,
        total_variavel,
        total_geral,
        por_categoria,
    })
}
