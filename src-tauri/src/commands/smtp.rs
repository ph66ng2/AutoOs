//! ╔══════════════════════════════════════════════════════════════╗
//! ║  commands/smtp.rs — Configuração e Envio de Email SMTP       ║
//! ╠══════════════════════════════════════════════════════════════╣
//! ║  - salvar_config_smtp: Salva configuração no keyring         ║
//! ║  - salvar_config_smtp_empresa: Salva a da empresa (cifrada)  ║
//! ║  - promover_config_smtp_local: Cofre local → empresa         ║
//! ║  - carregar_config_smtp: Carrega configuração (sem senha)    ║
//! ║  - enviar_email: Envia email real via SMTP                   ║
//! ╚══════════════════════════════════════════════════════════════╝
//!
//! Precedência no envio (ver `segredos_empresa::escolher_origem`): configuração da empresa
//! (banco, senha cifrada) → cofre deste computador (legado, só quando a empresa não tem
//! configuração ou ela não pode ser decifrada aqui). Nenhuma credencial SMTP vem no instalador.

use crate::commands::segredos_empresa::{
    self, chave_atual, escolher_origem, ler_linha, DetalhesOrigem, LinhaConfigEmpresa,
    SmtpDaEmpresa,
};
use crate::commands::types::{
    EmailAttachmentInput, EmailSendInput, SmtpConfigInput, SmtpConfigPublica, SmtpConfigResponse,
    SmtpConfigStored,
};
use crate::commands::auth::{
    record_security_event, require_permission, require_sensitive_access, PERMISSION_COMMUNICATION_SETTINGS,
};
use crate::db::get_pool;
use keyring::Entry;
use lettre::{
    Address,
    message::{header::ContentType, Attachment, Mailbox, MultiPart, SinglePart},
    transport::smtp::authentication::Credentials,
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};
use std::env;
use chrono::{DateTime, Utc};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use tracing::{debug, error, info, instrument, warn};

/// Timeout para conexão e envio SMTP. Sem timeout o cliente pode ficar
/// pendurado indefinidamente em caso de host/porta incorretos ou servidor
/// que não responde (ex.: STARTTLS contra porta de SMTPS implícito).
const SMTP_TIMEOUT: Duration = Duration::from_secs(30);

/// Porta padrão de SMTPS implícito (TLS desde o handshake).
/// Diferente de 587 (STARTTLS), que conecta em texto plano e faz upgrade.
const SMTPS_IMPLICIT_PORT: u16 = 465;

const KEYRING_SERVICE: &str = "autoos";
const KEYRING_USER: &str = "smtp_config";
const AUTOOS_TEMP_DIR: &str = "autoos";

fn get_keyring_entry() -> Result<Entry, String> {
    Entry::new(KEYRING_SERVICE, KEYRING_USER).map_err(|e| {
        error!("Erro ao criar entrada keyring: {}", e);
        e.to_string()
    })
}

fn load_stored_smtp_config() -> Result<Option<SmtpConfigStored>, String> {
    let entry = get_keyring_entry()?;
    let json = match entry.get_password() {
        Ok(password) => password,
        Err(_) => return Ok(None),
    };

    let stored = serde_json::from_str(&json).map_err(|e| {
        error!("Erro ao deserializar config SMTP: {}", e);
        e.to_string()
    })?;

    Ok(Some(stored))
}

/// Cofre local sem derrubar o envio: uma falha do cofre só faz o app seguir para a empresa.
fn smtp_local() -> Option<SmtpConfigStored> {
    load_stored_smtp_config().unwrap_or_else(|_| {
        warn!("Cofre local do SMTP ilegível; seguindo sem ele");
        None
    })
}

fn stored_da_empresa(smtp: SmtpDaEmpresa) -> SmtpConfigStored {
    SmtpConfigStored {
        host: smtp.host,
        port: smtp.port,
        username: smtp.username,
        from_name: smtp.from_name,
        from_email: smtp.from_email,
        use_tls: smtp.use_tls,
        password: smtp.password,
    }
}

