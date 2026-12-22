// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! ╔══════════════════════════════════════════════════════════════╗
//! ║  main.rs — Entry Point do Backend Tauri                      ║
//! ╠══════════════════════════════════════════════════════════════╣
//! ║  Inicializa o app Tauri, cria a pool PostgreSQL e registra  ║
//! ║  todos os comandos IPC (invoke) disponíveis para o          ║
//! ║  frontend React.                                             ║
//! ║                                                              ║
//! ║  DEPENDE DE:                                                 ║
//! ║  - db.rs (init_database)                                     ║
//! ║  - commands/ (módulos: auth, equipamentos, clientes,         ║
//! ║               produtos, verificacoes, comunicacoes, smtp,    ║
//! ║               whatsapp, util, equipamento_imagens)           ║
//! ║  - tracing (logging estruturado + arquivo local)             ║
//! ║                                                              ║
//! ║  FLUXO DE INICIALIZAÇÃO:                                     ║
//! ║  1. Inicializa tracing para logging estruturado              ║
//! ║  2. Inicializa banco PostgreSQL via block_on (síncrono)     ║
//! ║  3. Inicializa a pool global de banco em db.rs              ║
//! ║  4. Registra todos os comandos IPC usados pelo frontend     ║
//! ╚══════════════════════════════════════════════════════════════╝

mod ao_vivo;
mod commands;
mod db;
mod release_highlights;

use std::sync::OnceLock;
use tracing::{info, Level};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

static LOG_GUARD: OnceLock<WorkerGuard> = OnceLock::new();

fn init_tracing() -> Result<(), String> {
    let max_level = if cfg!(debug_assertions) {
        Level::DEBUG
    } else {
        Level::INFO
    };

    let log_directory = commands::util::autoos_logs_dir()?;
    let file_appender = tracing_appender::rolling::daily(&log_directory, "autoos.log");
    let (file_writer, guard) = tracing_appender::non_blocking(file_appender);
    let _ = LOG_GUARD.set(guard);

    let env_filter = EnvFilter::builder()
        .with_default_directive(max_level.into())
        .from_env_lossy();

    let stdout_layer = fmt::layer()
        .with_target(true)
        .with_thread_ids(true)
        .with_file(true)
        .with_line_number(true);

    let file_layer = fmt::layer()
        .with_ansi(false)
        .with_target(true)
        .with_thread_ids(true)
        .with_file(true)
        .with_line_number(true)
        .with_writer(file_writer);

    let subscriber = tracing_subscriber::registry()
        .with(env_filter)
        .with(stdout_layer)
        .with(file_layer);

    tracing::subscriber::set_global_default(subscriber)
        .map_err(|e| format!("Falha ao configurar tracing: {}", e))
}

