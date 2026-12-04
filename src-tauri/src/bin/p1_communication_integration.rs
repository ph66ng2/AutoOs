#![allow(dead_code)]

#[path = "../db.rs"]
mod db;
#[path = "../commands/mod.rs"]
mod commands;
#[path = "../test_support/memory_keyring.rs"]
mod memory_keyring;

use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use commands::auth;
use commands::smtp;
use commands::suporte::{self, ConfigSuporteInput};
use commands::types::{
    EmailAttachmentInput, EmailSendInput, SmtpConfigInput, WhatsappConfigInput, WhatsappSendInput,
};
use commands::util;
use commands::whatsapp;
use keyring::Entry;
use sqlx::PgPool;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const KEYRING_SERVICE: &str = "autoos";
const SMTP_KEYRING_USER: &str = "smtp_config";
const WHATSAPP_KEYRING_USER: &str = "whatsapp_config";
const SLACK_KEYRING_USER: &str = "suporte_slack_token";
const PROFILE_KEYRING_PREFIX: &str = "sensitive_access_profile_";
const PIN: &str = "2468";

#[derive(Clone, Default)]
struct KeyringBackup {
    smtp: Option<String>,
    whatsapp: Option<String>,
    slack: Option<String>,
}

#[derive(Default)]
struct CleanupState {
    previous_default_id: Option<i32>,
    profile_id: Option<i32>,
    empresa_id: Option<i32>,
    keyring_backup: KeyringBackup,
}

#[derive(Clone, Debug, Default)]
struct HttpCapture {
    headers: String,
    body: String,
}

#[derive(Clone, Debug, Default)]
struct SmtpCapture {
    raw_message: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    memory_keyring::install();
    let pool = db::init_database()
        .await
        .context("failed to init database for communication integration")?;
    let started_at = Utc::now();
    let mut cleanup = CleanupState::default();

    cleanup.keyring_backup = backup_channel_keyring().context("failed to backup channel keyring")?;
    cleanup.previous_default_id = current_default_profile_id(&pool).await?;

    let run_result: Result<()> = async {
        // Perfil sem empresa ativa não é utilizável: o perfil temporário nasce numa empresa ativa própria.
        let empresa_id = create_temporary_company(&pool).await?;
        cleanup.empresa_id = Some(empresa_id);
        let profile_id = create_temporary_profile(&pool, empresa_id).await?;
        cleanup.profile_id = Some(profile_id);
        set_default_profile(&pool, profile_id).await?;

        // A protected fixture must have a credential before authenticating.
        auth::store_profile_pin(profile_id, PIN)
            .map_err(|error| anyhow!("failed to provision temp profile pin: {}", error))?;
        auth::set_active_security_profile(profile_id, PIN.to_string(), None)
            .await
            .map_err(|error| anyhow!("failed to authenticate temp profile: {}", error))?;

        let (smtp_port, _smtp_capture, smtp_handle) = start_fake_smtp_server()?;
        let (http_url, http_capture, http_handle) = start_fake_whatsapp_server()?;

        smtp::salvar_config_smtp(SmtpConfigInput {
            host: "127.0.0.1".to_string(),
            port: smtp_port,
            username: "tester".to_string(),
            from_name: "AutoOS Test".to_string(),
            from_email: "autoos@test.local".to_string(),
            use_tls: false,
            password: Some("secret".to_string()),
            empresa_atualizado_em: None,
        })
        .await
        .map_err(|error| anyhow!("failed to save smtp config: {}", error))?;

        whatsapp::salvar_config_whatsapp(WhatsappConfigInput {
            provider: "EVOLUTION".to_string(),
            api_url: http_url.clone(),
            token: Some("token-123".to_string()),
        })
        .await
        .map_err(|error| anyhow!("failed to save whatsapp config: {}", error))?;

        // Um perfil operacional sem permissões sensíveis pode enviar pelos
        // canais configurados, mas não pode consultar suas configurações.
        sqlx::query("UPDATE security_profiles SET permissions = $1, atualizado_em = NOW() WHERE id = $2")
            .bind("[]")
            .bind(profile_id)
            .execute(&pool)
            .await
            .context("failed to remove smtp configuration permission")?;
        auth::lock_sensitive_access().await.map_err(|error| anyhow!(error))?;
        auth::unlock_sensitive_access(PIN.to_string())
            .await
            .map_err(|error| anyhow!("failed to unlock operator profile: {}", error))?;

        if smtp::carregar_config_smtp().await.is_ok() {
            return Err(anyhow!("operator unexpectedly accessed smtp configuration"));
        }
        if whatsapp::carregar_config_whatsapp().await.is_ok() {
            return Err(anyhow!("operator unexpectedly accessed whatsapp configuration"));
        }

        whatsapp::enviar_whatsapp(WhatsappSendInput {
            contato: "5511999999999".to_string(),
            mensagem: "P1 communication integration over controlled HTTP".to_string(),
        })
        .await
        .map_err(|error| anyhow!("failed to send whatsapp message: {}", error))?;

        let source_name = format!("p1-order-source-{}.pdf", profile_id);
        let attachment_name = format!("p1-order-attachment-{}.pdf", profile_id);
        let source_path =
            util::salvar_arquivo_temp(source_name, b"%PDF-1.4\nP1 attachment\n".to_vec())
                .await
                .map_err(|error| anyhow!("failed to save order PDF: {}", error))?;
        let attachment_path = util::copiar_anexo_email_para_temp(
            source_path.clone(),
            attachment_name.clone(),
        )
        .await
        .map_err(|error| anyhow!("operator failed to prepare order PDF attachment: {}", error))?;

        smtp::enviar_email(EmailSendInput {
            orcamento_equipamento_id: None,
            equipamento_id: None,
            destinatario: "Cliente Integracao".to_string(),
            email: "cliente@test.local".to_string(),
            cc: None,
            assunto: "P1 Communication Integration".to_string(),
            corpo: "Body from controlled SMTP integration".to_string(),
            corpo_texto: None,
            corpo_html: None,
            anexos: Some(vec![EmailAttachmentInput {
                filename: attachment_name.clone(),
                content_type: Some("application/pdf".to_string()),
                bytes: None,
                path: Some(attachment_path.clone()),
            }]),
        })
        .await
        .map_err(|error| anyhow!("failed to send smtp email: {}", error))?;

        util::remover_anexo_email_temp(source_path)
            .await
            .map_err(|error| anyhow!(error))?;
        util::remover_anexo_email_temp(attachment_path)
            .await
            .map_err(|error| anyhow!(error))?;

        let smtp_result = smtp_handle
            .join()
            .map_err(|_| anyhow!("fake smtp thread panicked"))??;
        let http_result = http_handle
            .join()
            .map_err(|_| anyhow!("fake whatsapp thread panicked"))??;

        let http_snapshot = http_capture
            .lock()
            .map_err(|_| anyhow!("failed to read whatsapp capture"))?
            .clone();

        if !smtp_result.raw_message.contains("Subject: P1 Communication Integration")
            || !smtp_result.raw_message.contains("Body from controlled SMTP integration")
            || !smtp_result.raw_message.contains(&attachment_name)
        {
            return Err(anyhow!("smtp capture missing expected subject/body/PDF attachment"));
        }

        if !http_result.body.contains("\"number\":\"5511999999999\"")
            || !http_result.body.contains("P1 communication integration over controlled HTTP")
        {
            return Err(anyhow!("whatsapp capture missing expected payload"));
        }

        if !http_snapshot.headers.to_ascii_lowercase().contains("apikey: token-123") {
            return Err(anyhow!("whatsapp request missing apikey header"));
        }

        let events: Vec<String> = sqlx::query_scalar(
            "SELECT event_type
             FROM security_audit_log
             WHERE profile_id = $1 AND created_at >= $2
             ORDER BY created_at ASC",
        )
        .bind(profile_id)
        .bind(started_at.naive_utc())
        .fetch_all(&pool)
        .await
        .context("failed to fetch communication audit events")?;

        for expected in [
            "SMTP_CONFIG_SAVED",
            "WHATSAPP_CONFIG_SAVED",
            "EMAIL_SENT",
            "WHATSAPP_SENT",
        ] {
            if !events.iter().any(|event| event == expected) {
                return Err(anyhow!("missing audit event {}", expected));
            }
        }

        cenario_smtp_da_empresa(&pool, empresa_id, profile_id).await?;

        println!("P1_COMM_SMTP_MESSAGE_OK=ok");
        println!("P1_COMM_WHATSAPP_REQUEST_OK=ok");
        println!("P1_COMM_AUDIT_OK=ok");
        println!("P1_COMM_OK");

        Ok(())
    }
    .await;

