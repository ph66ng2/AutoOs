use crate::commands::auth::{
    require_active_session_company_id, require_active_session_company_id_without_touch,
    require_permission, PERMISSION_STOCK_CONTROL,
};
use crate::commands::types::{
    EquipamentoImagemInput, EquipamentoImagemRow, EQUIPAMENTO_IMAGEM_SELECT,
};
use crate::commands::fotos_storage::{
    apagar_em_segundo_plano, eh_caminho_storage, preencher_exibicao, preparar_para_gravar,
    ClienteFotos, FotoPreparada,
};
use crate::db::get_pool;
use reqwest::Client;
use sqlx::{PgConnection, PgPool};
use std::collections::HashSet;
use keyring::Entry;
use tracing::{debug, error, info, instrument};

// Re-export for image_migration.rs
pub use crate::commands::types::SupabaseStorageConfig;

const KEYRING_SERVICE: &str = "autoos";
const KEYRING_USER: &str = "storage_config";

// ═══════════════════════════════════════════════════════════
// Storage helpers (used by image_migration.rs and photo_server.rs)
// ═══════════════════════════════════════════════════════════

/// Loads SupabaseStorageConfig from keyring. Returns None if not configured.
pub fn load_storage_config() -> Result<Option<SupabaseStorageConfig>, String> {
    let entry = Entry::new(KEYRING_SERVICE, KEYRING_USER).map_err(|e| {
        error!("Erro ao acessar keyring de storage config: {}", e);
        e.to_string()
    })?;

    let json = match entry.get_password() {
        Ok(password) => password,
        Err(_) => return Ok(None),
    };

    let config = serde_json::from_str(&json)
        .map_err(|_| "Configuração do Supabase inválida.".to_string())?;

    Ok(Some(config))
}

/// Builds the storage path for an equipment image.
/// Format: `equipamento-imagens/{empresa_id}/{equipamento_id}/{image_id}.{ext}`
pub fn build_storage_path(
    config: &SupabaseStorageConfig,
    equipamento_id: i32,
    image_id: i32,
    mime_type: &str,
) -> String {
    let empresa_id = config
        .empresa_id
        .as_deref()
        .unwrap_or("00000000-0000-0000-0000-000000000001");
    let ext = match mime_type {
        "image/png" => "png",
        _ => "jpg",
    };
    format!(
        "equipamento-imagens/{}/{}/{}.{}",
        empresa_id, equipamento_id, image_id, ext
    )
}

/// Uploads image bytes to Supabase Storage. Returns the public URL.
pub async fn upload_to_storage(
    config: &SupabaseStorageConfig,
    storage_path: &str,
    bytes: &[u8],
    mime_type: &str,
) -> Result<String, String> {
    let url = format!(
        "{}/storage/v1/object/{}",
        config.supabase_url.trim_end_matches('/'),
        storage_path
    );

    let client = Client::new();
    let response = client
        .post(&url)
        .header("apikey", &config.supabase_service_key)
        .header(
            "Authorization",
            format!("Bearer {}", config.supabase_service_key),
        )
        .header("Content-Type", mime_type)
        .header("x-upsert", "true")
        .body(bytes.to_vec())
        .send()
        .await
        .map_err(|_| "Erro de conexão com Storage.".to_string())?;

    if !response.status().is_success() {
        return Err(format!("Storage retornou HTTP {}.", response.status()));
    }

    let public_url = format!(
        "{}/storage/v1/object/public/{}",
        config.supabase_url.trim_end_matches('/'),
        storage_path
    );

    Ok(public_url)
}

/// Deletes an object from Supabase Storage.
pub async fn delete_from_storage(
    config: &SupabaseStorageConfig,
    storage_path: &str,
) -> Result<(), String> {
    let url = format!(
        "{}/storage/v1/object/{}",
        config.supabase_url.trim_end_matches('/'),
        storage_path
    );

    let client = Client::new();
    let response = client
        .delete(&url)
        .header("apikey", &config.supabase_service_key)
        .header(
            "Authorization",
            format!("Bearer {}", config.supabase_service_key),
        )
        .send()
        .await
        .map_err(|e| {
            error!("Erro ao deletar objeto do Storage: {}", e);
            format!("Erro de conexão com Storage: {}", e)
        })?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        error!("Storage DELETE retornou {}: {}", status, body);
        return Err(format!("Storage DELETE retornou {}: {}", status, body));
    }

    Ok(())
}

