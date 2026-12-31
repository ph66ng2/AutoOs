//! ╔══════════════════════════════════════════════════════════════╗
//! ║  commands/clientes.rs — CRUD de Clientes (PF/PJ)             ║
//! ╠══════════════════════════════════════════════════════════════╣
//! ║  - listar_clientes: Lista com paginação                      ║
//! ║  - buscar_cliente: Busca por ID                              ║
//! ║  - criar_cliente: INSERT novo cliente                        ║
//! ║  - atualizar_cliente: UPDATE por ID                          ║
//! ║  - deletar_cliente: DELETE por ID                            ║
//! ╚══════════════════════════════════════════════════════════════╝

use crate::commands::types::{
    ClienteInput, ClienteRow, ContagemClientes, ContatoInicialInput, PaginatedResult, ResumoCliente,
    CLIENTE_COLUNAS, CLIENTE_SELECT,
};
use crate::commands::auth::{
    record_security_event, require_active_session_company_id, require_permission,
    PERMISSION_DELETE_RECORDS,
};
use crate::db::get_pool;
use super::documento::{
    cnpj_valido, documento_normalizado, push_ou_documento, tem_formato_cnpj, tem_formato_cpf, tem_letras,
};
use sqlx::{PgPool, Postgres, QueryBuilder, Row};
use tracing::{debug, error, info, instrument};

use super::equipamentos::PAGE_SIZE;

fn optional_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
}

fn digits_only(value: Option<&str>) -> String {
    value
        .unwrap_or_default()
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect()
}

const MSG_CONTATO_OBRIGATORIO: &str =
    "Informe um contato com nome e celular com DDD e o 9 (11 dígitos) para receber orçamentos.";

pub(crate) const MSG_PJ_CONTATO: &str =
    "Cliente PJ precisa manter um contato com celular (DDD e o 9) para receber orçamentos.";

/// DDI 55 + DDD + número vira o nacional. Celular válido: 11 dígitos, DDD 11–99 e o 9 após o DDD.
pub(crate) fn celular_nacional(valor: &str) -> Option<String> {
    let mut digitos = digits_only(Some(valor));
    if (digitos.len() == 12 || digitos.len() == 13) && digitos.starts_with("55") {
        digitos = digitos[2..].to_string();
    }
    if digitos.len() == 11
        && digitos[..2].parse::<u8>().is_ok_and(|ddd| (11..=99).contains(&ddd))
        && digitos.as_bytes()[2] == b'9'
    {
        Some(digitos)
    } else {
        None
    }
}

/// Celular brasileiro: 11 dígitos, DDD entre 11 e 99 e o 9 logo após o DDD. Aceita prefixo +55.
fn celular_valido(valor: &str) -> bool {
    celular_nacional(valor).is_some()
}

pub(crate) fn pj_tem_contato_celular(telefones: &[String]) -> bool {
    telefones.iter().any(|telefone| celular_nacional(telefone).is_some())
}

/// Valida o contato inicial de cliente novo. Devolve (nome, telefone só com dígitos, e-mail).
fn validar_contato_inicial(
    contato: Option<&ContatoInicialInput>,
) -> Result<(String, String, Option<String>), String> {
    let contato = contato.ok_or_else(|| MSG_CONTATO_OBRIGATORIO.to_string())?;
    let nome = contato.nome.trim();
    let Some(telefone) = celular_nacional(&contato.telefone) else {
        return Err(MSG_CONTATO_OBRIGATORIO.to_string());
    };
    if nome.is_empty() {
        return Err(MSG_CONTATO_OBRIGATORIO.to_string());
    }
    Ok((
        nome.to_string(),
        telefone,
        optional_text(contato.email.as_deref()),
    ))
}

async fn telefones_contatos_ativos(
    executor: impl sqlx::Executor<'_, Database = sqlx::Postgres>,
    empresa_id: i32,
    cliente_id: i32,
) -> Result<Vec<String>, String> {
    sqlx::query_scalar(
        "SELECT COALESCE(telefone, '') FROM cliente_contatos
         WHERE cliente_id = $1 AND empresa_id = $2 AND ativo = true",
    )
    .bind(cliente_id)
    .bind(empresa_id)
    .fetch_all(executor)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)
}

fn normalize_tipo_pessoa(tipo_pessoa: Option<&str>, documento: Option<&str>, cpf_cnpj: Option<&str>) -> Result<String, String> {
    if let Some(tipo) = tipo_pessoa.map(str::trim).filter(|value| !value.is_empty()) {
        let normalized = tipo.to_uppercase();
        if normalized == "PF" || normalized == "PJ" {
            return Ok(normalized);
        }

        return Err("Tipo de pessoa deve ser PF ou PJ".to_string());
    }

    let documento = documento_normalizado(documento.or(cpf_cnpj).unwrap_or_default());
    Ok(if tem_formato_cnpj(&documento) { "PJ" } else { "PF" }.to_string())
}

fn validate_cliente_identity(
    tipo_pessoa: &str,
    nome: Option<&str>,
    razao_social: Option<&str>,
    documento: Option<&str>,
    cpf_cnpj: Option<&str>,
) -> Result<(String, String), String> {
    let mut normalizado = documento_normalizado(documento.unwrap_or_default());
    if normalizado.is_empty() {
        normalizado = documento_normalizado(cpf_cnpj.unwrap_or_default());
    }
    if !tem_formato_cpf(&normalizado) && !tem_formato_cnpj(&normalizado) {
        return Err("CPF ou CNPJ válido é obrigatório".to_string());
    }
    // CNPJ com letras é formato novo, sem cadastro antigo a preservar: os DVs são conferidos aqui
    // também. O numérico segue como sempre (DVs conferidos na tela), para não travar a edição de
    // cadastros antigos.
    if tem_letras(&normalizado) && !cnpj_valido(&normalizado) {
        return Err("CNPJ inválido: confira os dígitos verificadores.".to_string());
    }

    if tipo_pessoa == "PF" {
        let nome = optional_text(nome).ok_or_else(|| "Nome completo é obrigatório para Pessoa Física".to_string())?;
        if !tem_formato_cpf(&normalizado) {
            return Err("Pessoa Física deve informar um CPF válido".to_string());
        }

        return Ok((nome, normalizado));
    }

    let razao_social = optional_text(razao_social).ok_or_else(|| "Razão Social é obrigatória para Pessoa Jurídica".to_string())?;
    if !tem_formato_cnpj(&normalizado) {
        return Err("Pessoa Jurídica deve informar um CNPJ válido".to_string());
    }

    Ok((razao_social, normalizado))
}