fn main() {
    init_tracing().expect("Falha ao configurar tracing");

    info!("AutoOS iniciando...");
    match commands::util::run_local_housekeeping() {
        Ok(status) => info!(
            "Housekeeping local concluído: temp_removidos={}, logs_removidos={}, suporte_removidos={}",
            status.temp_files_removed,
            status.log_files_removed,
            status.support_files_removed
        ),
        Err(error) => info!("Housekeeping local não pôde ser concluído: {}", error),
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            info!("Inicializando banco de dados...");
            match tauri::async_runtime::block_on(db::init_database()) {
                Ok(_pool) => {
                    info!("Banco de dados inicializado com sucesso");
                }
                Err(e) => {
                    let msg = format!("Banco de dados não configurado ou indisponível: {}. O app continuará no modo de configuração.", e);
                    info!("{}", msg);
                }
            }
            // Atualização ao vivo entre computadores: espera o banco ficar pronto sozinha.
            ao_vivo::iniciar(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            release_highlights::get_seen_release_highlights,
            release_highlights::mark_release_highlights_seen,
            // Auth sensível
            commands::auth::get_sensitive_access_status,
            commands::auth::preparar_desbloqueio,
            commands::auth::aquecer_conexao_login,
            commands::auth::configure_sensitive_pin,
            commands::auth::unlock_sensitive_access,
            commands::auth::unlock_session_without_pin,
            commands::auth::lock_sensitive_access,
            commands::auth::set_active_security_profile,
            commands::auth::create_security_profile,
            commands::auth::update_security_profile,
            commands::auth::verificar_credenciais_banco,
            commands::auth::redefinir_pin_via_db,
            commands::auth::list_security_profiles,
            commands::auth::listar_tecnicos_da_empresa,
            commands::auth::deactivate_security_profile,
            commands::auth::reactivate_security_profile,
            commands::auth::deletar_perfil,
            commands::auth::register_security_audit_export,
            commands::auth::list_security_audit_events,
            commands::auth::verificar_config_inatividade,
            commands::auth::salvar_config_inatividade,
            commands::auth::registrar_empresa,
            commands::auth::login_empresa,
            commands::auth::criar_perfil_com_codigo,
            commands::auth::gerar_codigo_primeiro_acesso,
            commands::auth::ativar_perfil_com_codigo,
            commands::auth::salvar_personalizacao_perfil,
            commands::auth::salvar_tema_perfil,
            commands::auth::obter_garantia_servicos_dias,
            commands::auth::salvar_garantia_servicos_dias,
            commands::auth::registrar_tour_visto,
            commands::auth::listar_minhas_acoes,
            // Util
            commands::util::salvar_arquivo_temp,
            commands::util::salvar_exportacao_csv,
            commands::util::copiar_anexo_email_para_temp,
            commands::util::remover_anexo_email_temp,
            commands::util::salvar_ordem_servico_pdf,
            commands::util::salvar_orcamento_pdf,
            commands::util::verificar_documento_existe,
            commands::util::abrir_documento,
            commands::util::abrir_painel_impressoras_windows,
            commands::util::listar_impressoras_windows,
            commands::util::imprimir_teste_bmitag,
            commands::util::abrir_url,
            commands::util::salvar_imagem_equipamento,
            commands::util::salvar_relatorio_status_pdf,
            commands::util::obter_status_schema_banco,
            commands::util::obter_status_ferramentas_backup_postgres,
            commands::util::gerar_backup_postgres,
            commands::util::restaurar_backup_postgres,
            commands::util::obter_diagnostico_suporte_local,
            commands::util::exportar_pacote_suporte_local,
            commands::util::carregar_config_banco,
            commands::util::obter_config_banco_atual,
            commands::util::salvar_config_banco,
            commands::util::testar_config_banco,
            commands::util::verificar_status_banco,
            commands::util::obter_erro_inicializacao_banco,
            commands::util::tentar_reconectar_banco,
            commands::util::verificar_saude_banco,
            commands::util::reiniciar_banco_com_config,
            // Equipamentos
            commands::equipamentos::listar_equipamentos,
            commands::equipamentos::listar_equipamentos_paginados,
            commands::equipamentos::contar_equipamentos_por_status,
            commands::equipamentos::listar_nomes_tecnicos_verificacoes,
            commands::auth::obter_empresa_ativa,
            commands::equipamentos::listar_equipamentos_cliente,
            commands::equipamentos::listar_movimento_bancada,
            commands::equipamentos::buscar_equipamento,
            commands::equipamentos::listar_historico_equipamento,
            commands::equipamentos::buscar_equipamentos_por_serial,
            commands::equipamentos::criar_equipamento,
            commands::equipamentos::atualizar_equipamento,
            commands::equipamentos::definir_responsavel_equipamento,
            commands::equipamentos::deletar_equipamento,
            commands::equipamentos::atualizar_status_equipamento,
            commands::orcamento_decisao::obter_decisao_orcamento,
            commands::orcamento_decisao::marcar_solicitacao_orcamento_tratada,
            commands::orcamento_decisao::analisar_ajuste_orcamento,
            commands::orcamento_decisao::prorrogar_prazo_orcamento,
            commands::portal_cliente::listar_alertas_portal,
            commands::portal_cliente::contar_alertas_portal_nao_lidos,
            commands::portal_cliente::marcar_alertas_portal_lidos,
            commands::notificacoes::listar_avisos_internos,
            commands::notificacoes::marcar_avisos_lidos,
            commands::notificacoes::salvar_avisos_desligados,
            commands::portaria::portaria_obter_config,
            commands::portaria::portaria_salvar_config,
            commands::portaria::portaria_listar_sessoes,
            commands::portaria::portaria_encerrar_atendimento,
            commands::portaria::portaria_listar_assuntos,
            commands::portaria::portaria_salvar_assunto,
            commands::portaria::portaria_listar_concorrentes,
            commands::portaria::portaria_adicionar_concorrente,
            commands::portaria::portaria_remover_concorrente,
            commands::portaria::portaria_listar_contatos,
            commands::portaria::portaria_excluir_contato,
            commands::modelos_mensagem::listar_modelos_mensagem,
            commands::modelos_mensagem::salvar_modelo_mensagem,
            commands::modelos_mensagem::excluir_modelo_mensagem,
            commands::suporte::obter_config_suporte,
            commands::suporte::salvar_config_suporte,
            commands::suporte::promover_token_suporte_local,
            commands::suporte::abrir_chamado_suporte,
            commands::suporte::listar_chamados_suporte,
            commands::suporte::buscar_chamado_suporte,
            commands::suporte::listar_mensagens_chamado,
            commands::suporte::sincronizar_suporte,
            commands::suporte::responder_chamado_suporte,
            commands::suporte::retorno_chamado_suporte,
            commands::portal_cliente::definir_acesso_portal_contato,
            commands::portal_cliente::definir_senha_portal_contato,
            commands::portal_cliente::ver_senha_portal_contato,
            commands::portal_cliente::publicar_orcamento_portal,
            commands::portal_documentos::publicar_documento_portal,
            commands::portal_cliente::listar_orcamentos_pendentes_portal,
            commands::portal_cliente::publicar_orcamentos_pendentes_portal,
            commands::portal_cliente::obter_contato_portal_empresa,
            commands::portal_cliente::salvar_contato_portal_empresa,
            commands::portal_cliente::obter_estado_portal,
            commands::portal_cliente::obter_destinatario_orcamento,
            commands::portal_cliente::preparar_acesso_portal,
            commands::portal_cliente::definir_estado_portal,
            commands::orcamento_correcao::analisar_correcao_decisao,
            commands::orcamento_correcao::corrigir_decisao_orcamento,
            commands::envio_whatsapp::solicitar_envio_whatsapp,
            commands::public_status::obter_link_status_publico,
            commands::public_status::criar_link_status_publico,
            commands::public_status::revogar_link_status_publico,
            commands::public_status::gerar_qr_link_status_publico,
            commands::equipamento_imagens::listar_imagens_equipamento,
            commands::equipamento_imagens::substituir_imagens_equipamento,
            commands::equipamento_imagens::adicionar_imagem_equipamento,
            commands::equipamento_imagens::remover_imagem_equipamento,
            commands::photo_server::start_photo_server,
            commands::photo_server::stop_photo_server,
            commands::photo_server::generate_upload_token,
            commands::photo_server::consultar_status_foto,
            commands::qr_code::gerar_qr_upload,
            commands::photo_tunnel::salvar_config_photo_tunnel,
            commands::photo_tunnel::carregar_config_photo_tunnel,
            // Clientes
            commands::clientes::listar_clientes,
            commands::clientes::listar_clientes_paginados,
            commands::clientes::contar_clientes_por_filtro,
            commands::clientes::resumo_cliente,
            commands::clientes::buscar_cliente,
            commands::clientes::listar_historico_equipamentos_cliente,
            commands::clientes::listar_passagens_historico_cliente,
            commands::clientes::criar_cliente,
            commands::clientes::atualizar_cliente,
            commands::legacy_regularization::previsualizar_vinculo_empresa_perfil,
            commands::legacy_regularization::vincular_perfil_ativo_empresa,
            commands::legacy_regularization::previsualizar_regularizacao_legados,
            commands::legacy_regularization::executar_regularizacao_legados,
            commands::clientes::deletar_cliente,
            commands::cnpj::consultar_cnpj,
            // Contatos de cliente
            commands::contatos::listar_cliente_contatos,
            commands::contatos::criar_cliente_contato,
            commands::contatos::atualizar_cliente_contato,
            commands::contatos::inativar_cliente_contato,
            // Produtos
            commands::produtos::listar_produtos,
            commands::produtos::listar_produtos_paginados,
            commands::produtos::resumo_estoque,
            commands::produtos::buscar_produto,
            commands::produtos::criar_produto,
            commands::produtos::atualizar_produto,
            commands::produtos::deletar_produto,
            commands::produtos::registrar_movimentacao_estoque,
            commands::produtos::uso_produto_em_orcamentos,
            // Gastos
            commands::gastos::listar_gastos_fixos,
            commands::gastos::criar_gasto_fixo,
            commands::gastos::atualizar_gasto_fixo,
            commands::gastos::listar_gastos_variaveis,
            commands::gastos::criar_gasto_variavel,
            commands::gastos::carregar_financas,
            commands::gastos::resumo_financas_ano,
            // Notas fiscais (0076)
            commands::notas_fiscais::listar_notas_fiscais,
            commands::notas_fiscais::ler_xml_nota_fiscal,
            commands::notas_fiscais::ler_pdf_nota_fiscal,
            commands::notas_fiscais::anexar_nota_fiscal,
            commands::notas_fiscais::editar_nota_fiscal,
            commands::notas_fiscais::acrescentar_arquivo_nota_fiscal,
            commands::notas_fiscais::excluir_nota_fiscal,
            commands::notas_fiscais::abrir_arquivo_nota_fiscal,
            commands::notas_fiscais::baixar_arquivo_nota_fiscal,
            // Serviços (catálogo)
            commands::servicos::listar_servicos,
            commands::servicos::listar_servicos_paginados,
            commands::servicos::listar_servicos_catalogo_ativos,
            commands::servicos::buscar_servico,
            commands::servicos::criar_servico,
            commands::servicos::atualizar_servico,
            commands::servicos::deletar_servico,
            commands::servicos::reativar_servico,
            commands::servicos::contar_servicos,
            // Verificações
            commands::verificacoes::salvar_verificacao_tecnica,
            commands::verificacoes::buscar_verificacao_tecnica,
            commands::verificacoes::atualizar_servicos_verificacao,
            commands::equipamentos::aprovar_orcamento,
            commands::orcamento_estoque::listar_consumos_orcamento,
            commands::orcamento_estoque::listar_pecas_baixa_pendente,
            commands::orcamento_estoque::baixar_pecas_pendentes,
            commands::orcamentos_insumos::listar_orcamentos_insumos,
            commands::orcamentos_insumos::contar_orcamentos_insumos_por_status,
            commands::orcamentos_insumos::obter_orcamento_insumos,
            commands::orcamentos_insumos::criar_orcamento_insumos,
            commands::orcamentos_insumos::atualizar_orcamento_insumos,
            commands::orcamentos_insumos::obter_whatsapp_venda,
            commands::orcamentos_insumos::solicitar_whatsapp_venda,
            commands::orcamentos_insumos::marcar_orcamento_insumos_enviado,
            commands::orcamentos_insumos::aprovar_orcamento_insumos,
            commands::orcamentos_insumos::reprovar_orcamento_insumos,
            commands::orcamentos_insumos::cancelar_orcamento_insumos,
            commands::orcamentos_insumos::excluir_orcamento_insumos,
            commands::orcamentos_insumos::marcar_orcamento_insumos_entregue,
            // Comunicações
            commands::comunicacoes::registrar_comunicacao,
            commands::comunicacoes::listar_comunicacoes,
            // SMTP
            commands::smtp::salvar_config_smtp,
            commands::smtp::carregar_config_smtp,
            commands::smtp::salvar_config_smtp_empresa,
            commands::smtp::promover_config_smtp_local,
            commands::smtp::enviar_email,
            commands::smtp::copia_gerencia_da_empresa,
            // Storage Config (Supabase)
            commands::storage_config::salvar_config_storage,
            commands::storage_config::carregar_config_storage,
            // Enrollment
            commands::enrollment::generate_enrollment_code,
            commands::enrollment::validate_enrollment_code,
            commands::auth::provision_pin_with_enrollment,
            // Image Migration
            commands::image_migration::migrate_images_to_storage,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