/// SMTP da empresa da sessão, aberto com a chave deste computador. `None` quando a empresa não
/// tem SMTP, o banco não responde ou este computador não consegue decifrar (registra o motivo,
/// nunca o segredo).
async fn smtp_da_empresa_da_sessao() -> Option<SmtpConfigStored> {
    let pool = get_pool().await.ok()?;
    let empresa_id = crate::commands::auth::require_active_session_company_id_without_touch(&pool).await.ok()?;
    let linha = ler_linha(&pool, empresa_id).await.ok()??;
    let chave = chave_atual();
    match linha.abrir_smtp(empresa_id, chave.as_ref()) {
        Ok(smtp) => smtp.map(stored_da_empresa),
        Err(motivo) => {
            warn!("SMTP da empresa indisponível neste computador: {motivo}");
            None
        }
    }
}

/// Configuração SMTP para enviar, pela precedência do módulo.
async fn config_smtp_em_uso() -> Result<SmtpConfigStored, String> {
    let empresa = smtp_da_empresa_da_sessao().await;
    // O cofre local só é lido quando a empresa não tem configuração utilizável aqui.
    let local = if empresa.is_some() { None } else { smtp_local().filter(|config| !config.password.is_empty()) };
    let (config, origem) = escolher_origem(empresa, local)
        .ok_or_else(|| "Configure o SMTP primeiro".to_string())?;
    debug!("SMTP em uso: {:?}", origem);
    Ok(config)
}

fn validate_smtp_config(config: &SmtpConfigInput) -> Result<(), String> {
    if config.host.trim().is_empty() {
        return Err("Host SMTP é obrigatório".to_string());
    }

    if config.port == 0 {
        return Err("Porta SMTP inválida".to_string());
    }

    if config.username.trim().is_empty() {
        return Err("Usuário SMTP é obrigatório".to_string());
    }

    if config.from_name.trim().is_empty() {
        return Err("Nome do remetente é obrigatório".to_string());
    }

    config
        .from_email
        .trim()
        .parse::<Address>()
        .map_err(|_| "Email do remetente inválido".to_string())?;

    Ok(())
}

fn autoos_temp_dir() -> Result<PathBuf, String> {
    let temp_dir = env::temp_dir().join(AUTOOS_TEMP_DIR);
    fs::create_dir_all(&temp_dir).map_err(|e| {
        error!("Erro ao preparar diretório temporário do app: {}", e);
        format!("Erro ao preparar diretório temporário: {}", e)
    })?;
    Ok(temp_dir)
}

fn sanitize_leaf_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Nome do anexo é obrigatório".to_string());
    }

    let path = Path::new(trimmed);
    if path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err("Nome do anexo inválido".to_string());
    }

    let leaf = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "Nome do anexo inválido".to_string())?;

    let sanitized: String = leaf
        .chars()
        .map(|character| match character {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' | '_' => character,
            _ => '_',
        })
        .collect();

    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        return Err("Nome do anexo inválido".to_string());
    }

    Ok(sanitized)
}

fn resolve_allowed_attachment_path(path: &str) -> Result<PathBuf, String> {
    let allowed_root = autoos_temp_dir()?;
    let allowed_root = fs::canonicalize(&allowed_root).map_err(|e| {
        error!("Erro ao resolver diretório temporário seguro: {}", e);
        "Diretório temporário seguro indisponível".to_string()
    })?;

    let requested_path = Path::new(path);
    if !requested_path.is_absolute() {
        return Err("Anexos por caminho devem estar no diretório temporário do app".to_string());
    }

    let canonical = fs::canonicalize(requested_path).map_err(|e| {
        error!("Erro ao resolver caminho do anexo: {}", e);
        format!("Erro ao acessar anexo informado: {}", e)
    })?;

    if !canonical.starts_with(&allowed_root) {
        warn!("Tentativa de acesso a anexo fora do diretório temporário permitido");
        return Err("Anexo fora do diretório temporário permitido".to_string());
    }

    Ok(canonical)
}