fn required_concurrency_token(token: Option<&str>, entity_label: &str) -> Result<String, String> {
    token
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
        .ok_or_else(|| format!("Token de concorrência de {} é obrigatório para atualizar o cadastro.", entity_label))
}

fn concurrency_conflict_message(entity_label: &str) -> String {
    format!(
        "Conflito de concorrência: {} foi alterado por outro técnico. Recarregue os dados antes de salvar novamente.",
        entity_label
    )
}

async fn duplicate_client_document_message(
    error: &sqlx::Error,
    pool: &PgPool,
    empresa_id: i32,
    documento: &str,
    current_id: Option<i32>,
) -> Option<String> {
    let database_error = error.as_database_error()?;
    if database_error.code().as_deref() != Some("23505") {
        return None;
    }

    if !matches!(
        database_error.constraint()?,
        "ux_clientes_documento_ativo"
            | "ux_clientes_cpf_cnpj_ativo"
            | "clientes_documento_key"
            | "clientes_cpf_cnpj_key"
    ) {
        return None;
    }

    let owner = sqlx::query_scalar::<_, bool>(
        "SELECT COALESCE(ativo, false) FROM clientes
         WHERE empresa_id = $1 AND (documento = $2 OR cpf_cnpj = $2)
           AND ($3::INTEGER IS NULL OR id <> $3)
         ORDER BY ativo DESC NULLS LAST LIMIT 1",
    )
    .bind(empresa_id)
    .bind(documento)
    .bind(current_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();

    Some(match owner {
        Some(true) => "Este CPF/CNPJ já está cadastrado em um cliente ativo. Pesquise pelo documento para localizar o registro.",
        Some(false) => "Este CPF/CNPJ já está cadastrado em um cliente inativo. Peça a um administrador para localizar ou reativar o cadastro.",
        None => "Este CPF/CNPJ já está cadastrado, mas o registro não está disponível nesta empresa. Peça a um administrador para verificar o cadastro.",
    }.to_string())
}

fn telefone_search_digits(busca: &str) -> Option<String> {
    let is_telefone_search = busca.chars().all(|character| {
        character.is_ascii_digit() || character.is_ascii_whitespace() || matches!(character, '(' | ')' | '+' | '-' | '.')
    });
    let digits = digits_only(Some(busca));
    (is_telefone_search && digits.len() >= 4).then_some(digits)
}

fn busca_util(busca: Option<&str>) -> Option<&str> {
    busca.map(str::trim).filter(|value| !value.is_empty())
}

/// Grupo `( … )` com os campos do próprio cliente que a busca alcança.
fn push_busca_no_cliente(query: &mut QueryBuilder<Postgres>, busca: &str) {
    let pattern = format!("%{}%", busca);
    query.push("(");
    for (index, column) in [
        "COALESCE(nome, '')",
        "COALESCE(razao_social, '')",
        "COALESCE(nome_fantasia, '')",
        "COALESCE(documento, '')",
        "COALESCE(cpf_cnpj, '')",
        "COALESCE(telefone, '')",
        "COALESCE(email, '')",
    ]
    .iter()
    .enumerate()
    {
        if index > 0 {
            query.push(" OR ");
        }
        query.push(*column).push(" ILIKE ").push_bind(pattern.clone());
    }

    push_ou_documento(query, busca, &["documento", "cpf_cnpj"]);

    query.push(")");
}

/// Grupo `( … )` com os campos de um contato (`ct`) que a busca alcança.
/// Também usado pela busca de equipamentos.
pub(crate) fn push_busca_no_contato(query: &mut QueryBuilder<Postgres>, busca: &str) {
    let pattern = format!("%{}%", busca);
    query
        .push("(ct.nome ILIKE ")
        .push_bind(pattern.clone())
        .push(" OR COALESCE(ct.email, '') ILIKE ")
        .push_bind(pattern);

    if let Some(telefone_digits) = telefone_search_digits(busca) {
        query
            .push(" OR REGEXP_REPLACE(COALESCE(ct.telefone, ''), '[^0-9]', '', 'g') LIKE ")
            .push_bind(format!("%{}%", telefone_digits));
    }

    query.push(")");
}

/// A OS `e` é do cliente `c` (alias da tabela `clientes` na consulta externa), sempre na mesma
/// empresa: pelo `cliente_id` ou, nas OS antigas sem `cliente_id`, pelo `cliente_nome` gravado igual
/// (sem diferenciar maiúsculas nem espaços nas pontas) ao nome de exibição ou ao `nome` do cliente.
/// O histórico usa este critério na própria leitura e o painel usa os mesmos nomes
/// em `listar_equipamentos_cliente`, para os totais baterem com as OS exibidas.
fn os_do_cliente(c: &str) -> String {
    format!(
        "e.empresa_id = {c}.empresa_id AND (e.cliente_id = {c}.id OR (e.cliente_id IS NULL
           AND BTRIM(COALESCE(e.cliente_nome, '')) <> ''
           AND LOWER(BTRIM(e.cliente_nome)) IN (
             LOWER(BTRIM(COALESCE({c}.nome, ''))),
             LOWER(BTRIM(CASE WHEN {c}.tipo_pessoa = 'PJ'
               THEN COALESCE(NULLIF({c}.nome_fantasia, ''), NULLIF({c}.razao_social, ''), {c}.nome, '')
               ELSE '' END)))))"
    )
}

