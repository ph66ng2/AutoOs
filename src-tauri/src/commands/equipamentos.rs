//! ╔══════════════════════════════════════════════════════════════╗
//! ║  commands/equipamentos.rs — CRUD de Equipamentos             ║
//! ╠══════════════════════════════════════════════════════════════╣
//! ║  - listar_equipamentos: Lista com paginação                  ║
//! ║  - buscar_equipamento: Busca por ID                          ║
//! ║  - criar_equipamento: INSERT novo equipamento                ║
//! ║  - atualizar_equipamento: UPDATE por ID                      ║
//! ║  - deletar_equipamento: DELETE por ID                        ║
//! ║  - atualizar_status_equipamento: Atualiza status + datas     ║
//! ╚══════════════════════════════════════════════════════════════╝

use crate::commands::types::{
    normalize_forma_pagamento, AprovarOrcamentoInput, EquipamentoHistoricoEvento,
    ContagemStatusRow, EquipamentoInput, EquipamentoRow, PaginatedResult, EQUIPAMENTO_SELECT,
};
use crate::commands::auth::{
    current_session_profile, record_security_event, require_active_session_company_id,
    require_any_permission, require_permission, require_sensitive_access,
    SecurityProfileSummary, PERMISSION_DELETE_RECORDS, PERMISSION_FINANCIAL_ACTIONS,
    PERMISSION_PREPARE_QUOTES,
};
use crate::db::get_pool;
use crate::commands::orcamento_estoque::{aplicar_decisoes, normalizar_servicos, parse_servicos};
use chrono::NaiveDateTime;
use sqlx::{PgConnection, PgPool, Postgres, QueryBuilder, Row};
use std::collections::HashSet;
use tracing::{debug, error, info, instrument};

/// Limite padrão de itens por página.
pub const PAGE_SIZE: i32 = 50;
pub const UI_PAGE_SIZE: i32 = 10;

fn required_text(value: &str, field: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{} é obrigatório", field));
    }

    Ok(trimmed.to_string())
}

fn optional_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
}

fn validate_non_negative_i32(value: Option<i32>, field: &str) -> Result<(), String> {
    if let Some(value) = value {
        if value < 0 {
            return Err(format!("{} não pode ser negativo", field));
        }
    }

    Ok(())
}

fn validate_non_negative_f64(value: Option<f64>, field: &str) -> Result<(), String> {
    if let Some(value) = value {
        if value < 0.0 {
            return Err(format!("{} não pode ser negativo", field));
        }
    }

    Ok(())
}

/// Orçamento enviado para aprovação não pode ser 0 ou ausente: 0 é só garantia em item,
/// não o total deste caminho. None usa o valor já gravado.
fn reject_zero_quote_total(
    informado: Option<f64>,
    persistido: Option<f64>,
    status: &str,
) -> Result<(), String> {
    if status != "AGUARDANDO_APROVACAO" {
        return Ok(());
    }
    let total = match informado {
        Some(value) => Some(value),
        None => persistido,
    };
    if total.is_some_and(|value| value.is_finite() && value > 0.0) {
        Ok(())
    } else {
        Err("Informe um valor de orçamento maior que zero.".to_string())
    }
}

fn normalize_status_key(status: &str) -> String {
    match status.trim() {
        "Recebido" | "RECEBIDO" => "RECEBIDO",
        "Em Verificação" | "EM_VERIFICACAO" => "EM_VERIFICACAO",
        "Verificado" | "VERIFICADO" => "VERIFICADO",
        "Aguardando Aprovação" | "AGUARDANDO_APROVACAO" => "AGUARDANDO_APROVACAO",
        "Aprovado" | "APROVADO" => "APROVADO",
        "Reprovado" | "REPROVADO" => "REPROVADO",
        "Em Manutenção" | "EM_MANUTENCAO" => "EM_MANUTENCAO",
        "Aguardando Peça" | "AGUARDANDO_PECA" => "AGUARDANDO_PECA",
        "Pronto" | "PRONTO" => "PRONTO",
        "Entregue" | "ENTREGUE" => "ENTREGUE",
        "Orçamento Vencido" | "ORCAMENTO_VENCIDO" => "ORCAMENTO_VENCIDO",
        "Abandonado" | "ABANDONADO" => "ABANDONADO",
        other => other,
    }
    .to_string()
}

/// Status do filtro: aceita um só ou uma lista separada por vírgula; "TODOS" e vazios somem.
fn status_filtrados(status: Option<&str>) -> Vec<String> {
    let mut lista: Vec<String> = status
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "TODOS")
        .map(normalize_status_key)
        .collect();
    lista.sort_unstable();
    lista.dedup();
    lista
}

fn add_equipment_filters(
    query: &mut QueryBuilder<Postgres>,
    empresa_id: i32,
    busca: Option<&str>,
    status: Option<&str>,
    tecnico: Option<&str>,
) {
    query.push(" WHERE empresa_id = ").push_bind(empresa_id);

    if let Some(busca) = busca.map(str::trim).filter(|value| !value.is_empty()) {
        let pattern = format!("%{}%", busca);
        query.push(" AND (");
        for (index, column) in [
            "serial_number",
            "COALESCE(patrimonio, '')",
            "marca",
            "modelo",
            "COALESCE(defeito_relatado, '')",
            "COALESCE(cliente_nome, '')",
            "COALESCE(cliente_email, '')",
            "COALESCE(cliente_telefone, '')",
            "COALESCE(responsavel_nome, '')",
        ]
        .iter()
        .enumerate()
        {
            if index > 0 {
                query.push(" OR ");
            }
            query.push(*column).push(" ILIKE ").push_bind(pattern.clone());
        }
        query.push(
            " OR EXISTS (SELECT 1 FROM clientes c WHERE c.id = equipamentos.cliente_id AND c.empresa_id = equipamentos.empresa_id AND (COALESCE(c.nome, '') ILIKE "
        ).push_bind(pattern.clone());
        query.push(" OR COALESCE(c.razao_social, '') ILIKE ").push_bind(pattern.clone());
        query.push(" OR COALESCE(c.nome_fantasia, '') ILIKE ").push_bind(pattern.clone());
        query.push(" OR COALESCE(NULLIF(c.documento, ''), c.cpf_cnpj, '') ILIKE ").push_bind(pattern.clone());
        let document_digits = busca.chars().filter(|character| character.is_ascii_digit()).collect::<String>();
        let is_document_search = busca.chars().all(|character| {
            character.is_ascii_digit() || character.is_ascii_whitespace() || matches!(character, '.' | '-' | '/')
        });
        if is_document_search && document_digits.len() >= 3 {
            query.push(" OR regexp_replace(COALESCE(NULLIF(c.documento, ''), c.cpf_cnpj, ''), '[^0-9]', '', 'g') LIKE ")
                .push_bind(format!("%{}%", document_digits));
        }
        query.push("))");
        // Contato: o responsável da OS (mesmo inativo, porque continua ligado a ela) e
        // qualquer contato ativo do cliente, como na busca de clientes.
        query.push(
            " OR EXISTS (SELECT 1 FROM cliente_contatos ct
               WHERE ct.empresa_id = equipamentos.empresa_id
                 AND (ct.id = equipamentos.responsavel_contato_id
                      OR (ct.cliente_id = equipamentos.cliente_id AND ct.ativo = true))
                 AND ",
        );
        super::clientes::push_busca_no_contato(query, busca);
        query.push(")");
        query.push(")");
    }

    // Um status ou vários separados por vírgula ("RECEBIDO,EM_VERIFICACAO"), vindos das pílulas combinadas.
    let status_lista = status_filtrados(status);
    if !status_lista.is_empty() {
        query.push(" AND status = ANY(").push_bind(status_lista).push(")");
    }

    // Técnico = quem assinou a verificação mais recente (o mesmo que a lista mostra).
    if let Some(tecnico) = tecnico.map(str::trim).filter(|value| !value.is_empty()) {
        query
            .push(
                " AND (SELECT NULLIF(TRIM(v.tecnico_nome), '') FROM verificacoes v
                        WHERE v.equipamento_id = equipamentos.id ORDER BY v.id DESC LIMIT 1) = ",
            )
            .push_bind(tecnico.to_string());
    }
}

/// Período por data de entrada (inclusive nas duas pontas), em YYYY-MM-DD. Sem as duas, não filtra.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PeriodoEntrada {
    pub de: Option<String>,
    pub ate: Option<String>,
}

fn data_iso_valida(valor: &str) -> bool {
    let b = valor.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    if !valor.chars().enumerate().all(|(i, c)| matches!(i, 4 | 7) || c.is_ascii_digit()) {
        return false;
    }
    chrono::NaiveDate::parse_from_str(valor, "%Y-%m-%d").is_ok()
}

impl PeriodoEntrada {
    /// Valida as datas vindas da tela: formato YYYY-MM-DD e início antes do fim.
    pub(crate) fn de_entrada(de: Option<String>, ate: Option<String>) -> Result<Self, String> {
        let limpar = |valor: Option<String>| valor.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let (de, ate) = (limpar(de), limpar(ate));
        for valor in [&de, &ate].into_iter().flatten() {
            if !data_iso_valida(valor) {
                return Err(format!("Data de entrada inválida no filtro: {valor}"));
            }
        }
        if let (Some(inicio), Some(fim)) = (&de, &ate) {
            if inicio > fim {
                return Err("No filtro de período, a data inicial vem depois da final.".to_string());
            }
        }
        Ok(Self { de, ate })
    }
}

/// `data_entrada` é TEXT: ISO (com ou sem hora) ou dd/mm/aaaa dos legados. Outros formatos ficam
/// fora quando há período (não dá para dizer em que dia entraram).
const DATA_ENTRADA_ISO_SQL: &str = "(CASE
      WHEN BTRIM(COALESCE(data_entrada, '')) ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}' THEN LEFT(BTRIM(data_entrada), 10)
      WHEN BTRIM(COALESCE(data_entrada, '')) ~ '^[0-9]{2}/[0-9]{2}/[0-9]{4}' THEN
        SUBSTRING(BTRIM(data_entrada) FROM 7 FOR 4) || '-' || SUBSTRING(BTRIM(data_entrada) FROM 4 FOR 2) || '-' || SUBSTRING(BTRIM(data_entrada) FROM 1 FOR 2)
    END)";

fn add_entrada_filter(query: &mut QueryBuilder<Postgres>, periodo: &PeriodoEntrada) {
    if let Some(de) = &periodo.de {
        query.push(" AND ").push(DATA_ENTRADA_ISO_SQL).push(" >= ").push_bind(de.clone());
    }
    if let Some(ate) = &periodo.ate {
        query.push(" AND ").push(DATA_ENTRADA_ISO_SQL).push(" <= ").push_bind(ate.clone());
    }
}

