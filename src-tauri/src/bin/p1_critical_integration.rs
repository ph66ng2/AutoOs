#[path = "../commands/mod.rs"]
mod commands;
#[path = "../db.rs"]
mod db;
#[path = "../test_support/memory_keyring.rs"]
mod memory_keyring;

use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use commands::auth;
use commands::clientes;
use commands::comunicacoes;
use commands::contatos;
use commands::equipamentos;
use commands::equipamento_imagens;
use commands::photo_server;
use commands::legacy_regularization;
use commands::produtos;
use commands::types::{
    AprovarOrcamentoInput, ClienteContatoInput, ClienteInput, ComunicacaoInput, EquipamentoInput,
    EquipamentoImagemInput, FormaPagamento, FormaPagamentoCodigo, MovimentacaoEstoqueInput, ProdutoInput,
    VerificacaoInput,
};
use commands::verificacoes;

// A migration 0019 impede novos registros sem tenant. Para testar a
// regularização de dados legados, criamos a fixture em uma transação curta e
// restauramos o CHECK NOT VALID antes de executar qualquer operação testada.
async fn insert_legacy_client(
    pool: &sqlx::PgPool,
    nome: &str,
    tipo_pessoa: &str,
    documento: &str,
    telefone: &str,
) -> Result<i32> {
    let mut tx = pool.begin().await?;
    sqlx::query("ALTER TABLE clientes DROP CONSTRAINT chk_clientes_empresa_required_new")
        .execute(&mut *tx)
        .await?;
    let id = sqlx::query_scalar(
        "INSERT INTO clientes (nome, tipo_pessoa, documento, cpf_cnpj, telefone, ativo)
         VALUES ($1, $2, $3, $3, $4, true) RETURNING id",
    )
    .bind(nome)
    .bind(tipo_pessoa)
    .bind(documento)
    .bind(telefone)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "ALTER TABLE clientes ADD CONSTRAINT chk_clientes_empresa_required_new
         CHECK (empresa_id IS NOT NULL) NOT VALID",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

async fn insert_legacy_equipment(
    pool: &sqlx::PgPool,
    serial: &str,
    defeito: &str,
    cliente_id: i32,
    cliente_nome: &str,
) -> Result<i32> {
    let mut tx = pool.begin().await?;
    sqlx::query("ALTER TABLE equipamentos DROP CONSTRAINT chk_equipamentos_empresa_required_new")
        .execute(&mut *tx)
        .await?;
    let id = sqlx::query_scalar(
        "INSERT INTO equipamentos (serial_number, marca, modelo, tipo, status, defeito_relatado,
          data_entrada, cliente_id, cliente_nome)
         VALUES ($1, 'TESTE', 'LEGADO', 'IMPRESSORA', 'RECEBIDO', $2, CURRENT_DATE, $3, $4)
         RETURNING id",
    )
    .bind(serial)
    .bind(defeito)
    .bind(cliente_id)
    .bind(cliente_nome)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "ALTER TABLE equipamentos ADD CONSTRAINT chk_equipamentos_empresa_required_new
         CHECK (empresa_id IS NOT NULL) NOT VALID",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

#[tokio::main]
async fn main() -> Result<()> {
    memory_keyring::install();
    let pool = db::init_database().await.context("init db failed")?;
    let suffix = Utc::now().format("%Y%m%d%H%M%S%3f").to_string();
    let prefix = format!("TESTE-CONTATO-{}", suffix);

    let _ = auth::lock_sensitive_access().await;
    if photo_server::generate_upload_token(0, "ENTRADA".to_string())
        .await
        .is_ok()
    {
        return Err(anyhow!("token de upload foi emitido sem sessão desbloqueada"));
    }

    let previous_default_id: Option<i32> = sqlx::query_scalar(
        "SELECT id FROM security_profiles WHERE ativo = true AND is_default = true ORDER BY id LIMIT 1",
    )
    .fetch_optional(&pool)
    .await
    .context("fetch previous default profile failed")?;

    let empresa_id: i32 = sqlx::query_scalar(
        "INSERT INTO empresas (nome, email, status) VALUES ($1, $2, 'ativo') RETURNING id",
    )
    .bind(format!("{} Empresa", prefix))
    .bind(format!("{}@example.test", prefix.to_lowercase()))
    .fetch_one(&pool)
    .await
    .context("create synthetic company failed")?;

    let bootstrap_profile_permissions = serde_json::to_string(&vec![
        auth::PERMISSION_STOCK_CONTROL.to_string(),
    ])
    .context("serialize bootstrap profile permissions failed")?;
    let bootstrap_profile_id: i32 = sqlx::query_scalar(
        "INSERT INTO security_profiles (nome, role, permissions, ativo, is_default, empresa_id, atualizado_em)
         VALUES ($1, 'OPERADOR', $2, true, false, $3, NOW())
         RETURNING id",
    )
    .bind(format!("{} Bootstrap", prefix))
    .bind(bootstrap_profile_permissions)
    .bind(empresa_id)
    .fetch_one(&pool)
    .await
    .context("create company-bound bootstrap profile failed")?;
    sqlx::query(
        "UPDATE security_profiles SET is_default = (id = $1), atualizado_em = NOW() WHERE ativo = true",
    )
    .bind(bootstrap_profile_id)
    .execute(&pool)
    .await
    .context("set company-bound bootstrap profile default failed")?;

    // O CRUD agora deriva o tenant da sessão sensível, inclusive na QA real.
    auth::store_profile_pin(bootstrap_profile_id, "2468").map_err(|error| anyhow!(error))?;
    auth::set_active_security_profile(bootstrap_profile_id, "2468".to_string(), None)
        .await
        .map_err(|error| anyhow!(error))?;

    let cliente = clientes::criar_cliente(ClienteInput {
        empresa_id: Some(empresa_id),
        nome: Some(format!("{} Cliente", prefix)),
        tipo_pessoa: Some("PF".to_string()),
        documento: Some(format!(
            "{:011}",
            Utc::now().timestamp_millis().rem_euclid(100_000_000_000)
        )),
        telefone: "11999999999".to_string(),
        email: Some(format!("{}-cliente@example.test", prefix.to_lowercase())),
        ..ClienteInput::default()
    })
    .await
    .map_err(|error| anyhow!(error))?;
    assert_lista_tolera_telefone_nulo(&pool, empresa_id, &prefix, cliente.id).await?;
    println!("P1_INTEGRATION_NULL_TELEFONE=ok");
    let contato = contatos::criar_cliente_contato(ClienteContatoInput {
        empresa_id,
        cliente_id: cliente.id,
        nome: format!("{} Responsável Original", prefix),
        email: Some(format!("{}-contato@example.test", prefix.to_lowercase())),
        telefone: Some("11988887777".to_string()),
        atualizado_em: None,
        preservar_identidade_portal: false,
    })
    .await
    .map_err(|error| anyhow!(error))?;

    let equipamento = equipamentos::criar_equipamento(EquipamentoInput {
        serial_number: format!("{}-SN", prefix),
        marca: "HP".to_string(),
        modelo: "M404".to_string(),
        tipo: "IMPRESSORA".to_string(),
        status: "RECEBIDO".to_string(),
        defeito_relatado: Some(format!("{} Defeito relatado", prefix)),
        data_entrada: Utc::now().date_naive().to_string(),
        cliente_id: Some(cliente.id),
        cliente_nome: cliente.nome.clone(),
        cliente_telefone: cliente.telefone.clone(),
        cliente_email: cliente.email.clone(),
        empresa_id: Some(empresa_id),
        responsavel_contato_id: Some(contato.id),
        ..EquipamentoInput::default()
    })
    .await
    .map_err(|error| anyhow!(error))?;

    // A busca de equipamentos alcança os contatos: o responsável da OS (por e-mail,
    // que não fica copiado na OS) e qualquer outro contato ativo do cliente.
    let outro_contato = contatos::criar_cliente_contato(ClienteContatoInput {
        empresa_id,
        cliente_id: cliente.id,
        nome: format!("{} Contato Financeiro", prefix),
        email: None,
        telefone: Some("21 97654-3210".to_string()),
        atualizado_em: None,
        preservar_identidade_portal: false,
    })
    .await
    .map_err(|error| anyhow!(error))?;
    let mut busca_connection = pool.acquire().await?;
    for busca in [
        format!("{} Contato Financeiro", prefix),
        format!("{}-contato@example.test", prefix.to_lowercase()),
        "97654-3210".to_string(),
    ] {
        let encontrados = equipamentos::query_equipment_page_on_connection(
            &mut busca_connection,
            empresa_id,
            Some(0),
            Some(&busca),
            None,
            None,
            equipamentos::UI_PAGE_SIZE,
        )
        .await
        .map_err(|error| anyhow!(error))?;
        if !encontrados.items.iter().any(|item| item.id == equipamento.id) {
            return Err(anyhow!("busca de equipamentos por contato não encontrou a OS: {busca}"));
        }
    }
    // Lista e painel de Clientes: contato principal, OS abertas, filtros com contagem e resumo.
    let busca_cliente = cliente.nome.clone().unwrap_or_default();
    let com_os = clientes::listar_clientes_paginados(Some(0), Some(busca_cliente.clone()), Some("COM_OS_ABERTA".to_string()), None)
        .await
        .map_err(|error| anyhow!(error))?;
    let linha = com_os
        .items
        .iter()
        .find(|row| row.id == cliente.id)
        .ok_or_else(|| anyhow!("filtro COM_OS_ABERTA não trouxe o cliente com OS recebida"))?;
    if linha.os_abertas != Some(1) || linha.contato_principal.as_deref() != Some(format!("{} Responsável Original", prefix).as_str()) {
        return Err(anyhow!("lista de clientes com os_abertas/contato_principal errados: {:?} {:?}", linha.os_abertas, linha.contato_principal));
    }
    let portal = clientes::listar_clientes_paginados(Some(0), Some(busca_cliente.clone()), Some("PORTAL_ATIVO".to_string()), None)
        .await
        .map_err(|error| anyhow!(error))?;
    if portal.items.iter().any(|row| row.id == cliente.id) {
        return Err(anyhow!("cliente sem senha de portal apareceu em PORTAL_ATIVO"));
    }
    let contagem = clientes::contar_clientes_por_filtro_on_pool(&pool, empresa_id, Some(&busca_cliente))
        .await
        .map_err(|error| anyhow!(error))?;
    if contagem.todos < 1 || contagem.com_os_aberta < 1 || contagem.empresas + contagem.pessoas > contagem.todos {
        return Err(anyhow!("contagem dos filtros de clientes inconsistente"));
    }
    let sem_financeiro = clientes::resumo_cliente_on_pool(&pool, empresa_id, cliente.id, false)
        .await
        .map_err(|error| anyhow!(error))?;
    let com_financeiro = clientes::resumo_cliente_on_pool(&pool, empresa_id, cliente.id, true)
        .await
        .map_err(|error| anyhow!(error))?;
    if sem_financeiro.faturado.is_some() || com_financeiro.faturado.is_none() || sem_financeiro.os_abertas != 1 || sem_financeiro.no_ano != 1 {
        return Err(anyhow!("resumo do cliente errado: {:?} / {:?}", sem_financeiro, com_financeiro));
    }
    // OS antigas sem cliente_id entram pelo nome (como no painel e no histórico), só da mesma empresa.
    let outra_empresa_id: i32 = sqlx::query_scalar(
        "INSERT INTO empresas (nome, email, status) VALUES ($1, $2, 'ativo') RETURNING id",
    )
    .bind(format!("{} Outra Empresa", prefix))
    .bind(format!("{}-outra@example.test", prefix.to_lowercase()))
    .fetch_one(&pool)
    .await
    .context("create second synthetic company failed")?;
    let mut legadas_por_nome: Vec<i32> = Vec::new();
    for (empresa_da_os, nome_gravado) in [
        (empresa_id, format!("  {}  ", busca_cliente.to_uppercase())),
        (outra_empresa_id, busca_cliente.clone()),
    ] {
        let id: i32 = sqlx::query_scalar(
            "INSERT INTO equipamentos (serial_number, marca, modelo, tipo, status, defeito_relatado,
              data_entrada, cliente_id, cliente_nome, empresa_id)
             VALUES ($1, 'TESTE', 'LEGADO', 'IMPRESSORA', 'RECEBIDO', 'legado por nome', $2, NULL, $3, $4)
             RETURNING id",
        )
        .bind(format!("{}-LEGADO-NOME-{}", prefix, empresa_da_os))
        .bind(Utc::now().date_naive().to_string())
        .bind(&nome_gravado)
        .bind(empresa_da_os)
        .fetch_one(&pool)
        .await
        .context("insert legacy equipment by name failed")?;
        legadas_por_nome.push(id);
    }
    let resumo_legado = clientes::resumo_cliente_on_pool(&pool, empresa_id, cliente.id, true)
        .await
        .map_err(|error| anyhow!(error))?;
    let lista_legado = clientes::listar_clientes_paginados(Some(0), Some(busca_cliente.clone()), Some("COM_OS_ABERTA".to_string()), None)
        .await
        .map_err(|error| anyhow!(error))?;
    let linha_legado = lista_legado.items.iter().find(|row| row.id == cliente.id).map(|row| row.os_abertas);
    sqlx::query("DELETE FROM equipamentos WHERE id = ANY($1)")
        .bind(&legadas_por_nome)
        .execute(&pool)
        .await
        .context("cleanup legacy equipment by name failed")?;
    sqlx::query("DELETE FROM empresas WHERE id = $1")
        .bind(outra_empresa_id)
        .execute(&pool)
        .await
        .context("cleanup second company failed")?;
    if resumo_legado.os_abertas != 2 || resumo_legado.no_ano != 2 || linha_legado != Some(Some(2)) {
        return Err(anyhow!("OS legada por nome fora dos totais do cliente (ou de outra empresa contada): {:?} / {:?}", resumo_legado, linha_legado));
    }
    // Cliente que só tem OS antiga (sem cliente_id) aberta aparece em "Com OS aberta".
    let cliente_legado = clientes::criar_cliente(ClienteInput {
        empresa_id: Some(empresa_id),
        nome: Some(format!("{} Cliente Legado", prefix)),
        tipo_pessoa: Some("PF".to_string()),
        documento: Some(format!(
            "{:011}",
            (Utc::now().timestamp_millis() + 7).rem_euclid(100_000_000_000)
        )),
        telefone: "11999999998".to_string(),
        ..ClienteInput::default()
    })
    .await
    .map_err(|error| anyhow!(error))?;
    let nome_legado = cliente_legado.nome.clone().unwrap_or_default();
    let so_legada: i32 = sqlx::query_scalar(
        "INSERT INTO equipamentos (serial_number, marca, modelo, tipo, status, defeito_relatado,
          data_entrada, cliente_id, cliente_nome, empresa_id)
         VALUES ($1, 'TESTE', 'LEGADO', 'IMPRESSORA', 'RECEBIDO', 'legado por nome', $2, NULL, $3, $4)
         RETURNING id",
    )
    .bind(format!("{}-LEGADO-NOME-SO", prefix))
    .bind(Utc::now().date_naive().to_string())
    .bind(nome_legado.to_lowercase())
    .bind(empresa_id)
    .fetch_one(&pool)
    .await
    .context("insert lone legacy equipment failed")?;
    let filtro_legado = clientes::listar_clientes_paginados(Some(0), Some(nome_legado.clone()), Some("COM_OS_ABERTA".to_string()), None).await;
    let contagem_legado = clientes::contar_clientes_por_filtro_on_pool(&pool, empresa_id, Some(&nome_legado)).await;
    sqlx::query("DELETE FROM equipamentos WHERE id = $1")
        .bind(so_legada)
        .execute(&pool)
        .await
        .context("cleanup lone legacy equipment failed")?;
    sqlx::query("DELETE FROM cliente_contatos WHERE cliente_id = $1")
        .bind(cliente_legado.id)
        .execute(&pool)
        .await
        .context("cleanup legacy client contacts failed")?;
    sqlx::query("DELETE FROM clientes WHERE id = $1")
        .bind(cliente_legado.id)
        .execute(&pool)
        .await
        .context("cleanup legacy client failed")?;
    let filtro_legado = filtro_legado.map_err(|error| anyhow!(error))?;
    if filtro_legado.items.iter().find(|row| row.id == cliente_legado.id).map(|row| row.os_abertas) != Some(Some(1))
        || contagem_legado.map_err(|error| anyhow!(error))?.com_os_aberta != 1
    {
        return Err(anyhow!("cliente com só OS legada aberta sumiu do filtro Com OS aberta"));
    }
    let estoque_sem_valor = produtos::resumo_estoque_on_pool(&pool, empresa_id, false)
        .await
        .map_err(|error| anyhow!(error))?;
    let estoque_com_valor = produtos::resumo_estoque_on_pool(&pool, empresa_id, true)
        .await
        .map_err(|error| anyhow!(error))?;
    if estoque_sem_valor.valor_estoque.is_some()
        || estoque_com_valor.valor_estoque.is_none()
        || estoque_sem_valor.total_itens != estoque_sem_valor.por_categoria.iter().map(|c| c.total).sum::<i64>()
        || estoque_sem_valor.saidas_mes_os > estoque_sem_valor.saidas_mes
    {
        return Err(anyhow!("resumo do estoque errado: {:?}", estoque_sem_valor));
    }

    contatos::inativar_cliente_contato(outro_contato.id, empresa_id)
        .await
        .map_err(|error| anyhow!(error))?;
    let sem_inativo = equipamentos::query_equipment_page_on_connection(
        &mut busca_connection,
        empresa_id,
        Some(0),
        Some(&format!("{} Contato Financeiro", prefix)),
        None,
        None,
        equipamentos::UI_PAGE_SIZE,
    )
    .await
    .map_err(|error| anyhow!(error))?;
    if sem_inativo.items.iter().any(|item| item.id == equipamento.id) {
        return Err(anyhow!("contato inativo que não é o responsável não deveria achar a OS"));
    }
    drop(busca_connection);

    // A substituição usa os IDs carregados como compare-and-swap: uma edição
    // desatualizada não deve apagar as fotos gravadas desde o snapshot.
    let seed_image = equipamento_imagens::adicionar_imagem_equipamento_raw(
        equipamento.id,
        "ENTRADA".to_string(),
        "seed.jpg".to_string(),
        "image/jpeg".to_string(),
        "data:image/jpeg;base64,/9j/2Q==".to_string(),
        1,
        None,
        empresa_id,
    )
    .await
    .map_err(|error| anyhow!(error))?;
    let imagem_empresa: i32 = sqlx::query_scalar(
        "SELECT empresa_id FROM equipamento_imagens WHERE id = $1",
    )
    .bind(seed_image.id)
    .fetch_one(&pool)
    .await?;
    if imagem_empresa != empresa_id {
        return Err(anyhow!("imagem raw não herdou a empresa do token"));
    }
    let empresa_errada = equipamento_imagens::adicionar_imagem_equipamento_raw(
        equipamento.id,
        "ENTRADA".to_string(),
        "cross-tenant.jpg".to_string(),
        "image/jpeg".to_string(),
        "data:image/jpeg;base64,/9j/2Q==".to_string(),
        1,
        None,
        -1,
    )
    .await;
    if !empresa_errada
        .as_ref()
        .err()
        .is_some_and(|error| error.starts_with("Equipamento não encontrado"))
    {
        return Err(anyhow!("upload raw aceitou empresa divergente"));
    }
    let replacement = equipamento_imagens::substituir_imagens_equipamento(
        equipamento.id,
        vec![EquipamentoImagemInput {
            categoria: "ENTRADA".to_string(),
            filename: "replacement.jpg".to_string(),
            mime_type: "image/jpeg".to_string(),
            tamanho_bytes: Some(1),
            storage_path: "data:image/jpeg;base64,/9j/2Q==".to_string(),
            ..EquipamentoImagemInput::default()
        }],
        vec![seed_image.id],
    )
    .await
    .map_err(|error| anyhow!(error))?;
    let stale_result = equipamento_imagens::substituir_imagens_equipamento(
        equipamento.id,
        vec![EquipamentoImagemInput {
            categoria: "ENTRADA".to_string(),
            filename: "stale.jpg".to_string(),
            mime_type: "image/jpeg".to_string(),
            tamanho_bytes: Some(1),
            storage_path: "data:image/jpeg;base64,/9j/3Q==".to_string(),
            ..EquipamentoImagemInput::default()
        }],
        vec![seed_image.id],
    )
    .await;
    if !stale_result
        .as_ref()
        .err()
        .is_some_and(|message| message.contains("Conflito de concorrência"))
    {
        return Err(anyhow!("stale photo replacement was not rejected"));
    }
    let after_stale = equipamento_imagens::listar_imagens_equipamento(equipamento.id)
        .await
        .map_err(|error| anyhow!(error))?;
    if after_stale.len() != 1 || after_stale[0].id != replacement[0].id {
        return Err(anyhow!("stale photo replacement changed the current photos"));
    }

    // Upload celular (raw) e substituição disputam o mesmo lock. O upload deve
    // sobreviver em ambos os ordenamentos; se ele ganhar, o CAS acusa o snapshot
    // obsoleto e preserva a foto adicionada.
    let concurrent_snapshot: Vec<i32> = after_stale.iter().map(|image| image.id).collect();
    let upload = equipamento_imagens::adicionar_imagem_equipamento_raw(
        equipamento.id,
        "ENTRADA".to_string(),
        "concurrent.jpg".to_string(),
        "image/jpeg".to_string(),
        "data:image/jpeg;base64,/9j/4Q==".to_string(),
        1,
        None,
        empresa_id,
    );
    let replace = equipamento_imagens::substituir_imagens_equipamento(
        equipamento.id,
        vec![EquipamentoImagemInput {
            categoria: "ENTRADA".to_string(),
            filename: "concurrent-replacement.jpg".to_string(),
            mime_type: "image/jpeg".to_string(),
            tamanho_bytes: Some(1),
            storage_path: "data:image/jpeg;base64,/9j/5Q==".to_string(),
            ..EquipamentoImagemInput::default()
        }],
        concurrent_snapshot,
    );
    let (upload_result, replace_result) = tokio::join!(upload, replace);
    upload_result.map_err(|error| anyhow!(error))?;
    if let Err(error) = replace_result {
        if !error.contains("Conflito de concorrência") {
            return Err(anyhow!("unexpected concurrent photo replacement error: {}", error));
        }
    }
    let after_race = equipamento_imagens::listar_imagens_equipamento(equipamento.id)
        .await
        .map_err(|error| anyhow!(error))?;
    if !after_race
        .iter()
        .any(|image| image.storage_path == "data:image/jpeg;base64,/9j/4Q==")
    {
        return Err(anyhow!("concurrent mobile upload was lost during replacement"));
    }

    // As duas listagens podem produzir o mesmo texto SQL sem filtros. Verifique
    // os dois sentidos em conexões diferentes, mantendo cada par na mesma
    // conexão para cobrir o cache de prepared statements do SQLx.
    let mut legacy_first_connection = pool.acquire().await?;
    let mut paginated_first_connection = pool.acquire().await?;
    let legacy_first = equipamentos::listar_equipamentos_on_connection(
        &mut legacy_first_connection,
        empresa_id,
        Some(0),
        None,
        None,
    )
    .await
    .map_err(|error| anyhow!(error))?;
    let paginated_second = equipamentos::query_equipment_page_on_connection(
        &mut legacy_first_connection,
        empresa_id,
        Some(0),
        None,
        None,
        Some("CADASTRO_RECENTE"),
        equipamentos::UI_PAGE_SIZE,
    )
    .await
    .map_err(|error| anyhow!(error))?;
    let paginated_first = equipamentos::query_equipment_page_on_connection(
        &mut paginated_first_connection,
        empresa_id,
        Some(0),
        None,
        None,
        Some("CADASTRO_RECENTE"),
        equipamentos::UI_PAGE_SIZE,
    )
    .await
    .map_err(|error| anyhow!(error))?;
    let legacy_second = equipamentos::listar_equipamentos_on_connection(
        &mut paginated_first_connection,
        empresa_id,
        Some(0),
        None,
        None,
    )
    .await
    .map_err(|error| anyhow!(error))?;
    for (label, contains_equipment) in [
        ("simple equipment listing", legacy_first.iter().any(|item| item.id == equipamento.id)),
        ("paged listing after simple listing", paginated_second.items.iter().any(|item| item.id == equipamento.id)),
        ("recent paged listing", paginated_first.items.iter().any(|item| item.id == equipamento.id)),
        ("simple listing after recent paged listing", legacy_second.iter().any(|item| item.id == equipamento.id)),
    ] {
        if !contains_equipment {
            return Err(anyhow!("{} omitted the newly created equipment", label));
        }
    }

    // A listagem simples (busca do Balcão e "Entregar ao cliente") usa o mesmo filtro da lista
    // paginada: acha a OS pelo CPF/CNPJ do cliente cadastrado e pelo nome do contato responsável.
    let documento_cliente = cliente.documento.clone().unwrap_or_default();
    let nome_contato = format!("{} Responsável Original", prefix);
    for (label, busca) in [("documento do cliente", documento_cliente.as_str()), ("nome do contato", nome_contato.as_str())] {
        let achados = equipamentos::listar_equipamentos_on_connection(
            &mut legacy_first_connection,
            empresa_id,
            Some(0),
            Some(busca),
            None,
        )
        .await
        .map_err(|error| anyhow!(error))?;
        if !achados.iter().any(|item| item.id == equipamento.id) {
            return Err(anyhow!("simple equipment listing did not find the equipment by {}", label));
        }
    }
    // Marcador de resultado (não é debug): writeln por causa do filtro do pre-qa-check.
    std::io::Write::write_all(&mut std::io::stdout(), b"P1_INTEGRATION_SIMPLE_LISTING_SEARCH=ok\n")?;

    // CNPJ alfanumérico: a busca acha com máscara, minúsculas ou só um trecho, em todas as listas.
    sqlx::query("UPDATE clientes SET documento = '00000000E08G12', cpf_cnpj = '00000000E08G12' WHERE id = $1")
        .bind(cliente.id)
        .execute(&pool)
        .await?;
    for busca in ["00.000.000/E08G-12", "00000000e08g12", "000/e08g"] {
        let achados = equipamentos::listar_equipamentos_on_connection(
            &mut legacy_first_connection,
            empresa_id,
            Some(0),
            Some(busca),
            None,
        )
        .await
        .map_err(|error| anyhow!(error))?;
        if !achados.iter().any(|item| item.id == equipamento.id) {
            return Err(anyhow!("equipment listing did not find the alphanumeric CNPJ by {}", busca));
        }
        let clientes_achados = clientes::listar_clientes_paginados(None, Some(busca.to_string()), None, None)
            .await
            .map_err(|error| anyhow!(error))?;
        if !clientes_achados.items.iter().any(|item| item.id == cliente.id) {
            return Err(anyhow!("client listing did not find the alphanumeric CNPJ by {}", busca));
        }
        // Estas consultas são montadas em tempo de execução: aqui basta o banco aceitá-las.
        commands::portaria::portaria_listar_sessoes(empresa_id, None, Some(busca.to_string()), None, None, None)
            .await
            .map_err(|error| anyhow!(error))?;
        commands::portaria::portaria_listar_contatos(empresa_id, Some(busca.to_string()), None, None, None)
            .await
            .map_err(|error| anyhow!(error))?;
        commands::orcamentos_insumos::listar_orcamentos_insumos(
            Some(commands::orcamentos_insumos::FiltrosOrcamentosInsumos {
                busca: Some(busca.to_string()),
                ..Default::default()
            }),
            None,
        )
        .await
        .map_err(|error| anyhow!(error))?;
    }
    sqlx::query("UPDATE clientes SET documento = $2, cpf_cnpj = $2 WHERE id = $1")
        .bind(cliente.id)
        .bind(&documento_cliente)
        .execute(&pool)
        .await?;
    std::io::Write::write_all(&mut std::io::stdout(), b"P1_INTEGRATION_ALPHANUMERIC_CNPJ_SEARCH=ok\n")?;

    verificacoes::salvar_verificacao_tecnica(VerificacaoInput {
        equipamento_id: equipamento.id,
        empresa_id: Some(empresa_id),
        tecnico_nome: format!("{} Técnico", prefix),
        problema_relatado: format!("{} Problema", prefix),
        diagnostico: Some(format!("{} Diagnóstico", prefix)),
        servicos_necessarios: Some(r#"[{"id":"test-service","descricao":"Limpeza","valor":120.0}]"#.to_string()),
        observacoes: Some(format!("{} Observação inicial", prefix)),
        concluida: Some(true),
        ..VerificacaoInput::default()
    })
    .await
    .map_err(|error| anyhow!(error))?;
    sqlx::query(
        "UPDATE equipamentos
         SET status = 'AGUARDANDO_APROVACAO', valor_orcamento = 300, atualizado_em = NOW()
         WHERE id = $1",
    )
        .bind(equipamento.id)
        .execute(&pool)
        .await
        .context("prepare equipment approval status failed")?;
    sqlx::query("UPDATE verificacoes SET custo_total = 0 WHERE equipamento_id = $1")
        .bind(equipamento.id)
        .execute(&pool)
        .await
        .context("prepare zero-total equipment approval failed")?;
    let approval_token: String = sqlx::query_scalar("SELECT atualizado_em::TEXT FROM equipamentos WHERE id=$1")
        .bind(equipamento.id).fetch_one(&pool).await?;

    let recent_page = equipamentos::listar_equipamentos_paginados(
        Some(0),
        None,
        Some("AGUARDANDO_APROVACAO".to_string()),
        Some("CADASTRO_RECENTE".to_string()),
        None,
        None, // Sem data inicial, como no cenário original.
        None, // Sem data final, como no cenário original.
        None,
    ).await.map_err(|error| anyhow!(error))?;
    if !recent_page.items.iter().any(|item| item.id == equipamento.id) {
        return Err(anyhow!("recent equipment order omitted the expected record"));
    }

    let restricted_profile_permissions = serde_json::to_string(&vec![
        auth::PERMISSION_STOCK_CONTROL.to_string(),
        auth::PERMISSION_COMMUNICATION_SETTINGS.to_string(),
        auth::PERMISSION_MANAGE_PROFILES.to_string(),
    ])
    .context("serialize restricted permissions failed")?;
    let restricted_profile_id: i32 = sqlx::query_scalar(
        "INSERT INTO security_profiles (nome, role, permissions, ativo, is_default, empresa_id, atualizado_em) VALUES ($1, 'OPERADOR', $2, true, false, $3, NOW()) RETURNING id",
    )
    .bind(format!("{} Restricted", prefix))
    .bind(restricted_profile_permissions)
    .bind(empresa_id)
    .fetch_one(&pool)
    .await
    .context("create restricted profile failed")?;

    // Perfil sem empresa nunca é utilizável: some do seletor e não pode ser selecionado.
    let sem_empresa_id: i32 = sqlx::query_scalar(
        "INSERT INTO security_profiles (nome, role, permissions, ativo, is_default, empresa_id, atualizado_em) VALUES ($1, 'OPERADOR', '[]', true, false, NULL, NOW()) RETURNING id",
    )
    .bind(format!("{} Sem empresa", prefix))
    .fetch_one(&pool)
    .await
    .context("create profile without company failed")?;
    let sem_empresa_resultado = auth::set_active_security_profile(sem_empresa_id, String::new(), None).await;
    sqlx::query("DELETE FROM security_profiles WHERE id = $1")
        .bind(sem_empresa_id)
        .execute(&pool)
        .await
        .context("cleanup profile without company failed")?;
    if sem_empresa_resultado.is_ok() {
        return Err(anyhow!("profile without company was selectable"));
    }

    sqlx::query(
        "UPDATE security_profiles SET is_default = (id = $1), atualizado_em = NOW() WHERE ativo = true",
    )
    .bind(restricted_profile_id)
    .execute(&pool)
    .await
    .context("set restricted profile default failed")?;

    // Authentication selects this instance's profile; is_default is not a session switch.
    auth::store_profile_pin(restricted_profile_id, "2468").map_err(|error| anyhow!(error))?;
    auth::set_active_security_profile(restricted_profile_id, "2468".to_string(), None)
        .await
        .map_err(|error| anyhow!(error))?;

    // Perfil com empresa: a prévia do vínculo legado também recusa (só vale para perfil sem empresa,
    // que agora nem chega a entrar na sessão).
    if legacy_regularization::previsualizar_vinculo_empresa_perfil()
        .await
        .is_ok()
    {
        return Err(anyhow!("company bootstrap preview accepted a profile that already has a company"));
    }
    let company_input = legacy_regularization::VinculoEmpresaPerfilInput {
        empresa_id: Some(empresa_id),
        ..Default::default()
    };
    if legacy_regularization::vincular_perfil_ativo_empresa(company_input.clone(), "0000".into())
        .await
        .is_ok()
    {
        return Err(anyhow!("company bootstrap accepted invalid explicit PIN"));
    }
    // O perfil já nasce com empresa ativa (perfil sem empresa não é utilizável, ver acima): o
    // vínculo de perfil legado deve recusar sem alterar nada, nem com o PIN certo.
    let company_before: Option<i32> =
        sqlx::query_scalar("SELECT empresa_id FROM security_profiles WHERE id = $1")
            .bind(restricted_profile_id)
            .fetch_one(&pool)
            .await?;
    if company_before != Some(empresa_id) {
        return Err(anyhow!("restricted profile lost its company"));
    }
    if legacy_regularization::vincular_perfil_ativo_empresa(company_input.clone(), "2468".into())
        .await
        .is_ok()
    {
        return Err(anyhow!("company bootstrap overwrote an existing link"));
    }
    let company_after: Option<i32> =
        sqlx::query_scalar("SELECT empresa_id FROM security_profiles WHERE id = $1")
            .bind(restricted_profile_id)
            .fetch_one(&pool)
            .await?;
    if company_after != Some(empresa_id) {
        return Err(anyhow!("rejected company bootstrap changed profile ownership"));
    }

    // Regularização em lote: prévia/token, invalidação por concorrência e cadeia conflitante.
    let legacy_client_id = insert_legacy_client(
        &pool,
        &format!("{} Legado", prefix),
        "PJ",
        &format!("{:014}", Utc::now().timestamp_millis().rem_euclid(100_000_000_000_000)),
        "11999990000",
    ).await?;
    let legacy_chain_equipment_id = insert_legacy_equipment(
        &pool,
        &format!("{}-REG", prefix),
        &format!("{} Defeito legado", prefix),
        legacy_client_id,
        &format!("{} Legado", prefix),
    ).await?;
    sqlx::query("INSERT INTO verificacoes (equipamento_id, tecnico_nome, problema_relatado) VALUES ($1, $2, $3)")
        .bind(legacy_chain_equipment_id).bind(format!("{} Técnico", prefix)).bind(format!("{} Teste", prefix)).execute(&pool).await?;
    sqlx::query("INSERT INTO equipamento_imagens (equipamento_id, categoria, filename, mime_type, tamanho_bytes, ordem, storage_path) VALUES ($1, 'ENTRADA', $2, 'image/jpeg', 1, 0, $3)")
        .bind(legacy_chain_equipment_id).bind(format!("{}-foto.jpg", prefix)).bind(format!("teste/{}/foto.jpg", prefix)).execute(&pool).await?;
    sqlx::query("INSERT INTO comunicacoes (equipamento_id, tipo, canal, destinatario, contato, mensagem) VALUES ($1, 'ORCAMENTO', 'EMAIL', $2, $3, $4)")
        .bind(legacy_chain_equipment_id).bind(format!("{} Destinatário", prefix)).bind("teste@example.test").bind(format!("{} Mensagem", prefix)).execute(&pool).await?;

    let conflicting_company_id: i32 = sqlx::query_scalar(
        "INSERT INTO empresas (nome, email, status) VALUES ($1, $2, 'ativo') RETURNING id",
    )
    .bind(format!("{} Empresa Conflitante", prefix))
    .bind(format!("{}-conflito@example.test", prefix.to_lowercase()))
    .fetch_one(&pool)
    .await?;
    let conflicting_client_id = insert_legacy_client(
        &pool,
        &format!("{} Cliente Conflitante", prefix),
        "PJ",
        &format!("{:014}", (Utc::now().timestamp_millis() + 2).rem_euclid(100_000_000_000_000)),
        "11999990002",
    ).await?;
    let conflicting_equipment_id: i32 = sqlx::query_scalar(
        "INSERT INTO equipamentos (empresa_id, serial_number, marca, modelo, tipo, status, defeito_relatado, data_entrada, cliente_id, cliente_nome) VALUES ($1, $2, 'TESTE', 'CONFLITO', 'IMPRESSORA', 'RECEBIDO', $3, CURRENT_DATE, $4, $5) RETURNING id",
    )
    .bind(conflicting_company_id)
    .bind(format!("{}-CONFLITO", prefix))
    .bind(format!("{} Defeito conflitante", prefix))
    .bind(conflicting_client_id)
    .bind(format!("{} Cliente Conflitante", prefix))
    .fetch_one(&pool)
    .await?;
    sqlx::query("INSERT INTO verificacoes (equipamento_id, tecnico_nome, problema_relatado) VALUES ($1, $2, $3)")
        .bind(conflicting_equipment_id)
        .bind(format!("{} Técnico conflito", prefix))
        .bind(format!("{} Teste conflito", prefix))
        .execute(&pool)
        .await?;

    let stale_preview = legacy_regularization::previsualizar_regularizacao_legados()
        .await
        .map_err(|e| anyhow!(e))?;
    let late_client_id = insert_legacy_client(
        &pool,
        &format!("{} Tardio", prefix),
        "PF",
        &format!("{:011}", (Utc::now().timestamp_millis() + 1).rem_euclid(100_000_000_000)),
        "11999990001",
    ).await?;
    let stale_result =
        legacy_regularization::executar_regularizacao_legados(stale_preview.token, "2468".into())
            .await;
    if stale_result.is_ok() {
        return Err(anyhow!(
            "preview token should be invalidated after data change"
        ));
    }
    let still_null: Option<i32> = sqlx::query_scalar("SELECT empresa_id FROM clientes WHERE id=$1")
        .bind(legacy_client_id)
        .fetch_one(&pool)
        .await?;
    if still_null.is_some() {
        return Err(anyhow!("stale preview produced a partial update"));
    }

    let preview = legacy_regularization::previsualizar_regularizacao_legados()
        .await
        .map_err(|e| anyhow!(e))?;
    if preview.comunicacoes == 0 || preview.imagens == 0 || preview.verificacoes == 0 {
        return Err(anyhow!("preview omitted legacy dependencies"));
    }
    if !preview
        .conflitos
        .iter()
        .any(|item| item.cliente_id == Some(conflicting_client_id))
    {
        return Err(anyhow!("preview omitted conflicting ownership chain"));
    }
    let invalid_pin =
        legacy_regularization::executar_regularizacao_legados(preview.token.clone(), "0000".into())
            .await;
    if invalid_pin.is_ok() {
        return Err(anyhow!("regularization accepted an invalid explicit PIN"));
    }
    let result =
        legacy_regularization::executar_regularizacao_legados(preview.token, "2468".into())
            .await
            .map_err(|e| anyhow!(e))?;
    if result.clientes < 2 || result.equipamentos == 0 || result.comunicacoes == 0 {
        return Err(anyhow!("regularization did not update the complete chain"));
    }
    let chain: (Option<i32>, Option<i32>, Option<i32>, Option<i32>) = sqlx::query_as(
        "SELECT e.empresa_id, v.empresa_id, i.empresa_id, m.empresa_id FROM equipamentos e JOIN verificacoes v ON v.equipamento_id=e.id JOIN equipamento_imagens i ON i.equipamento_id=e.id JOIN comunicacoes m ON m.equipamento_id=e.id WHERE e.id=$1",
    ).bind(legacy_chain_equipment_id).fetch_one(&pool).await?;
    if chain
        != (
            Some(empresa_id),
            Some(empresa_id),
            Some(empresa_id),
            Some(empresa_id),
        )
    {
        return Err(anyhow!("legacy dependency chain remained inconsistent"));
    }
    let tenant_communication = comunicacoes::registrar_comunicacao(ComunicacaoInput {
        equipamento_id: legacy_chain_equipment_id,
        tipo: "MANUAL".to_string(),
        canal: "EMAIL".to_string(),
        destinatario: format!("{} Destinatário tenant", prefix),
        contato: "tenant@example.test".to_string(),
        mensagem: format!("{} Comunicação tenant", prefix),
        enviado: Some(false),
        ..ComunicacaoInput::default()
    })
    .await
    .map_err(|e| anyhow!(e))?;
    if tenant_communication.empresa_id != Some(empresa_id) {
        return Err(anyhow!("new communication did not inherit equipment company"));
    }
    let conflicting_chain: (Option<i32>, Option<i32>) = sqlx::query_as(
        "SELECT c.empresa_id, v.empresa_id FROM clientes c JOIN equipamentos e ON e.cliente_id=c.id JOIN verificacoes v ON v.equipamento_id=e.id WHERE c.id=$1",
    ).bind(conflicting_client_id).fetch_one(&pool).await?;
    if conflicting_chain != (None, None) {
        return Err(anyhow!("conflicting chain was partially regularized"));
    }

    let denied = equipamentos::aprovar_orcamento(AprovarOrcamentoInput {
        servicos_aprovados: vec!["test-service".to_string()],
        aprovado: None,
        resposta_esperada_id: None,
        motivo_divergencia: None,
        empresa_id,
        equipamento_id: equipamento.id,
        expected_updated_em: approval_token.clone(),
        pagamento: FormaPagamento {
            codigo: FormaPagamentoCodigo::Pix,
            detalhe: None,
        },
    })
    .await;
    if denied.is_ok() {
        return Err(anyhow!(
            "expected denied financial approval but it was allowed"
        ));
    }
    assert_approval_state(&pool, equipamento.id, "AGUARDANDO_APROVACAO", None).await?;

    // Simula a inconsistência observada em produção: equipamento já regularizado,
    // mas verificação técnica antiga ainda sem tenant.
    sqlx::query("UPDATE verificacoes SET empresa_id = NULL WHERE equipamento_id = $1")
        .bind(equipamento.id)
        .execute(&pool)
        .await
        .context("prepare legacy verification tenant gap failed")?;

    let privileged_permissions = serde_json::to_string(&vec![
        auth::PERMISSION_FINANCIAL_ACTIONS.to_string(),
        auth::PERMISSION_STOCK_CONTROL.to_string(),
        auth::PERMISSION_COMMUNICATION_SETTINGS.to_string(),
    ])
    .context("serialize privileged permissions failed")?;
    let privileged_profile_id: i32 = sqlx::query_scalar(
        "INSERT INTO security_profiles (nome, role, permissions, ativo, is_default, empresa_id, atualizado_em) VALUES ($1, 'OPERADOR', $2, true, false, $3, NOW()) RETURNING id",
    )
    .bind(format!("{} Privileged", prefix))
    .bind(privileged_permissions)
    .bind(empresa_id)
    .fetch_one(&pool)
    .await
    .context("create privileged profile failed")?;

    sqlx::query(
        "UPDATE security_profiles SET is_default = (id = $1), atualizado_em = NOW() WHERE ativo = true",
    )
    .bind(privileged_profile_id)
    .execute(&pool)
    .await
    .context("set privileged profile default failed")?;

    // Authentication selects this instance's profile; is_default is not a session switch.
    auth::store_profile_pin(privileged_profile_id, "2468").map_err(|error| anyhow!(error))?;
    auth::set_active_security_profile(privileged_profile_id, "2468".to_string(), None)
        .await
        .map_err(|error| anyhow!(error))?;

    let stale_approval = equipamentos::aprovar_orcamento(AprovarOrcamentoInput {
        servicos_aprovados: vec!["test-service".to_string()],
        aprovado: None,
        resposta_esperada_id: None,
        motivo_divergencia: None,
        empresa_id,
        equipamento_id: equipamento.id,
        expected_updated_em: "2000-01-01T00:00:00Z".to_string(),
        pagamento: FormaPagamento {
            codigo: FormaPagamentoCodigo::Boleto,
            detalhe: None,
        },
    })
    .await;
    if stale_approval.is_ok() {
        return Err(anyhow!("expected approval concurrency conflict"));
    }
    assert_approval_state(&pool, equipamento.id, "AGUARDANDO_APROVACAO", None).await?;
    let legacy_after_rollback: (Option<i32>, Option<String>) = sqlx::query_as(
        "SELECT empresa_id, forma_pagamento_codigo FROM verificacoes WHERE equipamento_id = $1",
    )
    .bind(equipamento.id)
    .fetch_one(&pool)
    .await?;
    if legacy_after_rollback != (None, None) {
        return Err(anyhow!("failed approval partially adopted the legacy verification"));
    }

    let equipamento_aprovado = equipamentos::aprovar_orcamento(AprovarOrcamentoInput {
        servicos_aprovados: vec!["test-service".to_string()],
        aprovado: None,
        resposta_esperada_id: None,
        motivo_divergencia: None,
        empresa_id,
        equipamento_id: equipamento.id,
        expected_updated_em: approval_token,
        pagamento: FormaPagamento {
            codigo: FormaPagamentoCodigo::Pix,
            detalhe: None,
        },
    })
    .await
    .map_err(|error| anyhow!(error))?;
    assert_approval_state(&pool, equipamento.id, "APROVADO", Some("PIX")).await?;
    let approved_totals: (Option<f64>, Option<f64>) = sqlx::query_as(
        "SELECT e.valor_orcamento::FLOAT8, v.custo_total::FLOAT8
         FROM equipamentos e JOIN verificacoes v ON v.equipamento_id = e.id
         WHERE e.id = $1",
    )
    .bind(equipamento.id)
    .fetch_one(&pool)
    .await?;
    if approved_totals != (Some(120.0), Some(120.0)) {
        return Err(anyhow!(
            "approving all services replaced the zero legacy total with the wrong value"
        ));
    }
    println!("P1_INTEGRATION_ZERO_TOTAL_ALL_SERVICES=ok");
    let adopted_company: Option<i32> = sqlx::query_scalar(
        "SELECT empresa_id FROM verificacoes WHERE equipamento_id = $1",
    )
    .bind(equipamento.id)
    .fetch_one(&pool)
    .await?;
    if adopted_company != Some(empresa_id) {
        return Err(anyhow!("successful approval did not adopt the legacy verification tenant"));
    }
    let historico = equipamentos::listar_historico_equipamento(equipamento.id, None)
        .await
        .map_err(|error| anyhow!(error))?;
    if !historico.iter().any(|evento| {
        evento.status == "APROVADO"
            && evento.status_anterior.as_deref() == Some("AGUARDANDO_APROVACAO")
            && evento.motivo == "Orçamento aprovado pelo cliente."
            && !evento.data.trim().is_empty()
    }) {
        return Err(anyhow!("equipment history omitted the audited approval transition"));
    }
    println!("P1_INTEGRATION_LEGACY_VERIFICATION_APPROVAL=ok");
    println!("P1_INTEGRATION_STATUS_HISTORY=ok");

    let verificacao_ajustada = verificacoes::atualizar_servicos_verificacao(
        equipamento.id,
        Some(r#"[{"descricao":"Limpeza técnica completa","valor":120.0}]"#.to_string()),
        Some(r#"[{"descricao":"Kit de manutenção","valor":79.0}]"#.to_string()),
        Some(199.0),
        privileged_profile_id,
        false,
        Some(format!("{} Descrição editada para o PDF", prefix)),
        Some(FormaPagamentoCodigo::Outro),
        Some("Faturamento corporativo em 15 dias".to_string()),
        Some(empresa_id),
        Some(true),
        None,
        None,
    )
    .await
    .map_err(|error| anyhow!(error))?;
    if verificacao_ajustada.forma_pagamento_codigo.as_deref() != Some("OUTRO")
        || verificacao_ajustada.forma_pagamento_detalhe.as_deref()
            != Some("Faturamento corporativo em 15 dias")
        || verificacao_ajustada.observacoes.as_deref()
            != Some(format!("{} Descrição editada para o PDF", prefix).as_str())
    {
        return Err(anyhow!(
            "budget adjustment did not persist description and payment"
        ));
    }

    let verificacao_sem_observacoes = verificacoes::atualizar_servicos_verificacao(
        equipamento.id,
        Some(r#"[{"descricao":"Limpeza técnica completa","valor":120.0}]"#.to_string()),
        Some(r#"[{"descricao":"Kit de manutenção","valor":79.0}]"#.to_string()),
        Some(199.0),
        privileged_profile_id,
        false,
        Some(String::new()),
        Some(FormaPagamentoCodigo::Outro),
        Some("Faturamento corporativo em 15 dias".to_string()),
        Some(empresa_id),
        Some(true),
        None,
        None,
    )
    .await
    .map_err(|error| anyhow!(error))?;
    if verificacao_sem_observacoes
        .observacoes
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
    {
        return Err(anyhow!("budget adjustment did not clear observations"));
    }

    contatos::atualizar_cliente_contato(
        contato.id,
        ClienteContatoInput {
            empresa_id,
            cliente_id: cliente.id,
            nome: format!("{} Responsável Editado", prefix),
            email: Some(format!("{}-editado@example.test", prefix.to_lowercase())),
            telefone: Some("11911112222".to_string()),
            atualizado_em: Some(contato.atualizado_em.clone()),
            preservar_identidade_portal: false,
        },
    )
    .await
    .map_err(|error| anyhow!(error))?;
    contatos::inativar_cliente_contato(contato.id, empresa_id)
        .await
        .map_err(|error| anyhow!(error))?;

    let equipamento_com_snapshot = equipamentos::buscar_equipamento(equipamento.id, None)
        .await
        .map_err(|error| anyhow!(error))?;
    if equipamento_com_snapshot.responsavel_nome.as_deref()
        != Some(format!("{} Responsável Original", prefix).as_str())
        || equipamento_com_snapshot.responsavel_email.as_deref()
            != Some(format!("{}-contato@example.test", prefix.to_lowercase()).as_str())
        || equipamento_com_snapshot.responsavel_telefone.as_deref() != Some("11988887777")
    {
        return Err(anyhow!("equipment responsible snapshot was rewritten"));
    }

    let legacy_equipment_id: i32 = sqlx::query_scalar(
        "INSERT INTO equipamentos
         (empresa_id, serial_number, marca, modelo, tipo, status, defeito_relatado,
          data_entrada, cliente_id, cliente_nome)
         VALUES ($1, $2, 'LEGACY', 'LEGACY', 'IMPRESSORA', 'APROVADO', $3,
                 CURRENT_DATE, $4, $5)
         RETURNING id",
    )
    .bind(empresa_id)
    .bind(format!("{}-LEGACY", prefix))
    .bind(format!("{} Defeito legado", prefix))
    .bind(cliente.id)
    .bind(format!("{} Cliente legado", prefix))
    .fetch_one(&pool)
    .await
    .context("create legacy equipment failed")?;
    sqlx::query(
        "INSERT INTO verificacoes (empresa_id, equipamento_id, tecnico_nome, problema_relatado)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(empresa_id)
    .bind(legacy_equipment_id)
    .bind(format!("{} Técnico legado", prefix))
    .bind(format!("{} Registro sem pagamento", prefix))
    .execute(&pool)
    .await
    .context("create legacy verification failed")?;
    let legacy = equipamentos::buscar_equipamento(legacy_equipment_id, None)
        .await
        .map_err(|error| anyhow!(error))?;
    let legacy_verification =
        verificacoes::buscar_verificacao_tecnica(legacy_equipment_id, Some(empresa_id))
            .await
            .map_err(|error| anyhow!(error))?;
    if legacy.responsavel_contato_id.is_some()
        || legacy.responsavel_nome.is_some()
        || legacy_verification.forma_pagamento_codigo.is_some()
    {
        return Err(anyhow!("legacy nullable contracts were not preserved"));
    }

    sqlx::query("UPDATE equipamentos SET status = 'AGUARDANDO_APROVACAO', valor_orcamento = 199 WHERE id = $1")
        .bind(legacy_equipment_id).execute(&pool).await?;
    sqlx::query("UPDATE verificacoes SET servicos_necessarios = '[]', pecas_necessarias = '[]', custo_total = 0 WHERE equipamento_id = $1")
        .bind(legacy_equipment_id).execute(&pool).await?;
    let legacy_token: String = sqlx::query_scalar("SELECT atualizado_em::TEXT FROM equipamentos WHERE id = $1")
        .bind(legacy_equipment_id).fetch_one(&pool).await?;
    equipamentos::aprovar_orcamento(AprovarOrcamentoInput {
        empresa_id,
        equipamento_id: legacy_equipment_id,
        expected_updated_em: legacy_token,
        pagamento: FormaPagamento { codigo: FormaPagamentoCodigo::Pix, detalhe: None },
        servicos_aprovados: vec![],
        aprovado: Some(true),
        resposta_esperada_id: None,
        motivo_divergencia: None,
    }).await.map_err(|error| anyhow!(error))?;
    assert_approval_state(&pool, legacy_equipment_id, "APROVADO", Some("PIX")).await?;
    let legacy_budget_totals: (Option<f64>, Option<f64>) = sqlx::query_as(
        "SELECT e.valor_orcamento::FLOAT8, v.custo_total::FLOAT8
         FROM equipamentos e JOIN verificacoes v ON v.equipamento_id = e.id
         WHERE e.id = $1",
    )
        .bind(legacy_equipment_id).fetch_one(&pool).await?;
    if legacy_budget_totals != (Some(199.0), Some(199.0)) {
        return Err(anyhow!(
            "approval without services changed the legacy budget total"
        ));
    }
    sqlx::query(
        "UPDATE equipamentos
         SET status = 'AGUARDANDO_APROVACAO', valor_orcamento = 300, atualizado_em = NOW()
         WHERE id = $1",
    )
        .bind(legacy_equipment_id)
        .execute(&pool)
        .await
        .context("prepare legacy budget rejection failed")?;
    sqlx::query("UPDATE verificacoes SET custo_total = 0 WHERE equipamento_id = $1")
        .bind(legacy_equipment_id)
        .execute(&pool)
        .await
        .context("prepare zero-total legacy rejection failed")?;
    let reject_legacy_token: String = sqlx::query_scalar(
        "SELECT atualizado_em::TEXT FROM equipamentos WHERE id = $1",
    )
    .bind(legacy_equipment_id)
    .fetch_one(&pool)
    .await?;
    equipamentos::aprovar_orcamento(AprovarOrcamentoInput {
        empresa_id,
        equipamento_id: legacy_equipment_id,
        expected_updated_em: reject_legacy_token,
        pagamento: FormaPagamento {
            codigo: FormaPagamentoCodigo::Pix,
            detalhe: None,
        },
        servicos_aprovados: vec![],
        aprovado: Some(false),
        resposta_esperada_id: None,
        motivo_divergencia: None,
    })
    .await
    .map_err(|error| anyhow!(error))?;
    assert_approval_state(&pool, legacy_equipment_id, "REPROVADO", Some("PIX")).await?;
    let rejected_budget_totals: (Option<f64>, Option<f64>) = sqlx::query_as(
        "SELECT e.valor_orcamento::FLOAT8, v.custo_total::FLOAT8
         FROM equipamentos e JOIN verificacoes v ON v.equipamento_id = e.id
         WHERE e.id = $1",
    )
    .bind(legacy_equipment_id)
    .fetch_one(&pool)
    .await?;
    if rejected_budget_totals != (Some(300.0), Some(300.0)) {
        return Err(anyhow!(
            "rejecting a zero-total legacy budget erased the equipment value"
        ));
    }
    println!("P1_INTEGRATION_ZERO_TOTAL_LEGACY_REJECTION=ok");

    let produto = produtos::criar_produto(ProdutoInput {
        codigo: format!("{}-PROD", prefix),
        nome: format!("{} Produto", prefix),
        categoria: "RIBBON".to_string(),
        quantidade_estoque: 10,
        quantidade_minima: Some(2),
        quantidade_maxima: Some(30),
        unidade_medida: Some("UN".to_string()),
        preco_custo: 10.0,
        preco_venda: 20.0,
        ..ProdutoInput::default()
    })
    .await
    .map_err(|error| anyhow!(error))?;

    produtos::registrar_movimentacao_estoque(MovimentacaoEstoqueInput {
        produto_id: produto.id,
        tipo: "ENTRADA".to_string(),
        quantidade: 5,
        origem: "p1_critical_integration".to_string(),
        referencia: Some("entrada".to_string()),
    })
    .await
    .map_err(|error| anyhow!(error))?;
    produtos::registrar_movimentacao_estoque(MovimentacaoEstoqueInput {
        produto_id: produto.id,
        tipo: "SAIDA".to_string(),
        quantidade: 3,
        origem: "p1_critical_integration".to_string(),
        referencia: Some("saida".to_string()),
    })
    .await
    .map_err(|error| anyhow!(error))?;

    let produto_final = produtos::buscar_produto(produto.id)
        .await
        .map_err(|error| anyhow!(error))?;
    let saldo = produto_final.quantidade_estoque.unwrap_or_default();
    if saldo != 12 {
        return Err(anyhow!("unexpected final stock: {}", saldo));
    }

    println!("P1_INTEGRATION_PERMISSION_DENIED=ok");
    println!("P1_INTEGRATION_CONCURRENCY_ROLLBACK=ok");
    println!("P1_INTEGRATION_PAYMENT_APPROVAL=ok");
    println!("P1_INTEGRATION_LEGACY_APPROVAL_WITHOUT_SERVICES=ok");
    println!("P1_INTEGRATION_RECENT_EQUIPMENT_ORDER=ok");
    println!("P1_INTEGRATION_CONTACT_SNAPSHOT=ok");
    println!("P1_INTEGRATION_LEGACY_NULLS=ok");
    println!("P1_INTEGRATION_LEGACY_REGULARIZATION=ok");
    println!("P1_INTEGRATION_LEGACY_PROFILE_COMPANY_BOOTSTRAP=ok");
    println!("P1_INTEGRATION_BUDGET_DESCRIPTION=ok");
    println!("P1_INTEGRATION_STOCK_OK=ok:saldo_final={}", saldo);
    println!(
        "P1_INTEGRATION_STATUS_OK=ok:{}",
        equipamento_aprovado.status.unwrap_or_default()
    );
    println!("P1_INTEGRATION_OK");

    sqlx::query("DELETE FROM movimentacoes_estoque WHERE produto_id = $1")
        .bind(produto.id)
        .execute(&pool)
        .await
        .context("cleanup stock movements failed")?;
    sqlx::query("DELETE FROM produtos WHERE id = $1")
        .bind(produto.id)
        .execute(&pool)
        .await
        .context("cleanup product failed")?;
    sqlx::query("DELETE FROM verificacoes WHERE equipamento_id = ANY($1)")
        .bind(vec![
            equipamento.id,
            legacy_equipment_id,
            legacy_chain_equipment_id,
            conflicting_equipment_id,
        ])
        .execute(&pool)
        .await
        .context("cleanup verifications failed")?;
    sqlx::query("DELETE FROM equipamentos WHERE id = ANY($1)")
        .bind(vec![
            equipamento.id,
            legacy_equipment_id,
            legacy_chain_equipment_id,
            conflicting_equipment_id,
        ])
        .execute(&pool)
        .await
        .context("cleanup equipment failed")?;
    sqlx::query("DELETE FROM cliente_contatos WHERE id = $1 OR cliente_id = $2")
        .bind(contato.id)
        .bind(cliente.id)
        .execute(&pool)
        .await
        .context("cleanup contact failed")?;
    sqlx::query("DELETE FROM clientes WHERE id = ANY($1)")
        .bind(vec![
            cliente.id,
            legacy_client_id,
            late_client_id,
            conflicting_client_id,
        ])
        .execute(&pool)
        .await
        .context("cleanup client failed")?;
    sqlx::query("DELETE FROM security_audit_log WHERE profile_id = ANY($1)")
        .bind(vec![bootstrap_profile_id, restricted_profile_id, privileged_profile_id])
        .execute(&pool)
        .await
        .context("cleanup temporary audit events failed")?;
    sqlx::query("DELETE FROM security_profiles WHERE id = ANY($1)")
        .bind(vec![bootstrap_profile_id, restricted_profile_id, privileged_profile_id])
        .execute(&pool)
        .await
        .context("cleanup temporary profiles failed")?;
    if let Some(previous_default_id) = previous_default_id {
        sqlx::query(
            "UPDATE security_profiles SET is_default = (id = $1), atualizado_em = NOW() WHERE ativo = true",
        )
        .bind(previous_default_id)
        .execute(&pool)
        .await
        .context("restore previous default profile failed")?;
    }
    sqlx::query("DELETE FROM empresas WHERE id = $1")
        .bind(empresa_id)
        .execute(&pool)
        .await
        .context("cleanup company failed")?;
    sqlx::query("DELETE FROM empresas WHERE id = $1")
        .bind(conflicting_company_id)
        .execute(&pool)
        .await
        .context("cleanup conflicting company failed")?;

    Ok(())
}

/// Um cliente com `telefone` NULL não pode derrubar a lista nem a busca.
/// `email` e `telefone_secundario` já são opcionais e entram no mesmo assert.
async fn assert_lista_tolera_telefone_nulo(
    pool: &sqlx::PgPool,
    empresa_id: i32,
    prefix: &str,
    cliente_com_telefone_id: i32,
) -> Result<()> {
    let nome = format!("{prefix} Sem Telefone");
    let documento = format!(
        "{:011}",
        (Utc::now().timestamp_millis() + 97).rem_euclid(100_000_000_000)
    );
    let id: i32 = sqlx::query_scalar(
        "INSERT INTO clientes (
            empresa_id, nome, tipo_pessoa, documento, cpf_cnpj,
            telefone, telefone_secundario, email, ativo
         ) VALUES ($1, $2, 'PF', $3, $3, NULL, NULL, NULL, true)
         RETURNING id",
    )
    .bind(empresa_id)
    .bind(&nome)
    .bind(&documento)
    .fetch_one(pool)
    .await
    .context("insert client with NULL telefone failed")?;

    let outcome = async {
        let lista = clientes::listar_clientes(Some(0), None)
            .await
            .map_err(|error| anyhow!("listar_clientes failed with a NULL telefone row: {error}"))?;
        let nulo = lista.iter().find(|row| row.id == id).ok_or_else(|| {
            anyhow!("client with NULL telefone missing from list")
        })?;
        if nulo.telefone.is_some() || nulo.telefone_secundario.is_some() || nulo.email.is_some() {
            return Err(anyhow!(
                "NULL contact fields did not decode as None: telefone={:?} secundario={:?} email={:?}",
                nulo.telefone,
                nulo.telefone_secundario,
                nulo.email
            ));
        }
        if !lista.iter().any(|row| row.id == cliente_com_telefone_id) {
            return Err(anyhow!("NULL telefone row hid the rest of the client list"));
        }

        let busca = clientes::listar_clientes(Some(0), Some(nome.clone()))
            .await
            .map_err(|error| anyhow!("search failed with a NULL telefone row: {error}"))?;
        if !busca.iter().any(|row| row.id == id && row.telefone.is_none()) {
            return Err(anyhow!("search did not return the client with NULL telefone"));
        }

        let pagina = clientes::listar_clientes_paginados(Some(0), Some(nome), None, None)
            .await
            .map_err(|error| anyhow!("paginated search failed with a NULL telefone row: {error}"))?;
        if !pagina.items.iter().any(|row| row.id == id) {
            return Err(anyhow!("paginated search did not return the client with NULL telefone"));
        }

        let buscado = clientes::buscar_cliente(id, None)
            .await
            .map_err(|error| anyhow!("buscar_cliente failed with NULL telefone: {error}"))?;
        if buscado.id != id || buscado.telefone.is_some() || buscado.email.is_some() {
            return Err(anyhow!("buscar_cliente did not tolerate NULL telefone"));
        }
        Ok(())
    }
    .await;

    sqlx::query("DELETE FROM clientes WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await
        .context("cleanup NULL telefone client failed")?;
    outcome
}

async fn assert_approval_state(
    pool: &sqlx::PgPool,
    equipamento_id: i32,
    expected_status: &str,
    expected_payment: Option<&str>,
) -> Result<()> {
    let (status, payment): (String, Option<String>) = sqlx::query_as(
        "SELECT e.status, v.forma_pagamento_codigo
         FROM equipamentos e
         JOIN verificacoes v ON v.equipamento_id = e.id
         WHERE e.id = $1",
    )
    .bind(equipamento_id)
    .fetch_one(pool)
    .await
    .context("fetch approval state failed")?;
    if status != expected_status || payment.as_deref() != expected_payment {
        return Err(anyhow!(
            "unexpected approval state: status={}, payment={:?}",
            status,
            payment
        ));
    }
    Ok(())
}