/// OS do cliente ainda em atendimento (não entregue nem abandonada). `clientes` é a tabela externa.
fn existe_os_aberta() -> String {
    format!(
        " EXISTS (SELECT 1 FROM equipamentos e WHERE {} AND e.status NOT IN ('ENTREGUE', 'ABANDONADO'))",
        os_do_cliente("clientes")
    )
}

/// Algum contato ativo entra no portal (tem acesso e senha definida).
const EXISTE_PORTAL_ATIVO: &str = " EXISTS (SELECT 1 FROM cliente_contatos ct
   WHERE ct.cliente_id = clientes.id AND ct.empresa_id = clientes.empresa_id AND ct.ativo = true
     AND ct.portal_acesso <> 'NENHUM' AND ct.portal_senha_hash IS NOT NULL)";

fn add_client_filters(query: &mut QueryBuilder<Postgres>, empresa_id: i32, busca: Option<&str>) {
    add_client_filters_com(query, empresa_id, busca, None);
}

/// Filtros da lista: busca e, opcionalmente, um recorte (EMPRESAS, PESSOAS, COM_OS_ABERTA, PORTAL_ATIVO).
fn add_client_filters_com(query: &mut QueryBuilder<Postgres>, empresa_id: i32, busca: Option<&str>, filtro: Option<&str>) {
    query.push(" WHERE ativo = true AND empresa_id = ").push_bind(empresa_id);
    match filtro.map(str::trim) {
        Some("EMPRESAS") => {
            query.push(" AND tipo_pessoa = 'PJ'");
        }
        Some("PESSOAS") => {
            query.push(" AND tipo_pessoa = 'PF'");
        }
        Some("COM_OS_ABERTA") => {
            query.push(" AND").push(existe_os_aberta());
        }
        Some("PORTAL_ATIVO") => {
            query.push(" AND").push(EXISTE_PORTAL_ATIVO);
        }
        _ => {}
    }

    if let Some(busca) = busca_util(busca) {
        query.push(" AND (");
        push_busca_no_cliente(query, busca);
        query.push(
            " OR EXISTS (SELECT 1 FROM cliente_contatos ct
               WHERE ct.cliente_id = clientes.id AND ct.empresa_id = clientes.empresa_id
                 AND ct.ativo = true AND ",
        );
        push_busca_no_contato(query, busca);
        query.push("))");
    }
}

/// `SELECT <colunas>, contato_encontrado FROM clientes`. Com busca, informa o contato que
/// fez o cliente aparecer (só quando o próprio cliente não bate com a busca).
fn push_client_select(query: &mut QueryBuilder<Postgres>, busca: Option<&str>) {
    query.push("SELECT ").push(CLIENTE_COLUNAS).push(", ");
    match busca_util(busca) {
        Some(busca) => {
            query.push("CASE WHEN ");
            push_busca_no_cliente(query, busca);
            query.push(
                " THEN NULL ELSE (SELECT ct.nome FROM cliente_contatos ct
                   WHERE ct.cliente_id = clientes.id AND ct.empresa_id = clientes.empresa_id
                     AND ct.ativo = true AND ",
            );
            push_busca_no_contato(query, busca);
            query.push(" ORDER BY ct.nome LIMIT 1) END AS contato_encontrado");
        }
        None => {
            query.push("NULL::TEXT AS contato_encontrado");
        }
    }
    query.push(" FROM clientes");
}