const MAX_IMAGES_PER_EQUIPMENT: usize = 6;
pub const MAX_IMAGE_BYTES: usize = 3 * 1024 * 1024;

fn normalize_category(category: &str) -> Result<String, String> {
    match category.trim() {
        "" | "ENTRADA" => Ok("ENTRADA".to_string()),
        "SAIDA" => Ok("SAIDA".to_string()),
        "VERIFICACAO" => Ok("VERIFICACAO".to_string()),
        other => Err(format!("Categoria de imagem inválida: {}", other)),
    }
}

fn sanitize_filename(filename: &str) -> Result<String, String> {
    let trimmed = filename.trim();
    if trimmed.is_empty() {
        return Err("Nome da imagem é obrigatório".to_string());
    }

    let sanitized: String = trimmed
        .chars()
        .map(|character| match character {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' | '_' => character,
            _ => '_',
        })
        .collect();

    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        return Err("Nome da imagem inválido".to_string());
    }

    Ok(sanitized)
}

fn normalize_mime_type(mime_type: &str) -> Result<String, String> {
    match mime_type.trim() {
        "image/jpeg" | "image/png" => Ok(mime_type.trim().to_string()),
        other => Err(format!("Tipo de imagem não suportado: {}", other)),
    }
}

fn normalize_optional_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
}

fn validate_dimension(value: Option<i32>, field: &str) -> Result<Option<i32>, String> {
    if let Some(value) = value {
        if value <= 0 {
            return Err(format!("{} deve ser maior que zero", field));
        }
        return Ok(Some(value));
    }

    Ok(None)
}