/// Salvar configuração SMTP no keyring do sistema.
#[tauri::command]
#[instrument(skip_all)]
pub async fn salvar_config_smtp(config: SmtpConfigInput) -> Result<bool, String> {
    let actor = require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    validate_smtp_config(&config)?;
    debug!("Salvando configuração SMTP");

    let existing_password = load_stored_smtp_config()?
        .map(|stored| stored.password)
        .unwrap_or_default();

    let password = config
        .password
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(existing_password);

    let stored = SmtpConfigStored {
        host: config.host.trim().to_string(),
        port: config.port,
        username: config.username.trim().to_string(),
        from_name: config.from_name.trim().to_string(),
        from_email: config.from_email.trim().to_string(),
        use_tls: config.use_tls,
        password,
    };

    let json = serde_json::to_string(&stored).map_err(|e| {
        error!("Erro ao serializar config SMTP: {}", e);
        e.to_string()
    })?;

    let entry = get_keyring_entry()?;

    entry.set_password(&json).map_err(|e| {
        error!("Erro ao salvar no keyring: {}", e);
        e.to_string()
    })?;

    record_security_event(
        "SMTP_CONFIG_SAVED",
        Some(&actor),
        format!(
            "host={}; port={}; username={}; use_tls={}",
            stored.host,
            stored.port,
            stored.username,
            stored.use_tls,
        ),
        true,
    )
    .await;

    info!("Configuração SMTP salva com sucesso");
    Ok(true)
}

/// Carregar configuração SMTP (sem senha): a em uso, a da empresa e a deste computador.
#[tauri::command]
#[instrument(skip_all)]
pub async fn carregar_config_smtp() -> Result<SmtpConfigResponse, String> {
    require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    debug!("Carregando configuração SMTP");
    Ok(montar_resposta_smtp().await)
}

/// Linha da empresa da sessão, ou o motivo (sem segredo) de não ter sido lida.
async fn linha_da_empresa_da_sessao() -> Result<(i32, Option<LinhaConfigEmpresa>), String> {
    let pool = get_pool().await.map_err(|_| "sem conexão com o banco".to_string())?;
    let empresa_id = crate::commands::auth::require_active_session_company_id(&pool).await?;
    Ok((empresa_id, ler_linha(&pool, empresa_id).await?))
}

async fn montar_resposta_smtp() -> SmtpConfigResponse {
    let local = smtp_local();
    let chave = chave_atual();
    let leitura = linha_da_empresa_da_sessao().await;
    let mut detalhes = DetalhesOrigem {
        neste_computador: local.as_ref().is_some_and(|config| !config.password.is_empty()),
        chave_disponivel: chave.is_ok() && leitura.is_ok(),
        ..Default::default()
    };
    let mut empresa_publica = None;
    let mut empresa_aberta = None;
    match &leitura {
        Ok((empresa_id, Some(linha))) => {
            empresa_publica = linha.smtp_publico().map(|publico| SmtpConfigPublica {
                host: publico.host,
                port: publico.port,
                username: publico.username,
                from_name: publico.from_name,
                from_email: publico.from_email,
                use_tls: publico.use_tls,
                has_password: linha.smtp_senha_cifrada.is_some(),
            });
            detalhes.empresa_configurada = linha.smtp_configurado();
            detalhes.empresa_atualizado_em = linha.smtp_atualizado_em.map(segredos_empresa::timestamp_integracao_para_tela);
            detalhes.empresa_atualizado_por = linha.smtp_atualizado_por.clone();
            match linha.abrir_smtp(*empresa_id, chave.as_ref()) {
                Ok(aberta) => empresa_aberta = aberta.map(stored_da_empresa),
                Err(motivo) => detalhes.empresa_indisponivel_motivo = Some(motivo),
            }
        }
        Ok((_, None)) => {
            if let Err(motivo) = &chave {
                detalhes.empresa_indisponivel_motivo = Some(motivo.mensagem().to_string());
            }
        }
        Err(motivo) => detalhes.empresa_indisponivel_motivo = Some(motivo.clone()),
    }
    detalhes.empresa_disponivel = empresa_aberta.is_some();
    let computador = local.as_ref().map(SmtpConfigStored::publica);
    let local_com_senha = local.filter(|config| !config.password.is_empty());
    let em_uso = escolher_origem(empresa_aberta, local_com_senha);
    detalhes.origem = em_uso.as_ref().map(|(_, origem)| *origem);
    let publica = em_uso
        .map(|(config, _)| config.publica())
        .or_else(|| computador.clone())
        .unwrap_or(SmtpConfigPublica {
            host: String::new(),
            port: SMTPS_IMPLICIT_PORT,
            username: String::new(),
            from_name: String::new(),
            from_email: String::new(),
            use_tls: true,
            has_password: false,
        });
    SmtpConfigResponse {
        host: publica.host,
        port: publica.port,
        username: publica.username,
        from_name: publica.from_name,
        from_email: publica.from_email,
        use_tls: publica.use_tls,
        has_password: publica.has_password,
        detalhes_origem: detalhes,
        empresa: empresa_publica,
        computador,
    }
}

