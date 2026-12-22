//! ╔══════════════════════════════════════════════════════════════╗
//! ║  commands/mod.rs — Módulo Raiz dos Comandos Tauri            ║
//! ╠══════════════════════════════════════════════════════════════╣
//! ║  Organiza os comandos em submódulos por domínio:             ║
//! ║  - types: Structs de entrada/saída compartilhadas            ║
//! ║  - equipamentos: CRUD de equipamentos (6 comandos)           ║
//! ║  - clientes: CRUD de clientes PF/PJ (5 comandos)             ║
//! ║  - produtos: CRUD de produtos/estoque (5 comandos)           ║
//! ║  - verificacoes: Verificações técnicas (2 comandos)          ║
//! ║  - comunicacoes: Histórico de comunicações (2 comandos)      ║
//! ║  - smtp: Configuração e envio de email (3 comandos)          ║
//! ║  - util: Comandos utilitários (2 comandos)                   ║
//! ╚══════════════════════════════════════════════════════════════╝

pub mod types;
pub mod operator_errors;
pub mod auth;
pub mod cofre_passagem;
pub mod pin_banco;
pub mod equipamentos;
pub mod equipamento_imagens;
pub mod fotos_storage;
pub mod notas_fiscais;
pub mod notas_fiscais_storage;
pub mod notas_fiscais_pdf;
pub mod notas_fiscais_xml;
pub mod photo_server;
pub mod photo_tunnel;
pub mod clientes;
pub mod contatos;
pub mod cnpj;
pub mod produtos;
pub mod orcamento_estoque;
pub mod orcamentos_insumos;
pub mod servicos;
pub mod verificacoes;
pub mod comunicacoes;
pub mod smtp;
pub mod segredos_empresa;
pub mod whatsapp;
pub mod util;
pub mod gastos;
pub mod qr_code;
pub mod storage_config;
pub mod enrollment;
pub mod envio_whatsapp;
pub mod orcamento_correcao;
pub mod orcamento_decisao;
pub mod notificacoes;
pub mod modelos_mensagem;
pub mod suporte;
pub mod portal_cliente;
pub mod public_status;
pub mod image_migration;
pub mod legacy_regularization;

pub mod portal_documentos;