fn equipment_order_clause(ordenacao: Option<&str>) -> &'static str {
    match ordenacao {
        Some("CADASTRO_RECENTE") => " ORDER BY criado_em DESC NULLS LAST, id DESC",
        // Atividade recente inclui respostas e pedidos do cliente no portal, que não mexem em
        // `atualizado_em` (token de concorrência do operador).
        _ => " ORDER BY GREATEST(COALESCE(atualizado_em, criado_em), COALESCE(ultima_atividade_cliente_em, criado_em)) DESC NULLS LAST, id DESC",
    }
}

pub(crate) async fn query_equipment_page_on_connection(
    connection: &mut PgConnection,
    empresa_id: i32,
    page: Option<i32>,
    busca: Option<&str>,
    status: Option<&str>,
    ordenacao: Option<&str>,
    page_size: i32,
) -> Result<PaginatedResult<EquipamentoRow>, String> {
    query_equipment_page_filtered(connection, empresa_id, page, busca, status, None, &PeriodoEntrada::default(), ordenacao, page_size).await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn query_equipment_page_filtered(
    connection: &mut PgConnection,
    empresa_id: i32,
    page: Option<i32>,
    busca: Option<&str>,
    status: Option<&str>,
    tecnico: Option<&str>,
    entrada: &PeriodoEntrada,
    ordenacao: Option<&str>,
    page_size: i32,
) -> Result<PaginatedResult<EquipamentoRow>, String> {
    let mut count_query = QueryBuilder::<Postgres>::new("SELECT COUNT(*) FROM equipamentos");
    add_equipment_filters(&mut count_query, empresa_id, busca, status, tecnico);
    add_entrada_filter(&mut count_query, entrada);
    let total = count_query
        .build_query_scalar::<i64>()
        .fetch_one(&mut *connection)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;

    let safe_page = page.unwrap_or(0).max(0) as i64;
    let mut items_query = QueryBuilder::<Postgres>::new(EQUIPAMENTO_SELECT);
    add_equipment_filters(&mut items_query, empresa_id, busca, status, tecnico);
    add_entrada_filter(&mut items_query, entrada);
    items_query
        .push(equipment_order_clause(ordenacao))
        .push(" LIMIT ")
        .push_bind(i64::from(page_size))
        .push(" OFFSET ")
        .push_bind(safe_page * i64::from(page_size));

    let items = items_query
        .build_query_as::<EquipamentoRow>()
        .fetch_all(&mut *connection)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;

    Ok(PaginatedResult {
        items,
        total,
        below_minimum: None,
    })
}

fn status_change_requires_sensitive_access(
    normalized_status: &str,
    valor_orcamento: Option<f64>,
    prazo_aprovacao: Option<&str>,
    valor_final: Option<f64>,
) -> bool {
    valor_orcamento.is_some()
        || prazo_aprovacao.is_some()
        || valor_final.is_some()
        || matches!(
            normalized_status,
            "AGUARDANDO_APROVACAO" | "APROVADO" | "REPROVADO" | "ORCAMENTO_VENCIDO" | "ABANDONADO"
        )
}

fn status_change_allows_quote_preparation(
    atual: &str,
    novo: &str,
    is_correction: bool,
    valor_final: Option<f64>,
) -> bool {
    !is_correction
        && valor_final.is_none()
        && ((novo == "AGUARDANDO_APROVACAO"
            && matches!(atual, "VERIFICADO" | "AGUARDANDO_APROVACAO" | "REPROVADO" | "ORCAMENTO_VENCIDO"))
            || (atual == "AGUARDANDO_APROVACAO" && novo == "REPROVADO"))
}

fn is_regular_status_transition(from: &str, to: &str) -> bool {
    from == to
        || matches!(
            (from, to),
            ("RECEBIDO", "EM_VERIFICACAO")
                | ("EM_VERIFICACAO", "VERIFICADO")
                | ("VERIFICADO", "AGUARDANDO_APROVACAO")
                | ("AGUARDANDO_APROVACAO", "APROVADO" | "REPROVADO" | "ORCAMENTO_VENCIDO")
                | ("APROVADO", "EM_MANUTENCAO")
                | ("EM_MANUTENCAO", "AGUARDANDO_PECA" | "PRONTO")
                | ("AGUARDANDO_PECA", "EM_MANUTENCAO")
                | ("PRONTO", "ENTREGUE")
                | ("REPROVADO", "AGUARDANDO_APROVACAO" | "ENTREGUE" | "ABANDONADO")
                | ("ORCAMENTO_VENCIDO", "ABANDONADO" | "AGUARDANDO_APROVACAO")
        )
}

fn is_status_correction(from: &str, to: &str) -> bool {
    matches!(
        (from, to),
        ("EM_VERIFICACAO", "RECEBIDO")
            | ("VERIFICADO", "EM_VERIFICACAO")
            | ("AGUARDANDO_APROVACAO", "VERIFICADO")
            | ("APROVADO", "AGUARDANDO_APROVACAO")
            | ("EM_MANUTENCAO", "APROVADO" | "AGUARDANDO_APROVACAO")
            | ("AGUARDANDO_PECA", "EM_MANUTENCAO" | "AGUARDANDO_APROVACAO")
            | ("PRONTO", "EM_MANUTENCAO" | "AGUARDANDO_PECA" | "AGUARDANDO_APROVACAO")
            | ("REPROVADO", "AGUARDANDO_APROVACAO")
            | ("ORCAMENTO_VENCIDO", "AGUARDANDO_APROVACAO")
    )
}

fn status_date_field(status: &str) -> Option<&'static str> {
    match status {
        "VERIFICADO" => Some("data_verificacao"),
        "APROVADO" => Some("data_aprovacao"),
        "REPROVADO" => Some("data_reprovacao"),
        "PRONTO" => Some("data_pronto"),
        "ENTREGUE" => Some("data_saida"),
        _ => None,
    }
}

fn parse_history_timestamp(value: &str) -> Option<NaiveDateTime> {
    let value = value.trim().trim_end_matches('Z');
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(value, format).ok())
}

/// Mantém a etapa legada, mas não apresenta como verdadeiro um horário que
/// antecede o próprio cadastro do equipamento.
fn sanitize_legacy_event_date(candidate: Option<String>, received_at: Option<&str>) -> Option<(String, bool)> {
    let candidate = candidate.filter(|value| !value.trim().is_empty())?;
    let is_before_receipt = received_at
        .and_then(parse_history_timestamp)
        .zip(parse_history_timestamp(&candidate))
        .is_some_and(|(received, event)| event < received);

    if is_before_receipt {
        received_at.map(|value| (value.to_string(), false))
    } else {
        Some((candidate, true))
    }
}

fn required_concurrency_token(token: Option<&str>, entity_label: &str) -> Result<String, String> {
    token
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
        .ok_or_else(|| format!("Token de concorrência de {} é obrigatório para atualizar o registro.", entity_label))
}

fn concurrency_conflict_message(entity_label: &str) -> String {
    format!(
        "Conflito de concorrência: {} foi alterado por outro técnico. Recarregue os dados antes de tentar novamente.",
        entity_label
    )
}

fn duplicate_equipment_patrimonio_message(error: &sqlx::Error) -> Option<String> {
    let lower = error.to_string().to_lowercase();
    if lower.contains("autoos_patrimonio_serial_conflict")
        || lower.contains("ux_equipamentos_patrimonio_when_present")
    {
        return Some(
            "Este patrimônio já está associado a outro número de série. Para registrar outro ciclo de manutenção, use o mesmo número de série do equipamento.".to_string(),
        );
    }
    None
}

fn reject_direct_approval(status: &str) -> Result<(), String> {
    if normalize_status_key(status) == "APROVADO" {
        return Err("A aprovação deve usar a operação aprovar_orcamento com pagamento válido.".to_string());
    }
    Ok(())
}

fn audit_detail(details: &str, key: &str) -> Option<String> {
    details.split(';').find_map(|part| {
        let (candidate, value) = part.trim().split_once('=')?;
        (candidate == key)
            .then(|| value.trim().to_string())
            .filter(|value| !value.is_empty())
    })
}

/// Motivo dado pelo operador ao aplicar decisão diferente da do cliente, pronto para os detalhes
/// da auditoria (`chave=valor; ...`): sem `;`/quebras de linha e com tamanho limitado.
fn motivo_divergencia_auditoria(motivo: Option<&str>) -> String {
    let limpo: String = motivo
        .unwrap_or("")
        .chars()
        .map(|c| if c == ';' || c.is_control() { ' ' } else { c })
        .collect();
    let limpo = limpo.split_whitespace().collect::<Vec<_>>().join(" ");
    limpo.chars().take(300).collect()
}

async fn resolve_responsavel_snapshot(
    pool: &PgPool,
    input: &EquipamentoInput,
    empresa_id: i32,
) -> Result<(Option<i32>, Option<String>, Option<String>, Option<String>), String> {
    let Some(contact_id) = input.responsavel_contato_id else {
        return Ok((
            None,
            optional_text(input.responsavel_nome.as_deref()),
            optional_text(input.responsavel_email.as_deref()),
            optional_text(input.responsavel_telefone.as_deref()),
        ));
    };

    let cliente_id = input
        .cliente_id
        .ok_or_else(|| "cliente_id é obrigatório ao associar um contato responsável.".to_string())?;

    let snapshot = buscar_contato_responsavel_ativo(pool, contact_id, empresa_id, cliente_id).await?;

    let Some((nome, email, telefone)) = snapshot else {
        return Err("Contato responsável não encontrado, inativo ou incompatível com o cliente/empresa.".to_string());
    };

    Ok((Some(contact_id), Some(nome), email, telefone))
}

/// Busca nome/email/telefone de um contato ativo do cliente, na empresa informada.
/// Retorna `None` se o contato não existir, estiver inativo ou pertencer a outro cliente/empresa.
async fn buscar_contato_responsavel_ativo(
    pool: &PgPool,
    contact_id: i32,
    empresa_id: i32,
    cliente_id: i32,
) -> Result<Option<(String, Option<String>, Option<String>)>, String> {
    sqlx::query_as(
        "SELECT nome, email, telefone
         FROM cliente_contatos
         WHERE id = $1 AND empresa_id = $2 AND cliente_id = $3 AND ativo = true",
    )
    .bind(contact_id)
    .bind(empresa_id)
    .bind(cliente_id)
    .fetch_optional(pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)
}