fn chave_para_gravar() -> Result<segredos_empresa::ChaveConfig, String> {
    chave_atual().map_err(|motivo| {
        format!("Não é possível salvar para a empresa neste computador: {}.", motivo.mensagem())
    })
}

const ERRO_CHAVE_EMPRESA: &str = "Não é possível gravar a configuração da empresa neste computador: a configuração atual da empresa foi cifrada com outra chave (o segredo não confere). Use um computador com a chave correta.";

fn validar_chave_smtp_existente(linha: Option<&LinhaConfigEmpresa>, empresa_id: i32, chave: &segredos_empresa::ChaveConfig) -> Result<(), String> {
    if let Some(linha) = linha.filter(|linha| linha.smtp_senha_cifrada.is_some()) {
        linha.abrir_smtp(empresa_id, Ok(chave)).map_err(|_| ERRO_CHAVE_EMPRESA)?.ok_or(ERRO_CHAVE_EMPRESA)?;
    }
    Ok(())
}

/// Grava o SMTP da empresa da sessão (todos os computadores passam a usá-lo). Senha em branco
/// mantém a atual da empresa.
#[tauri::command]
#[instrument(skip_all)]
pub async fn salvar_config_smtp_empresa(config: SmtpConfigInput) -> Result<SmtpConfigResponse, String> {
    let actor = require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    validate_smtp_config(&config)?;
    let chave = chave_para_gravar()?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = crate::commands::auth::require_active_session_company_id(&pool).await?;
    let senha_nova = config
        .password
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let informou_senha = senha_nova.is_some();
    let token = config.empresa_atualizado_em.as_deref().map(DateTime::parse_from_rfc3339).transpose()
        .map_err(|_| "Token de concorrência SMTP inválido. Recarregue antes de salvar novamente.".to_string())?
        .map(|dt| dt.with_timezone(&Utc));
    let mut tx = pool.begin().await.map_err(|_| "Não foi possível iniciar a gravação SMTP.".to_string())?;
    let linha = sqlx::query_as::<_, LinhaConfigEmpresa>("SELECT smtp_host, smtp_porta, smtp_usa_tls, smtp_usuario, smtp_remetente_nome, smtp_remetente_email, smtp_senha_cifrada, smtp_senha_versao_chave, smtp_atualizado_em, smtp_atualizado_por, slack_token_cifrado, slack_token_versao_chave, slack_atualizado_em, slack_atualizado_por FROM autoos_privado.config_integracoes_empresa WHERE empresa_id = $1 FOR UPDATE")
        .bind(empresa_id).fetch_optional(&mut *tx).await.map_err(|_| "Não foi possível ler a configuração SMTP da empresa.".to_string())?;
    if linha.as_ref().and_then(|l| l.smtp_atualizado_em) != token {
        return Err("Conflito de concorrência: a configuração SMTP da empresa foi alterada em outro computador. Recarregue antes de salvar novamente.".to_string());
    }
    validar_chave_smtp_existente(linha.as_ref(), empresa_id, &chave)?;
    let password = match senha_nova {
        Some(senha) => senha,
        None => {
            let linha = linha.unwrap_or_default();
            match linha.abrir_smtp(empresa_id, Ok(&chave)) {
                Ok(Some(atual)) => atual.password,
                Ok(None) => return Err("Informe a senha do SMTP da empresa.".to_string()),
                Err(motivo) => {
                    return Err(format!(
                        "Informe a senha de novo: a senha atual da empresa não pode ser lida neste computador ({motivo})."
                    ))
                }
            }
        }
    };
    let smtp = SmtpDaEmpresa {
        host: config.host.trim().to_string(),
        port: config.port,
        use_tls: config.use_tls,
        username: config.username.trim().to_string(),
        from_name: config.from_name.trim().to_string(),
        from_email: config.from_email.trim().to_string(),
        password,
    };
    segredos_empresa::gravar_smtp(&mut *tx, empresa_id, &smtp, &chave, &actor.nome, token).await?;
    tx.commit().await.map_err(|_| "Não foi possível concluir a gravação SMTP.".to_string())?;
    record_security_event(
        "SMTP_EMPRESA_CONFIG_SALVA",
        Some(&actor),
        format!(
            "empresa_id={empresa_id}; host={}; port={}; username={}; use_tls={}; senha_nova={informou_senha}; versao_chave={}",
            smtp.host,
            smtp.port,
            smtp.username,
            smtp.use_tls,
            chave.versao(),
        ),
        true,
    )
    .await;
    info!("Configuração SMTP da empresa salva");
    Ok(montar_resposta_smtp().await)
}

