//! ╔══════════════════════════════════════════════════════════════╗
//! ║  commands/comunicacoes.rs — Histórico de Comunicações        ║
//! ╠══════════════════════════════════════════════════════════════╣
//! ║  - registrar_comunicacao: INSERT nova comunicação            ║
//! ║  - listar_comunicacoes: Lista por equipamento_id             ║
//! ╚══════════════════════════════════════════════════════════════╝

use super::auth::{require_active_session_company_id, require_active_session_company_id_without_touch};
use crate::commands::types::{ComunicacaoInput, ComunicacaoRow, COMUNICACAO_SELECT};
use crate::db::get_pool;
use tracing::{debug, error, info, instrument};

/// Registrar nova comunicação (email ou WhatsApp).
#[tauri::command]
#[instrument(skip_all, fields(equipamento_id = input.equipamento_id, tipo = %input.tipo, canal = %input.canal))]
pub async fn registrar_comunicacao(input: ComunicacaoInput) -> Result<ComunicacaoRow, String> {
    debug!("Registrando comunicação {} via {} para equipamento {}", 
           input.tipo, input.canal, input.equipamento_id);
    let pool = get_pool().await.map_err(|e| e.to_string())?;

    let empresa_id = require_active_session_company_id(&pool).await?;

    registrar_comunicacao_da_empresa(&pool, input, empresa_id).await
}

async fn registrar_comunicacao_da_empresa<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    input: ComunicacaoInput,
    empresa_id: i32,
) -> Result<ComunicacaoRow, String> {
    let query = format!(
        r#"WITH comunicacoes AS (
            INSERT INTO comunicacoes (
                empresa_id, equipamento_id, tipo, canal, destinatario, contato,
                assunto, mensagem, anexos, enviado, data_envio, erro
            )
            SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10,
                   CASE WHEN $10 = true THEN NOW() ELSE NULL END, $11
            FROM equipamentos WHERE id = $2 AND empresa_id = $1
            RETURNING *
        ) {COMUNICACAO_SELECT}"#
    );
    let comunicacao = sqlx::query_as::<_, ComunicacaoRow>(sqlx::AssertSqlSafe(query))
        .bind(empresa_id)
        .bind(input.equipamento_id)
        .bind(&input.tipo)
        .bind(&input.canal)
        .bind(&input.destinatario)
        .bind(&input.contato)
        .bind(&input.assunto)
        .bind(&input.mensagem)
        .bind(&input.anexos)
        .bind(input.enviado.unwrap_or(false))
        .bind(&input.erro)
        .fetch_optional(executor)
        .await
        .map_err(|e| {
            error!("Erro ao registrar comunicação: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })?
        .ok_or_else(|| "Equipamento não encontrado.".to_string())?;

    info!("Comunicação registrada: id={}", comunicacao.id);
    Ok(comunicacao)
}

/// Listar comunicações de um equipamento (ordenadas por data decrescente).
#[tauri::command]
#[instrument(skip_all, fields(equipamento_id = equipamento_id))]
pub async fn listar_comunicacoes(equipamento_id: i32) -> Result<Vec<ComunicacaoRow>, String> {
    debug!("Listando comunicações do equipamento {}", equipamento_id);
    let pool = get_pool().await.map_err(|e| {
        error!("Erro ao obter pool: {}", e);
        e.to_string()
    })?;

    let empresa_id = require_active_session_company_id_without_touch(&pool).await?;

    listar_comunicacoes_da_empresa(&pool, equipamento_id, empresa_id).await
}

async fn listar_comunicacoes_da_empresa<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    equipamento_id: i32,
    empresa_id: i32,
) -> Result<Vec<ComunicacaoRow>, String> {
    let query = format!(
        "{} WHERE equipamento_id = $1 AND (empresa_id = $2 OR empresa_id IS NULL)
         AND EXISTS (SELECT 1 FROM equipamentos WHERE id = $1 AND empresa_id = $2)
         ORDER BY criado_em DESC",
        COMUNICACAO_SELECT
    );

    let rows = sqlx::query_as::<_, ComunicacaoRow>(sqlx::AssertSqlSafe(&*query))
        .bind(equipamento_id)
        .bind(empresa_id)
        .fetch_all(executor)
        .await
        .map_err(|e| {
            error!("Erro ao listar comunicações: {}", e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    info!("Comunicações do equipamento {}: {} itens", equipamento_id, rows.len());
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::{Connection, PgConnection};

    #[tokio::test]
    async fn comunicacoes_so_gravam_e_listam_na_empresa_da_os() {
        let Ok(url) = std::env::var("AUTOOS_FINANCAS_TEST_DATABASE_URL") else {
            return;
        };
        let mut conn = PgConnection::connect(&url).await.unwrap();
        let mut tx = conn.begin().await.unwrap();
        sqlx::raw_sql(
            "CREATE TEMP TABLE equipamentos (id int, empresa_id int);
             CREATE TEMP TABLE comunicacoes (
                 id int GENERATED ALWAYS AS IDENTITY, empresa_id int, equipamento_id int,
                 tipo text, canal text, destinatario text, contato text, assunto text,
                 mensagem text, anexos text, enviado bool, data_envio timestamptz,
                 erro text, criado_em timestamptz DEFAULT now()
             );
             INSERT INTO equipamentos VALUES (1, 10), (2, 20);",
        )
        .execute(&mut *tx)
        .await
        .unwrap();

        let input = |equipamento_id| ComunicacaoInput {
            equipamento_id,
            tipo: "ENTRADA".into(),
            canal: "EMAIL".into(),
            destinatario: "Cliente".into(),
            contato: "cliente@example.invalid".into(),
            assunto: None,
            mensagem: "Entrada registrada".into(),
            anexos: None,
            enviado: Some(true),
            erro: None,
        };
        let erro = registrar_comunicacao_da_empresa(&mut *tx, input(2), 10)
            .await
            .unwrap_err();
        assert_eq!(erro, "Equipamento não encontrado.");

        let comunicacao = registrar_comunicacao_da_empresa(&mut *tx, input(1), 10)
            .await
            .unwrap();
        let lista = listar_comunicacoes_da_empresa(&mut *tx, 1, 10).await.unwrap();
        assert_eq!(lista.len(), 1);
        assert_eq!(lista[0].id, comunicacao.id);
        assert!(listar_comunicacoes_da_empresa(&mut *tx, 1, 20).await.unwrap().is_empty());
        tx.rollback().await.unwrap();
    }
}