    cleanup_state(&pool, cleanup).await?;
    run_result
}

/// Chave de teste gerada na hora (nunca uma chave real).
fn chave_de_teste() -> String {
    use base64::Engine;
    use rand::RngCore;
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

async fn trocar_permissoes(pool: &PgPool, profile_id: i32, permissoes: &[&str]) -> Result<()> {
    sqlx::query("UPDATE security_profiles SET permissions = $1, atualizado_em = NOW() WHERE id = $2")
        .bind(serde_json::to_string(permissoes)?)
        .bind(profile_id)
        .execute(pool)
        .await
        .context("failed to update temp profile permissions")?;
    auth::lock_sensitive_access().await.map_err(|error| anyhow!(error))?;
    auth::unlock_sensitive_access(PIN.to_string())
        .await
        .map_err(|error| anyhow!("failed to unlock temp profile: {}", error))?;
    Ok(())
}

/// SMTP configurado uma vez para a empresa: senha cifrada no banco, envio usando a da empresa
/// mesmo com outro SMTP no cofre local, nada de segredo na resposta, colaborador sem permissão
/// não lê nem grava, sem chave cai para o cofre local, adulteração no banco não decifra.
async fn cenario_smtp_da_empresa(pool: &PgPool, empresa_id: i32, profile_id: i32) -> Result<()> {
    use commands::segredos_empresa::{self, OrigemConfig};
    const SENHA: &str = "senha-empresa-ficticia";
    let vinculo_suporte_anterior: (Option<i32>, Option<String>) = sqlx::query_as(
        "SELECT suporte_slack_empresa_id, suporte_slack_canal FROM configuracoes_sistema WHERE id = 1",
    ).fetch_one(pool).await?;
    sqlx::query("UPDATE configuracoes_sistema SET suporte_slack_empresa_id = $1, suporte_slack_canal = 'C0CE5M6GTRV' WHERE id = 1")
        .bind(empresa_id).execute(pool).await?;
    let chave_a = chave_de_teste();
    cenario_trava_integracao_vazia(pool, empresa_id, &chave_a).await?;
    std::env::set_var(segredos_empresa::VARIAVEL_CHAVE, &chave_a);
    let resultado: Result<()> = async {
        trocar_permissoes(pool, profile_id, &[auth::PERMISSION_COMMUNICATION_SETTINGS]).await?;
        let (porta, _captura, servidor) = start_fake_smtp_server()?;
        let resposta = smtp::salvar_config_smtp_empresa(SmtpConfigInput {
            host: "127.0.0.1".to_string(),
            port: porta,
            username: "empresa".to_string(),
            from_name: "Empresa Teste".to_string(),
            from_email: "empresa@test.local".to_string(),
            use_tls: false,
            password: Some(SENHA.to_string()),
            empresa_atualizado_em: None,
        })
        .await
        .map_err(|error| anyhow!("failed to save company smtp: {}", error))?;
        let json = serde_json::to_string(&resposta)?;
        if json.contains(SENHA) || resposta.detalhes_origem.origem != Some(OrigemConfig::Empresa) || !resposta.has_password {
            return Err(anyhow!("company smtp response leaked the password or wrong origin: {json}"));
        }
        let token_visto = resposta.detalhes_origem.empresa_atualizado_em.clone();
        let timestamp_banco: Option<chrono::DateTime<Utc>> = sqlx::query_scalar(
            "SELECT smtp_atualizado_em FROM autoos_privado.config_integracoes_empresa WHERE empresa_id = $1",
        ).bind(empresa_id).fetch_one(pool).await?;
        if timestamp_banco.map(segredos_empresa::timestamp_integracao_para_tela) != token_visto {
            return Err(anyhow!("SMTP timestamp round trip did not preserve the database token"));
        }
        let primeiro = smtp::salvar_config_smtp_empresa(SmtpConfigInput {
            host: "127.0.0.1".to_string(), port: porta, username: "empresa".to_string(),
            from_name: "Empresa Teste".to_string(), from_email: "empresa@test.local".to_string(),
            use_tls: false, password: Some("senha-nova-ficticia".to_string()),
            empresa_atualizado_em: token_visto.clone(),
        }).await.map_err(|erro| anyhow!("first concurrent smtp save failed: {}", erro))?;
        let conflito = smtp::salvar_config_smtp_empresa(SmtpConfigInput {
            host: "127.0.0.1".to_string(), port: porta, username: "empresa".to_string(),
            from_name: "Empresa Teste".to_string(), from_email: "empresa@test.local".to_string(),
            use_tls: false, password: None, empresa_atualizado_em: token_visto,
        }).await.unwrap_err();
        if !conflito.contains("Conflito de concorrência") {
            return Err(anyhow!("stale blank-password save was not rejected"));
        }
        let linha = segredos_empresa::ler_linha(pool, empresa_id).await.map_err(|_| anyhow!("failed to reload company smtp row"))?
            .ok_or_else(|| anyhow!("company smtp row disappeared"))?;
        let chave = segredos_empresa::chave_atual().map_err(|_| anyhow!("test encryption key unavailable"))?;
        let atual = linha.abrir_smtp(empresa_id, Ok(&chave)).map_err(|_| anyhow!("failed to decrypt company smtp test fixture"))?
            .ok_or_else(|| anyhow!("company smtp password disappeared"))?;
        if atual.password != "senha-nova-ficticia" || primeiro.detalhes_origem.empresa_atualizado_em == resposta.detalhes_origem.empresa_atualizado_em {
            return Err(anyhow!("stale save changed the current smtp password or timestamp"));
        }
        segredos_empresa::gravar_token_slack(pool, empresa_id, "xoxb-ficticio", &chave, "teste", None)
            .await.map_err(|_| anyhow!("failed to create slack-only integration row"))?;
        sqlx::query("UPDATE autoos_privado.config_integracoes_empresa SET smtp_host = NULL, smtp_porta = NULL, smtp_usa_tls = NULL, smtp_usuario = NULL, smtp_remetente_nome = NULL, smtp_remetente_email = NULL, smtp_senha_cifrada = NULL, smtp_senha_versao_chave = NULL, smtp_atualizado_em = NULL, smtp_atualizado_por = NULL WHERE empresa_id = $1")
            .bind(empresa_id).execute(pool).await?;
        let slack_only = smtp::salvar_config_smtp_empresa(SmtpConfigInput {
            host: "127.0.0.1".to_string(), port: porta, username: "empresa".to_string(),
            from_name: "Empresa Teste".to_string(), from_email: "empresa@test.local".to_string(),
            use_tls: false, password: Some("senha-slack-only-ficticia".to_string()), empresa_atualizado_em: None,
        }).await.map_err(|erro| anyhow!("smtp save over slack-only row failed: {}", erro))?;
        if slack_only.detalhes_origem.empresa_atualizado_em.is_none() {
            return Err(anyhow!("smtp timestamp was not set over a slack-only row"));
        }
        let cifrada: Vec<u8> = sqlx::query_scalar(
            "SELECT smtp_senha_cifrada FROM autoos_privado.config_integracoes_empresa WHERE empresa_id = $1",
        )
        .bind(empresa_id)
        .fetch_one(pool)
        .await
        .context("failed to read company smtp row")?;
        if cifrada.windows(SENHA.len()).any(|janela| janela == SENHA.as_bytes()) {
            return Err(anyhow!("company smtp password stored in plain text"));
        }

        // Colaborador sem permissão: envia pela configuração da empresa, mas não lê nem grava.
        trocar_permissoes(pool, profile_id, &[]).await?;
        if smtp::carregar_config_smtp().await.is_ok()
            || smtp::promover_config_smtp_local(None).await.is_ok()
            || smtp::salvar_config_smtp_empresa(SmtpConfigInput::default()).await.is_ok()
        {
            return Err(anyhow!("operator unexpectedly managed the company smtp config"));
        }
        smtp::enviar_email(EmailSendInput {
            orcamento_equipamento_id: None,
            equipamento_id: None,
            destinatario: "Cliente Empresa".to_string(),
            email: "cliente@test.local".to_string(),
            cc: None,
            assunto: "P1 SMTP da empresa".to_string(),
            corpo: "Enviado pela configuracao da empresa".to_string(),
            corpo_texto: None,
            corpo_html: None,
            anexos: None,
        })
        .await
        .map_err(|error| anyhow!("failed to send through company smtp: {}", error))?;
        let capturado = servidor.join().map_err(|_| anyhow!("fake smtp thread panicked"))??;
        if !capturado.raw_message.contains("Subject: P1 SMTP da empresa") {
            return Err(anyhow!("company smtp did not receive the message"));
        }

        // Com chave diferente: a configuração da empresa fica indisponível e o cofre local vale.
        trocar_permissoes(pool, profile_id, &[auth::PERMISSION_COMMUNICATION_SETTINGS]).await?;
        std::env::set_var(segredos_empresa::VARIAVEL_CHAVE, chave_de_teste());
        let sem_chave = smtp::carregar_config_smtp().await.map_err(|error| anyhow!(error))?;
        let detalhes = &sem_chave.detalhes_origem;
        if !detalhes.empresa_configurada || detalhes.empresa_disponivel || !detalhes.chave_disponivel
            || detalhes.origem != Some(OrigemConfig::Computador) || detalhes.empresa_indisponivel_motivo.is_none()
        {
            return Err(anyhow!("company smtp with a different key should be unavailable: {:?}", detalhes));
        }
        if smtp::salvar_config_smtp_empresa(SmtpConfigInput {
            host: "127.0.0.1".to_string(),
            port: porta,
            username: "empresa".to_string(),
            from_name: "Empresa Teste".to_string(),
            from_email: "empresa@test.local".to_string(),
            use_tls: false,
            password: Some(SENHA.to_string()),
            empresa_atualizado_em: None,
        })
        .await
        .is_ok()
        {
            return Err(anyhow!("company smtp saved with a key that cannot decrypt the current secret"));
        }
        std::env::set_var(segredos_empresa::VARIAVEL_CHAVE, chave_de_teste());
        let outra_chave = smtp::carregar_config_smtp().await.map_err(|error| anyhow!(error))?;
        if outra_chave.detalhes_origem.empresa_disponivel {
            return Err(anyhow!("company smtp opened with a different key"));
        }

        // Os dois comandos públicos do Slack rejeitam timestamps obsoletos.
        std::env::set_var(segredos_empresa::VARIAVEL_CHAVE, &chave_a);
        let chave = segredos_empresa::chave_atual().map_err(|motivo| anyhow!(motivo.mensagem()))?;
        sqlx::query("UPDATE autoos_privado.config_integracoes_empresa SET slack_token_cifrado = NULL, slack_token_versao_chave = NULL, slack_atualizado_em = NULL, slack_atualizado_por = NULL WHERE empresa_id = $1")
            .bind(empresa_id).execute(pool).await?;
        let primeira = suporte::salvar_config_suporte(ConfigSuporteInput {
            token: Some("xoxb-ficticio-a".to_string()), canal: "C0CE5M6GTRV".to_string(),
            destino: Some("empresa".to_string()), empresa_atualizado_em: None,
        }).await.map_err(|_| anyhow!("initial company Slack save failed"))?;
        let timestamp_visto = primeira.detalhes_origem.as_ref().and_then(|d| d.empresa_atualizado_em.clone());
        if timestamp_visto.is_none() { return Err(anyhow!("initial company Slack save did not return its timestamp")); }
        let salvo_b = suporte::salvar_config_suporte(ConfigSuporteInput {
            token: Some("xoxb-ficticio-b".to_string()), canal: "C0CE5M6GTRV".to_string(),
            destino: Some("empresa".to_string()), empresa_atualizado_em: timestamp_visto.clone(),
        }).await.map_err(|_| anyhow!("company Slack save with current timestamp failed"))?;
        let stale_save = suporte::salvar_config_suporte(ConfigSuporteInput {
            token: Some("xoxb-ficticio-a".to_string()), canal: "C0CE5M6GTRV".to_string(),
            destino: Some("empresa".to_string()), empresa_atualizado_em: timestamp_visto.clone(),
        }).await;
        Entry::new(KEYRING_SERVICE, SLACK_KEYRING_USER).map_err(|_| anyhow!("failed to create fake Slack keyring entry"))?
            .set_password("xoxb-ficticio-a").map_err(|_| anyhow!("failed to set fake Slack keyring token"))?;
        let stale_promote = suporte::promover_token_suporte_local(timestamp_visto).await;
        if !stale_save.as_ref().is_err_and(|e| e.contains("Conflito de concorrência"))
            || !stale_promote.as_ref().is_err_and(|e| e.contains("Conflito de concorrência")) {
            return Err(anyhow!("stale Slack save or promotion was not rejected"));
        }
        let depois_dos_conflitos = segredos_empresa::ler_linha(pool, empresa_id).await
            .map_err(|_| anyhow!("failed to read Slack token after concurrency conflicts"))?.unwrap_or_default();
        if depois_dos_conflitos.abrir_token_slack(empresa_id, Ok(&chave))
            .map_err(|_| anyhow!("failed to decrypt Slack token after concurrency conflicts"))?.as_deref() != Some("xoxb-ficticio-b") {
            return Err(anyhow!("stale Slack operation changed the company token"));
        }
        let token_atual = salvo_b.detalhes_origem.as_ref().and_then(|d| d.empresa_atualizado_em.clone());
        suporte::salvar_config_suporte(ConfigSuporteInput {
            token: Some("xoxb-ficticio-c".to_string()), canal: "C0CE5M6GTRV".to_string(),
            destino: Some("empresa".to_string()), empresa_atualizado_em: token_atual,
        }).await.map_err(|_| anyhow!("company Slack save with current timestamp failed"))?;
        let linha = segredos_empresa::ler_linha(pool, empresa_id).await.map_err(|error| anyhow!(error))?.unwrap_or_default();
        if linha.abrir_token_slack(empresa_id, Ok(&chave)).map_err(|error| anyhow!(error))?.as_deref() != Some("xoxb-ficticio-c") {
            return Err(anyhow!("company slack token did not round-trip"));
        }

        // Uma chave diferente não pode substituir segredos existentes, nem ao salvar nem ao promover.
        let smtp_local = serde_json::json!({
            "host": "127.0.0.1", "port": 2526, "username": "local",
            "from_name": "Local Teste", "from_email": "local@test.local",
            "use_tls": false, "password": "senha-local-ficticia"
        });
        Entry::new(KEYRING_SERVICE, SMTP_KEYRING_USER).map_err(|_| anyhow!("failed to access fake SMTP keyring entry"))?
            .set_password(&smtp_local.to_string()).map_err(|_| anyhow!("failed to set fake SMTP keyring config"))?;
        let slack_local = Entry::new(KEYRING_SERVICE, SLACK_KEYRING_USER).map_err(|_| anyhow!("failed to access fake Slack keyring entry"))?;
        slack_local.set_password("xoxb-ficticio-local").map_err(|_| anyhow!("failed to set fake Slack keyring token"))?;
        let antes = segredos_empresa::ler_linha(pool, empresa_id).await.map_err(|_| anyhow!("failed to snapshot company secrets"))?.unwrap_or_default();
        let ts_smtp = antes.smtp_atualizado_em.map(segredos_empresa::timestamp_integracao_para_tela);
        let ts_slack = antes.slack_atualizado_em.map(segredos_empresa::timestamp_integracao_para_tela);
        let chave_errada = chave_de_teste();
        std::env::set_var(segredos_empresa::VARIAVEL_CHAVE, &chave_errada);
        let erro_smtp = smtp::salvar_config_smtp_empresa(SmtpConfigInput {
            host: "127.0.0.1".into(), port: 2527, username: "novo".into(), from_name: "Novo".into(),
            from_email: "novo@test.local".into(), use_tls: false, password: Some("senha-nova-ficticia".into()),
            empresa_atualizado_em: ts_smtp.clone(),
        }).await.unwrap_err();
        let erro_promover_smtp = smtp::promover_config_smtp_local(ts_smtp).await.unwrap_err();
        let erro_slack = suporte::salvar_config_suporte(ConfigSuporteInput {
            token: Some("xoxb-ficticio-novo".into()), canal: "C0CE5M6GTRV".into(),
            destino: Some("empresa".into()), empresa_atualizado_em: ts_slack.clone(),
        }).await.unwrap_err();
        let erro_promover_slack = suporte::promover_token_suporte_local(ts_slack).await.unwrap_err();
        for erro in [&erro_smtp, &erro_promover_smtp, &erro_slack, &erro_promover_slack] {
            if !erro.contains("Não é possível gravar nesta empresa") || !erro.contains("outra chave") {
                return Err(anyhow!("wrong-key integration write did not return the safe rejection"));
            }
        }
        let depois = segredos_empresa::ler_linha(pool, empresa_id).await.map_err(|_| anyhow!("failed to verify company secret snapshot"))?.unwrap_or_default();
        if depois.smtp_senha_cifrada != antes.smtp_senha_cifrada || depois.smtp_atualizado_em != antes.smtp_atualizado_em
            || depois.slack_token_cifrado != antes.slack_token_cifrado || depois.slack_atualizado_em != antes.slack_atualizado_em {
            return Err(anyhow!("wrong-key operations changed a company secret or timestamp"));
        }

        // Caso cruzado: SMTP vazio e Slack cifrado com A não podem receber SMTP cifrado com B.
        sqlx::query("UPDATE autoos_privado.config_integracoes_empresa SET smtp_host = NULL, smtp_porta = NULL, smtp_usa_tls = NULL, smtp_usuario = NULL, smtp_remetente_nome = NULL, smtp_remetente_email = NULL, smtp_senha_cifrada = NULL, smtp_senha_versao_chave = NULL, smtp_atualizado_em = NULL, smtp_atualizado_por = NULL WHERE empresa_id = $1")
            .bind(empresa_id).execute(pool).await?;
        std::env::set_var(segredos_empresa::VARIAVEL_CHAVE, &chave_errada);
        let cruzado_antes = segredos_empresa::ler_linha(pool, empresa_id).await.map_err(|_| anyhow!("failed to snapshot cross-key row"))?.unwrap_or_default();
        let erro_smtp_cruzado = smtp::salvar_config_smtp_empresa(SmtpConfigInput {
            host: "127.0.0.1".into(), port: 2527, username: "novo".into(), from_name: "Novo".into(),
            from_email: "novo@test.local".into(), use_tls: false, password: Some("senha-nova-ficticia".into()),
            empresa_atualizado_em: None,
        }).await.unwrap_err();
        let erro_promocao_cruzada = smtp::promover_config_smtp_local(None).await.unwrap_err();
        if !erro_smtp_cruzado.contains("token Slack") || !erro_promocao_cruzada.contains("token Slack") {
            return Err(anyhow!("SMTP writes did not identify the Slack key mismatch"));
        }
        let cruzado_depois = segredos_empresa::ler_linha(pool, empresa_id).await.map_err(|_| anyhow!("failed to verify cross-key row"))?.unwrap_or_default();
        if cruzado_depois.smtp_senha_cifrada != cruzado_antes.smtp_senha_cifrada
            || cruzado_depois.slack_token_cifrado != cruzado_antes.slack_token_cifrado
            || cruzado_depois.smtp_atualizado_em != cruzado_antes.smtp_atualizado_em {
            return Err(anyhow!("cross-key SMTP writes changed the company row"));
        }
        std::env::set_var(segredos_empresa::VARIAVEL_CHAVE, &chave_a);
        smtp::salvar_config_smtp_empresa(SmtpConfigInput {
            host: "127.0.0.1".into(), port: 2527, username: "novo".into(), from_name: "Novo".into(),
            from_email: "novo@test.local".into(), use_tls: false, password: Some("senha-nova-ficticia".into()),
            empresa_atualizado_em: None,
        }).await.map_err(|_| anyhow!("SMTP missing secret could not be added with the matching key"))?;

        // Caso inverso: Slack vazio e SMTP cifrado com A não podem receber token cifrado com B.
        sqlx::query("UPDATE autoos_privado.config_integracoes_empresa SET slack_token_cifrado = NULL, slack_token_versao_chave = NULL, slack_atualizado_em = NULL, slack_atualizado_por = NULL WHERE empresa_id = $1")
            .bind(empresa_id).execute(pool).await?;
        std::env::set_var(segredos_empresa::VARIAVEL_CHAVE, &chave_errada);
        let erro_slack_cruzado = suporte::salvar_config_suporte(ConfigSuporteInput {
            token: Some("xoxb-ficticio-novo".into()), canal: "C0CE5M6GTRV".into(),
            destino: Some("empresa".into()), empresa_atualizado_em: None,
        }).await.unwrap_err();
        if !erro_slack_cruzado.contains("senha SMTP") {
            return Err(anyhow!("Slack write did not identify the SMTP key mismatch"));
        }
        std::env::set_var(segredos_empresa::VARIAVEL_CHAVE, &chave_a);
        suporte::salvar_config_suporte(ConfigSuporteInput {
            token: Some("xoxb-ficticio-novo".into()), canal: "C0CE5M6GTRV".into(),
            destino: Some("empresa".into()), empresa_atualizado_em: None,
        }).await.map_err(|_| anyhow!("Slack missing secret could not be added with the matching key"))?;

        std::env::set_var(segredos_empresa::VARIAVEL_CHAVE, &chave_a);
        let chave_certa = segredos_empresa::chave_atual().map_err(|_| anyhow!("original encryption key unavailable"))?;
        if depois.abrir_smtp(empresa_id, Ok(&chave_certa)).map_err(|_| anyhow!("company SMTP failed to decrypt after wrong-key attempts"))?.is_none()
            || depois.abrir_token_slack(empresa_id, Ok(&chave_certa)).map_err(|_| anyhow!("company Slack token failed to decrypt after wrong-key attempts"))?.is_none() {
            return Err(anyhow!("company secrets could not be read with the original key"));
        }
        if linha.abrir_token_slack(empresa_id + 1, Ok(&chave)).is_ok() {
            return Err(anyhow!("company slack token opened for another company"));
        }
        sqlx::query(
            "UPDATE autoos_privado.config_integracoes_empresa
             SET smtp_senha_cifrada = slack_token_cifrado, smtp_senha_versao_chave = slack_token_versao_chave
             WHERE empresa_id = $1",
        )
        .bind(empresa_id)
        .execute(pool)
        .await
        .context("failed to swap ciphertexts")?;
        let trocado = smtp::carregar_config_smtp().await.map_err(|error| anyhow!(error))?;
        if trocado.detalhes_origem.empresa_disponivel || trocado.detalhes_origem.origem == Some(OrigemConfig::Empresa) {
            return Err(anyhow!("swapped ciphertext was accepted as the smtp password"));
        }

        // Uma empresa sem esses segredos pode configurar ambos pela primeira vez com a chave B.
        sqlx::query("UPDATE autoos_privado.config_integracoes_empresa SET smtp_senha_cifrada = NULL, smtp_senha_versao_chave = NULL, smtp_atualizado_em = NULL, slack_token_cifrado = NULL, slack_token_versao_chave = NULL, slack_atualizado_em = NULL WHERE empresa_id = $1")
            .bind(empresa_id).execute(pool).await?;
        std::env::set_var(segredos_empresa::VARIAVEL_CHAVE, chave_de_teste());
        sqlx::query("DELETE FROM autoos_privado.config_integracoes_empresa WHERE empresa_id = $1").bind(empresa_id).execute(pool).await?;
        smtp::salvar_config_smtp_empresa(SmtpConfigInput {
            host: "127.0.0.1".into(), port: 2528, username: "primeiro".into(), from_name: "Primeiro".into(),
            from_email: "primeiro@test.local".into(), use_tls: false, password: Some("senha-primeira-ficticia".into()),
            empresa_atualizado_em: None,
        }).await.map_err(|_| anyhow!("initial SMTP secret could not be configured with key B"))?;
        suporte::salvar_config_suporte(ConfigSuporteInput {
            token: Some("xoxb-primeiro-ficticio".into()), canal: "C0CE5M6GTRV".into(),
            destino: Some("empresa".into()), empresa_atualizado_em: None,
        }).await.map_err(|_| anyhow!("initial Slack secret could not be configured with key B"))?;

        let eventos: Vec<String> = sqlx::query_scalar(
            "SELECT event_type || ' ' || COALESCE(details, '') FROM security_audit_log WHERE profile_id = $1",
        )
        .bind(profile_id)
        .fetch_all(pool)
        .await
        .context("failed to read audit")?;
        if !eventos.iter().any(|evento| evento.starts_with("SMTP_EMPRESA_CONFIG_SALVA"))
            || eventos.iter().any(|evento| evento.contains(SENHA) || evento.contains("xoxb-ficticio"))
        {
            return Err(anyhow!("company smtp audit missing or leaked a secret"));
        }
        Ok(())
    }
    .await;
    std::env::remove_var(segredos_empresa::VARIAVEL_CHAVE);
    sqlx::query("UPDATE configuracoes_sistema SET suporte_slack_empresa_id = $1, suporte_slack_canal = $2 WHERE id = 1")
        .bind(vinculo_suporte_anterior.0).bind(vinculo_suporte_anterior.1).execute(pool).await?;
    resultado
}

/// Duas transações com chaves distintas disputam uma empresa sem linha de integração.
/// A segunda usa o mesmo helper da produção e só valida depois de adquirir a trava.
async fn cenario_trava_integracao_vazia(pool: &PgPool, empresa_id: i32, chave_a_texto: &str) -> Result<()> {
    use commands::segredos_empresa::{self, SmtpDaEmpresa};
    sqlx::query("DELETE FROM autoos_privado.config_integracoes_empresa WHERE empresa_id = $1")
        .bind(empresa_id).execute(pool).await?;
    let chave_a = segredos_empresa::interpretar_chave(chave_a_texto).map_err(|_| anyhow!("invalid fixture key"))?;
    let chave_b_texto = chave_de_teste();
    let chave_b = segredos_empresa::interpretar_chave(&chave_b_texto).map_err(|_| anyhow!("invalid fixture key"))?;
    let mut tx_a = pool.begin().await?;
    let linha_a = segredos_empresa::travar_linha(&mut tx_a, empresa_id).await.map_err(|_| anyhow!("failed to lock empty integration row"))?;
    if linha_a.as_ref().is_some_and(|linha| linha.smtp_senha_cifrada.is_some() || linha.slack_token_cifrado.is_some()) {
        return Err(anyhow!("integration fixture was not empty"));
    }
    let pool_b = pool.clone();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let second = tokio::spawn(async move {
        let mut tx_b = pool_b.begin().await.map_err(|_| "begin failed")?;
        let _ = started_tx.send(());
        let linha = segredos_empresa::travar_linha(&mut tx_b, empresa_id).await.map_err(|_| "lock failed")?;
        let validacao = linha.as_ref().ok_or("locked row missing")?.validar_chave_integracoes(empresa_id, &chave_b);
        tx_b.rollback().await.map_err(|_| "rollback failed")?;
        Ok::<bool, &str>(validacao.is_err())
    });
    started_rx.await?;
    // Dá à segunda transação tempo para bater na linha já travada pela primeira.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let smtp = SmtpDaEmpresa {
        host: "smtp.exemplo.test".to_string(), port: 465, use_tls: true,
        username: "teste@exemplo.test".to_string(), from_name: "Teste".to_string(),
        from_email: "teste@exemplo.test".to_string(), password: "senha-ficticia".to_string(),
    };
    segredos_empresa::gravar_smtp(&mut *tx_a, empresa_id, &smtp, &chave_a, "fixture", None)
        .await.map_err(|_| anyhow!("failed to save first fixture integration"))?;
    tx_a.commit().await?;
    if !second.await.map_err(|_| anyhow!("second fixture transaction task failed"))?
        .map_err(|_| anyhow!("second fixture transaction could not lock and validate"))? {
        return Err(anyhow!("second transaction accepted a divergent integration key"));
    }
    let (smtp_cifrado, slack_cifrado): (Option<Vec<u8>>, Option<Vec<u8>>) = sqlx::query_as(
        "SELECT smtp_senha_cifrada, slack_token_cifrado FROM autoos_privado.config_integracoes_empresa WHERE empresa_id = $1",
    ).bind(empresa_id).fetch_one(pool).await?;
    if smtp_cifrado.is_none() || slack_cifrado.is_some() {
        return Err(anyhow!("final fixture row contains an unexpected combination of secrets"));
    }
    // O restante do cenário testa as APIs a partir de uma empresa sem SMTP nem Slack.
    sqlx::query("DELETE FROM autoos_privado.config_integracoes_empresa WHERE empresa_id = $1")
        .bind(empresa_id).execute(pool).await?;
    Ok(())
}

