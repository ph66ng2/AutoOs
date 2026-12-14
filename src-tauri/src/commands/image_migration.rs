use crate::commands::auth::{
    require_active_session_company_id, require_permission, require_sensitive_access_without_touch,
    PERMISSION_COMMUNICATION_SETTINGS, PERMISSION_STOCK_CONTROL,
};
use crate::commands::equipamento_imagens::{
    build_storage_path, load_storage_config, upload_to_storage,
};
use crate::db::get_pool;
use sqlx::FromRow;
use tracing::{debug, error, info, instrument};

#[derive(Debug, serde::Serialize)]
pub struct ImageMigrationResult {
    pub migrated: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

#[derive(FromRow)]
struct ImageRow {
    id: i32,
    equipamento_id: i32,
    mime_type: String,
    bytes: Vec<u8>,
}

const COLUNA_BYTES_EXISTE: &str =
    "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_attribute
                    WHERE attrelid = to_regclass('equipamento_imagens')
                      AND attname = 'bytes' AND NOT attisdropped)";

const IMAGENS_PARA_MIGRAR: &str =
    "SELECT i.id, i.equipamento_id, i.mime_type, i.bytes
     FROM equipamento_imagens i JOIN equipamentos e ON e.id = i.equipamento_id
     WHERE e.empresa_id = $1 AND (i.empresa_id = $1 OR i.empresa_id IS NULL)
       AND i.bytes IS NOT NULL ORDER BY i.id";

const SUBSTITUIR_BYTES: &str =
    "UPDATE equipamento_imagens i SET storage_path = $1, bytes = NULL
     FROM equipamentos e WHERE e.id = i.equipamento_id AND i.id = $2
       AND e.empresa_id = $3 AND (i.empresa_id = $3 OR i.empresa_id IS NULL)
       AND i.bytes IS NOT NULL";

#[tauri::command]
#[instrument(skip_all)]
pub async fn migrate_images_to_storage() -> Result<ImageMigrationResult, String> {
    let actor = require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    let estoque = require_permission(PERMISSION_STOCK_CONTROL)?;
    if estoque.id != actor.id {
        return Err("O perfil da sessão mudou. Inicie a migração novamente.".to_string());
    }
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    if require_sensitive_access_without_touch()?.id != actor.id {
        return Err("O perfil da sessão mudou. Inicie a migração novamente.".to_string());
    }

    // A migration 0013 removeu a coluna depois da migração das fotos.
    let coluna_bytes_existe: bool = sqlx::query_scalar(COLUNA_BYTES_EXISTE)
        .fetch_one(&pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    if !coluna_bytes_existe {
        return Ok(ImageMigrationResult {
            migrated: 0,
            skipped: 0,
            errors: Vec::new(),
        });
    }

    let config = match load_storage_config()? {
        Some(c) => c,
        None => return Err("Configuração de storage não encontrada. Configure o Supabase Storage primeiro.".to_string()),
    };

    let rows = sqlx::query_as::<_, ImageRow>(IMAGENS_PARA_MIGRAR)
        .bind(empresa_id)
        .fetch_all(&pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;

    info!("Encontradas {} imagens para migrar para o storage", rows.len());

    let mut migrated = 0usize;
    let mut skipped = 0usize;
    let mut errors = Vec::new();

    for row in &rows {
        let storage_path = build_storage_path(&config, row.equipamento_id, row.id, &row.mime_type);

        match upload_to_storage(&config, &storage_path, &row.bytes, &row.mime_type).await {
            Ok(public_url) => {
                match sqlx::query(SUBSTITUIR_BYTES)
                    .bind(&public_url)
                    .bind(row.id)
                    .bind(empresa_id)
                    .execute(&pool)
                    .await
                {
                    Ok(result) if result.rows_affected() == 1 => {
                        migrated += 1;
                        debug!("Imagem {} migrada", row.id);
                    }
                    Ok(_) => skipped += 1,
                    Err(e) => {
                        let msg = super::operator_errors::mapear_erro_sql(e);
                        errors.push(msg);
                        skipped += 1;
                    }
                }
            }
            Err(e) => {
                let msg = format!("Imagem {}: {}", row.id, e);
                error!("{}", msg);
                errors.push(msg);
                skipped += 1;
            }
        }
    }

    info!(
        "Migração de imagens concluída: {} migradas, {} puladas, {} erros",
        migrated, skipped, errors.len()
    );

    Ok(ImageMigrationResult {
        migrated,
        skipped,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::{Connection, PgConnection};

    #[tokio::test]
    async fn selecao_e_atualizacao_da_migracao_respeitam_empresa_e_reexecucao() {
        let Ok(url) = std::env::var("AUTOOS_FINANCAS_TEST_DATABASE_URL") else {
            return;
        };
        let mut conn = PgConnection::connect(&url).await.unwrap();
        let mut tx = conn.begin().await.unwrap();
        sqlx::raw_sql(
            "CREATE TEMP TABLE equipamentos (id int, empresa_id int);
             CREATE TEMP TABLE equipamento_imagens (
                 id int, equipamento_id int, empresa_id int, bytes bytea, storage_path text,
                 mime_type text DEFAULT 'image/jpeg'
             );
             INSERT INTO equipamentos VALUES (1, 10), (2, 20);
             INSERT INTO equipamento_imagens (id, equipamento_id, empresa_id, bytes)
             VALUES (1, 1, NULL, decode('ff', 'hex')), (2, 2, NULL, decode('ff', 'hex')),
                    (3, 1, 20, decode('ff', 'hex'));",
        )
        .execute(&mut *tx)
        .await
        .unwrap();

        let rows = sqlx::query_as::<_, ImageRow>(IMAGENS_PARA_MIGRAR)
            .bind(10)
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), [1]);

        for (id, esperadas) in [(2, 0), (3, 0), (1, 1), (1, 0)] {
            let alteradas = sqlx::query(SUBSTITUIR_BYTES)
                .bind("foto.jpg")
                .bind(id)
                .bind(10)
                .execute(&mut *tx)
                .await
                .unwrap()
                .rows_affected();
            assert_eq!(alteradas, esperadas);
        }

        assert!(sqlx::query_scalar::<_, bool>(COLUNA_BYTES_EXISTE)
            .fetch_one(&mut *tx)
            .await
            .unwrap());
        sqlx::query("ALTER TABLE pg_temp.equipamento_imagens DROP COLUMN bytes")
            .execute(&mut *tx)
            .await
            .unwrap();
        assert!(!sqlx::query_scalar::<_, bool>(COLUNA_BYTES_EXISTE)
            .fetch_one(&mut *tx)
            .await
            .unwrap());
        tx.rollback().await.unwrap();
    }
}