async fn require_cliente_da_empresa(
    pool: &PgPool,
    cliente_id: Option<i32>,
    empresa_id: i32,
) -> Result<(), String> {
    let Some(cliente_id) = cliente_id else {
        return Ok(());
    };

    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM clientes WHERE id = $1 AND empresa_id = $2 AND ativo = true)",
    )
    .bind(cliente_id)
    .bind(empresa_id)
    .fetch_one(pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;

    if exists {
        Ok(())
    } else {
        Err("O cliente informado não existe, está inativo ou pertence a outra empresa.".to_string())
    }
}

    fn equipment_has_sensitive_financial_input(input: &EquipamentoInput) -> bool {
        input.preco_compra.is_some()
            || input.preco_venda.is_some()
            || input.valor_orcamento.is_some()
            || optional_text(input.prazo_aprovacao.as_deref()).is_some()
    }

    fn equipment_financial_audit_details(action: &str, equipamento_id: Option<i32>, input: &EquipamentoInput) -> String {
        format!(
            "action={}; equipamento_id={}; preco_compra={}; preco_venda={}; valor_orcamento={}; prazo_aprovacao={}",
            action,
            equipamento_id
                .map(|value| value.to_string())
                .unwrap_or_else(|| "novo".to_string()),
            input.preco_compra.is_some(),
            input.preco_venda.is_some(),
            input.valor_orcamento.is_some(),
            optional_text(input.prazo_aprovacao.as_deref()).is_some(),
        )
    }

    async fn require_financial_actor_for_equipment_write(
        equipment_id: Option<i32>,
        input: &EquipamentoInput,
    ) -> Result<Option<SecurityProfileSummary>, String> {
        let normalized_status = normalize_status_key(&input.status);
        let prazo_aprovacao = optional_text(input.prazo_aprovacao.as_deref());

        let mut needs_financial = equipment_has_sensitive_financial_input(input)
            || status_change_requires_sensitive_access(
                &normalized_status,
                input.valor_orcamento,
                prazo_aprovacao.as_deref(),
                None,
            );

        if !needs_financial {
            if let Some(id) = equipment_id {
                let pool = get_pool().await.map_err(|e| e.to_string())?;
                let empresa_id = require_active_session_company_id(&pool).await?;
                let current_status: Option<String> = sqlx::query_scalar(
                    "SELECT status FROM equipamentos WHERE id = $1 AND empresa_id = $2",
                )
                .bind(id)
                .bind(empresa_id)
                .fetch_optional(&pool)
                .await
                .map_err(|e| {
                    error!("Erro ao consultar status atual do equipamento {}: {}", id, e);
                    super::operator_errors::mapear_erro_sql(e)
                })?;

                if let Some(current_status) = current_status {
                    let current_normalized = normalize_status_key(&current_status);
                    if current_normalized != normalized_status
                        && status_change_requires_sensitive_access(&normalized_status, None, None, None)
                    {
                        needs_financial = true;
                    }
                }
            }
        }

        if needs_financial {
            return Ok(Some(require_permission(PERMISSION_FINANCIAL_ACTIONS)?));
        }

        Ok(None)
    }

/// Listar equipamentos com paginação.
/// - `page`: Página atual (começa em 0)
/// - Retorna até PAGE_SIZE itens por página
#[tauri::command]
#[instrument(skip_all, fields(page = page))]
pub async fn listar_equipamentos(
    page: Option<i32>,
    busca: Option<String>,
    status: Option<String>,
    segundo_plano: Option<bool>,
) -> Result<Vec<EquipamentoRow>, String> {
    debug!("Listando equipamentos");
    let pool = get_pool().await.map_err(|e| {
        error!("Erro ao obter pool: {}", e);
        e.to_string()
    })?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;

    let mut connection = pool.acquire().await.map_err(super::operator_errors::mapear_erro_sql)?;
    listar_equipamentos_on_connection(
        &mut connection,
        empresa_id,
        page,
        busca.as_deref(),
        status.as_deref(),
    )
    .await
}