/// Serializa alterações nas imagens do mesmo equipamento. Todos os writers devem
/// chamar este helper dentro da própria transação antes de ler ou gravar imagens.
async fn lock_equipment_for_update(
    connection: &mut PgConnection,
    equipamento_id: i32,
    empresa_id: Option<i32>,
) -> Result<(), String> {
    let exists: Option<i32> = if let Some(empresa_id) = empresa_id {
        sqlx::query_scalar(
            "SELECT id FROM equipamentos WHERE id = $1 AND empresa_id = $2 FOR UPDATE",
        )
        .bind(equipamento_id)
        .bind(empresa_id)
        .fetch_optional(&mut *connection)
        .await
    } else {
        sqlx::query_scalar("SELECT id FROM equipamentos WHERE id = $1 FOR UPDATE")
            .bind(equipamento_id)
            .fetch_optional(&mut *connection)
            .await
    }
    .map_err(|e| {
        error!("Erro ao bloquear equipamento {}: {}", equipamento_id, e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    if exists.is_none() {
        return Err(if empresa_id.is_some() {
            "Equipamento não encontrado ou não pertence à empresa ativa".to_string()
        } else {
            "Equipamento não encontrado".to_string()
        });
    }

    Ok(())
}

#[tauri::command]
#[instrument(skip_all, fields(equipamento_id = equipamento_id))]
pub async fn listar_imagens_equipamento(
    equipamento_id: i32,
) -> Result<Vec<EquipamentoImagemRow>, String> {
    debug!("Listando imagens do equipamento {}", equipamento_id);
    let pool = get_pool().await.map_err(|e| e.to_string())?;

    let empresa_id = require_active_session_company_id_without_touch(&pool).await?;
    let mut imagens = listar_imagens_da_empresa(&pool, equipamento_id, empresa_id).await?;
    preencher_exibicao(&pool, empresa_id, &mut imagens).await;
    Ok(imagens)
}

/// SHA-256 do `storage_path` de cada foto já gravada no equipamento. Uma foto antiga que volta
/// igual da tela (data URI) é reconhecida e mantida, sem ser migrada sozinha.
async fn hashes_das_fotos_gravadas(
    pool: &PgPool,
    equipamento_id: i32,
    empresa_id: i32,
) -> Result<HashSet<String>, String> {
    let consulta = format!(
        "SELECT encode(sha256(convert_to(storage_path, 'UTF8')), 'hex')
         FROM equipamento_imagens WHERE equipamento_id = $1 AND {IMAGEM_DA_EMPRESA}"
    );
    let hashes: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(consulta))
        .bind(equipamento_id)
        .bind(empresa_id)
        .fetch_all(pool)
        .await
        .map_err(|e| {
            error!(
                "Erro ao ler fotos gravadas do equipamento {}: {}",
                equipamento_id, e
            );
            super::operator_errors::mapear_erro_sql(e)
        })?;
    Ok(hashes.into_iter().collect())
}

/// Garante que o equipamento é da empresa antes de enviar qualquer arquivo ao Storage.
async fn equipamento_da_empresa(
    pool: &PgPool,
    equipamento_id: i32,
    empresa_id: i32,
) -> Result<(), String> {
    let existe: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM equipamentos WHERE id = $1 AND empresa_id = $2)",
    )
    .bind(equipamento_id)
    .bind(empresa_id)
    .fetch_one(pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    if existe {
        Ok(())
    } else {
        Err("Equipamento não encontrado ou não pertence à empresa ativa".to_string())
    }
}

/// Envia ao Storage as fotos novas (data URI) antes da transação, para não segurar o bloqueio do
/// equipamento durante a rede. Em erro, apaga o que já tinha subido.
async fn preparar_fotos(
    pool: &PgPool,
    empresa_id: i32,
    equipamento_id: i32,
    caminhos: Vec<String>,
) -> Result<Vec<FotoPreparada>, String> {
    if caminhos.iter().any(String::is_empty) {
        return Err("Imagem sem storage_path informado".to_string());
    }
    equipamento_da_empresa(pool, equipamento_id, empresa_id).await?;
    let existentes = hashes_das_fotos_gravadas(pool, equipamento_id, empresa_id).await?;
    let cliente = ClienteFotos::do_ambiente();
    let mut preparadas: Vec<FotoPreparada> = Vec::with_capacity(caminhos.len());
    for caminho in caminhos {
        match preparar_para_gravar(
            cliente.as_ref(),
            pool,
            empresa_id,
            equipamento_id,
            caminho,
            &existentes,
        )
        .await
        {
            Ok(foto) => preparadas.push(foto),
            Err(erro) => {
                descartar_enviadas(pool, empresa_id, equipamento_id, &preparadas);
                return Err(erro);
            }
        }
    }
    Ok(preparadas)
}

/// Apaga do Storage, em segundo plano, o que subiu para uma gravação que não se concretizou.
fn descartar_enviadas(
    pool: &PgPool,
    empresa_id: i32,
    equipamento_id: i32,
    fotos: &[FotoPreparada],
) {
    let enviadas: Vec<String> = fotos
        .iter()
        .filter(|foto| foto.enviada)
        .map(|foto| foto.storage_path.clone())
        .collect();
    apagar_em_segundo_plano(pool.clone(), empresa_id, equipamento_id, enviadas);
}

// Fotos antigas podem não ter empresa gravada. Nesse caso vale a empresa da OS.
const IMAGEM_DA_EMPRESA: &str = "(empresa_id = $2 OR empresa_id IS NULL)
    AND EXISTS (SELECT 1 FROM equipamentos e
                WHERE e.id = equipamento_imagens.equipamento_id AND e.empresa_id = $2)";

async fn listar_imagens_da_empresa<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    equipamento_id: i32,
    empresa_id: i32,
) -> Result<Vec<EquipamentoImagemRow>, String> {
    let query = format!(
        "{} WHERE equipamento_id = $1 AND {IMAGEM_DA_EMPRESA} ORDER BY categoria ASC, ordem ASC, id ASC",
        EQUIPAMENTO_IMAGEM_SELECT
    );

    sqlx::query_as::<_, EquipamentoImagemRow>(sqlx::AssertSqlSafe(&*query))
        .bind(equipamento_id)
        .bind(empresa_id)
        .fetch_all(executor)
        .await
        .map_err(|e| {
            error!("Erro ao listar imagens do equipamento {}: {}", equipamento_id, e);
            super::operator_errors::mapear_erro_sql(e)
        })
}