async fn current_default_profile_id(pool: &PgPool) -> Result<Option<i32>> {
    sqlx::query_scalar(
        "SELECT id FROM security_profiles WHERE ativo = true AND is_default = true ORDER BY id LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .context("failed to read current default profile")
}

async fn create_temporary_company(pool: &PgPool) -> Result<i32> {
    let sufixo = Utc::now().format("%Y%m%d%H%M%S%3f");
    sqlx::query_scalar(
        "INSERT INTO empresas (nome, email, status) VALUES ($1, $2, 'ativo') RETURNING id",
    )
    .bind(format!("P1 Communication Empresa {}", sufixo))
    .bind(format!("p1-communication-{}@example.test", sufixo))
    .fetch_one(pool)
    .await
    .context("failed to create temporary communication company")
}

async fn create_temporary_profile(pool: &PgPool, empresa_id: i32) -> Result<i32> {
    let permissions = serde_json::to_string(&vec![
        auth::PERMISSION_COMMUNICATION_SETTINGS.to_string(),
    ])
    .context("failed to serialize temp profile permissions")?;

    sqlx::query_scalar(
        "INSERT INTO security_profiles (nome, role, permissions, ativo, is_default, empresa_id, atualizado_em)
         VALUES ($1, 'OPERADOR', $2, true, false, $3, NOW())
         RETURNING id",
    )
    .bind(format!("P1 Communication {}", Utc::now().format("%Y%m%d%H%M%S")))
    .bind(permissions)
    .bind(empresa_id)
    .fetch_one(pool)
    .await
    .context("failed to create temporary communication profile")
}

async fn set_default_profile(pool: &PgPool, profile_id: i32) -> Result<()> {
    sqlx::query("UPDATE security_profiles SET is_default = (id = $1), atualizado_em = NOW() WHERE ativo = true")
        .bind(profile_id)
        .execute(pool)
        .await
        .context("failed to switch default profile")?;
    let _ = auth::lock_sensitive_access().await;
    Ok(())
}

async fn cleanup_state(pool: &PgPool, cleanup: CleanupState) -> Result<()> {
    let _ = auth::lock_sensitive_access().await;

    if let Some(profile_id) = cleanup.profile_id {
        sqlx::query("DELETE FROM security_profiles WHERE id = $1")
            .bind(profile_id)
            .execute(pool)
            .await
            .context("failed to delete temporary communication profile")?;

        if let Ok(entry) = Entry::new(KEYRING_SERVICE, &format!("{}{}", PROFILE_KEYRING_PREFIX, profile_id)) {
            let _ = entry.delete_password();
        }
    }

    if let Some(empresa_id) = cleanup.empresa_id {
        sqlx::query("DELETE FROM empresas WHERE id = $1")
            .bind(empresa_id)
            .execute(pool)
            .await
            .context("failed to delete temporary communication company")?;
    }

    if let Some(previous_default_id) = cleanup.previous_default_id {
        sqlx::query("UPDATE security_profiles SET is_default = (id = $1), atualizado_em = NOW() WHERE ativo = true")
            .bind(previous_default_id)
            .execute(pool)
            .await
            .context("failed to restore previous default profile")?;
    }

    restore_channel_keyring(&cleanup.keyring_backup).context("failed to restore channel keyring")?;
    Ok(())
}

fn backup_channel_keyring() -> Result<KeyringBackup> {
    Ok(KeyringBackup {
        smtp: read_keyring_password(SMTP_KEYRING_USER)?,
        whatsapp: read_keyring_password(WHATSAPP_KEYRING_USER)?,
        slack: read_keyring_password(SLACK_KEYRING_USER)?,
    })
}

fn restore_channel_keyring(backup: &KeyringBackup) -> Result<()> {
    restore_keyring_password(SMTP_KEYRING_USER, backup.smtp.as_deref())?;
    restore_keyring_password(WHATSAPP_KEYRING_USER, backup.whatsapp.as_deref())?;
    restore_keyring_password(SLACK_KEYRING_USER, backup.slack.as_deref())?;
    Ok(())
}

fn read_keyring_password(user: &str) -> Result<Option<String>> {
    let entry = Entry::new(KEYRING_SERVICE, user).map_err(|error| anyhow!("keyring entry error: {}", error))?;
    match entry.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(_) => Ok(None),
    }
}