/// Executa a consulta simples de equipamentos na conexão recebida.
/// Os parâmetros de paginação usam o mesmo tipo da consulta paginada para
/// evitar incompatibilidade no cache de prepared statements do PostgreSQL.
pub(crate) async fn listar_equipamentos_on_connection(
    connection: &mut PgConnection,
    empresa_id: i32,
    page: Option<i32>,
    busca: Option<&str>,
    status: Option<&str>,
) -> Result<Vec<EquipamentoRow>, String> {
    let offset = i64::from(page.unwrap_or(0).max(0)) * i64::from(PAGE_SIZE);
    let mut query_builder = sqlx::QueryBuilder::<sqlx::Postgres>::new(EQUIPAMENTO_SELECT);
    // Mesmo filtro da lista de Equipamentos: série, patrimônio, aparelho, cliente cadastrado (nome,
    // razão social, nome fantasia, CPF/CNPJ), responsável e contatos. A busca do Balcão ("Série,
    // nome do cliente, CPF/CNPJ ou telefone") e "Entregar ao cliente" usam esta consulta.
    add_equipment_filters(&mut query_builder, empresa_id, busca, status, None);

    query_builder.push(" ORDER BY id DESC LIMIT ");
    query_builder.push_bind(i64::from(PAGE_SIZE));
    query_builder.push(" OFFSET ");
    query_builder.push_bind(offset);

    let rows = query_builder
        .build_query_as::<EquipamentoRow>()
        .fetch_all(&mut *connection)
        .await
        .map_err(|e| {
            error!("Erro ao listar equipamentos: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    info!("Equipamentos listados: {} itens (página {})", rows.len(), page.unwrap_or(0));
    Ok(rows)
}

/// Uma OS entregue para o faturado de Finanças: a data de saída e o valor que conta.
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct ReceitaOsEntregueRow {
    pub data_saida: Option<String>,
    /// `COALESCE(valor_final, valor_orcamento)`, a mesma regra da ficha do cliente.
    pub valor: Option<f64>,
}

/// Faixa de anos (texto de 4 dígitos) para filtrar datas TEXT em formatos variados: a
/// comparação por prefixo não converte nada, então um valor legado estranho não derruba a
/// consulta (o frontend descarta o que não for data).
pub(crate) fn faixa_de_anos_receita(ano_inicio: i32, ano_fim: i32) -> Result<(String, String), String> {
    if !(1900..=9999).contains(&ano_inicio) || !(1900..=9999).contains(&ano_fim) || ano_inicio > ano_fim {
        return Err("Período inválido para o faturado.".to_string());
    }
    Ok((format!("{ano_inicio:04}"), format!("{ano_fim:04}")))
}

/// Consulta do faturado de Finanças por OS: só `ENTREGUE` com `data_saida` no período. Aprovada,
/// pronta, reprovada ou abandonada não entra. O valor é `valor_final` e, só se ele for nulo, o
/// `valor_orcamento`; zero explícito continua zero. Sem fallback para o custo de verificação.
pub(crate) const SQL_RECEITA_OS_ENTREGUE: &str = "SELECT data_saida,
        COALESCE(valor_final, valor_orcamento)::FLOAT8 AS valor
   FROM equipamentos
  WHERE empresa_id = $1
    AND status = 'ENTREGUE'
    AND data_saida IS NOT NULL
    AND LEFT(BTRIM(data_saida), 4) BETWEEN $2 AND $3";

/// OS entregues da empresa da sessão com saída entre `ano_inicio` e `ano_fim` (inclusive), sem
/// paginação: o faturado de Finanças não pode depender das últimas 50 OS.
#[tauri::command]
#[instrument(skip_all, fields(ano_inicio = ano_inicio, ano_fim = ano_fim))]
pub async fn listar_receita_os_entregue(
    ano_inicio: i32,
    ano_fim: i32,
    segundo_plano: Option<bool>,
) -> Result<Vec<ReceitaOsEntregueRow>, String> {
    super::auth::require_permission_para_leitura(super::auth::PERMISSION_VIEW_EXPENSES, segundo_plano)?;
    let (inicio, fim) = faixa_de_anos_receita(ano_inicio, ano_fim)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;
    sqlx::query_as::<_, ReceitaOsEntregueRow>(SQL_RECEITA_OS_ENTREGUE)
        .bind(empresa_id)
        .bind(inicio)
        .bind(fim)
        .fetch_all(&pool)
        .await
        .map_err(|e| {
            error!("Erro ao listar o faturado das OS: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })
}

/// Datas de uma OS para o "Movimento da bancada" do Início: só o que a contagem usa.
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct MovimentoBancadaRow {
    pub status: String,
    pub data_entrada: Option<String>,
    pub data_saida: Option<String>,
    pub data_reprovacao: Option<String>,
}

/// Entradas, entregas e reprovações da empresa da sessão com alguma dessas datas entre
/// `ano_inicio` e `ano_fim` (inclusive), sem paginação: o Início não pode contar só as
/// últimas 50 OS. O mês no fuso da operação é calculado no frontend (`movimentoDaBancada`).
#[tauri::command]
#[instrument(skip_all, fields(ano_inicio = ano_inicio, ano_fim = ano_fim))]
pub async fn listar_movimento_bancada(
    ano_inicio: i32,
    ano_fim: i32,
    segundo_plano: Option<bool>,
) -> Result<Vec<MovimentoBancadaRow>, String> {
    let (inicio, fim) = faixa_de_anos_receita(ano_inicio, ano_fim)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;
    sqlx::query_as::<_, MovimentoBancadaRow>(
        "SELECT COALESCE(status, '') AS status, data_entrada, data_saida, data_reprovacao
           FROM equipamentos
          WHERE empresa_id = $1
            AND (LEFT(BTRIM(COALESCE(data_entrada, '')), 4) BETWEEN $2 AND $3
              OR LEFT(BTRIM(COALESCE(data_saida, '')), 4) BETWEEN $2 AND $3
              OR LEFT(BTRIM(COALESCE(data_reprovacao, '')), 4) BETWEEN $2 AND $3)",
    )
    .bind(empresa_id)
    .bind(inicio)
    .bind(fim)
    .fetch_all(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao listar o movimento da bancada: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })
}

/// Quantas OS (as mais recentes) a lista resumida do cliente traz.
const LIMITE_EQUIPAMENTOS_CLIENTE: i64 = 200;

/// Lista os equipamentos de um cliente pelo `cliente_id`. Equipamentos antigos sem
/// `cliente_id` entram apenas se o `cliente_nome` gravado for igual (sem diferenciar
/// maiúsculas) a um dos `nomes` informados. Sem `completo`, traz só as 200 OS mais
/// recentes (painel de Clientes, seletor da Nova entrada); com `completo = true`, traz o
/// histórico inteiro, para a tela que soma passagens e serviços por aparelho.
#[tauri::command]
#[instrument(skip_all, fields(cliente_id = cliente_id))]
pub async fn listar_equipamentos_cliente(
    cliente_id: i32,
    nomes: Option<Vec<String>>,
    completo: Option<bool>,
    segundo_plano: Option<bool>,
) -> Result<Vec<EquipamentoRow>, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;
    let mut connection = pool.acquire().await.map_err(super::operator_errors::mapear_erro_sql)?;
    let limite = if completo.unwrap_or(false) { None } else { Some(LIMITE_EQUIPAMENTOS_CLIENTE) };
    listar_equipamentos_cliente_on_connection(&mut connection, empresa_id, cliente_id, nomes.unwrap_or_default(), limite).await
}

fn consulta_equipamentos_cliente(
    empresa_id: i32,
    cliente_id: i32,
    nomes: Vec<String>,
    limite: Option<i64>,
) -> QueryBuilder<Postgres> {
    let nomes: Vec<String> = nomes
        .into_iter()
        .map(|nome| nome.trim().to_lowercase())
        .filter(|nome| !nome.is_empty())
        .collect();
    let mut query_builder = QueryBuilder::<Postgres>::new(EQUIPAMENTO_SELECT);
    query_builder.push(" WHERE empresa_id = ");
    query_builder.push_bind(empresa_id);
    query_builder.push(" AND (cliente_id = ");
    query_builder.push_bind(cliente_id);
    query_builder.push(" OR (cliente_id IS NULL AND LOWER(BTRIM(COALESCE(cliente_nome, ''))) = ANY(");
    query_builder.push_bind(nomes);
    query_builder.push(")))");
    query_builder.push(" ORDER BY id DESC");
    if let Some(limite) = limite {
        query_builder.push(" LIMIT ");
        query_builder.push_bind(limite);
    }
    query_builder
}

pub(crate) async fn listar_equipamentos_cliente_on_connection(
    connection: &mut PgConnection,
    empresa_id: i32,
    cliente_id: i32,
    nomes: Vec<String>,
    limite: Option<i64>,
) -> Result<Vec<EquipamentoRow>, String> {
    let mut query_builder = consulta_equipamentos_cliente(empresa_id, cliente_id, nomes, limite);
    query_builder
        .build_query_as::<EquipamentoRow>()
        .fetch_all(&mut *connection)
        .await
        .map_err(|e| {
            error!("Erro ao listar equipamentos do cliente: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })
}

/// Lista uma página de equipamentos, com contagem aplicada aos mesmos filtros.
#[tauri::command]
#[instrument(skip_all, fields(page = page))]
pub async fn listar_equipamentos_paginados(
    page: Option<i32>,
    busca: Option<String>,
    status: Option<String>,
    ordenacao: Option<String>,
    tecnico: Option<String>,
    entrada_de: Option<String>,
    entrada_ate: Option<String>,
    segundo_plano: Option<bool>,
) -> Result<PaginatedResult<EquipamentoRow>, String> {
    let entrada = PeriodoEntrada::de_entrada(entrada_de, entrada_ate)?;
    let pool = get_pool().await.map_err(|error| error.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;
    let mut connection = pool.acquire().await.map_err(super::operator_errors::mapear_erro_sql)?;
    query_equipment_page_filtered(
        &mut connection,
        empresa_id,
        page,
        busca.as_deref(),
        status.as_deref(),
        tecnico.as_deref(),
        &entrada,
        ordenacao.as_deref(),
        UI_PAGE_SIZE,
    )
    .await
}

/// Quantos equipamentos cada status tem, com a mesma busca e técnico da lista (para os filtros).
#[tauri::command]
#[instrument(skip_all)]
pub async fn contar_equipamentos_por_status(
    busca: Option<String>,
    tecnico: Option<String>,
    entrada_de: Option<String>,
    entrada_ate: Option<String>,
    segundo_plano: Option<bool>,
) -> Result<Vec<ContagemStatusRow>, String> {
    let entrada = PeriodoEntrada::de_entrada(entrada_de, entrada_ate)?;
    let pool = get_pool().await.map_err(|error| error.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;
    let mut query = QueryBuilder::<Postgres>::new("SELECT COALESCE(status, '') AS status, COUNT(*) AS total FROM equipamentos");
    add_equipment_filters(&mut query, empresa_id, busca.as_deref(), None, tecnico.as_deref());
    add_entrada_filter(&mut query, &entrada);
    query.push(" GROUP BY status");
    query
        .build_query_as::<ContagemStatusRow>()
        .fetch_all(&pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)
}

/// Nomes de técnico já gravados nas verificações (o filtro inclui quem não é mais perfil técnico).
#[tauri::command]
#[instrument(skip_all)]
pub async fn listar_nomes_tecnicos_verificacoes(
    segundo_plano: Option<bool>,
) -> Result<Vec<String>, String> {
    let pool = get_pool().await.map_err(|error| error.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;
    sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT TRIM(v.tecnico_nome) FROM verificacoes v
         JOIN equipamentos e ON e.id = v.equipamento_id
         WHERE e.empresa_id = $1 AND NULLIF(TRIM(v.tecnico_nome), '') IS NOT NULL
         ORDER BY 1",
    )
    .bind(empresa_id)
    .fetch_all(&pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)
}

/// Buscar equipamento por ID.
#[tauri::command]
#[instrument(skip_all, fields(id = id))]
pub async fn buscar_equipamento(id: i32, segundo_plano: Option<bool>) -> Result<EquipamentoRow, String> {
    debug!("Buscando equipamento {}", id);
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;

    let query = format!("{} WHERE id = $1 AND empresa_id = $2", EQUIPAMENTO_SELECT);
    let row = sqlx::query_as::<_, EquipamentoRow>(sqlx::AssertSqlSafe(&*query))
        .bind(id)
        .bind(empresa_id)
        .fetch_one(&pool)
        .await
        .map_err(|e| {
            error!("Equipamento {} não encontrado: {}", id, e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    info!("Equipamento {} encontrado", id);
    Ok(row)
}

/// Retorna a linha do tempo operacional e as mudanças de status auditadas.
/// O tenant vem exclusivamente do perfil autenticado; a tela não informa empresa_id.
#[tauri::command]
#[instrument(skip_all, fields(equipamento_id = equipamento_id))]
pub async fn listar_historico_equipamento(
    equipamento_id: i32,
    segundo_plano: Option<bool>,
) -> Result<Vec<EquipamentoHistoricoEvento>, String> {
    let pool = get_pool().await.map_err(|error| error.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;

    let equipamento: Option<(
        Option<String>, String, Option<String>, Option<String>, Option<String>, Option<String>,
        Option<String>, Option<String>,
    )> = sqlx::query_as(
        "SELECT to_char(e.criado_em, 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), e.data_entrada, e.data_aprovacao,
                e.data_reprovacao, e.data_pronto, e.data_saida,
                to_char(v.data_inicio, 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),
                to_char(v.data_fim, 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM equipamentos e
         LEFT JOIN LATERAL (
             SELECT data_inicio, data_fim
             FROM verificacoes
             WHERE equipamento_id = e.id
               AND (empresa_id = e.empresa_id OR empresa_id IS NULL)
             ORDER BY COALESCE(data_fim, data_inicio) DESC, id DESC
             LIMIT 1
         ) v ON true
         WHERE e.id = $1 AND e.empresa_id = $2",
    )
    .bind(equipamento_id)
    .bind(empresa_id)
    .fetch_optional(&pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    let Some((criado_em, data_entrada, data_aprovacao, data_reprovacao, data_pronto, data_saida, verificacao_inicio, verificacao_fim)) = equipamento else {
        return Err("Equipamento não encontrado na empresa do perfil ativo.".to_string());
    };

    let audit_rows: Vec<(String, Option<String>, Option<String>, String)> = sqlx::query_as(
        "SELECT event_type, profile_name, details,
                to_char(created_at, 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
         FROM security_audit_log
         WHERE success = true
           AND event_type IN ('EQUIPMENT_STATUS_UPDATED', 'EQUIPMENT_STATUS_CORRECTED', 'BUDGET_APPROVED', 'BUDGET_REJECTED')
           AND (empresa_id = $1 OR empresa_id IS NULL)
           AND split_part(split_part(COALESCE(details, ''), 'equipamento_id=', 2), ';', 1) = $2
         ORDER BY created_at ASC, id ASC",
    )
    .bind(empresa_id)
    .bind(equipamento_id.to_string())
    .fetch_all(&pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;

    let mut eventos = Vec::new();
    let mut statuses_auditados = HashSet::new();
    for (event_type, profile_name, details, created_at) in audit_rows {
        let details = details.unwrap_or_default();
        let status = audit_detail(&details, "status").unwrap_or_else(|| "APROVADO".to_string());
        let status_anterior = audit_detail(&details, "status_anterior").or_else(|| {
            (event_type == "BUDGET_APPROVED").then(|| "AGUARDANDO_APROVACAO".to_string())
        });
        let motivo = audit_detail(&details, "motivo").unwrap_or_else(|| {
            if event_type == "BUDGET_APPROVED" {
                "Orçamento aprovado pelo cliente.".to_string()
            } else {
                "Transição do fluxo operacional.".to_string()
            }
        });
        statuses_auditados.insert(status.clone());
        eventos.push(EquipamentoHistoricoEvento {
            tipo: if event_type == "EQUIPMENT_STATUS_CORRECTED" {
                "CORRECAO_STATUS".to_string()
            } else {
                "MUDANCA_STATUS".to_string()
            },
            data: created_at,
            data_confiavel: true,
            status_anterior,
            status,
            motivo,
            autor: profile_name,
        });
    }

    let recebido_em = criado_em.or(Some(data_entrada));
    let recebido_referencia = recebido_em.clone();
    let mut adicionar_legado = |status: &str, data: Option<(String, bool)>, motivo: &str| {
        if let Some((data, data_confiavel)) = data {
            if !statuses_auditados.contains(status) {
                eventos.push(EquipamentoHistoricoEvento {
                    tipo: "ETAPA".to_string(),
                    data,
                    data_confiavel,
                    status_anterior: None,
                    status: status.to_string(),
                    motivo: motivo.to_string(),
                    autor: None,
                });
            }
        }
    };
    adicionar_legado("RECEBIDO", recebido_em.map(|data| (data, true)), "Equipamento recebido e cadastrado.");
    adicionar_legado("VERIFICADO", sanitize_legacy_event_date(verificacao_fim, recebido_referencia.as_deref()), "Verificação técnica registrada.");
    adicionar_legado(
        "EM_VERIFICACAO",
        sanitize_legacy_event_date(verificacao_inicio, recebido_referencia.as_deref()),
        "Verificação técnica iniciada.",
    );
    adicionar_legado("APROVADO", sanitize_legacy_event_date(data_aprovacao, recebido_referencia.as_deref()), "Orçamento aprovado pelo cliente.");
    adicionar_legado("REPROVADO", sanitize_legacy_event_date(data_reprovacao, recebido_referencia.as_deref()), "Orçamento reprovado pelo cliente.");
    adicionar_legado("PRONTO", sanitize_legacy_event_date(data_pronto, recebido_referencia.as_deref()), "Serviço concluído; equipamento pronto.");
    adicionar_legado("ENTREGUE", sanitize_legacy_event_date(data_saida, recebido_referencia.as_deref()), "Equipamento entregue ao cliente.");
    eventos.sort_by(|left, right| left.data.cmp(&right.data));
    Ok(eventos)
}

/// Buscar equipamentos por número de série (case-insensitive).
/// Retorna múltiplos registros para o mesmo serial (ciclos de manutenção).
#[tauri::command]
#[instrument(skip_all, fields(serial = %serial))]
pub async fn buscar_equipamentos_por_serial(serial: String) -> Result<Vec<EquipamentoRow>, String> {
    debug!("Buscando equipamentos por serial: {}", serial);
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let query = format!("{} WHERE LOWER(serial_number) = LOWER($1) AND empresa_id = $2 ORDER BY id DESC", EQUIPAMENTO_SELECT);
    let rows = sqlx::query_as::<_, EquipamentoRow>(sqlx::AssertSqlSafe(&*query))
        .bind(serial.trim())
        .bind(empresa_id)
        .fetch_all(&pool)
        .await
        .map_err(|e| {
            error!("Erro ao buscar equipamentos por serial: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })?;
    info!("Equipamentos encontrados para serial {}: {}", serial, rows.len());
    Ok(rows)
}

/// Criar novo equipamento.
pub(super) fn prazo_de_aprovacao_valido(prazo: &str) -> Result<String, String> {
    let prazo = prazo.trim();
    let data = chrono::NaiveDate::parse_from_str(prazo, "%Y-%m-%d").ok();
    if prazo.len() == 10 && !prazo.starts_with("0000")
        && data.is_some_and(|data| data.format("%Y-%m-%d").to_string() == prazo)
    {
        return Ok(prazo.to_string());
    }
    Err("Prazo de aprovação inválido. Use AAAA-MM-DD.".to_string())
}

#[tauri::command]
#[instrument(skip_all, fields(serial = %input.serial_number))]
pub async fn criar_equipamento(input: EquipamentoInput) -> Result<EquipamentoRow, String> {
    debug!("Criando equipamento: {}", input.serial_number);
    let financial_actor = require_financial_actor_for_equipment_write(None, &input).await?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let serial_number = required_text(&input.serial_number, "Número de série")?;
    let defeito_relatado = required_text(input.defeito_relatado.as_deref().unwrap_or(""), "Defeito")?;
    let marca = required_text(&input.marca, "Marca")?;
    let modelo = required_text(&input.modelo, "Modelo")?;
    let tipo = required_text(&input.tipo, "Tipo")?;
    let status = required_text(&normalize_status_key(&input.status), "Status")?;
    reject_direct_approval(&status)?;
    let data_entrada = required_text(&input.data_entrada, "Data de entrada")?;
    let prazo_aprovacao = optional_text(input.prazo_aprovacao.as_deref()).as_deref()
        .map(prazo_de_aprovacao_valido).transpose()?;

    validate_non_negative_i32(input.paginas_impressas, "Páginas impressas")?;
    validate_non_negative_f64(input.preco_compra, "Preço de compra")?;
    validate_non_negative_f64(input.preco_venda, "Preço de venda")?;
    validate_non_negative_f64(input.valor_orcamento, "Valor do orçamento")?;
    require_cliente_da_empresa(&pool, input.cliente_id, empresa_id).await?;
    let responsavel = resolve_responsavel_snapshot(&pool, &input, empresa_id).await?;

    let row = sqlx::query(
        r#"
        INSERT INTO equipamentos (
            serial_number, patrimonio, marca, modelo, tipo, status,
            defeito_relatado, acessorios, acessorios_outros,
            paginas_impressas, tecnologia, conectividade, data_entrada, proprietario,
            preco_compra, preco_venda, observacoes, cliente_id, cliente_nome,
            cliente_telefone, cliente_email, prazo_aprovacao, valor_orcamento,
            empresa_id, responsavel_contato_id, responsavel_nome, responsavel_email,
            responsavel_telefone
        ) VALUES (
            $1, $2, $3, $4, $5, $6, $7, $8, $9, $10,
            $11, $12, $13, $14, $15, $16, $17, $18, $19,
            $20, $21, $22, $23, $24, $25, $26, $27, $28
        ) RETURNING id
        "#,
    )
    .bind(serial_number)
    .bind(optional_text(input.patrimonio.as_deref()))
    .bind(marca)
    .bind(modelo)
    .bind(tipo)
    .bind(status)
    .bind(defeito_relatado)
    .bind(optional_text(input.acessorios.as_deref()))
    .bind(optional_text(input.acessorios_outros.as_deref()))
    .bind(input.paginas_impressas)
    .bind(optional_text(input.tecnologia.as_deref()))
    .bind(optional_text(input.conectividade.as_deref()))
    .bind(data_entrada)
    .bind(optional_text(input.proprietario.as_deref()))
    .bind(input.preco_compra)
    .bind(input.preco_venda)
    .bind(optional_text(input.observacoes.as_deref()))
    .bind(input.cliente_id)
    .bind(optional_text(input.cliente_nome.as_deref()))
    .bind(optional_text(input.cliente_telefone.as_deref()))
    .bind(optional_text(input.cliente_email.as_deref()))
    .bind(prazo_aprovacao)
    .bind(input.valor_orcamento)
    .bind(empresa_id)
    .bind(responsavel.0)
    .bind(responsavel.1)
    .bind(responsavel.2)
    .bind(responsavel.3)
    .fetch_one(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao criar equipamento: {}", e);
        duplicate_equipment_patrimonio_message(&e)
            .unwrap_or_else(|| super::operator_errors::erro_sql_para_operador(&e))
    })?;

    let id: i32 = row.get("id");
    if let Some(actor) = financial_actor.as_ref() {
        record_security_event(
            "EQUIPMENT_FINANCIAL_CREATED",
            Some(actor),
            equipment_financial_audit_details("create", Some(id), &input),
            true,
        )
        .await;
    }
    info!("Equipamento criado: id={}", id);
    buscar_equipamento(id, None).await
}

/// Atualizar equipamento por ID.
#[tauri::command]
#[instrument(skip_all, fields(id = id))]
pub async fn atualizar_equipamento(id: i32, input: EquipamentoInput) -> Result<EquipamentoRow, String> {
    debug!("Atualizando equipamento {}", id);
    let financial_actor = require_financial_actor_for_equipment_write(Some(id), &input).await?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let concurrency_token = required_concurrency_token(input.atualizado_em.as_deref(), "equipamento")?;
    let serial_number = required_text(&input.serial_number, "Número de série")?;
    let defeito_relatado = required_text(input.defeito_relatado.as_deref().unwrap_or(""), "Defeito")?;
    let marca = required_text(&input.marca, "Marca")?;
    let modelo = required_text(&input.modelo, "Modelo")?;
    let tipo = required_text(&input.tipo, "Tipo")?;
    let status = required_text(&normalize_status_key(&input.status), "Status")?;
    reject_direct_approval(&status)?;
    let data_entrada = required_text(&input.data_entrada, "Data de entrada")?;
    let prazo_aprovacao = optional_text(input.prazo_aprovacao.as_deref()).as_deref()
        .map(prazo_de_aprovacao_valido).transpose()?;

    validate_non_negative_i32(input.paginas_impressas, "Páginas impressas")?;
    validate_non_negative_f64(input.preco_compra, "Preço de compra")?;
    validate_non_negative_f64(input.preco_venda, "Preço de venda")?;
    validate_non_negative_f64(input.valor_orcamento, "Valor do orçamento")?;
    require_cliente_da_empresa(&pool, input.cliente_id, empresa_id).await?;
    let responsavel = resolve_responsavel_snapshot(&pool, &input, empresa_id).await?;

    let updated_rows = sqlx::query(
        r#"
        UPDATE equipamentos SET
            serial_number = $1, patrimonio = $2, marca = $3, modelo = $4, tipo = $5, status = $6,
            defeito_relatado = $7, acessorios = $8, acessorios_outros = $9,
            paginas_impressas = $10, tecnologia = $11, conectividade = $12, data_entrada = $13,
            proprietario = $14, preco_compra = $15, preco_venda = $16, observacoes = $17,
            cliente_id = $18, cliente_nome = $19, cliente_telefone = $20, cliente_email = $21,
            prazo_aprovacao = $22, valor_orcamento = $23,
            responsavel_contato_id = $24, responsavel_nome = $25,
            responsavel_email = $26, responsavel_telefone = $27,
            atualizado_em = NOW()
        WHERE id = $28 AND atualizado_em = $29::TIMESTAMPTZ
          AND empresa_id = $30
        "#,
    )
    .bind(serial_number)
    .bind(optional_text(input.patrimonio.as_deref()))
    .bind(marca)
    .bind(modelo)
    .bind(tipo)
    .bind(status)
    .bind(defeito_relatado)
    .bind(optional_text(input.acessorios.as_deref()))
    .bind(optional_text(input.acessorios_outros.as_deref()))
    .bind(input.paginas_impressas)
    .bind(optional_text(input.tecnologia.as_deref()))
    .bind(optional_text(input.conectividade.as_deref()))
    .bind(data_entrada)
    .bind(optional_text(input.proprietario.as_deref()))
    .bind(input.preco_compra)
    .bind(input.preco_venda)
    .bind(optional_text(input.observacoes.as_deref()))
    .bind(input.cliente_id)
    .bind(optional_text(input.cliente_nome.as_deref()))
    .bind(optional_text(input.cliente_telefone.as_deref()))
    .bind(optional_text(input.cliente_email.as_deref()))
    .bind(prazo_aprovacao)
    .bind(input.valor_orcamento)
    .bind(responsavel.0)
    .bind(responsavel.1)
    .bind(responsavel.2)
    .bind(responsavel.3)
    .bind(id)
    .bind(concurrency_token)
    .bind(empresa_id)
    .execute(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao atualizar equipamento {}: {}", id, e);
        duplicate_equipment_patrimonio_message(&e)
            .unwrap_or_else(|| super::operator_errors::erro_sql_para_operador(&e))
    })?
    .rows_affected();

    if updated_rows == 0 {
        return Err(concurrency_conflict_message("o equipamento"));
    }

    if let Some(actor) = financial_actor.as_ref() {
        record_security_event(
            "EQUIPMENT_FINANCIAL_UPDATED",
            Some(actor),
            equipment_financial_audit_details("update", Some(id), &input),
            true,
        )
        .await;
    }

    info!("Equipamento {} atualizado", id);
    buscar_equipamento(id, None).await
}

/// Define o responsável de um equipamento a partir de um contato ativo do cliente da OS.
/// O snapshot (nome/email/telefone) é copiado do contato no momento da operação.
#[tauri::command]
#[instrument(skip_all, fields(equipamento_id = equipamento_id, contato_id = contato_id))]
pub async fn definir_responsavel_equipamento(
    equipamento_id: i32,
    contato_id: i32,
    expected_updated_em: String,
) -> Result<EquipamentoRow, String> {
    debug!("Definindo responsável do equipamento {}", equipamento_id);
    let actor = require_sensitive_access()?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let concurrency_token = required_concurrency_token(Some(expected_updated_em.as_str()), "equipamento")?;

    let cliente_id: Option<i32> = sqlx::query_scalar(
        "SELECT cliente_id FROM equipamentos WHERE id = $1 AND empresa_id = $2",
    )
    .bind(equipamento_id)
    .bind(empresa_id)
    .fetch_optional(&pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?
    .ok_or_else(|| "Equipamento não encontrado.".to_string())?;

    let cliente_id = cliente_id
        .ok_or_else(|| "O equipamento não tem cliente associado; não é possível definir um responsável.".to_string())?;

    let snapshot = buscar_contato_responsavel_ativo(&pool, contato_id, empresa_id, cliente_id).await?;
    let Some((nome, email, telefone)) = snapshot else {
        return Err("Contato responsável não encontrado, inativo ou incompatível com o cliente/empresa.".to_string());
    };

    let updated_rows = sqlx::query(
        r#"
        UPDATE equipamentos SET
            responsavel_contato_id = $1, responsavel_nome = $2,
            responsavel_email = $3, responsavel_telefone = $4,
            atualizado_em = NOW()
        WHERE id = $5 AND atualizado_em = $6::TIMESTAMPTZ
          AND empresa_id = $7
        "#,
    )
    .bind(contato_id)
    .bind(nome)
    .bind(email)
    .bind(telefone)
    .bind(equipamento_id)
    .bind(concurrency_token)
    .bind(empresa_id)
    .execute(&pool)
    .await
    .map_err(|e| {
        error!("Erro ao definir responsável do equipamento {}: {}", equipamento_id, e);
        super::operator_errors::erro_sql_para_operador(&e)
    })?
    .rows_affected();

    if updated_rows == 0 {
        return Err(concurrency_conflict_message("o equipamento"));
    }

    record_security_event(
        "EQUIPMENT_RESPONSIBLE_LINKED",
        Some(&actor),
        format!("equipamento_id={}; contato_id={}", equipamento_id, contato_id),
        true,
    )
    .await;

    info!("Responsável do equipamento {} definido", equipamento_id);
    buscar_equipamento(equipamento_id, None).await
}

/// Deletar equipamento por ID.
#[tauri::command]
#[instrument(skip_all, fields(id = id))]
pub async fn deletar_equipamento(id: i32) -> Result<bool, String> {
    let actor = require_permission(PERMISSION_DELETE_RECORDS)?;
    debug!("Deletando equipamento {}", id);
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;

    let result = sqlx::query("DELETE FROM equipamentos WHERE id = $1 AND empresa_id = $2")
        .bind(id)
        .bind(empresa_id)
        .execute(&pool)
        .await
        .map_err(|e| {
            error!("Erro ao deletar equipamento {}: {}", id, e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    let deleted = result.rows_affected() > 0;
    record_security_event(
        "EQUIPMENT_DELETED",
        Some(&actor),
        format!("equipamento_id={}; deleted={}", id, deleted),
        deleted,
    )
    .await;
    if deleted {
        info!("Equipamento {} deletado", id);
    } else {
        error!("Equipamento {} não encontrado para deleção", id);
    }
    Ok(deleted)
}

/// Atualizar status de equipamento (com atualização automática de datas).
/// Cada transição de status atualiza a data correspondente.
#[tauri::command]
#[instrument(skip_all, fields(id = id, status = %novo_status))]
pub async fn atualizar_status_equipamento(
    id: i32,
    novo_status: String,
    valor_orcamento: Option<f64>,
    prazo_aprovacao: Option<String>,
    valor_final: Option<f64>,
    expected_updated_em: Option<String>,
    motivo_correcao: Option<String>,
) -> Result<EquipamentoRow, String> {
    validate_non_negative_f64(valor_orcamento, "Valor do orçamento")?;
    validate_non_negative_f64(valor_final, "Valor final")?;
    let concurrency_token = required_concurrency_token(expected_updated_em.as_deref(), "equipamento")?;
    let normalized_status = normalize_status_key(&novo_status);
    reject_direct_approval(&normalized_status)?;
    let prazo_aprovacao_value = optional_text(prazo_aprovacao.as_deref()).as_deref()
        .map(prazo_de_aprovacao_valido).transpose()?;
    let motivo_correcao_value = optional_text(motivo_correcao.as_deref());
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let current: Option<(String, Option<f64>)> = sqlx::query_as(
        "SELECT COALESCE(status, ''), valor_orcamento::FLOAT8 FROM equipamentos WHERE id = $1 AND empresa_id = $2",
    )
        .bind(id)
        .bind(empresa_id)
        .fetch_optional(&pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    let (current_status, valor_orcamento_persistido) =
        current.ok_or_else(|| "Equipamento não encontrado.".to_string())?;
    reject_zero_quote_total(valor_orcamento, valor_orcamento_persistido, &normalized_status)?;
    let normalized_current_status = normalize_status_key(&current_status);
    let is_regular = is_regular_status_transition(&normalized_current_status, &normalized_status);
    let is_correction = !is_regular && is_status_correction(&normalized_current_status, &normalized_status);
    if !is_regular && !is_correction {
        return Err("Transição de status inválida para este equipamento.".to_string());
    }
    if is_correction && motivo_correcao_value.is_none() {
        return Err("Informe o motivo da correção de status.".to_string());
    }
    let financial_actor = if is_correction || status_change_requires_sensitive_access(
        &normalized_status,
        valor_orcamento,
        prazo_aprovacao_value.as_deref(),
        valor_final,
    ) {
        if status_change_allows_quote_preparation(
            &normalized_current_status,
            &normalized_status,
            is_correction,
            valor_final,
        ) {
            Some(require_any_permission(&[PERMISSION_FINANCIAL_ACTIONS, PERMISSION_PREPARE_QUOTES])?)
        } else {
            Some(require_permission(PERMISSION_FINANCIAL_ACTIONS)?)
        }
    } else {
        None
    };

    debug!("Atualizando status do equipamento {} para {}", id, normalized_status);
    // Determinar qual campo de data atualizar baseado no novo status
    let date_field = status_date_field(&normalized_status);

    let query = if let Some(date_field) = date_field {
        format!(
            "UPDATE equipamentos SET status = $1, {} = NOW(), valor_orcamento = COALESCE($2, valor_orcamento), prazo_aprovacao = COALESCE($3, prazo_aprovacao), valor_final = COALESCE($4, valor_final), atualizado_em = NOW() WHERE id = $5 AND atualizado_em = $6::TIMESTAMPTZ AND empresa_id = $7",
            date_field
        )
    } else {
        "UPDATE equipamentos SET status = $1, valor_orcamento = COALESCE($2, valor_orcamento), prazo_aprovacao = COALESCE($3, prazo_aprovacao), valor_final = COALESCE($4, valor_final), atualizado_em = NOW() WHERE id = $5 AND atualizado_em = $6::TIMESTAMPTZ AND empresa_id = $7".to_string()
    };

    let updated_rows = sqlx::query(sqlx::AssertSqlSafe(&*query))
        .bind(&normalized_status)
        .bind(valor_orcamento)
        .bind(prazo_aprovacao_value.clone())
        .bind(valor_final)
        .bind(id)
        .bind(concurrency_token)
        .bind(empresa_id)
        .execute(&pool)
        .await
        .map_err(|e| {
            error!("Erro ao atualizar status do equipamento {}: {}", id, e);
            super::operator_errors::mapear_erro_sql(e)
        })?
        .rows_affected();

    if updated_rows == 0 {
        return Err(concurrency_conflict_message("o equipamento"));
    }

    let audit_actor = financial_actor.or_else(|| {
        current_session_profile()
            .ok()
            .flatten()
            .map(|(_, profile)| profile)
    });
    let motivo_auditoria = motivo_correcao_value
        .as_deref()
        .unwrap_or("Transição do fluxo operacional.")
        .replace(';', ",");
    record_security_event(
        if is_correction { "EQUIPMENT_STATUS_CORRECTED" } else { "EQUIPMENT_STATUS_UPDATED" },
        audit_actor.as_ref(),
        format!(
            "equipamento_id={}; status_anterior={}; status={}; correcao={}; motivo={}; valor_orcamento={}; prazo_aprovacao={}; valor_final={}",
            id,
            normalized_current_status,
            normalized_status,
            is_correction,
            motivo_auditoria,
            valor_orcamento.is_some(),
            prazo_aprovacao_value.is_some(),
            valor_final.is_some(),
        ),
        true,
    )
    .await;

    info!("Status do equipamento {} atualizado para {}", id, normalized_status);
    buscar_equipamento(id, None).await
}

/// Aprova um orçamento atualizando pagamento, status e data de aprovação na
/// mesma transação. A verificação e o equipamento são sempre conferidos no
/// mesmo tenant; falhas de concorrência deixam ambos inalterados.
#[tauri::command]
#[instrument(skip_all, fields(equipamento_id = input.equipamento_id))]
pub async fn aprovar_orcamento(input: AprovarOrcamentoInput) -> Result<EquipamentoRow, String> {
    if input.equipamento_id <= 0 {
        return Err("Equipamento inválido".to_string());
    }
    let concurrency_token = required_concurrency_token(
        Some(input.expected_updated_em.as_str()),
        "equipamento",
    )?;
    let (payment_code, payment_detail) = normalize_forma_pagamento(
        Some(&input.pagamento.codigo),
        input.pagamento.detalhe.as_deref(),
    )?;
    let actor = require_any_permission(&[PERMISSION_FINANCIAL_ACTIONS, PERMISSION_PREPARE_QUOTES])?;
    let pool = get_pool().await.map_err(|error| error.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    if input.empresa_id != empresa_id { return Err("Empresa diferente do perfil autenticado.".to_string()); }
    let mut tx = pool.begin().await.map_err(|error| {
        error!("Erro ao iniciar transação de aprovação do equipamento {}: {}", input.equipamento_id, error);
        super::operator_errors::mapear_erro_sql(error)
    })?;

    let equipment: Option<(String, String, Option<f64>)> = sqlx::query_as(
        "SELECT COALESCE(status, ''), atualizado_em::TEXT, valor_orcamento::FLOAT8
         FROM equipamentos
         WHERE id = $1 AND empresa_id = $2
         FOR UPDATE",
    )
    .bind(input.equipamento_id)
    .bind(empresa_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;

    let Some((current_status, _current_updated_em, equipment_total)) = equipment else {
        return Err("Equipamento não encontrado na empresa do perfil autenticado.".to_string());
    };
    if normalize_status_key(&current_status) != "AGUARDANDO_APROVACAO" {
        return Err("Somente orçamentos aguardando aprovação podem ser aprovados.".to_string());
    }

    let conflicting_verification: Option<i32> = sqlx::query_scalar(
        "SELECT id
         FROM verificacoes
         WHERE equipamento_id = $1 AND empresa_id IS NOT NULL AND empresa_id <> $2
         ORDER BY id DESC
         LIMIT 1
         FOR UPDATE",
    )
    .bind(input.equipamento_id)
    .bind(empresa_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    if conflicting_verification.is_some() {
        return Err("A verificação técnica pertence a outra empresa e não pode ser usada nesta aprovação.".to_string());
    }

    let verification: Option<(i32, Option<i32>, Option<String>, Option<String>, Option<f64>)> = sqlx::query_as(
        "SELECT id, empresa_id, servicos_necessarios, pecas_necessarias, custo_total::FLOAT8
         FROM verificacoes
         WHERE equipamento_id = $1 AND (empresa_id = $2 OR empresa_id IS NULL)
         ORDER BY (empresa_id = $2) DESC, id DESC
         LIMIT 1
         FOR UPDATE",
    )
    .bind(input.equipamento_id)
    .bind(empresa_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;

    let Some((verification_id, verification_empresa_id, servicos_json, pecas_json, total_original)) = verification else {
        return Err("Não é possível aprovar sem uma verificação técnica.".to_string());
    };
    let servicos = parse_servicos(servicos_json.as_deref().unwrap_or("[]"))?;
    let aprovado = input.aprovado.unwrap_or(!input.servicos_aprovados.is_empty());
    if aprovado && !servicos.is_empty() && input.servicos_aprovados.is_empty() {
        return Err("Selecione ao menos um serviço para aprovar este orçamento.".to_string());
    }
    if !aprovado && !input.servicos_aprovados.is_empty() {
        return Err("Uma reprovação não pode conter serviços aprovados.".to_string());
    }
    let itens = normalizar_servicos(servicos_json.as_deref().unwrap_or("[]"))?;
    let vinculadas: HashSet<String> = itens.iter().flat_map(|s| {
        let id = s.get("id").and_then(|v| v.as_str()).unwrap_or("");
        s.get("pecas").and_then(|v| v.as_array()).into_iter().flatten().map(move |p| {
            format!("{}:{}", id, p.get("produto_id").and_then(|v| v.as_i64()).unwrap_or(0))
        })
    }).collect();
    let pecas_antigas: Vec<serde_json::Value> = serde_json::from_str(pecas_json.as_deref().unwrap_or("[]"))
        .map_err(|_| "Peças do orçamento inválidas.".to_string())?;
    if !input.servicos_aprovados.is_empty() && pecas_antigas.iter().any(|p| !p.get("id").and_then(|v| v.as_str()).is_some_and(|id| vinculadas.contains(id))) {
        return Err("Há peças antigas sem serviço vinculado. Use Alterar Orçamento para vinculá-las antes da aprovação.".to_string());
    }
    super::orcamento_decisao::conferir_e_aplicar_resposta(
        &mut tx,
        empresa_id,
        input.equipamento_id,
        aprovado,
        input.resposta_esperada_id,
        input.motivo_divergencia.as_deref(),
        actor.id,
    )
    .await?;
    aplicar_decisoes(&mut tx, empresa_id, verification_id, &servicos, &input.servicos_aprovados).await?;
    let novo_status = if aprovado { "APROVADO" } else { "REPROVADO" };
    let todos = itens;
    let selecionados: HashSet<&str> = input.servicos_aprovados.iter().map(String::as_str).collect();
    let mut aceitos: Vec<serde_json::Value> = todos.into_iter().filter(|servico| {
        servico.get("id").and_then(|id| id.as_str()).is_some_and(|id| selecionados.contains(id))
    }).collect();
    let mut pecas_aceitas = Vec::new();
    let mut total = 0.0_f64;
    for servico in &aceitos {
        total += servico.get("valor").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if let Some(pecas) = servico.get("pecas").and_then(|v| v.as_array()) {
            for peca in pecas {
                let quantidade = peca.get("quantidade").and_then(|v| v.as_i64()).unwrap_or(0);
                let unitario = peca.get("valor_unitario").and_then(|v| v.as_f64()).unwrap_or(0.0);
                total += quantidade as f64 * unitario;
                pecas_aceitas.push(serde_json::json!({
                    "id": format!("{}:{}", servico.get("id").and_then(|v| v.as_str()).unwrap_or(""), peca.get("produto_id").and_then(|v| v.as_i64()).unwrap_or(0)),
                    "nome": peca.get("nome").and_then(|v| v.as_str()).unwrap_or("Peça"),
                    "quantidade": quantidade,
                    "valorUnitario": unitario,
                    "valorTotal": quantidade as f64 * unitario,
                }));
            }
        }
    }
    if aprovado && servicos.is_empty() {
        total = equipment_total.filter(|value| *value > 0.0)
            .or(total_original.filter(|value| *value > 0.0))
            .or(equipment_total)
            .or(total_original)
            .unwrap_or(total);
    } else if aprovado && selecionados.len() == servicos.len() {
        total = total_original.filter(|value| *value > 0.0).unwrap_or(total);
    }
    if aprovado && servicos.is_empty() {
        pecas_aceitas = pecas_antigas.clone();
    }
    if !aprovado {
        aceitos = normalizar_servicos(servicos_json.as_deref().unwrap_or("[]"))?;
        pecas_aceitas = pecas_antigas;
        total = equipment_total
            .filter(|value| *value > 0.0)
            .or(total_original.filter(|value| *value > 0.0))
            .or(equipment_total)
            .or(total_original)
            .unwrap_or(0.0);
    }
    if !total.is_finite() || total < 0.0 { return Err("Total aprovado inválido.".to_string()); }

    let payment_updated_rows = sqlx::query(
        "UPDATE verificacoes
         SET forma_pagamento_codigo = $1, forma_pagamento_detalhe = $2,
             empresa_id = COALESCE(empresa_id, $5),
             servicos_orcamento_original = servicos_necessarios::jsonb,
             pecas_orcamento_original = pecas_necessarias::jsonb,
             valor_orcamento_original = custo_total,
             servicos_necessarios = $6, pecas_necessarias = $7, custo_total = $8
         WHERE id = $3 AND equipamento_id = $4
           AND (empresa_id = $5 OR empresa_id IS NULL)",
    )
    .bind(payment_code.as_deref())
    .bind(payment_detail.as_deref())
    .bind(verification_id)
    .bind(input.equipamento_id)
    .bind(empresa_id)
    .bind(serde_json::to_string(&aceitos).map_err(|e| e.to_string())?)
    .bind(serde_json::to_string(&pecas_aceitas).map_err(|e| e.to_string())?)
    .bind(total)
    .execute(&mut *tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?
    .rows_affected();

    if payment_updated_rows != 1 {
        return Err("A verificação técnica mudou durante a aprovação. Recarregue os dados e tente novamente.".to_string());
    }

    let updated_rows = sqlx::query(
        "UPDATE equipamentos
         SET status = $4, valor_orcamento = $5,
             data_aprovacao = CASE WHEN $4 = 'APROVADO' THEN NOW()::TEXT ELSE data_aprovacao END,
             data_reprovacao = CASE WHEN $4 = 'REPROVADO' THEN NOW()::TEXT ELSE data_reprovacao END,
             atualizado_em = NOW()
         WHERE id = $1 AND empresa_id = $2 AND atualizado_em = $3::TIMESTAMPTZ",
    )
    .bind(input.equipamento_id)
    .bind(empresa_id)
    .bind(&concurrency_token)
    .bind(novo_status)
    .bind(total)
    .execute(&mut *tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?
    .rows_affected();

    if updated_rows == 0 {
        return Err(concurrency_conflict_message("o orçamento"));
    }

    tx.commit().await.map_err(|error| {
        error!("Erro ao confirmar aprovação do equipamento {}: {}", input.equipamento_id, error);
        super::operator_errors::mapear_erro_sql(error)
    })?;

    record_security_event(
        if aprovado { "BUDGET_APPROVED" } else { "BUDGET_REJECTED" },
        Some(&actor),
        format!(
            "empresa_id={}; equipamento_id={}; verificacao_id={}; pagamento_codigo={}; status_anterior=AGUARDANDO_APROVACAO; status={}; motivo={}; servicos_aprovados={}; verificacao_legada_regularizada={}; motivo_divergencia_cliente={}",
            empresa_id,
            input.equipamento_id,
            verification_id,
            payment_code.as_deref().unwrap_or(""),
            novo_status,
            if aprovado { "Orçamento aprovado pelo cliente." } else { "Orçamento reprovado pelo cliente." },
            selecionados.len(),
            verification_empresa_id.is_none(),
            motivo_divergencia_auditoria(input.motivo_divergencia.as_deref()),
        ),
        true,
    )
    .await;

    let query = format!("{} WHERE id = $1 AND empresa_id = $2", EQUIPAMENTO_SELECT);
    sqlx::query_as::<_, EquipamentoRow>(sqlx::AssertSqlSafe(query))
        .bind(input.equipamento_id)
        .bind(empresa_id)
        .fetch_one(&pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periodo_de_entrada_valida_formato_e_ordem() {
        assert_eq!(PeriodoEntrada::de_entrada(None, Some(" ".into())).unwrap(), PeriodoEntrada::default());
        let p = PeriodoEntrada::de_entrada(Some("2026-11-01".into()), Some("2026-11-30".into())).unwrap();
        assert_eq!(p.de.as_deref(), Some("2026-11-01"));
        assert_eq!(p.ate.as_deref(), Some("2026-11-30"));
        assert!(PeriodoEntrada::de_entrada(Some("2026-11-30".into()), Some("2026-11-01".into())).is_err());
        assert!(PeriodoEntrada::de_entrada(Some("01/11/2026".into()), None).is_err());
        assert!(PeriodoEntrada::de_entrada(Some("2026-13-01".into()), None).is_err());
        assert!(PeriodoEntrada::de_entrada(Some("2026-02-31".into()), None).is_err());
        assert!(PeriodoEntrada::de_entrada(Some("2026-02-29".into()), None).is_err());
        assert!(PeriodoEntrada::de_entrada(Some("2028-02-29".into()), None).is_ok());
        assert!(PeriodoEntrada::de_entrada(Some("2026-11-01'; --".into()), None).is_err());
    }

    #[test]
    fn periodo_de_entrada_entra_no_sql_como_parametro() {
        let mut q = QueryBuilder::<Postgres>::new("SELECT 1 FROM equipamentos WHERE true");
        add_entrada_filter(&mut q, &PeriodoEntrada { de: Some("2026-11-01".into()), ate: Some("2026-11-30".into()) });
        let sql = q.sql().as_str().to_string();
        assert!(sql.contains(">= $1") && sql.contains("<= $2"));
        assert!(!sql.contains("2026-11"));
        let mut vazio = QueryBuilder::<Postgres>::new("SELECT 1");
        add_entrada_filter(&mut vazio, &PeriodoEntrada::default());
        assert_eq!(vazio.sql().as_str(), "SELECT 1");
    }

    #[test]
    fn faixa_de_anos_do_faturado_e_texto_de_quatro_digitos() {
        assert_eq!(faixa_de_anos_receita(2024, 2027), Ok(("2024".to_string(), "2027".to_string())));
        assert!(faixa_de_anos_receita(2027, 2024).is_err());
        assert!(faixa_de_anos_receita(99, 2024).is_err());
        assert!(faixa_de_anos_receita(2024, 10_000).is_err());
    }

    #[test]
    fn receita_das_os_so_entregues_pela_saida_com_valor_final_primeiro() {
        let sql = SQL_RECEITA_OS_ENTREGUE;
        assert!(sql.contains("status = 'ENTREGUE'"), "{sql}");
        assert!(sql.contains("data_saida IS NOT NULL"), "{sql}");
        assert!(sql.contains("COALESCE(valor_final, valor_orcamento)"), "{sql}");
        assert!(!sql.contains("data_aprovacao"), "aprovada não entra no faturado: {sql}");
        assert!(!sql.contains("verificacoes"), "sem fallback para o custo de verificação: {sql}");
    }

    #[test]
    fn historico_completo_do_cliente_nao_tem_limite() {
        let resumida = consulta_equipamentos_cliente(1, 7, vec!["Oficina".into()], Some(LIMITE_EQUIPAMENTOS_CLIENTE));
        let sql = resumida.sql().as_str().to_string();
        assert!(sql.contains("WHERE empresa_id = $1"), "{sql}");
        assert!(sql.trim_end().ends_with("ORDER BY id DESC LIMIT $4"), "{sql}");

        let completa = consulta_equipamentos_cliente(1, 7, vec!["Oficina".into()], None);
        let sql = completa.sql().as_str().to_string();
        assert!(sql.contains("WHERE empresa_id = $1"), "{sql}");
        assert!(sql.trim_end().ends_with("ORDER BY id DESC"), "{sql}");
    }

    #[test]
    fn filtro_aceita_um_ou_varios_status() {
        assert!(status_filtrados(None).is_empty());
        assert!(status_filtrados(Some("TODOS")).is_empty());
        assert_eq!(status_filtrados(Some("Recebido")), vec!["RECEBIDO"]);
        assert_eq!(
            status_filtrados(Some("EM_VERIFICACAO, RECEBIDO,,RECEBIDO")),
            vec!["EM_VERIFICACAO", "RECEBIDO"]
        );
    }

    #[test]
    fn motivo_divergencia_vai_para_auditoria_sem_quebrar_os_detalhes() {
        let detalhes = format!("status=APROVADO; motivo_divergencia_cliente={}", motivo_divergencia_auditoria(Some("  Cliente ligou;\n confirmou  ")));
        assert_eq!(audit_detail(&detalhes, "motivo_divergencia_cliente").as_deref(), Some("Cliente ligou confirmou"));
        assert_eq!(motivo_divergencia_auditoria(None), "");
        assert_eq!(motivo_divergencia_auditoria(Some(&"x".repeat(500))).chars().count(), 300);
    }

    #[test]
    fn p0_sensitive_status_gate_flags_status_only_changes_on_update() {
        assert!(!status_change_requires_sensitive_access("ENTREGUE", None, None, None));
        assert!(!status_change_requires_sensitive_access("EM_VERIFICACAO", None, None, None));
    }

    #[test]
    fn status_correction_is_limited_to_the_rework_paths() {
        assert!(is_status_correction("PRONTO", "AGUARDANDO_APROVACAO"));
        assert!(is_regular_status_transition("PRONTO", "ENTREGUE"));
        assert!(is_regular_status_transition("REPROVADO", "AGUARDANDO_APROVACAO"));
        assert!(!is_status_correction("ENTREGUE", "PRONTO"));
    }

    #[test]
    fn p0_sensitive_equipment_write_detects_financial_payload() {
        let mut input = EquipamentoInput::default();
        assert!(!equipment_has_sensitive_financial_input(&input));

        input.preco_compra = Some(10.0);
        assert!(equipment_has_sensitive_financial_input(&input));

        input.preco_compra = None;
        input.prazo_aprovacao = Some("2026-04-16".to_string());
        assert!(equipment_has_sensitive_financial_input(&input));
    }

    #[test]
    fn p0_sensitive_status_gate_flags_financial_status_or_values() {
        assert!(status_change_requires_sensitive_access("APROVADO", None, None, None));
        assert!(status_change_requires_sensitive_access(
            "RECEBIDO",
            Some(99.0),
            None,
            None,
        ));
        assert!(!status_change_requires_sensitive_access("RECEBIDO", None, None, None));
    }

    #[test]
    fn quote_preparation_allows_only_verified_to_awaiting_approval_without_final_value() {
        assert!(status_change_allows_quote_preparation("VERIFICADO", "AGUARDANDO_APROVACAO", false, None));
        assert!(status_change_allows_quote_preparation("REPROVADO", "AGUARDANDO_APROVACAO", false, None));
        assert!(status_change_allows_quote_preparation("ORCAMENTO_VENCIDO", "AGUARDANDO_APROVACAO", false, None));
        assert!(status_change_allows_quote_preparation("AGUARDANDO_APROVACAO", "REPROVADO", false, None));
        assert!(!status_change_allows_quote_preparation("REPROVADO", "AGUARDANDO_APROVACAO", true, None));
        assert!(!status_change_allows_quote_preparation("ORCAMENTO_VENCIDO", "AGUARDANDO_APROVACAO", false, Some(0.0)));
        assert!(status_change_requires_sensitive_access("ENTREGUE", None, None, Some(0.0)));
        assert!(status_change_requires_sensitive_access("ABANDONADO", None, None, None));
        assert!(!status_change_requires_sensitive_access("PRONTO", None, None, None));
        assert!(status_change_allows_quote_preparation("AGUARDANDO_APROVACAO", "AGUARDANDO_APROVACAO", false, None));
        assert!(!status_change_allows_quote_preparation("VERIFICADO", "AGUARDANDO_APROVACAO", true, None));
        assert!(!status_change_allows_quote_preparation("VERIFICADO", "AGUARDANDO_APROVACAO", false, Some(10.0)));
        assert!(!status_change_allows_quote_preparation("VERIFICADO", "APROVADO", false, None));
        assert!(!status_change_allows_quote_preparation("VERIFICADO", "REPROVADO", false, None));
        assert!(!status_change_allows_quote_preparation("VERIFICADO", "ENTREGUE", false, None));
        assert!(!status_change_allows_quote_preparation("EM_VERIFICACAO", "AGUARDANDO_APROVACAO", false, None));
    }

    #[test]
    fn p1_equipment_status_normalization_supports_legacy_labels() {
        assert_eq!(normalize_status_key("Recebido"), "RECEBIDO");
        assert_eq!(normalize_status_key("Em Verificação"), "EM_VERIFICACAO");
        assert_eq!(normalize_status_key("Orçamento Vencido"), "ORCAMENTO_VENCIDO");
    }

    #[test]
    fn verification_timestamp_is_only_recorded_when_verification_is_finished() {
        assert_eq!(status_date_field("VERIFICADO"), Some("data_verificacao"));
        assert_eq!(status_date_field("EM_VERIFICACAO"), None);
        assert_eq!(status_date_field("EM_MANUTENCAO"), None);
    }

    #[test]
    fn legacy_history_does_not_display_an_event_before_receipt() {
        let received = "2026-09-10T15:32:51.000000Z";
        let sanitized = sanitize_legacy_event_date(
            Some("2026-09-10T14:13:22.000000Z".to_string()),
            Some(received),
        );

        assert_eq!(sanitized, Some((received.to_string(), false)));
    }

    #[test]
    fn valid_history_timestamp_is_preserved() {
        let event = "2026-09-10T16:13:22.000000Z";
        let sanitized = sanitize_legacy_event_date(
            Some(event.to_string()),
            Some("2026-09-10T15:32:51.000000Z"),
        );

        assert_eq!(sanitized, Some((event.to_string(), true)));
    }

    #[test]
    fn p1_equipment_financial_validation_rejects_negative_values() {
        assert!(validate_non_negative_f64(Some(-1.0), "Valor do orçamento")
            .unwrap_err()
            .contains("negativo"));
        assert!(validate_non_negative_i32(Some(-1), "Páginas impressas")
            .unwrap_err()
            .contains("negativo"));
        assert!(validate_non_negative_f64(Some(0.0), "Valor do orçamento").is_ok());
        assert!(reject_zero_quote_total(Some(0.0), Some(150.0), "AGUARDANDO_APROVACAO").is_err());
        assert!(reject_zero_quote_total(Some(10.0), Some(0.0), "AGUARDANDO_APROVACAO").is_ok());
        assert!(reject_zero_quote_total(None, Some(150.0), "AGUARDANDO_APROVACAO").is_ok());
        assert!(reject_zero_quote_total(None, Some(0.0), "AGUARDANDO_APROVACAO").is_err());
        assert!(reject_zero_quote_total(None, None, "AGUARDANDO_APROVACAO").is_err());
        assert!(reject_zero_quote_total(Some(0.0), None, "RECEBIDO").is_ok());
        assert!(reject_zero_quote_total(None, None, "RECEBIDO").is_ok());
    }

    #[test]
    fn direct_approval_is_rejected_without_payment_transaction() {
        assert!(reject_direct_approval("APROVADO").is_err());
        assert!(reject_direct_approval("AGUARDANDO_APROVACAO").is_ok());
    }

    #[test]
    fn status_history_extracts_reason_without_exposing_other_fields() {
        let details = "equipamento_id=42; status_anterior=PRONTO; status=EM_MANUTENCAO; motivo=Falha no teste final; pagamento_codigo=PIX";
        assert_eq!(audit_detail(details, "status").as_deref(), Some("EM_MANUTENCAO"));
        assert_eq!(audit_detail(details, "motivo").as_deref(), Some("Falha no teste final"));
        assert_eq!(audit_detail(details, "destinatario"), None);
    }

    #[test]
    fn duplicate_patrimonio_is_mapped_to_a_functional_message() {
        let error = sqlx::Error::Protocol(
            "AUTOOS_PATRIMONIO_SERIAL_CONFLICT: patrimônio já associado".to_string(),
        );

        let message = duplicate_equipment_patrimonio_message(&error)
            .expect("conflito de patrimônio deve ser reconhecido");
        assert!(message.contains("outro número de série"));
    }

    #[test]
    fn equipment_order_is_whitelisted_and_defaults_to_recent_changes() {
        assert!(equipment_order_clause(None).contains("atualizado_em"));
        assert!(equipment_order_clause(None).contains("ultima_atividade_cliente_em"));
        assert_eq!(equipment_order_clause(Some("CADASTRO_RECENTE")), " ORDER BY criado_em DESC NULLS LAST, id DESC");
        assert_eq!(equipment_order_clause(Some("id; DROP TABLE equipamentos")), equipment_order_clause(None));
    }
}

#[cfg(test)]
#[test]
fn prazo_exige_data_real_no_formato_iso() {
    assert_eq!(prazo_de_aprovacao_valido(" 2028-02-29 ").unwrap(), "2028-02-29");
    for invalido in ["2026-13-45", "2026-02-29", "2026-2-09", "0000-01-01", "2026-11-22T00:00:00"] {
        assert!(prazo_de_aprovacao_valido(invalido).is_err(), "{invalido}");
    }
}