/// Contato principal, OS abertas e último atendimento dos clientes da página, numa consulta só
/// pelos ids (a listagem em si continua sem ler contatos nem equipamentos).
async fn preencher_resumo_da_pagina(pool: &PgPool, empresa_id: i32, items: &mut [ClienteRow]) -> Result<(), String> {
    if items.is_empty() {
        return Ok(());
    }
    let ids: Vec<i32> = items.iter().map(|row| row.id).collect();
    let consulta = format!(
        "SELECT c.id,
                COALESCE(
                  (SELECT ct.nome FROM equipamentos e
                     JOIN cliente_contatos ct ON ct.id = e.responsavel_contato_id AND ct.empresa_id = c.empresa_id
                    WHERE e.cliente_id = c.id AND e.empresa_id IS NOT DISTINCT FROM c.empresa_id
                    ORDER BY e.data_entrada DESC, e.id DESC LIMIT 1),
                  (SELECT ct.nome FROM cliente_contatos ct
                    WHERE ct.cliente_id = c.id AND ct.empresa_id = c.empresa_id AND ct.ativo = true
                    ORDER BY ct.id LIMIT 1)
                ) AS contato_principal,
                (SELECT COUNT(*) FROM equipamentos e
                  WHERE {os} AND e.status NOT IN ('ENTREGUE', 'ABANDONADO')) AS os_abertas,
                (SELECT MAX(e.data_entrada) FROM equipamentos e WHERE {os}) AS ultimo_atendimento
           FROM clientes c
          WHERE c.empresa_id = $1 AND c.id = ANY($2)",
        os = os_do_cliente("c")
    );
    let linhas = sqlx::query(sqlx::AssertSqlSafe(&*consulta))
        .bind(empresa_id)
        .bind(&ids)
        .fetch_all(pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    for linha in linhas {
        let id: i32 = linha.try_get("id").map_err(|e| e.to_string())?;
        if let Some(item) = items.iter_mut().find(|row| row.id == id) {
            item.contato_principal = linha.try_get("contato_principal").map_err(|e| e.to_string())?;
            item.os_abertas = linha.try_get("os_abertas").map_err(|e| e.to_string())?;
            item.ultimo_atendimento = linha.try_get("ultimo_atendimento").map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

async fn query_client_page(
    pool: &PgPool,
    empresa_id: i32,
    page: Option<i32>,
    busca: Option<&str>,
    filtro: Option<&str>,
    page_size: i32,
) -> Result<PaginatedResult<ClienteRow>, String> {
    let mut count_query = QueryBuilder::<Postgres>::new("SELECT COUNT(*) FROM clientes");
    add_client_filters_com(&mut count_query, empresa_id, busca, filtro);
    let total = count_query
        .build_query_scalar::<i64>()
        .fetch_one(pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;

    let safe_page = page.unwrap_or(0).max(0) as i64;
    let page_limit = i64::from(page_size);
    let mut items_query = QueryBuilder::<Postgres>::new("");
    push_client_select(&mut items_query, busca);
    add_client_filters_com(&mut items_query, empresa_id, busca, filtro);
    items_query
        .push(" ORDER BY id DESC LIMIT ")
        .push_bind(page_limit)
        .push(" OFFSET ")
        .push_bind(safe_page * page_limit);

    let mut items = items_query
        .build_query_as::<ClienteRow>()
        .fetch_all(pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    preencher_resumo_da_pagina(pool, empresa_id, &mut items).await?;

    Ok(PaginatedResult {
        items,
        total,
        below_minimum: None,
    })
}

/// Listar clientes com paginação.
#[tauri::command]
#[instrument(skip_all, fields(page = page))]
pub async fn listar_clientes(page: Option<i32>, busca: Option<String>) -> Result<Vec<ClienteRow>, String> {
    debug!("Listando clientes");
    let pool = get_pool().await.map_err(|e| {
        error!("Erro ao obter pool: {}", e);
        e.to_string()
    })?;
    let empresa_id = require_active_session_company_id(&pool).await?;

    let safe_page = i64::from(page.unwrap_or(0).max(0));
    let page_limit = i64::from(PAGE_SIZE);
    let offset = safe_page * page_limit;
    let busca_ref = busca.as_deref();
    let mut query_builder = sqlx::QueryBuilder::<sqlx::Postgres>::new("");
    push_client_select(&mut query_builder, busca_ref);
    add_client_filters(&mut query_builder, empresa_id, busca_ref);

    query_builder.push(" ORDER BY id DESC LIMIT ");
    query_builder.push_bind(page_limit);
    query_builder.push(" OFFSET ");
    query_builder.push_bind(offset);

    let rows = query_builder
        .build_query_as::<ClienteRow>()
        .fetch_all(&pool)
        .await
        .map_err(|e| {
            error!("Erro ao listar clientes: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    info!("Clientes listados: {} itens (página {})", rows.len(), page.unwrap_or(0));
    Ok(rows)
}

/// Lista uma página de clientes e informa o total após aplicar a busca.
#[tauri::command]
#[instrument(skip_all, fields(page = page))]
pub async fn listar_clientes_paginados(
    page: Option<i32>,
    busca: Option<String>,
    filtro: Option<String>,
    segundo_plano: Option<bool>,
) -> Result<PaginatedResult<ClienteRow>, String> {
    let pool = get_pool().await.map_err(|error| error.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;
    query_client_page(
        &pool,
        empresa_id,
        page,
        busca.as_deref(),
        filtro.as_deref(),
        super::equipamentos::UI_PAGE_SIZE,
    )
    .await
}

/// Contagem de cada filtro da lista de clientes, com a busca aplicada.
#[tauri::command]
#[instrument(skip_all)]
pub async fn contar_clientes_por_filtro(
    busca: Option<String>,
    segundo_plano: Option<bool>,
) -> Result<ContagemClientes, String> {
    let pool = get_pool().await.map_err(|error| error.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;
    contar_clientes_por_filtro_on_pool(&pool, empresa_id, busca.as_deref()).await
}

pub(crate) async fn contar_clientes_por_filtro_on_pool(
    pool: &PgPool,
    empresa_id: i32,
    busca: Option<&str>,
) -> Result<ContagemClientes, String> {
    let mut query = QueryBuilder::<Postgres>::new(
        "SELECT COUNT(*) AS todos,
                COUNT(*) FILTER (WHERE tipo_pessoa = 'PJ') AS empresas,
                COUNT(*) FILTER (WHERE tipo_pessoa = 'PF') AS pessoas,
                COUNT(*) FILTER (WHERE",
    );
    query
        .push(existe_os_aberta())
        .push(") AS com_os_aberta, COUNT(*) FILTER (WHERE")
        .push(EXISTE_PORTAL_ATIVO)
        .push(") AS portal_ativo FROM clientes");
    add_client_filters(&mut query, empresa_id, busca);
    query
        .build_query_as::<ContagemClientes>()
        .fetch_one(pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)
}

/// Números do painel do cliente: OS abertas, OS que entraram no ano e o faturado no ano
/// (entregues no ano, valor final ou orçado). O faturado só vai para quem tem VIEW_EXPENSES.
#[tauri::command]
#[instrument(skip_all, fields(cliente_id = cliente_id))]
pub async fn resumo_cliente(cliente_id: i32, segundo_plano: Option<bool>) -> Result<ResumoCliente, String> {
    let pool = get_pool().await.map_err(|error| error.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;
    let ver_faturado = crate::commands::auth::session_has_permission(crate::commands::auth::PERMISSION_VIEW_EXPENSES);
    resumo_cliente_on_pool(&pool, empresa_id, cliente_id, ver_faturado).await
}

pub(crate) async fn resumo_cliente_on_pool(
    pool: &PgPool,
    empresa_id: i32,
    cliente_id: i32,
    ver_faturado: bool,
) -> Result<ResumoCliente, String> {
    let ano = chrono::Local::now().format("%Y").to_string();
    let consulta = format!(
        "SELECT
           COUNT(e.id) FILTER (WHERE e.status NOT IN ('ENTREGUE', 'ABANDONADO')) AS os_abertas,
           COUNT(e.id) FILTER (WHERE LEFT(e.data_entrada, 4) = $3) AS no_ano,
           COALESCE(SUM(COALESCE(e.valor_final, e.valor_orcamento, 0))
             FILTER (WHERE e.status = 'ENTREGUE' AND LEFT(COALESCE(e.data_saida, ''), 4) = $3), 0)::FLOAT8 AS faturado
         FROM clientes c
         JOIN equipamentos e ON {}
         WHERE c.id = $1 AND c.empresa_id = $2",
        os_do_cliente("c")
    );
    let row = sqlx::query(sqlx::AssertSqlSafe(&*consulta))
        .bind(cliente_id)
        .bind(empresa_id)
        .bind(&ano)
        .fetch_one(pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    Ok(ResumoCliente {
        os_abertas: row.try_get("os_abertas").map_err(|e| e.to_string())?,
        no_ano: row.try_get("no_ano").map_err(|e| e.to_string())?,
        faturado: if ver_faturado {
            Some(row.try_get::<f64, _>("faturado").map_err(|e| e.to_string())?)
        } else {
            None
        },
    })
}

const HISTORICO_POR_PAGINA: i64 = 25;

fn indice_pagina_historico(pagina: i32) -> i64 {
    (i64::from(pagina) - 1).max(0)
}

async fn consultar_historico_cliente(
    cliente_id: i32,
    filtro: &str,
    pagina: i32,
    segundo_plano: Option<bool>,
    sql_pagina: &str,
) -> Result<serde_json::Value, String> {
    // Mesmo contrato de empresa_da_sessao, resolvendo o vínculo dentro desta leitura.
    let perfil = if segundo_plano == Some(true) {
        super::auth::require_sensitive_access_without_touch()?
    } else {
        super::auth::require_sensitive_access()?
    };
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let sql = include_str!("historico_cliente.sql").replace("{criterio}", &os_do_cliente("c")) + sql_pagina;
    let (tem_empresa, dados): (bool, Option<serde_json::Value>) =
        sqlx::query_as(sqlx::AssertSqlSafe(&*sql))
            .bind(perfil.id)
            .bind(cliente_id)
            .bind(filtro)
            .bind(indice_pagina_historico(pagina))
            .bind(HISTORICO_POR_PAGINA)
            .fetch_one(&pool)
            .await
            .map_err(super::operator_errors::mapear_erro_sql)?;
    if !tem_empresa {
        return Err(
            "O perfil autenticado não está vinculado a uma empresa ativa. Vincule uma empresa ao perfil antes de continuar."
                .into(),
        );
    }
    dados.ok_or_else(|| "Cliente não encontrado.".into())
}

#[tauri::command]
#[instrument(skip_all, fields(cliente_id, pagina))]
pub async fn listar_historico_equipamentos_cliente(
    cliente_id: i32,
    pagina: i32,
    busca: String,
    segundo_plano: Option<bool>,
) -> Result<serde_json::Value, String> {
    consultar_historico_cliente(
        cliente_id,
        busca.trim(),
        pagina,
        segundo_plano,
        include_str!("historico_aparelhos.sql"),
    )
    .await
}

#[tauri::command]
#[instrument(skip_all, fields(cliente_id, pagina))]
pub async fn listar_passagens_historico_cliente(
    cliente_id: i32,
    chave: String,
    pagina: i32,
    segundo_plano: Option<bool>,
) -> Result<serde_json::Value, String> {
    consultar_historico_cliente(
        cliente_id,
        &chave,
        pagina,
        segundo_plano,
        include_str!("historico_passagens.sql"),
    )
    .await
}

/// Buscar cliente por ID.
#[tauri::command]
#[instrument(skip_all, fields(id = id))]
pub async fn buscar_cliente(id: i32, segundo_plano: Option<bool>) -> Result<ClienteRow, String> {
    debug!("Buscando cliente {}", id);
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;

    let query = format!("{} WHERE id = $1 AND empresa_id = $2", CLIENTE_SELECT);
    let row = sqlx::query_as::<_, ClienteRow>(sqlx::AssertSqlSafe(&*query))
        .bind(id)
        .bind(empresa_id)
        .fetch_one(&pool)
        .await
        .map_err(|e| {
            error!("Cliente {} não encontrado: {}", id, e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    info!("Cliente {} encontrado", id);
    Ok(row)
}

/// Criar novo cliente (PF ou PJ).
#[tauri::command]
#[instrument(skip_all, fields(telefone = %input.telefone))]
pub async fn criar_cliente(input: ClienteInput) -> Result<ClienteRow, String> {
    debug!("Criando cliente: {}", input.telefone);
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let tipo_pessoa = normalize_tipo_pessoa(
        input.tipo_pessoa.as_deref(),
        input.documento.as_deref(),
        input.cpf_cnpj.as_deref(),
    )?;
    let (nome_base, documento) = validate_cliente_identity(
        &tipo_pessoa,
        input.nome.as_deref(),
        input.razao_social.as_deref(),
        input.documento.as_deref(),
        input.cpf_cnpj.as_deref(),
    )?;
    let nome_exibicao = if tipo_pessoa == "PJ" {
        optional_text(input.nome_fantasia.as_deref()).unwrap_or_else(|| nome_base.clone())
    } else {
        nome_base.clone()
    };
    let razao_social = if tipo_pessoa == "PJ" {
        Some(nome_base.clone())
    } else {
        None
    };
    let uf = optional_text(input.uf.as_deref()).map(|value| value.to_uppercase());
    if let Some(uf) = uf.as_ref() {
        if uf.len() > 2 {
            return Err("UF deve ter no máximo 2 caracteres".to_string());
        }
    }

    let contato = if tipo_pessoa == "PJ" {
        Some(validar_contato_inicial(input.contato_inicial.as_ref())?)
    } else {
        let telefone = digits_only(Some(input.telefone.as_str()));
        if (10..=11).contains(&telefone.len()) {
            Some((
                nome_base.clone(),
                telefone,
                optional_text(input.email.as_deref()),
            ))
        } else {
            None
        }
    };

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let row = sqlx::query(
        r#"
        INSERT INTO clientes (
            empresa_id, nome, tipo_pessoa, documento, razao_social, nome_fantasia,
            inscricao_estadual, cpf_cnpj, telefone, telefone_secundario, email,
            cep, endereco, numero, complemento, bairro, cidade, uf,
            receber_email, receber_whatsapp, observacoes, exige_ordem_compra
        ) VALUES (
            $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11,
            $12, $13, $14, $15, $16, $17, $18, $19, $20, $21, $22
        ) RETURNING id
        "#,
    )
    .bind(empresa_id)
    .bind(Some(nome_exibicao))
    .bind(tipo_pessoa)
    .bind(Some(documento.clone()))
    .bind(razao_social)
    .bind(optional_text(input.nome_fantasia.as_deref()))
    .bind(optional_text(input.inscricao_estadual.as_deref()))
    .bind(Some(documento.clone()))
    .bind(input.telefone.trim())
    .bind(optional_text(input.telefone_secundario.as_deref()))
    .bind(optional_text(input.email.as_deref()))
    .bind(optional_text(input.cep.as_deref()))
    .bind(optional_text(input.endereco.as_deref()))
    .bind(optional_text(input.numero.as_deref()))
    .bind(optional_text(input.complemento.as_deref()))
    .bind(optional_text(input.bairro.as_deref()))
    .bind(optional_text(input.cidade.as_deref()))
    .bind(uf)
    .bind(input.receber_email.unwrap_or(true))
    .bind(input.receber_whatsapp.unwrap_or(true))
    .bind(optional_text(input.observacoes.as_deref()))
    .bind(input.exige_ordem_compra.unwrap_or(false))
    .fetch_one(&mut *tx)
    .await;
    let row = match row {
        Ok(row) => row,
        Err(e) => {
            error!("Erro ao criar cliente: {}", e);
            let _ = tx.rollback().await;
            return Err(duplicate_client_document_message(&e, &pool, empresa_id, &documento, None)
                .await
                .unwrap_or_else(|| super::operator_errors::erro_sql_para_operador(&e)));
        }
    };

    let id: i32 = row.get("id");
    if let Some((nome, telefone, email)) = contato {
        let inserido = sqlx::query(
            "INSERT INTO cliente_contatos (empresa_id, cliente_id, nome, email, telefone)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(empresa_id)
        .bind(id)
        .bind(nome)
        .bind(email)
        .bind(telefone)
        .execute(&mut *tx)
        .await;
        if let Err(e) = inserido {
            error!("Erro ao criar contato inicial do cliente {}: {}", id, e);
            let _ = tx.rollback().await;
            return Err(super::operator_errors::erro_sql_para_operador(&e));
        }
    }
    tx.commit().await.map_err(|e| e.to_string())?;

    info!("Cliente criado: id={}", id);
    buscar_cliente(id, None).await
}

/// Atualizar cliente por ID.
#[tauri::command]
#[instrument(skip_all, fields(id = id))]
pub async fn atualizar_cliente(id: i32, input: ClienteInput) -> Result<ClienteRow, String> {
    debug!("Atualizando cliente {}", id);
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let concurrency_token = required_concurrency_token(input.atualizado_em.as_deref(), "cliente")?;
    let tipo_pessoa = normalize_tipo_pessoa(
        input.tipo_pessoa.as_deref(),
        input.documento.as_deref(),
        input.cpf_cnpj.as_deref(),
    )?;
    let (nome_base, documento) = validate_cliente_identity(
        &tipo_pessoa,
        input.nome.as_deref(),
        input.razao_social.as_deref(),
        input.documento.as_deref(),
        input.cpf_cnpj.as_deref(),
    )?;
    let nome_exibicao = if tipo_pessoa == "PJ" {
        optional_text(input.nome_fantasia.as_deref()).unwrap_or_else(|| nome_base.clone())
    } else {
        nome_base.clone()
    };
    let razao_social = if tipo_pessoa == "PJ" {
        Some(nome_base.clone())
    } else {
        None
    };
    let uf = optional_text(input.uf.as_deref()).map(|value| value.to_uppercase());
    if let Some(uf) = uf.as_ref() {
        if uf.len() > 2 {
            return Err("UF deve ter no máximo 2 caracteres".to_string());
        }
    }

    // Só quem passa a ser PJ agora (era PF) precisa do contato com celular. PJ antigo sem
    // celular salva como está; o contato, se vier, é validado e gravado.
    let contato_pj = if tipo_pessoa == "PJ" {
        let existentes = telefones_contatos_ativos(&pool, empresa_id, id).await?;
        let ja_era_pj: bool = sqlx::query_scalar(
            "SELECT COALESCE(tipo_pessoa,
                    CASE WHEN upper(regexp_replace(COALESCE(documento, cpf_cnpj, ''), '[^0-9A-Za-z]', '', 'g'))
                              ~ '^[0-9A-Z]{12}[0-9]{2}$'
                         THEN 'PJ' ELSE 'PF' END) = 'PJ'
             FROM clientes WHERE id = $1 AND empresa_id = $2",
        )
        .bind(id)
        .bind(empresa_id)
        .fetch_optional(&pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?
        .unwrap_or(false);
        if pj_tem_contato_celular(&existentes) {
            None
        } else if ja_era_pj {
            input
                .contato_inicial
                .as_ref()
                .map(|contato| validar_contato_inicial(Some(contato)))
                .transpose()?
        } else {
            Some(validar_contato_inicial(input.contato_inicial.as_ref())?)
        }
    } else {
        None
    };

    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let updated_rows = sqlx::query(
        r#"
        UPDATE clientes SET
            nome = $1, tipo_pessoa = $2, documento = $3, razao_social = $4,
            nome_fantasia = $5, inscricao_estadual = $6, cpf_cnpj = $7,
            telefone = $8, telefone_secundario = $9, email = $10,
            cep = $11, endereco = $12, numero = $13, complemento = $14,
            bairro = $15, cidade = $16, uf = $17,
            receber_email = COALESCE($18, receber_email),
            receber_whatsapp = COALESCE($19, receber_whatsapp),
            observacoes = $20,
            exige_ordem_compra = COALESCE($24, exige_ordem_compra),
            atualizado_em = NOW()
        WHERE id = $21 AND atualizado_em = $22::TIMESTAMPTZ
          AND empresa_id = $23
        "#,
    )
    .bind(Some(nome_exibicao))
    .bind(&tipo_pessoa)
    .bind(Some(documento.clone()))
    .bind(razao_social)
    .bind(optional_text(input.nome_fantasia.as_deref()))
    .bind(optional_text(input.inscricao_estadual.as_deref()))
    .bind(Some(documento.clone()))
    .bind(input.telefone.trim())
    .bind(optional_text(input.telefone_secundario.as_deref()))
    .bind(optional_text(input.email.as_deref()))
    .bind(optional_text(input.cep.as_deref()))
    .bind(optional_text(input.endereco.as_deref()))
    .bind(optional_text(input.numero.as_deref()))
    .bind(optional_text(input.complemento.as_deref()))
    .bind(optional_text(input.bairro.as_deref()))
    .bind(optional_text(input.cidade.as_deref()))
    .bind(uf)
    .bind(input.receber_email)
    .bind(input.receber_whatsapp)
    .bind(optional_text(input.observacoes.as_deref()))
    .bind(id)
    .bind(concurrency_token)
    .bind(empresa_id)
    .bind(input.exige_ordem_compra)
    .execute(&mut *tx)
    .await;
    let updated_rows = match updated_rows {
        Ok(result) => result.rows_affected(),
        Err(e) => {
            error!("Erro ao atualizar cliente {}: {}", id, e);
            let _ = tx.rollback().await;
            return Err(duplicate_client_document_message(&e, &pool, empresa_id, &documento, Some(id))
                .await
                .unwrap_or_else(|| super::operator_errors::erro_sql_para_operador(&e)));
        }
    };

    if updated_rows == 0 {
        let _ = tx.rollback().await;
        return Err(concurrency_conflict_message("o cliente"));
    }

    if let Some((nome, telefone, email)) = contato_pj {
        let inserido = sqlx::query(
            "INSERT INTO cliente_contatos (empresa_id, cliente_id, nome, email, telefone)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(empresa_id)
        .bind(id)
        .bind(nome)
        .bind(email)
        .bind(telefone)
        .execute(&mut *tx)
        .await;
        if let Err(e) = inserido {
            error!("Erro ao criar contato do cliente {}: {}", id, e);
            let _ = tx.rollback().await;
            return Err(super::operator_errors::erro_sql_para_operador(&e));
        }
    }
    tx.commit().await.map_err(|e| e.to_string())?;

    info!("Cliente {} atualizado", id);
    buscar_cliente(id, None).await
}

/// Deletar cliente por ID (soft delete - marca como inativo).
#[tauri::command]
#[instrument(skip_all, fields(id = id))]
pub async fn deletar_cliente(id: i32) -> Result<bool, String> {
    let actor = require_permission(PERMISSION_DELETE_RECORDS)?;
    debug!("Deletando cliente {}", id);
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;

    // Soft delete: marca como inativo em vez de deletar
    let result = sqlx::query("UPDATE clientes SET ativo = false, atualizado_em = NOW() WHERE id = $1 AND empresa_id = $2")
        .bind(id)
        .bind(empresa_id)
        .execute(&pool)
        .await
        .map_err(|e| {
            error!("Erro ao deletar cliente {}: {}", id, e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    let deleted = result.rows_affected() > 0;
    record_security_event(
        "CLIENT_DELETED",
        Some(&actor),
        format!("cliente_id={}; deleted={}", id, deleted),
        deleted,
    )
    .await;
    if deleted {
        info!("Cliente {} marcado como inativo", id);
    } else {
        error!("Cliente {} não encontrado para deleção", id);
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indice_do_historico_aceita_paginas_a_partir_de_um() {
        assert_eq!(indice_pagina_historico(i32::MIN), 0);
        assert_eq!(indice_pagina_historico(1), 0);
        assert_eq!(indice_pagina_historico(2), 1);
        assert_eq!(indice_pagina_historico(i32::MAX), i64::from(i32::MAX) - 1);
    }

    #[test]
    fn busca_de_cliente_tambem_olha_contatos_ativos() {
        let mut query = QueryBuilder::<Postgres>::new("");
        push_client_select(&mut query, Some("Maria"));
        add_client_filters(&mut query, 1, Some("Maria"));
        let sql = query.sql().as_str().to_string();
        assert!(sql.contains("cliente_contatos"));
        assert!(sql.contains("ct.ativo = true"));
        assert!(sql.contains("contato_encontrado"));
    }

    #[test]
    fn identidade_aceita_cnpj_com_letras_e_grava_normalizado() {
        let validar = |tipo: &str, doc: &str| {
            validate_cliente_identity(tipo, Some("Ana"), Some("Banco SA"), Some(doc), None)
        };
        assert_eq!(validar("PJ", "00.000.000/e08g-12").unwrap().1, "00000000E08G12");
        assert_eq!(validar("PJ", "11.222.333/0001-81").unwrap().1, "11222333000181");
        assert_eq!(validar("PF", "529.982.247-25").unwrap().1, "52998224725");
        // Cadastro numérico antigo com DV errado continua editável; com letras o DV é conferido.
        assert!(validar("PJ", "12345678000199").is_ok());
        assert!(validar("PJ", "00000000E08G13").is_err());
        assert!(validar("PF", "00000000E08G12").is_err());
        assert!(validar("PJ", "52998224725").is_err());
        assert!(validar("PF", "5299822472A").is_err());
        assert_eq!(normalize_tipo_pessoa(None, Some("00.000.000/E08G-12"), None).unwrap(), "PJ");
        assert_eq!(normalize_tipo_pessoa(None, Some("52998224725"), None).unwrap(), "PF");
    }

    #[test]
    fn busca_por_cnpj_com_letras_ignora_a_mascara() {
        let mut query = QueryBuilder::<Postgres>::new("");
        add_client_filters(&mut query, 1, Some("00.000.000/e08g-12"));
        let sql = query.sql().as_str().to_string();
        assert!(sql.contains("UPPER(REGEXP_REPLACE(COALESCE(documento, ''), '[^0-9A-Za-z]'"), "{sql}");
        assert!(sql.contains("COALESCE(cpf_cnpj, ''), '[^0-9A-Za-z]'"), "{sql}");
    }

    #[test]
    fn listagem_sem_busca_nao_junta_contatos() {
        let mut query = QueryBuilder::<Postgres>::new("");
        push_client_select(&mut query, None);
        add_client_filters(&mut query, 1, None);
        let sql = query.sql().as_str().to_string();
        assert!(!sql.contains("cliente_contatos"));
        assert!(sql.contains("NULL::TEXT AS contato_encontrado"));
    }

    #[test]
    fn totais_do_cliente_contam_os_legadas_pelo_nome_na_mesma_empresa() {
        let criterio = os_do_cliente("c");
        assert!(criterio.starts_with("e.empresa_id = c.empresa_id AND ("));
        assert!(criterio.contains("e.cliente_id = c.id OR (e.cliente_id IS NULL"));
        assert!(criterio.contains("BTRIM(COALESCE(e.cliente_nome, '')) <> ''"));
        assert!(criterio.contains("NULLIF(c.nome_fantasia, '')"));
        let aberta = existe_os_aberta();
        assert!(aberta.contains("e.empresa_id = clientes.empresa_id"));
        assert!(aberta.contains("e.cliente_id IS NULL"));
        let mut contagem = QueryBuilder::<Postgres>::new("");
        add_client_filters_com(&mut contagem, 1, None, Some("COM_OS_ABERTA"));
        assert!(contagem.sql().as_str().contains("LOWER(BTRIM(e.cliente_nome))"));
    }

    #[test]
    fn telefone_search_digits_exige_quatro_digitos_e_so_caracteres_de_telefone() {
        assert_eq!(telefone_search_digits("(11) 9876-5432"), Some("1198765432".to_string()));
        assert_eq!(telefone_search_digits("987"), None);
        assert_eq!(telefone_search_digits("ab 1234"), None);
        assert_eq!(telefone_search_digits("12/34"), None);
    }

    fn contato(nome: &str, telefone: &str) -> ContatoInicialInput {
        ContatoInicialInput {
            nome: nome.to_string(),
            telefone: telefone.to_string(),
            email: Some(" a@b.com ".to_string()),
        }
    }

    #[test]
    fn contato_inicial_ausente_e_rejeitado() {
        assert_eq!(validar_contato_inicial(None), Err(MSG_CONTATO_OBRIGATORIO.to_string()));
    }

    #[test]
    fn contato_inicial_sem_nome_ou_telefone_curto_e_rejeitado() {
        assert!(validar_contato_inicial(Some(&contato("  ", "11999999999"))).is_err());
        assert!(validar_contato_inicial(Some(&contato("Ana", "119999999"))).is_err());
        assert!(validar_contato_inicial(Some(&contato("Ana", "119999999999"))).is_err());
    }

    #[test]
    fn contato_inicial_valido_normaliza_campos() {
        let (nome, tel, email) =
            validar_contato_inicial(Some(&contato(" Ana ", "(11) 99999-9999"))).unwrap();
        assert_eq!(nome, "Ana");
        assert_eq!(tel, "11999999999");
        assert_eq!(email.as_deref(), Some("a@b.com"));
    }

    #[test]
    fn contato_inicial_fixo_de_10_digitos_e_rejeitado() {
        assert_eq!(
            validar_contato_inicial(Some(&contato("Ana", "1133334444"))),
            Err(MSG_CONTATO_OBRIGATORIO.to_string())
        );
    }

    #[test]
    fn celular_valido_aceita_so_celular_com_ddd_e_o_9() {
        assert!(celular_valido("(11) 99999-0000"));
        assert!(celular_valido("71988887777"));
        assert!(!celular_valido("(11) 3333-4444"));
        assert!(!celular_valido("(11) 83333-4444"));
        assert!(!celular_valido("(10) 99999-0000"));
        assert!(!celular_valido("(100) 99999-0000"));
        assert!(!celular_valido(""));
    }

    #[test]
    fn celular_nacional_aceita_prefixo_55() {
        assert_eq!(celular_nacional("+55 71 98888-7777").as_deref(), Some("71988887777"));
        assert_eq!(celular_nacional("5571988887777").as_deref(), Some("71988887777"));
        assert_eq!(celular_nacional("71988887777").as_deref(), Some("71988887777"));
        // DDD 55 (Santa Maria) sem DDI não é cortado.
        assert_eq!(celular_nacional("55988887777").as_deref(), Some("55988887777"));
    }

    #[test]
    fn pj_sem_contato_celular_exige_contato_inicial() {
        assert!(!pj_tem_contato_celular(&[]));
        assert!(!pj_tem_contato_celular(&["7133334444".into(), "".into()]));
        assert!(pj_tem_contato_celular(&["+55 71 98888-7777".into()]));
        assert_eq!(validar_contato_inicial(None), Err(MSG_CONTATO_OBRIGATORIO.to_string()));
    }
}