fn restore_keyring_password(user: &str, value: Option<&str>) -> Result<()> {
    let entry = Entry::new(KEYRING_SERVICE, user).map_err(|error| anyhow!("keyring entry error: {}", error))?;
    if let Some(value) = value {
        entry
            .set_password(value)
            .map_err(|error| anyhow!("failed to restore keyring value for {}: {}", user, error))?;
    } else {
        let _ = entry.delete_password();
    }
    Ok(())
}

fn start_fake_smtp_server() -> Result<(u16, Arc<Mutex<SmtpCapture>>, JoinHandle<Result<SmtpCapture>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").context("failed to bind fake smtp server")?;
    listener
        .set_nonblocking(false)
        .context("failed to configure fake smtp listener")?;
    let port = listener.local_addr().context("failed to read fake smtp addr")?.port();
    let capture = Arc::new(Mutex::new(SmtpCapture::default()));
    let capture_for_thread = Arc::clone(&capture);

    let handle = thread::spawn(move || -> Result<SmtpCapture> {
        let (mut stream, _) = listener.accept().context("failed to accept fake smtp connection")?;
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .context("failed to set fake smtp read timeout")?;
        stream
            .set_write_timeout(Some(Duration::from_secs(15)))
            .context("failed to set fake smtp write timeout")?;

        write_smtp_line(&mut stream, "220 localhost ESMTP AutoOS")?;
        let mut reader = BufReader::new(stream.try_clone().context("failed to clone smtp stream")?);
        let mut raw_message = String::new();
        let mut in_data = false;
        let mut auth_login_stage = 0_u8;

        loop {
            let mut line = String::new();
            let bytes = reader.read_line(&mut line).context("failed to read fake smtp line")?;
            if bytes == 0 {
                break;
            }
            let trimmed = line.trim_end_matches(['\r', '\n']);

            if in_data {
                if trimmed == "." {
                    in_data = false;
                    write_smtp_line(&mut stream, "250 queued")?;
                    continue;
                }
                raw_message.push_str(trimmed);
                raw_message.push('\n');
                continue;
            }

            if auth_login_stage == 1 {
                auth_login_stage = 2;
                write_smtp_line(&mut stream, "334 UGFzc3dvcmQ6")?;
                continue;
            }

            if auth_login_stage == 2 {
                auth_login_stage = 0;
                write_smtp_line(&mut stream, "235 authenticated")?;
                continue;
            }

            let upper = trimmed.to_ascii_uppercase();
            if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                stream
                    .write_all(b"250-localhost\r\n250-AUTH PLAIN LOGIN\r\n250 OK\r\n")
                    .context("failed to write fake smtp EHLO response")?;
            } else if upper.starts_with("AUTH PLAIN") {
                write_smtp_line(&mut stream, "235 authenticated")?;
            } else if upper == "AUTH LOGIN" {
                auth_login_stage = 1;
                write_smtp_line(&mut stream, "334 VXNlcm5hbWU6")?;
            } else if upper.starts_with("MAIL FROM:") || upper.starts_with("RCPT TO:") {
                write_smtp_line(&mut stream, "250 OK")?;
            } else if upper == "DATA" {
                in_data = true;
                write_smtp_line(&mut stream, "354 End data with <CR><LF>.<CR><LF>")?;
            } else if upper == "QUIT" {
                write_smtp_line(&mut stream, "221 bye")?;
                break;
            } else {
                write_smtp_line(&mut stream, "250 OK")?;
            }
        }

        let snapshot = SmtpCapture { raw_message };
        if let Ok(mut guard) = capture_for_thread.lock() {
            *guard = snapshot.clone();
        }
        Ok(snapshot)
    });

    Ok((port, capture, handle))
}