/// "Usar a configuração deste computador para toda a empresa": copia o SMTP do cofre local
/// (com a senha) para a configuração da empresa, cifrada.
#[tauri::command]
#[instrument(skip_all)]
pub async fn promover_config_smtp_local(empresa_atualizado_em: Option<String>) -> Result<SmtpConfigResponse, String> {
    let actor = require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    let local = load_stored_smtp_config()
        .map_err(|_| "Não foi possível ler o SMTP do cofre deste computador.".to_string())?
        .filter(|config| !config.password.is_empty())
        .ok_or_else(|| "Este computador não tem SMTP com senha guardado no cofre.".to_string())?;
    validate_smtp_config(&SmtpConfigInput {
        host: local.host.clone(),
        port: local.port,
        username: local.username.clone(),
        from_name: local.from_name.clone(),
        from_email: local.from_email.clone(),
        use_tls: local.use_tls,
        password: None,
        empresa_atualizado_em: None,
    })?;
    let chave = chave_para_gravar()?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = crate::commands::auth::require_active_session_company_id(&pool).await?;
    let smtp = SmtpDaEmpresa {
        host: local.host,
        port: local.port,
        use_tls: local.use_tls,
        username: local.username,
        from_name: local.from_name,
        from_email: local.from_email,
        password: local.password,
    };
    let mut tx = pool.begin().await.map_err(|_| "Não foi possível iniciar a gravação SMTP.".to_string())?;
    let linha = sqlx::query_as::<_, LinhaConfigEmpresa>("SELECT smtp_host, smtp_porta, smtp_usa_tls, smtp_usuario, smtp_remetente_nome, smtp_remetente_email, smtp_senha_cifrada, smtp_senha_versao_chave, smtp_atualizado_em, smtp_atualizado_por, slack_token_cifrado, slack_token_versao_chave, slack_atualizado_em, slack_atualizado_por FROM autoos_privado.config_integracoes_empresa WHERE empresa_id = $1 FOR UPDATE")
        .bind(empresa_id).fetch_optional(&mut *tx).await.map_err(|_| "Não foi possível ler a configuração SMTP da empresa.".to_string())?;
    let token = empresa_atualizado_em.as_deref().map(DateTime::parse_from_rfc3339).transpose()
        .map_err(|_| "Token de concorrência SMTP inválido. Recarregue antes de salvar novamente.".to_string())?
        .map(|dt| dt.with_timezone(&Utc));
    if linha.as_ref().and_then(|l| l.smtp_atualizado_em) != token {
        return Err("Conflito de concorrência: a configuração SMTP da empresa foi alterada em outro computador. Recarregue antes de salvar novamente.".to_string());
    }
    validar_chave_smtp_existente(linha.as_ref(), empresa_id, &chave)?;
    segredos_empresa::gravar_smtp(&mut *tx, empresa_id, &smtp, &chave, &actor.nome, token).await?;
    tx.commit().await.map_err(|_| "Não foi possível concluir a gravação SMTP.".to_string())?;
    record_security_event(
        "SMTP_EMPRESA_CONFIG_PROMOVIDA",
        Some(&actor),
        format!(
            "empresa_id={empresa_id}; host={}; port={}; username={}; use_tls={}; versao_chave={}",
            smtp.host,
            smtp.port,
            smtp.username,
            smtp.use_tls,
            chave.versao(),
        ),
        true,
    )
    .await;
    info!("Configuração SMTP deste computador promovida para a empresa");
    Ok(montar_resposta_smtp().await)
}

