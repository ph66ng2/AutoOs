//! ╔══════════════════════════════════════════════════════════════╗
//! ║  commands/smtp.rs — Configuração e Envio de Email SMTP       ║
//! ╠══════════════════════════════════════════════════════════════╣
//! ║  - salvar_config_smtp: Salva configuração no keyring         ║
//! ║  - carregar_config_smtp: Carrega configuração (sem senha)    ║
//! ║  - enviar_email: Envia email real via SMTP                   ║
//! ╚══════════════════════════════════════════════════════════════╝

use crate::commands::types::{
    EmailAttachmentInput, EmailSendInput, SmtpConfigInput, SmtpConfigResponse, SmtpConfigStored,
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

fn smtp_embutido(password: Option<&str>) -> Option<SmtpConfigStored> {
    let password = password.map(str::trim).filter(|value| !value.is_empty())?;
    let email = "bmi.tag.ssa@gmail.com";
    Some(SmtpConfigStored {
        host: "smtp.gmail.com".to_owned(),
        port: SMTPS_IMPLICIT_PORT,
        username: email.to_owned(),
        from_name: "BMI Tag".to_owned(),
        from_email: email.to_owned(),
        use_tls: true,
        password: password.to_owned(),
    })
}

async fn carregar_smtp_efetivo() -> Result<Option<SmtpConfigStored>, String> {
    let local = load_stored_smtp_config();
    if matches!(local, Ok(Some(_))) {
        return local;
    }

    // Mesmo escopo da cópia da gerência: instalação de empresa única ou empresa vinculada ao suporte.
    if let Some(config) = smtp_embutido(option_env!("SMTP_BMITAG")) {
        if copia_gerencia_da_empresa().await? {
            return Ok(Some(config));
        }
    }

    local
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
        .or_else(|| (!existing_password.is_empty()).then_some(existing_password))
        .ok_or_else(|| "Informe a senha para salvar a configuração SMTP deste computador.".to_string())?;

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

/// Carregar configuração SMTP efetiva (sem senha).
#[tauri::command]
#[instrument(skip_all)]
pub async fn carregar_config_smtp() -> Result<SmtpConfigResponse, String> {
    require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    debug!("Carregando configuração SMTP");

    let stored = match carregar_smtp_efetivo().await? {
        Some(config) => config,
        None => {
            warn!("Configuração SMTP não encontrada");
            return Err("Configuração SMTP não encontrada".to_string());
        }
    };

    info!("Configuração SMTP carregada");
    Ok(SmtpConfigResponse {
        host: stored.host,
        port: stored.port,
        username: stored.username,
        from_name: stored.from_name,
        from_email: stored.from_email,
        use_tls: stored.use_tls,
        has_password: !stored.password.is_empty(),
    })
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
    let config = carregar_smtp_efetivo().await?.ok_or_else(|| "Configure o SMTP primeiro".to_string())?;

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
    use super::{montar_mailbox, smtp_embutido};

    #[test]
    fn smtp_do_instalador_usa_o_padrao_da_bmi_com_tls() {
        assert!(smtp_embutido(None).is_none());
        assert!(smtp_embutido(Some("   ")).is_none());

        let config = smtp_embutido(Some("senha-sintetica")).unwrap();
        assert_eq!(config.host, "smtp.gmail.com");
        assert_eq!(config.port, 465);
        assert!(config.use_tls);
        assert_eq!(config.username, config.from_email);
        assert_eq!(config.password, "senha-sintetica");
    }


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