fn write_smtp_line(stream: &mut TcpStream, line: &str) -> Result<()> {
    stream
        .write_all(format!("{}\r\n", line).as_bytes())
        .context("failed to write fake smtp line")?;
    Ok(())
}

fn start_fake_whatsapp_server() -> Result<(String, Arc<Mutex<HttpCapture>>, JoinHandle<Result<HttpCapture>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").context("failed to bind fake whatsapp server")?;
    let port = listener.local_addr().context("failed to read fake whatsapp addr")?.port();
    let capture = Arc::new(Mutex::new(HttpCapture::default()));
    let capture_for_thread = Arc::clone(&capture);

    let handle = thread::spawn(move || -> Result<HttpCapture> {
        let (mut stream, _) = listener.accept().context("failed to accept fake whatsapp connection")?;
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .context("failed to set fake whatsapp read timeout")?;
        stream
            .set_write_timeout(Some(Duration::from_secs(15)))
            .context("failed to set fake whatsapp write timeout")?;

        let mut buffer = Vec::new();
        let mut chunk = [0_u8; 1024];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    buffer.extend_from_slice(&chunk[..read]);
                    if let Some((header_end, content_length)) = parse_http_header(&buffer) {
                        let total = header_end + content_length;
                        if buffer.len() >= total {
                            break;
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(error) => return Err(anyhow!("failed to read fake whatsapp request: {}", error)),
            }
        }

        let request = String::from_utf8_lossy(&buffer).to_string();
        let (header_end, content_length) = parse_http_header(&buffer)
            .ok_or_else(|| anyhow!("failed to parse fake whatsapp request headers"))?;
        let headers = String::from_utf8_lossy(&buffer[..header_end]).to_string();
        let body_bytes = &buffer[header_end..header_end + content_length];
        let body = String::from_utf8_lossy(body_bytes).to_string();

        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}",
            )
            .context("failed to write fake whatsapp response")?;

        let snapshot = HttpCapture { headers, body };
        if let Ok(mut guard) = capture_for_thread.lock() {
            *guard = snapshot.clone();
        }
        let _ = request;
        Ok(snapshot)
    });

    Ok((format!("http://127.0.0.1:{}/send", port), capture, handle))
}

fn parse_http_header(buffer: &[u8]) -> Option<(usize, usize)> {
    let marker = b"\r\n\r\n";
    let header_pos = buffer.windows(marker.len()).position(|window| window == marker)?;
    let header_end = header_pos + marker.len();
    let headers = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let content_length = headers
        .lines()
        .find_map(|line| {
            let mut parts = line.splitn(2, ':');
            let key = parts.next()?.trim();
            let value = parts.next()?.trim();
            if key.eq_ignore_ascii_case("content-length") {
                value.parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    Some((header_end, content_length))
}