fn montar_mailbox(nome: &str, email: &str) -> Result<Mailbox, lettre::address::AddressError> {
    let nome = nome.trim();
    let email = email.trim();
    let nome = (!nome.is_empty() && nome != email && !nome.contains('@'))
        .then(|| nome.to_owned());
    Ok(Mailbox::new(nome, email.parse()?))
}

/// Enviar email real via SMTP.
/// Suporta anexos (bytes diretos ou caminho de arquivo).
#[tauri::command]
#[instrument(skip_all)]
pub async fn enviar_email(input: EmailSendInput) -> Result<bool, String> {
    let actor = require_sensitive_access()?;
    debug!("Enviando email via SMTP");

    let mut audit_details = format!(
        "destinatario={}; email={}; assunto={}",
        input.destinatario.trim(),
        input.email.trim(),
        input.assunto.trim(),
    );

    if let Some(id) = input.orcamento_equipamento_id.or(input.equipamento_id) {
        audit_details.push_str(&format!("; equipamento_id={id}"));
    }
    let evento_envio = if input.orcamento_equipamento_id.is_some() {
        "BUDGET_EMAIL_SENT"
    } else {
        "EMAIL_SENT"
    };
    let resultado = enviar_email_smtp(&input).await;
    match &resultado {
        Ok(()) => record_security_event(evento_envio, Some(&actor), audit_details, true).await,
        Err(erro) => {
            let details = format!("{}; motivo={}", audit_details, erro);
            record_security_event("EMAIL_SEND_FAILED", Some(&actor), details, false).await;
        }
    }
    resultado.map(|()| true)
}