#[tauri::command]
#[instrument(skip_all, fields(equipamento_id = equipamento_id, quantidade = imagens.len()))]
pub async fn substituir_imagens_equipamento(
    equipamento_id: i32,
    imagens: Vec<EquipamentoImagemInput>,
    expected_image_ids: Vec<i32>,
) -> Result<Vec<EquipamentoImagemRow>, String> {
    if imagens.len() > MAX_IMAGES_PER_EQUIPMENT {
        return Err(format!(
            "Limite de {} imagens por equipamento excedido",
            MAX_IMAGES_PER_EQUIPMENT
        ));
    }

    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let preparadas = preparar_fotos(
        &pool,
        empresa_id,
        equipamento_id,
        imagens
            .iter()
            .map(|imagem| imagem.storage_path.clone())
            .collect(),
    )
    .await?;

    let resultado = substituir_no_banco(
        &pool,
        equipamento_id,
        empresa_id,
        imagens,
        &preparadas,
        expected_image_ids,
    )
    .await;
    match resultado {
        Ok((mut salvas, anteriores)) => {
            let atuais: HashSet<&str> = salvas
                .iter()
                .map(|foto| foto.storage_path.as_str())
                .collect();
            let removidas: Vec<String> = anteriores
                .into_iter()
                .filter(|caminho| !atuais.contains(caminho.as_str()))
                .collect();
            apagar_em_segundo_plano(pool.clone(), empresa_id, equipamento_id, removidas);
            preencher_exibicao(&pool, empresa_id, &mut salvas).await;
            Ok(salvas)
        }
        Err(erro) => {
            descartar_enviadas(&pool, empresa_id, equipamento_id, &preparadas);
            Err(erro)
        }
    }
}