async fn enviar_email_smtp(input: &EmailSendInput) -> Result<(), String> {
    let config = config_smtp_em_uso().await?;

    let mut message_builder = Message::builder()
        .from(montar_mailbox(&config.from_name, &config.from_email).map_err(|e| {
            error!("Email de origem inválido: {}", e);
            format!("Email de origem inválido: {}", e)
        })?)
        .to(montar_mailbox(&input.destinatario, &input.email).map_err(|e| {
            error!("Email de destino inválido: {}", e);
            format!("Email de destino inválido: {}", e)
        })?)
        .subject(&input.assunto);

    if let Some(cc_list) = &input.cc {
        for cc in cc_list {
            let cc_email = cc.trim();
            if cc_email.is_empty() {
                continue;
            }
            message_builder = message_builder.cc(montar_mailbox("", cc_email).map_err(|e| {
                error!("Email de CC inválido: {}", e);
                format!("Email de CC inválido: {}", e)
            })?);
        }
    }

    let corpo_texto = input
        .corpo_texto
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| input.corpo.clone());
    let corpo_html = input
        .corpo_html
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);

    let corpo_multipart = if let Some(html) = corpo_html {
        MultiPart::alternative()
            .singlepart(
                SinglePart::builder()
                    .header(ContentType::TEXT_PLAIN)
                    .body(corpo_texto.clone()),
            )
            .singlepart(
                SinglePart::builder()
                    .header(ContentType::TEXT_HTML)
                    .body(html),
            )
    } else {
        MultiPart::alternative().singlepart(
            SinglePart::builder()
                .header(ContentType::TEXT_PLAIN)
                .body(corpo_texto),
        )
    };

    let email = if let Some(ref anexos) = input.anexos {
        if !anexos.is_empty() {
            debug!("Processando {} anexo(s)", anexos.len());
            let mut multipart = MultiPart::mixed().multipart(corpo_multipart);

            for anexo in anexos {
                let bytes = get_attachment_bytes(anexo)?;
                let content_type = anexo
                    .content_type
                    .clone()
                    .unwrap_or_else(|| "application/octet-stream".to_string());
                let content_type = content_type.parse::<ContentType>().map_err(|e| {
                    error!("Content-Type inválido para anexo: {}", e);
                    format!("Content-Type inválido para o anexo {}", anexo.filename)
                })?;
                let attachment = Attachment::new(sanitize_leaf_name(&anexo.filename)?)
                    .body(bytes, content_type);
                multipart = multipart.singlepart(attachment);
            }

            message_builder.multipart(multipart).map_err(|e| {
                error!("Erro ao construir email com anexos: {}", e);
                e.to_string()
            })?
        } else {
            message_builder.multipart(corpo_multipart).map_err(|e| {
                error!("Erro ao construir email: {}", e);
                e.to_string()
            })?
        }
    } else {
        message_builder.multipart(corpo_multipart).map_err(|e| {
            error!("Erro ao construir email: {}", e);
            e.to_string()
        })?
    };

    // Configurar transporte SMTP
    let creds = Credentials::new(config.username.clone(), config.password.clone());

    let mailer = if !config.use_tls {
        info!(
            "Configurando SMTP sem TLS (host={}, porta={})",
            config.host, config.port
        );
        AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&config.host)
            .credentials(creds)
            .port(config.port)
            .timeout(Some(SMTP_TIMEOUT))
            .build()
    } else if config.port == SMTPS_IMPLICIT_PORT {
        // SMTPS implícito (TLS desde o handshake). Usar `relay()` em vez de
        // `starttls_relay()`. Caso contrário a conexão fica pendurada
        // indefinidamente, pois o servidor espera TLS antes de qualquer
        // comando SMTP em texto.
        info!(
            "Configurando SMTPS implícito (host={}, porta={})",
            config.host, config.port
        );
        AsyncSmtpTransport::<Tokio1Executor>::relay(&config.host)
            .map_err(|e| {
                error!("Erro ao configurar SMTPS implícito: {}", e);
                e.to_string()
            })?
            .credentials(creds)
            .port(config.port)
            .timeout(Some(SMTP_TIMEOUT))
            .build()
    } else {
        info!(
            "Configurando SMTP STARTTLS (host={}, porta={})",
            config.host, config.port
        );
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&config.host)
            .map_err(|e| {
                error!("Erro ao configurar SMTP STARTTLS: {}", e);
                e.to_string()
            })?
            .credentials(creds)
            .port(config.port)
            .timeout(Some(SMTP_TIMEOUT))
            .build()
    };

    debug!("Conectando ao servidor SMTP...");
    // Enviar
    mailer.send(email).await.map_err(|e| {
        error!("Erro ao enviar email: {}", e);
        format!("Erro ao enviar email: {}", e)
    })?;

    info!("Email enviado com sucesso para {}", input.email);
    Ok(())
}

/// Tamanho máximo de anexo permitido (25 MB).
const MAX_ATTACHMENT_SIZE: usize = 25 * 1024 * 1024;

/// Obter bytes do anexo (de bytes diretos ou lendo arquivo).
fn get_attachment_bytes(anexo: &EmailAttachmentInput) -> Result<Vec<u8>, String> {
    if let Some(ref bytes) = anexo.bytes {
        if bytes.len() > MAX_ATTACHMENT_SIZE {
            return Err(format!(
                "Anexo {} excede o limite de {} MB",
                anexo.filename,
                MAX_ATTACHMENT_SIZE / (1024 * 1024)
            ));
        }
        debug!("Usando bytes diretos para anexo {}", anexo.filename);
        return Ok(bytes.clone());
    }

    if let Some(ref path) = anexo.path {
        debug!("Lendo anexo de arquivo permitido");
        let allowed_path = resolve_allowed_attachment_path(path)?;
        let metadata = fs::metadata(&allowed_path).map_err(|e| {
            error!("Erro ao verificar tamanho do anexo: {}", e);
            format!("Erro ao acessar anexo informado: {}", e)
        })?;
        if metadata.len() > MAX_ATTACHMENT_SIZE as u64 {
            return Err(format!(
                "Anexo {} excede o limite de {} MB",
                anexo.filename,
                MAX_ATTACHMENT_SIZE / (1024 * 1024)
            ));
        }
        return fs::read(&allowed_path).map_err(|e| {
            error!("Erro ao ler anexo informado: {}", e);
            format!("Erro ao ler anexo informado: {}", e)
        });
    }

    error!("Anexo {} sem bytes nem caminho", anexo.filename);
    Err(format!(
        "Anexo {} não tem bytes nem caminho",
        anexo.filename
    ))
}

/// A cópia fixa da gerência (CC_GERENCIA no frontend) é da BMITAG. Vale para a empresa da sessão
/// quando a instalação tem uma só empresa ativa (instalações atuais, de empresa única) ou quando
/// ela é a empresa vinculada ao canal de suporte (só a BMITAG, por desenho). Numa instalação com
/// várias empresas e canal sem vínculo, nenhuma empresa leva a cópia.
pub(crate) fn copia_gerencia_permitida(empresas_ativas: i64, empresa_vinculada: Option<i32>, empresa_id: i32) -> bool {
    empresas_ativas == 1 || empresa_vinculada == Some(empresa_id)
}

/// Se os e-mails automáticos da empresa da sessão levam a cópia da gerência. Lido sozinho quando
/// a sessão muda: exige a sessão desbloqueada, mas não a renova.
#[tauri::command]
#[instrument(skip_all)]
pub async fn copia_gerencia_da_empresa() -> Result<bool, String> {
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = crate::commands::auth::require_active_session_company_id_without_touch(&pool).await?;
    let (empresas_ativas, vinculada): (i64, Option<i32>) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM empresas WHERE LOWER(status) = 'ativo'),
                (SELECT suporte_slack_empresa_id FROM configuracoes_sistema WHERE id = 1)",
    )
    .fetch_one(&pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    Ok(copia_gerencia_permitida(empresas_ativas, vinculada, empresa_id))
}

#[cfg(test)]
mod copia_gerencia_tests {
    use super::copia_gerencia_permitida;

    #[test]
    fn empresa_unica_mantem_a_copia() {
        assert!(copia_gerencia_permitida(1, None, 5));
        assert!(copia_gerencia_permitida(1, Some(9), 5));
    }

    #[test]
    fn varias_empresas_so_a_vinculada_ao_suporte() {
        assert!(copia_gerencia_permitida(2, Some(5), 5));
        assert!(!copia_gerencia_permitida(2, Some(9), 5));
        assert!(!copia_gerencia_permitida(3, None, 5));
    }
}

#[cfg(test)]
mod tests {
    use super::montar_mailbox;

    #[test]
    fn monta_caixas_postais_com_endereco_validado() {
        for (nome, email, nome_esperado) in [
            ("Suporte @ Loja", "suporte@example.com", None),
            ("  ", "contato@example.com", None),
            ("  Ana, da Loja  ", "ana@example.com", Some("Ana, da Loja")),
            ("tecnico@example.com", "tecnico@example.com", None),
        ] {
            let mailbox = montar_mailbox(nome, email).unwrap();
            assert_eq!(mailbox.name.as_deref(), nome_esperado);
            assert_eq!(mailbox.email.to_string(), email);
        }
        assert!(montar_mailbox("Ana", "inválido").is_err());
    }
}