/// Transação da troca do conjunto de fotos. Devolve as fotos salvas e os caminhos do Storage
/// que existiam antes (para limpar os que saíram).
async fn substituir_no_banco(
    pool: &PgPool,
    equipamento_id: i32,
    empresa_id: i32,
    imagens: Vec<EquipamentoImagemInput>,
    preparadas: &[FotoPreparada],
    expected_image_ids: Vec<i32>,
) -> Result<(Vec<EquipamentoImagemRow>, Vec<String>), String> {
    let mut tx = pool.begin().await.map_err(|e| {
        error!("Erro ao iniciar transação de imagens: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    lock_equipment_for_update(&mut *tx, equipamento_id, Some(empresa_id)).await?;

    let consulta = format!(
        "SELECT id FROM equipamento_imagens WHERE equipamento_id = $1 AND {IMAGEM_DA_EMPRESA}"
    );
    let mut current_ids: Vec<i32> = sqlx::query_scalar(sqlx::AssertSqlSafe(consulta))
    .bind(equipamento_id)
    .bind(empresa_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| {
        error!("Erro ao ler snapshot de imagens do equipamento {}: {}", equipamento_id, e);
        super::operator_errors::mapear_erro_sql(e)
    })?;
    let mut expected_ids = expected_image_ids;
    expected_ids.sort_unstable();
    current_ids.sort_unstable();
    if current_ids != expected_ids {
        return Err(
            "Conflito de concorrência: as fotos do equipamento foram alteradas. Recarregue as fotos antes de salvar novamente."
                .to_string(),
        );
    }

    let consulta = format!(
        "DELETE FROM equipamento_imagens WHERE equipamento_id = $1 AND {IMAGEM_DA_EMPRESA}
         RETURNING storage_path"
    );
    let anteriores: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(consulta))
        .bind(equipamento_id)
        .bind(empresa_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| {
            error!(
                "Erro ao limpar imagens existentes do equipamento {}: {}",
                equipamento_id, e
            );
            super::operator_errors::mapear_erro_sql(e)
        })?;
    let anteriores: Vec<String> = anteriores
        .into_iter()
        .filter(|caminho| eh_caminho_storage(caminho))
        .collect();

    for (index, (imagem, foto)) in imagens.into_iter().zip(preparadas).enumerate() {

        let categoria = normalize_category(&imagem.categoria)?;
        let filename = sanitize_filename(&imagem.filename)?;
        let mime_type = normalize_mime_type(&imagem.mime_type)?;
        let largura = validate_dimension(imagem.largura, "Largura da imagem")?;
        let altura = validate_dimension(imagem.altura, "Altura da imagem")?;
        let observacao = normalize_optional_text(imagem.observacao.as_deref());
        let tamanho_bytes = foto.tamanho_bytes.or(imagem.tamanho_bytes).unwrap_or(0);
        let ordem = i32::try_from(index).map_err(|_| "Ordem de imagem inválida".to_string())?;

        sqlx::query(
            r#"
            INSERT INTO equipamento_imagens (
                equipamento_id, categoria, filename, mime_type,
                tamanho_bytes, largura, altura, ordem, observacao, storage_path, empresa_id
            ) SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11
            FROM equipamentos WHERE id = $1 AND empresa_id = $11
            "#,
        )
        .bind(equipamento_id)
        .bind(categoria)
        .bind(filename)
        .bind(mime_type)
        .bind(tamanho_bytes)
        .bind(largura)
        .bind(altura)
        .bind(ordem)
        .bind(observacao)
        .bind(&foto.storage_path)
        .bind(empresa_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            error!(
                "Erro ao inserir imagem {} do equipamento {}: {}",
                index, equipamento_id, e
            );
            super::operator_errors::mapear_erro_sql(e)
        })?;
    }

    let imagens = listar_imagens_da_empresa(&mut *tx, equipamento_id, empresa_id).await?;
    tx.commit().await.map_err(|e| {
        error!("Erro ao concluir transação de imagens: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    info!("Imagens do equipamento {} atualizadas", equipamento_id);
    Ok((imagens, anteriores))
}

pub async fn adicionar_imagem_equipamento_raw(
    equipamento_id: i32,
    categoria: String,
    filename: String,
    mime_type: String,
    storage_path: String,
    tamanho_bytes: i32,
    observacao: Option<String>,
    empresa_id: i32,
) -> Result<EquipamentoImagemRow, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let preparadas = preparar_fotos(&pool, empresa_id, equipamento_id, vec![storage_path]).await?;
    let foto = &preparadas[0];
    let resultado = inserir_foto_do_celular(
        &pool,
        equipamento_id,
        categoria,
        filename,
        mime_type,
        foto.storage_path.clone(),
        foto.tamanho_bytes.unwrap_or(tamanho_bytes),
        observacao,
        empresa_id,
    )
    .await;
    match resultado {
        Ok(mut row) => {
            preencher_exibicao(&pool, empresa_id, std::slice::from_mut(&mut row)).await;
            Ok(row)
        }
        Err(erro) => {
            descartar_enviadas(&pool, empresa_id, equipamento_id, &preparadas);
            Err(erro)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn inserir_foto_do_celular(
    pool: &PgPool,
    equipamento_id: i32,
    categoria: String,
    filename: String,
    mime_type: String,
    storage_path: String,
    tamanho_bytes: i32,
    observacao: Option<String>,
    empresa_id: i32,
) -> Result<EquipamentoImagemRow, String> {
    let mut tx = pool.begin().await.map_err(|e| {
        error!("Erro ao iniciar transação para adicionar imagem: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;
    lock_equipment_for_update(&mut *tx, equipamento_id, Some(empresa_id)).await?;

    let count: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM equipamento_imagens WHERE equipamento_id = $1"
    )
    .bind(equipamento_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        error!("Erro ao contar imagens do equipamento {}: {}", equipamento_id, e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    if count.0 >= MAX_IMAGES_PER_EQUIPMENT as i64 {
        return Err(format!(
            "Limite de {} imagens por equipamento atingido",
            MAX_IMAGES_PER_EQUIPMENT
        ));
    }

    let categoria = normalize_category(&categoria)?;
    let filename = sanitize_filename(&filename)?;
    let mime_type = normalize_mime_type(&mime_type)?;
    let ordem = i32::try_from(count.0).map_err(|_| "Ordem de imagem inválida".to_string())?;
    let observacao = normalize_optional_text(observacao.as_deref());

    let row: EquipamentoImagemRow = sqlx::query_as(
        r#"
        INSERT INTO equipamento_imagens (
            equipamento_id, categoria, filename, mime_type,
            tamanho_bytes, largura, altura, ordem, observacao, storage_path, empresa_id
        ) VALUES (
            $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11
        )
        RETURNING
            id, equipamento_id, categoria, filename, mime_type,
            tamanho_bytes, largura, altura, ordem, observacao, storage_path,
            criado_em::TEXT as criado_em, atualizado_em::TEXT as atualizado_em
        "#,
    )
    .bind(equipamento_id)
    .bind(categoria)
    .bind(filename)
    .bind(mime_type)
    .bind(tamanho_bytes)
    .bind(None::<i32>)
    .bind(None::<i32>)
    .bind(ordem)
    .bind(observacao)
    .bind(storage_path)
    .bind(empresa_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        error!("Erro ao inserir imagem do equipamento {}: {}", equipamento_id, e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    tx.commit().await.map_err(|e| {
        error!("Erro ao concluir adição de imagem: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    info!("Imagem adicionada ao equipamento {}", equipamento_id);
    Ok(row)
}

#[tauri::command]
#[instrument(skip_all, fields(imagem_id = imagem_id))]
pub async fn remover_imagem_equipamento(imagem_id: i32) -> Result<(), String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let mut tx = pool.begin().await.map_err(|e| {
        error!("Erro ao iniciar transação para remover imagem: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    let equipamento_id: Option<i32> = sqlx::query_scalar(
        "SELECT i.equipamento_id FROM equipamento_imagens i
         JOIN equipamentos e ON e.id = i.equipamento_id
         WHERE i.id = $1 AND e.empresa_id = $2 AND (i.empresa_id = $2 OR i.empresa_id IS NULL)",
    )
    .bind(imagem_id)
    .bind(empresa_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| {
        error!("Erro ao localizar imagem {}: {}", imagem_id, e);
        super::operator_errors::mapear_erro_sql(e)
    })?;
    let equipamento_id = equipamento_id.ok_or_else(|| "Imagem não encontrada".to_string())?;
    lock_equipment_for_update(&mut *tx, equipamento_id, Some(empresa_id)).await?;

    let consulta = format!(
        "DELETE FROM equipamento_imagens WHERE id = $1 AND {IMAGEM_DA_EMPRESA} RETURNING storage_path"
    );
    let removida: Option<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(consulta))
        .bind(imagem_id)
        .bind(empresa_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| {
            error!("Erro ao remover imagem {}: {}", imagem_id, e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    let Some(removida) = removida else {
        return Err("Imagem não encontrada".to_string());
    };

    tx.commit().await.map_err(|e| {
        error!("Erro ao concluir remoção de imagem: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    if eh_caminho_storage(&removida) {
        apagar_em_segundo_plano(pool.clone(), empresa_id, equipamento_id, vec![removida]);
    }
    info!("Imagem {} removida com sucesso", imagem_id);
    Ok(())
}

#[tauri::command]
#[instrument(skip_all, fields(equipamento_id = equipamento_id))]
pub async fn adicionar_imagem_equipamento(
    equipamento_id: i32,
    imagem: EquipamentoImagemInput,
) -> Result<EquipamentoImagemRow, String> {
    require_permission(PERMISSION_STOCK_CONTROL)?;

    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let preparadas = preparar_fotos(
        &pool,
        empresa_id,
        equipamento_id,
        vec![imagem.storage_path.clone()],
    )
    .await?;
    match inserir_imagem_avulsa(&pool, equipamento_id, empresa_id, imagem, &preparadas[0]).await {
        Ok(mut row) => {
            preencher_exibicao(&pool, empresa_id, std::slice::from_mut(&mut row)).await;
            Ok(row)
        }
        Err(erro) => {
            descartar_enviadas(&pool, empresa_id, equipamento_id, &preparadas);
            Err(erro)
        }
    }
}

async fn inserir_imagem_avulsa(
    pool: &PgPool,
    equipamento_id: i32,
    empresa_id: i32,
    imagem: EquipamentoImagemInput,
    foto: &FotoPreparada,
) -> Result<EquipamentoImagemRow, String> {
    let mut tx = pool.begin().await.map_err(|e| {
        error!("Erro ao iniciar transação para adicionar imagem: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;
    lock_equipment_for_update(&mut *tx, equipamento_id, Some(empresa_id)).await?;

    let consulta = format!(
        "SELECT COUNT(*) FROM equipamento_imagens WHERE equipamento_id = $1 AND {IMAGEM_DA_EMPRESA}"
    );
    let count: (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(consulta))
    .bind(equipamento_id)
    .bind(empresa_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        error!(
            "Erro ao contar imagens do equipamento {}: {}",
            equipamento_id, e
        );
        super::operator_errors::mapear_erro_sql(e)
    })?;

    if count.0 as usize >= MAX_IMAGES_PER_EQUIPMENT {
        return Err(format!(
            "Limite de {} imagens atingido para este equipamento",
            MAX_IMAGES_PER_EQUIPMENT
        ));
    }

    let categoria = normalize_category(&imagem.categoria)?;
    let filename = sanitize_filename(&imagem.filename)?;
    let mime_type = normalize_mime_type(&imagem.mime_type)?;
    let largura = validate_dimension(imagem.largura, "Largura da imagem")?;
    let altura = validate_dimension(imagem.altura, "Altura da imagem")?;
    let observacao = normalize_optional_text(imagem.observacao.as_deref());
    let tamanho_bytes = foto.tamanho_bytes.or(imagem.tamanho_bytes).unwrap_or(0);
    let ordem = imagem
        .ordem
        .unwrap_or(count.0 as i32);

    let inserted_id: i32 = sqlx::query_scalar(
        "INSERT INTO equipamento_imagens (
            equipamento_id, categoria, filename, mime_type,
            tamanho_bytes, largura, altura, ordem, observacao, storage_path, empresa_id
        ) SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11
        FROM equipamentos WHERE id = $1 AND empresa_id = $11
        RETURNING id"
    )
        .bind(equipamento_id)
        .bind(&categoria)
        .bind(&filename)
        .bind(&mime_type)
        .bind(tamanho_bytes)
        .bind(largura)
        .bind(altura)
        .bind(ordem)
        .bind(observacao)
        .bind(&foto.storage_path)
        .bind(empresa_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| {
            error!(
                "Erro ao inserir imagem no equipamento {}: {}",
                equipamento_id, e
            );
            super::operator_errors::mapear_erro_sql(e)
        })?;

    let select_query = format!("{} WHERE id = $1 AND {IMAGEM_DA_EMPRESA}", EQUIPAMENTO_IMAGEM_SELECT);
    let image = sqlx::query_as::<_, EquipamentoImagemRow>(sqlx::AssertSqlSafe(&*select_query))
        .bind(inserted_id)
        .bind(empresa_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| {
            error!("Erro ao buscar imagem inserida no equipamento {}: {}", equipamento_id, e);
            super::operator_errors::mapear_erro_sql(e)
        })?;

    tx.commit().await.map_err(|e| {
        error!("Erro ao concluir adição de imagem: {}", e);
        super::operator_errors::mapear_erro_sql(e)
    })?;

    Ok(image)
}

#[cfg(test)]
mod escopo_empresa_tests {
    use super::*;
    use sqlx::{Connection, PgConnection};

    #[tokio::test]
    async fn listar_fotos_exige_empresa_da_os_e_preserva_fotos_legadas() {
        let Ok(url) = std::env::var("AUTOOS_FINANCAS_TEST_DATABASE_URL") else {
            return;
        };
        let mut conn = PgConnection::connect(&url).await.unwrap();
        let mut tx = conn.begin().await.unwrap();
        sqlx::raw_sql(
            "CREATE TEMP TABLE equipamentos (id int, empresa_id int);
             CREATE TEMP TABLE equipamento_imagens (
                 id int, equipamento_id int, empresa_id int, categoria text DEFAULT 'ENTRADA',
                 filename text DEFAULT 'foto.jpg', mime_type text DEFAULT 'image/jpeg',
                 tamanho_bytes int DEFAULT 1, largura int, altura int, ordem int DEFAULT 0,
                 observacao text, storage_path text DEFAULT 'foto.jpg', criado_em timestamp DEFAULT now(),
                 atualizado_em timestamp DEFAULT now()
             );
             INSERT INTO equipamentos VALUES (1, 10), (2, 20);
             INSERT INTO equipamento_imagens (id, equipamento_id, empresa_id)
             VALUES (1, 1, 10), (2, 1, NULL), (3, 1, 20), (4, 2, 10), (5, 2, NULL);",
        )
        .execute(&mut *tx)
        .await
        .unwrap();

        let fotos = listar_imagens_da_empresa(&mut *tx, 1, 10).await.unwrap();
        assert_eq!(fotos.into_iter().map(|foto| foto.id).collect::<Vec<_>>(), [1, 2]);
        assert!(listar_imagens_da_empresa(&mut *tx, 2, 10).await.unwrap().is_empty());
        tx.rollback().await.unwrap();
    }
}
