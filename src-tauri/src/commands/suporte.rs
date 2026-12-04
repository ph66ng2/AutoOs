//! Suporte pelo Slack (só a BMITAG). A pessoa abre um chamado no AutoOS e ele vira uma thread
//! no canal configurado; o atendimento (automático ou humano) responde na thread. O canal fica
//! no banco. O token do bot vem, nesta ordem (`segredos_empresa::escolher_origem`): configuração
//! da empresa no banco (cifrada, `autoos_privado.config_integracoes_empresa`); cofre deste
//! computador (legado, só quando a empresa não tem token utilizável aqui). Nenhum token vem no
//! instalador. O token nunca vai em texto puro ao banco nem à tela.
//! O endereço da API pode ser trocado por `AUTOOS_SLACK_API_URL` (testes com servidor falso).

use crate::commands::auth::{
    profile_has_permission, record_security_event, require_permission, require_sensitive_access,
    PERMISSION_COMMUNICATION_SETTINGS,
};
use crate::commands::segredos_empresa::{
    self, chave_atual, escolher_origem, ler_linha, DetalhesOrigem, OrigemConfig,
};
use crate::db::get_pool;
use base64::Engine;
use chrono::{DateTime, Utc};
use keyring::Entry;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::FromRow;
use tracing::{error, instrument, warn};

const KEYRING_SERVICE: &str = "autoos";
const KEYRING_USER: &str = "suporte_slack_token";
const MAX_IMAGENS: usize = 3;
const MAX_BYTES_IMAGEM: usize = 5 * 1024 * 1024;
const MAX_TEXTO: usize = 4000;

fn api_base() -> String {
    std::env::var("AUTOOS_SLACK_API_URL")
        .ok()
        .map(|url| url.trim_end_matches('/').to_string())
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| "https://slack.com/api".to_string())
}

fn entrada_token() -> Result<Entry, String> {
    Entry::new(KEYRING_SERVICE, KEYRING_USER).map_err(|e| {
        error!("Erro ao abrir o cofre para o token do suporte: {}", e);
        e.to_string()
    })
}

fn token_do_cofre() -> Option<String> {
    entrada_token().ok()?.get_password().ok().filter(|t| !t.trim().is_empty())
}

/// Token guardado no cofre deste computador (legado).
fn token_local() -> Option<String> {
    token_do_cofre().map(|token| token.trim().to_string())
}

/// Situação do token na empresa do suporte, sem o segredo: o token aberto (para uso) e os
/// detalhes para a tela.
struct EstadoToken {
    em_uso: Option<(String, OrigemConfig)>,
    detalhes: DetalhesOrigem,
}

/// Token da empresa aberto com a chave deste computador, e os detalhes (sem o token) para a tela.
async fn token_da_empresa(pool: &sqlx::PgPool, empresa_id: i32, detalhes: &mut DetalhesOrigem) -> Option<String> {
    let chave = chave_atual();
    let mut empresa = None;
    match ler_linha(pool, empresa_id).await {
        Ok(linha) => {
            detalhes.chave_disponivel = chave.is_ok();
            let linha = linha.unwrap_or_default();
            detalhes.empresa_configurada = linha.slack_token_cifrado.is_some();
            detalhes.empresa_atualizado_em = linha.slack_atualizado_em.map(segredos_empresa::timestamp_integracao_para_tela);
            detalhes.empresa_atualizado_por = linha.slack_atualizado_por.clone();
            match linha.abrir_token_slack(empresa_id, chave.as_ref()) {
                Ok(token) => empresa = token.filter(|t| t.starts_with("xoxb-")),
                Err(motivo) => {
                    warn!("Token do suporte da empresa indisponível neste computador: {motivo}");
                    detalhes.empresa_indisponivel_motivo = Some(motivo);
                }
            }
            if let (Err(motivo), None) = (&chave, &detalhes.empresa_indisponivel_motivo) {
                detalhes.empresa_indisponivel_motivo = Some(motivo.mensagem().to_string());
            }
        }
        Err(motivo) => detalhes.empresa_indisponivel_motivo = Some(motivo),
    }
    detalhes.empresa_disponivel = empresa.is_some();
    empresa
}

async fn estado_token(pool: &sqlx::PgPool, empresa_id: i32) -> EstadoToken {
    let local = token_local();
    let mut detalhes = DetalhesOrigem { neste_computador: local.is_some(), ..Default::default() };
    let empresa = token_da_empresa(pool, empresa_id, &mut detalhes).await;
    let em_uso = escolher_origem(empresa, local);
    detalhes.origem = em_uso.as_ref().map(|(_, origem)| *origem);
    EstadoToken { em_uso, detalhes }
}

/// Token para falar com o Slack em nome da empresa do suporte: o da empresa; sem ele, o do cofre
/// deste computador (lido só nesse caso).
pub(crate) async fn token_suporte(pool: &sqlx::PgPool, empresa_id: i32) -> Option<String> {
    let empresa = token_da_empresa(pool, empresa_id, &mut DetalhesOrigem::default()).await;
    let local = if empresa.is_some() { None } else { token_local() };
    escolher_origem(empresa, local).map(|(token, _)| token)
}

/// Canal no formato do Slack (C… público, G… privado antigo).
pub(crate) fn canal_valido(canal: &str) -> bool {
    let canal = canal.trim();
    canal.len() >= 9
        && canal.len() <= 20
        && (canal.starts_with('C') || canal.starts_with('G'))
        && canal.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

const SUPORTE_NAO_CONFIGURADO: &str =
    "Suporte não configurado neste computador. Peça a quem administra para cadastrar em Configurações › Integrações.";

const SUPORTE_SEM_VINCULO: &str =
    "Há várias empresas ativas e o canal de suporte está sem vínculo. Um administrador da empresa de suporte precisa salvar o canal novamente em Configurações › Integrações.";

#[derive(Debug, FromRow)]
struct DestinoSuporte {
    empresa_perfil: Option<i32>,
    empresa_vinculada: Option<i32>,
    empresas_ativas: i64,
    canal: Option<String>,
}

impl DestinoSuporte {
    fn empresa_elegivel(&self) -> Result<Option<i32>, String> {
        let Some(empresa_id) = self.empresa_perfil else { return Ok(None) };
        match (self.empresas_ativas, self.empresa_vinculada) {
            (1, _) => Ok(Some(empresa_id)),
            (2.., None) => Err(SUPORTE_SEM_VINCULO.to_string()),
            (2.., Some(vinculada)) if vinculada == empresa_id => Ok(Some(empresa_id)),
            _ => Ok(None),
        }
    }

    fn empresa_para_salvar(&self, administrador: bool) -> Result<i32, String> {
        if let Some(empresa_id) = self.empresa_perfil.filter(|_| {
            administrador && self.empresas_ativas > 1 && self.empresa_vinculada.is_none()
        }) {
            return Ok(empresa_id);
        }
        self.exigir_empresa_elegivel()
    }

    fn exigir_empresa_elegivel(&self) -> Result<i32, String> {
        self.empresa_elegivel()?
            .ok_or_else(|| "O suporte pelo Slack não está disponível para a empresa deste perfil.".to_string())
    }
}

async fn destino_suporte<'a>(
    executor: impl sqlx::Executor<'a, Database = sqlx::Postgres>,
    perfil_id: i32,
) -> Result<DestinoSuporte, String> {
    sqlx::query_as(
        "SELECT
            (SELECT e.id FROM security_profiles p
             JOIN empresas e ON e.id = p.empresa_id AND LOWER(e.status) = 'ativo'
             WHERE p.id = $1 AND p.ativo = true) AS empresa_perfil,
            suporte_slack_empresa_id AS empresa_vinculada,
            (SELECT COUNT(*) FROM empresas WHERE LOWER(status) = 'ativo') AS empresas_ativas,
            NULLIF(BTRIM(suporte_slack_canal), '') AS canal
         FROM configuracoes_sistema WHERE id = 1",
    )
    .bind(perfil_id)
    .fetch_one(executor)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)
}

async fn empresa_do_suporte(pool: &sqlx::PgPool, perfil_id: i32) -> Result<i32, String> {
    destino_suporte(pool, perfil_id).await?.exigir_empresa_elegivel()
}

// ─── API do Slack ──────────────────────────────────────────

/// Resposta do Slack: `ok` falso vira erro com o código que o Slack devolveu.
/// Cliente HTTP do Slack com prazo: um Slack que aceita a conexão e para de responder não pode
/// deixar o chamado (e a transação aberta durante o envio da mensagem) pendurado para sempre.
fn cliente_slack() -> Result<Client, String> {
    Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| format!("Não foi possível preparar a conexão com o Slack: {e}"))
}

/// Perfil da sessão para uma leitura. Em segundo plano (atualização ao vivo) não renova a sessão:
/// senão mudanças de outro computador manteriam aberta uma estação abandonada.
fn perfil_da_leitura(segundo_plano: Option<bool>) -> Result<crate::commands::auth::SecurityProfileSummary, String> {
    if segundo_plano == Some(true) {
        super::auth::require_sensitive_access_without_touch()
    } else {
        require_sensitive_access()
    }
}

fn conferir(resposta: Value, acao: &str) -> Result<Value, String> {
    if resposta.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(resposta);
    }
    let codigo = resposta.get("error").and_then(Value::as_str).unwrap_or("resposta inesperada");
    let explicacao = match codigo {
        "not_in_channel" => "o app do suporte não está no canal; convide-o no Slack",
        "channel_not_found" => "canal do suporte não encontrado; confira o ID em Configurações",
        "invalid_auth" | "not_authed" | "token_revoked" | "account_inactive" => {
            "token do suporte inválido neste computador; cadastre de novo em Configurações"
        }
        _ => codigo,
    };
    Err(format!("Slack recusou ({acao}): {explicacao}."))
}

pub(crate) async fn slack_post(
    client: &Client,
    token: &str,
    metodo: &str,
    corpo: &Value,
) -> Result<Value, String> {
    let resposta = client
        .post(format!("{}/{}", api_base(), metodo))
        .bearer_auth(token)
        .json(corpo)
        .send()
        .await
        .map_err(|e| format!("Sem conexão com o Slack: {e}"))?
        .json::<Value>()
        .await
        .map_err(|e| format!("Resposta inválida do Slack: {e}"))?;
    conferir(resposta, metodo)
}

/// Envia um arquivo para a thread (fluxo novo do Slack: pede a URL, sobe e conclui).
async fn slack_enviar_arquivo(
    client: &Client,
    token: &str,
    canal: &str,
    thread_ts: &str,
    nome: &str,
    bytes: Vec<u8>,
) -> Result<(), String> {
    let pedido = client
        .post(format!("{}/files.getUploadURLExternal", api_base()))
        .bearer_auth(token)
        .form(&[("filename", nome.to_string()), ("length", bytes.len().to_string())])
        .send()
        .await
        .map_err(|e| format!("Sem conexão com o Slack: {e}"))?
        .json::<Value>()
        .await
        .map_err(|e| format!("Resposta inválida do Slack: {e}"))?;
    let pedido = conferir(pedido, "files.getUploadURLExternal")?;
    let url = pedido.get("upload_url").and_then(Value::as_str).ok_or("Slack não devolveu o endereço do envio.")?;
    let file_id = pedido.get("file_id").and_then(Value::as_str).ok_or("Slack não devolveu o arquivo.")?;
    let envio = client.post(url).body(bytes).send().await.map_err(|e| format!("Falha ao enviar o print: {e}"))?;
    if !envio.status().is_success() {
        return Err(format!("Falha ao enviar o print (HTTP {}).", envio.status()));
    }
    slack_post(
        client,
        token,
        "files.completeUploadExternal",
        &json!({ "files": [{ "id": file_id, "title": nome }], "channel_id": canal, "thread_ts": thread_ts }),
    )
    .await?;
    Ok(())
}

// ─── Configuração ─────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct ConfigSuporte {
    /// Há um token do bot em uso neste computador (da empresa ou do cofre local).
    pub token_neste_computador: bool,
    pub canal: Option<String>,
    pub empresa_elegivel: bool,
    /// Origem do token e configuração da empresa (sem o token). Só para quem configura
    /// integrações (Comunicação externa ou Administrador).
    pub detalhes_origem: Option<DetalhesOrigem>,
}

fn montar_config(estado: EstadoToken, canal: Option<String>, mostrar_detalhes: bool) -> ConfigSuporte {
    ConfigSuporte {
        token_neste_computador: estado.em_uso.is_some(),
        canal,
        empresa_elegivel: true,
        detalhes_origem: mostrar_detalhes.then_some(estado.detalhes),
    }
}

#[tauri::command]
#[instrument(skip_all)]
pub async fn obter_config_suporte() -> Result<ConfigSuporte, String> {
    let indisponivel = ConfigSuporte {
        token_neste_computador: false,
        canal: None,
        empresa_elegivel: false,
        detalhes_origem: None,
    };
    let Ok(perfil) = perfil_da_leitura(Some(true)) else { return Ok(indisponivel) };
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let destino = destino_suporte(&pool, perfil.id).await?;
    let Some(empresa_id) = destino.empresa_elegivel()? else {
        return Ok(indisponivel);
    };
    let estado = estado_token(&pool, empresa_id).await;
    let mostrar = profile_has_permission(&perfil, PERMISSION_COMMUNICATION_SETTINGS);
    Ok(montar_config(estado, destino.canal, mostrar))
}

#[derive(Deserialize)]
pub struct ConfigSuporteInput {
    /// Vazio mantém o token atual.
    pub token: Option<String>,
    pub canal: String,
    /// Onde gravar o token informado: `empresa` (banco, cifrado; vale para todos os
    /// computadores) ou `computador` (cofre deste computador). Ausente = `computador`, como antes.
    #[serde(default)]
    pub destino: Option<String>,
    /// Timestamp da configuração Slack da empresa exibido ao abrir o cartão.
    pub empresa_atualizado_em: Option<String>,
}

impl std::fmt::Debug for ConfigSuporteInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigSuporteInput")
            .field("canal", &self.canal)
            .field("destino", &self.destino)
            .field("token_informado", &self.token.as_deref().is_some_and(|t| !t.trim().is_empty()))
            .finish()
    }
}

fn chave_para_gravar() -> Result<segredos_empresa::ChaveConfig, String> {
    chave_atual().map_err(|motivo| {
        format!("Não é possível salvar para a empresa neste computador: {}.", motivo.mensagem())
    })
}

const ERRO_CHAVE_EMPRESA: &str = "Não é possível gravar a configuração da empresa neste computador: a configuração atual da empresa foi cifrada com outra chave (o segredo não confere). Use um computador com a chave correta.";

fn validar_chave_slack_existente(linha: Option<&segredos_empresa::LinhaConfigEmpresa>, empresa_id: i32, chave: &segredos_empresa::ChaveConfig) -> Result<(), String> {
    if let Some(linha) = linha.filter(|linha| linha.slack_token_cifrado.is_some()) {
        linha.abrir_token_slack(empresa_id, Ok(chave)).map_err(|_| ERRO_CHAVE_EMPRESA)?.ok_or(ERRO_CHAVE_EMPRESA)?;
    }
    Ok(())
}

/// Grava o canal (empresa) e, se veio, o token do bot (na empresa, cifrado, ou no cofre deste
/// computador, conforme `destino`).
#[tauri::command]
#[instrument(skip_all)]
pub async fn salvar_config_suporte(input: ConfigSuporteInput) -> Result<ConfigSuporte, String> {
    let actor = require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let canal = input.canal.trim().to_string();
    if !canal_valido(&canal) {
        return Err("Informe o ID do canal do Slack (começa com C, ex.: C0CE5M6GTRV).".to_string());
    }
    let para_empresa = match input.destino.as_deref() {
        None | Some("computador") => false,
        Some("empresa") => true,
        Some(_) => return Err("Destino do token inválido.".to_string()),
    };
    let token = input.token.as_deref().map(str::trim).filter(|t| !t.is_empty());
    let token_esperado = input.empresa_atualizado_em.as_deref().map(DateTime::parse_from_rfc3339).transpose()
        .map_err(|_| "Token de concorrência Slack inválido. Recarregue antes de salvar novamente.".to_string())?
        .map(|dt| dt.with_timezone(&Utc));
    if token.is_some_and(|token| !token.starts_with("xoxb-")) {
        return Err("Use o Bot User OAuth Token do app (começa com xoxb-).".to_string());
    }
    let chave = match (token, para_empresa) {
        (Some(_), true) => Some(chave_para_gravar()?),
        _ => None,
    };
    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
    // Serializa as tentativas de vincular um canal legado sem empresa.
    sqlx::query("SELECT id FROM configuracoes_sistema WHERE id = 1 FOR UPDATE")
        .fetch_one(&mut *tx)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    let empresa_id = destino_suporte(&mut *tx, actor.id).await?
        .empresa_para_salvar(actor.role == "ADMIN")?;
    match (token, chave.as_ref()) {
        (Some(token), Some(chave)) => {
            let linha = sqlx::query_as::<_, segredos_empresa::LinhaConfigEmpresa>(
                "SELECT smtp_host, smtp_porta, smtp_usa_tls, smtp_usuario, smtp_remetente_nome, smtp_remetente_email, smtp_senha_cifrada, smtp_senha_versao_chave, smtp_atualizado_em, smtp_atualizado_por, slack_token_cifrado, slack_token_versao_chave, slack_atualizado_em, slack_atualizado_por FROM autoos_privado.config_integracoes_empresa WHERE empresa_id = $1 FOR UPDATE",
            ).bind(empresa_id).fetch_optional(&mut *tx).await
                .map_err(super::operator_errors::mapear_erro_sql)?;
            if linha.as_ref().and_then(|l| l.slack_atualizado_em) != token_esperado {
                return Err("Conflito de concorrência: o token do Slack da empresa foi alterado em outro computador. Recarregue antes de salvar novamente.".to_string());
            }
            validar_chave_slack_existente(linha.as_ref(), empresa_id, chave)?;
            segredos_empresa::gravar_token_slack(&mut *tx, empresa_id, token, chave, &actor.nome, token_esperado).await?;
        }
        (Some(token), None) => {
            entrada_token()?.set_password(token).map_err(|e| {
                error!("Erro ao guardar o token do suporte: {}", e);
                e.to_string()
            })?;
        }
        (None, _) => {
            if token_suporte(&pool, empresa_id).await.is_none() {
                return Err("Informe o token do bot do suporte (xoxb-).".to_string());
            }
        }
    }
    sqlx::query(
        "UPDATE configuracoes_sistema
         SET suporte_slack_canal = $1, suporte_slack_empresa_id = $2, updated_at = NOW()
         WHERE id = 1",
    )
        .bind(&canal)
        .bind(empresa_id)
        .execute(&mut *tx)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;
    let destino_token = match (token.is_some(), para_empresa) {
        (false, _) => "nenhum",
        (true, true) => "empresa",
        (true, false) => "computador",
    };
    record_security_event(
        "SUPORTE_SLACK_CONFIGURADO",
        Some(&actor),
        format!("canal={canal}; empresa_id={empresa_id}; token_novo={}; destino_token={destino_token}", token.is_some()),
        true,
    )
    .await;
    let estado = estado_token(&pool, empresa_id).await;
    Ok(montar_config(estado, Some(canal), true))
}

/// "Usar a configuração deste computador para toda a empresa": copia o token do cofre deste
/// computador para a configuração da empresa do suporte, cifrado.
#[tauri::command]
#[instrument(skip_all)]
pub async fn promover_token_suporte_local(empresa_atualizado_em: Option<String>) -> Result<ConfigSuporte, String> {
    let actor = require_permission(PERMISSION_COMMUNICATION_SETTINGS)?;
    let token = token_local().ok_or("Este computador não tem token do suporte guardado no cofre.")?;
    let chave = chave_para_gravar()?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
    let destino = destino_suporte(&mut *tx, actor.id).await?;
    let empresa_id = destino.exigir_empresa_elegivel()?;
    let token_esperado = empresa_atualizado_em.as_deref().map(DateTime::parse_from_rfc3339).transpose()
        .map_err(|_| "Token de concorrência Slack inválido. Recarregue antes de salvar novamente.".to_string())?
        .map(|dt| dt.with_timezone(&Utc));
    let linha = sqlx::query_as::<_, segredos_empresa::LinhaConfigEmpresa>(
        "SELECT smtp_host, smtp_porta, smtp_usa_tls, smtp_usuario, smtp_remetente_nome, smtp_remetente_email, smtp_senha_cifrada, smtp_senha_versao_chave, smtp_atualizado_em, smtp_atualizado_por, slack_token_cifrado, slack_token_versao_chave, slack_atualizado_em, slack_atualizado_por FROM autoos_privado.config_integracoes_empresa WHERE empresa_id = $1 FOR UPDATE",
    ).bind(empresa_id).fetch_optional(&mut *tx).await.map_err(super::operator_errors::mapear_erro_sql)?;
    if linha.as_ref().and_then(|l| l.slack_atualizado_em) != token_esperado {
        return Err("Conflito de concorrência: o token do Slack da empresa foi alterado em outro computador. Recarregue antes de salvar novamente.".to_string());
    }
    validar_chave_slack_existente(linha.as_ref(), empresa_id, &chave)?;
    segredos_empresa::gravar_token_slack(&mut *tx, empresa_id, &token, &chave, &actor.nome, token_esperado).await?;
    tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;
    record_security_event(
        "SUPORTE_SLACK_TOKEN_PROMOVIDO",
        Some(&actor),
        format!("empresa_id={empresa_id}; versao_chave={}", chave.versao()),
        true,
    )
    .await;
    let estado = estado_token(&pool, empresa_id).await;
    Ok(montar_config(estado, destino.canal, true))
}

// ─── Chamados ─────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct ImagemChamado {
    pub nome: String,
    /// Conteúdo em base64 (sem o prefixo data:).
    pub base64: String,
}

#[derive(Debug, Deserialize)]
pub struct AbrirChamadoInput {
    pub texto: String,
    pub tela: Option<String>,
    /// Relatório técnico do erro (quando o chamado vem de "Enviar ao suporte").
    pub relatorio_erro: Option<String>,
    #[serde(default)]
    pub imagens: Vec<ImagemChamado>,
}

#[derive(Debug, Serialize, FromRow)]
pub struct ChamadoSuporte {
    pub id: i32,
    pub texto: String,
    pub situacao: String,
    pub criado_em: String,
    pub atualizado_em: String,
    /// Quantas respostas do suporte já chegaram.
    pub respostas: i64,
    /// Só no envio: posições (na ordem enviada) dos prints que não chegaram ao Slack (a mensagem
    /// chegou). A tela devolve esses prints à caixa de resposta do chamado para reenviar.
    #[sqlx(skip)]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub prints_nao_enviados: Vec<usize>,
}

#[derive(Debug, Serialize, FromRow)]
pub struct MensagemSuporte {
    pub id: i32,
    pub autor: String,
    pub autor_nome: Option<String>,
    pub texto: String,
    pub automatica: bool,
    pub criado_em: String,
}

/// Somente rotas conhecidas, sem IDs, parâmetros ou segmentos vindos do usuário.
fn tela_do_diagnostico(tela: Option<&str>) -> Option<&'static str> {
    let segmento = tela?.strip_prefix('/')?.split(['/', '?', '#']).next()?;
    match segmento {
        "" => Some("/"),
        "equipamentos" => Some("/equipamentos"),
        "clientes" => Some("/clientes"),
        "insumos" => Some("/insumos"),
        "vendas" => Some("/vendas"),
        "servicos" => Some("/servicos"),
        "gastos" => Some("/gastos"),
        "configuracoes" => Some("/configuracoes"),
        "balcao" => Some("/balcao"),
        "perfil" => Some("/perfil"),
        "equipe" => Some("/equipe"),
        "suporte" => Some("/suporte"),
        _ => None,
    }
}

/// A frase vem do catálogo do backend. Respostas livres de comandos podem conter dados
/// sensíveis em qualquer formato, inclusive credenciais sem marcador ou separador.
fn sanitizar_relatorio(bruto: &str, tela: Option<&str>) -> String {
    use chrono::{DateTime, Utc};

    let campo = |prefixo: &str| bruto.lines().take(8)
        .find_map(|linha| linha.strip_prefix(prefixo));
    let codigo = campo("Código: ").unwrap_or_default();
    let (codigo, mensagem) = if codigo == "AUTOOS:23505" || codigo.starts_with("AUTOOS:23505:") {
        ("AUTOOS:23505", "Cadastro duplicado.")
    } else if codigo == "AUTOOS:DB" || codigo.starts_with("AUTOOS:DB:") {
        ("AUTOOS:DB", "Falha no banco de dados.")
    } else if codigo == "AUTOOS:OP" {
        ("AUTOOS:OP", "Falha operacional.")
    } else {
        ("COMANDO", "Falha ao executar uma ação. Detalhes disponíveis localmente.")
    };
    let data = campo("Data/Hora: ")
        .and_then(|valor| DateTime::parse_from_rfc3339(valor.split(' ').next()?).ok())
        .map(|data| data.with_timezone(&Utc))
        .unwrap_or_else(Utc::now);
    let versao = env!("CARGO_PKG_VERSION");
    let tela = tela.unwrap_or("indisponível");
    let mut relatorio = format!(
        "AutoOS — relatório de erro\nVersão: {versao}\nTela: {tela}\nCódigo: {codigo}\nMensagem: {mensagem}\nData/Hora: {}",
        data.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    );
    for (prefixo, valida) in [
        ("Registro local: ", registro_local_valido as fn(&str) -> bool),
        ("Referência no log: ", referencia_log_valida),
    ] {
        if let Some(valor) = campo(prefixo).filter(|valor| valida(valor)) {
            relatorio.push_str(&format!("\n{prefixo}{valor}"));
        }
    }
    relatorio
}

fn registro_local_valido(valor: &str) -> bool {
    valor.split_once('-').is_some_and(|(data, sufixo)| {
        (8..=10).contains(&data.len())
            && sufixo.len() == 5
            && data.bytes().chain(sufixo.bytes()).all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
    })
}

fn referencia_log_valida(valor: &str) -> bool {
    valor.len() == 8 && valor.bytes().all(|b| b"ABCDEFGHJKMNPQRSTUVWXYZ23456789".contains(&b))
}

pub(crate) fn montar_mensagem(
    numero: i32,
    perfil: &str,
    papel: &str,
    texto: &str,
    tela: Option<&str>,
    versao: Option<&str>,
    relatorio: Option<&str>,
) -> String {
    let citado: String = texto.lines().map(|linha| format!("> {linha}")).collect::<Vec<_>>().join("\n");
    let mut partes = vec![format!(":sos: *Chamado #{numero}* — {perfil} ({papel})"), citado];
    let mut contexto = Vec::new();
    if let Some(tela) = tela.filter(|t| !t.trim().is_empty()) {
        contexto.push(format!("*Tela:* {}", tela.trim()));
    }
    if let Some(versao) = versao.filter(|v| !v.trim().is_empty()) {
        contexto.push(format!("*Versão:* {}", versao.trim()));
    }
    if !contexto.is_empty() {
        partes.push(contexto.join(" · "));
    }
    if let Some(relatorio) = relatorio.filter(|r| !r.trim().is_empty()) {
        partes.push(format!("*Erro:*\n```{relatorio}```"));
    }
    partes.join("\n\n")
}

fn decodificar_imagens(imagens: &[ImagemChamado]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if imagens.len() > MAX_IMAGENS {
        return Err(format!("Envie no máximo {MAX_IMAGENS} prints por chamado."));
    }
    imagens
        .iter()
        .map(|imagem| {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(imagem.base64.trim())
                .map_err(|_| "Print inválido.".to_string())?;
            if bytes.is_empty() || bytes.len() > MAX_BYTES_IMAGEM {
                return Err("Cada print pode ter até 5 MB.".to_string());
            }
            let nome: String = imagem
                .nome
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                .take(60)
                .collect::<String>()
                .trim_start_matches('.')
                .to_string();
            Ok((if nome.is_empty() { "print.png".to_string() } else { nome }, bytes))
        })
        .collect()
}

/// Abre o chamado: grava, posta no canal e anexa os prints na thread. Se o Slack recusar a
/// mensagem, nada fica gravado (a pessoa vê o motivo e tenta de novo).
#[tauri::command]
#[instrument(skip_all)]
pub async fn abrir_chamado_suporte(input: AbrirChamadoInput) -> Result<ChamadoSuporte, String> {
    let perfil = require_sensitive_access()?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let destino = destino_suporte(&pool, perfil.id).await?;
    let empresa_id = destino.exigir_empresa_elegivel()?;
    let texto = input.texto.trim().to_string();
    if texto.is_empty() || texto.chars().count() > MAX_TEXTO {
        return Err("Descreva o problema (até 4000 caracteres).".to_string());
    }
    let imagens = decodificar_imagens(&input.imagens)?;
    let token = token_suporte(&pool, empresa_id).await.ok_or(SUPORTE_NAO_CONFIGURADO)?;
    let canal = destino.canal.ok_or("Canal do suporte não configurado. Peça a quem administra para cadastrar em Configurações › Integrações.")?;

    let tela = tela_do_diagnostico(input.tela.as_deref());
    let versao = env!("CARGO_PKG_VERSION");
    let relatorio = input.relatorio_erro.as_deref()
        .filter(|texto| !texto.trim().is_empty())
        .map(|texto| sanitizar_relatorio(texto, tela));
    let contexto = json!({
        "tela": tela,
        "versao": versao,
        "relatorio_erro": relatorio,
        "prints": imagens.len(),
        "perfil": perfil.nome,
    });
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let id: i32 = sqlx::query_scalar(
        "INSERT INTO suporte_chamados (empresa_id, profile_id, texto, contexto, slack_canal) VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(empresa_id)
    .bind(perfil.id)
    .bind(&texto)
    .bind(&contexto)
    .bind(&canal)
    .fetch_one(&mut *tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;

    let client = cliente_slack()?;
    let mensagem = montar_mensagem(
        id,
        &perfil.nome,
        &perfil.role,
        &texto,
        tela,
        Some(versao),
        relatorio.as_deref(),
    );
    let postado = slack_post(&client, &token, "chat.postMessage", &json!({ "channel": canal, "text": mensagem })).await?;
    let thread_ts = postado.get("ts").and_then(Value::as_str).ok_or("Slack não devolveu a mensagem.")?.to_string();

    sqlx::query("UPDATE suporte_chamados SET slack_thread_ts = $1 WHERE id = $2")
        .bind(&thread_ts)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    sqlx::query(
        "INSERT INTO suporte_mensagens (empresa_id, chamado_id, autor, autor_nome, texto, slack_ts) VALUES ($1, $2, 'pessoa', $3, $4, $5)",
    )
    .bind(empresa_id)
    .bind(id)
    .bind(&perfil.nome)
    .bind(&texto)
    .bind(&thread_ts)
    .execute(&mut *tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    tx.commit().await.map_err(|e| e.to_string())?;

    // A mensagem já está no canal: um print que falhe não desfaz o chamado, só avisa na thread.
    let mut nao_enviados = Vec::new();
    for (posicao, (nome, bytes)) in imagens.into_iter().enumerate() {
        if let Err(erro) = slack_enviar_arquivo(&client, &token, &canal, &thread_ts, &nome, bytes).await {
            error!("Print do chamado #{} não foi enviado: {}", id, erro);
            nao_enviados.push(posicao);
            let _ = slack_post(
                &client,
                &token,
                "chat.postMessage",
                &json!({ "channel": canal, "thread_ts": thread_ts, "text": format!("(Um print do chamado #{id} não pôde ser enviado: {erro})") }),
            )
            .await;
        }
    }

    record_security_event("SUPORTE_CHAMADO_ABERTO", Some(&perfil), format!("chamado={id}"), true).await;
    let mut chamado = buscar_chamado(&pool, empresa_id, perfil.id, id).await?;
    chamado.prints_nao_enviados = nao_enviados;
    Ok(chamado)
}

async fn buscar_chamado(pool: &sqlx::PgPool, empresa_id: i32, profile_id: i32, id: i32) -> Result<ChamadoSuporte, String> {
    sqlx::query_as::<_, ChamadoSuporte>(
        "SELECT c.id, c.texto, c.situacao, c.criado_em::TEXT AS criado_em, c.atualizado_em::TEXT AS atualizado_em,
                (SELECT COUNT(*) FROM suporte_mensagens m WHERE m.chamado_id = c.id AND m.autor = 'suporte') AS respostas
         FROM suporte_chamados c WHERE c.id = $1 AND c.empresa_id = $2 AND c.profile_id = $3",
    )
    .bind(id)
    .bind(empresa_id)
    .bind(profile_id)
    .fetch_optional(pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?
    .ok_or_else(|| "Chamado não encontrado.".to_string())
}

/// Quantos chamados encerrados (os mais recentes) a lista traz além dos abertos.
const LIMITE_CHAMADOS_RECENTES: i64 = 50;

/// Chamados do perfil da sessão, do mais recente para o mais antigo: todos os abertos (podem
/// receber resposta e ainda precisam de "Isso resolveu?") e os 50 mais recentes de qualquer situação.
const LISTAR_CHAMADOS_SQL: &str = "SELECT c.id, c.texto, c.situacao, c.criado_em::TEXT AS criado_em, c.atualizado_em::TEXT AS atualizado_em,
        (SELECT COUNT(*) FROM suporte_mensagens m WHERE m.chamado_id = c.id AND m.autor = 'suporte') AS respostas
 FROM suporte_chamados c WHERE c.empresa_id = $1 AND c.profile_id = $2
   AND (c.situacao = 'aberto' OR c.id IN (
     SELECT r.id FROM suporte_chamados r WHERE r.empresa_id = $1 AND r.profile_id = $2
     ORDER BY r.criado_em DESC, r.id DESC LIMIT $3))
 ORDER BY c.criado_em DESC, c.id DESC";

#[tauri::command]
#[instrument(skip_all)]
pub async fn listar_chamados_suporte(segundo_plano: Option<bool>) -> Result<Vec<ChamadoSuporte>, String> {
    let perfil = perfil_da_leitura(segundo_plano)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;
    sqlx::query_as::<_, ChamadoSuporte>(LISTAR_CHAMADOS_SQL)
        .bind(empresa_id)
        .bind(perfil.id)
        .bind(LIMITE_CHAMADOS_RECENTES)
        .fetch_all(&pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)
}

/// Um chamado do perfil da sessão pelo id, para abrir um que não veio na lista (encerrado antigo,
/// "Ver" de uma notificação). Mesmo recorte de empresa e perfil da lista.
#[tauri::command]
#[instrument(skip_all, fields(id = id))]
pub async fn buscar_chamado_suporte(id: i32, segundo_plano: Option<bool>) -> Result<ChamadoSuporte, String> {
    let perfil = perfil_da_leitura(segundo_plano)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;
    buscar_chamado(&pool, empresa_id, perfil.id, id).await
}

/// Conversa de um chamado do perfil da sessão.
#[tauri::command]
#[instrument(skip_all, fields(id = id))]
pub async fn listar_mensagens_chamado(id: i32, segundo_plano: Option<bool>) -> Result<Vec<MensagemSuporte>, String> {
    let perfil = perfil_da_leitura(segundo_plano)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = super::auth::empresa_da_sessao(&pool, segundo_plano).await?;
    buscar_chamado(&pool, empresa_id, perfil.id, id).await?;
    if segundo_plano != Some(true) {
        // A conversa local continua disponível se o Slack estiver fora ou em pausa.
        if let Err(erro) = sincronizar_threads(&pool, perfil.id, Some(id)).await {
            error!("Não foi possível atualizar o chamado #{}: {}", id, erro);
        }
    }
    sqlx::query_as::<_, MensagemSuporte>(
        "SELECT id, autor, autor_nome, texto, automatica, criado_em::TEXT AS criado_em
         FROM suporte_mensagens WHERE chamado_id = $1 AND empresa_id = $2 ORDER BY criado_em, id",
    )
    .bind(id)
    .bind(empresa_id)
    .fetch_all(&pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)
}

// ─── Respostas da thread, resposta pelo app e encerramento ─────────────

/// Texto do Slack para mostrar no AutoOS: tira o rodapé "Sent using <@app>" e as menções, troca
/// marcação de canal pelo nome, desfaz os escapes e troca os emojis mais comuns. Links
/// (`<url|rótulo>`, `<url>`) ficam como vieram: a tela decide (allowlist) se viram clicáveis.
/// Negrito (`*x*`) e itálico (`_x_`) também ficam: a tela sabe mostrar.
pub(crate) fn limpar_texto_slack(texto: &str) -> String {
    let mut base = texto.trim_end();
    if let Some(pos) = base.rfind("*Sent using*") {
        let resto = base[pos + "*Sent using*".len()..].trim();
        if resto.starts_with("<@") && resto.ends_with('>') && resto.matches('>').count() == 1 {
            base = base[..pos].trim_end();
        }
    }
    let desfazer = |trecho: &str| trecho.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    let mut saida = String::with_capacity(base.len());
    let mut resto = base;
    while let Some(inicio) = resto.find('<') {
        saida.push_str(&desfazer(&resto[..inicio]));
        let depois = &resto[inicio + 1..];
        match depois.find('>') {
            Some(fim) => {
                let dentro = &depois[..fim];
                let (alvo, rotulo) = dentro.split_once('|').map_or((dentro, None), |(a, r)| (a, Some(r)));
                if alvo.starts_with('#') {
                    saida.push('#');
                    saida.push_str(&desfazer(rotulo.unwrap_or("canal")));
                } else if !(alvo.starts_with('@') || alvo.starts_with('!')) {
                    // Link: fica no formato do Slack (escapes inclusos) para a tela.
                    saida.push('<');
                    saida.push_str(dentro);
                    saida.push('>');
                }
                resto = &depois[fim + 1..];
            }
            None => {
                saida.push('<');
                resto = depois;
            }
        }
    }
    saida.push_str(&desfazer(resto));
    for (codigo, emoji) in [
        (":slightly_smiling_face:", "🙂"), (":smile:", "😄"), (":blush:", "😊"), (":wink:", "😉"),
        (":+1:", "👍"), (":thumbsup:", "👍"), (":pray:", "🙏"), (":white_check_mark:", "✅"),
        (":heavy_check_mark:", "✔️"), (":warning:", "⚠️"), (":x:", "❌"), (":sos:", "🆘"),
        (":wave:", "👋"), (":eyes:", "👀"), (":tada:", "🎉"), (":point_right:", "👉"),
    ] {
        saida = saida.replace(codigo, emoji);
    }
    saida.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim().to_string()
}

/// Resposta que veio da thread, já pronta para gravar.
#[derive(Debug, PartialEq)]
pub(crate) struct RespostaDaThread {
    pub ts: String,
    pub usuario: Option<String>,
    pub texto: String,
    pub automatica: bool,
}

/// Mensagem da thread que entra na conversa: não é a abertura, não é do nosso bot (a pessoa já
/// tem as próprias mensagens e os prints), e tem texto ou anexo.
pub(crate) fn resposta_da_thread(mensagem: &Value, thread_ts: &str, bot_proprio: Option<&str>) -> Option<RespostaDaThread> {
    let ts = mensagem.get("ts")?.as_str()?;
    if ts == thread_ts {
        return None;
    }
    let bot_id = mensagem.get("bot_id").and_then(Value::as_str);
    if bot_id.is_some() && bot_id == bot_proprio {
        return None;
    }
    if matches!(
        mensagem.get("subtype").and_then(Value::as_str),
        Some("channel_join" | "channel_leave" | "message_deleted" | "message_changed" | "tombstone")
    ) {
        return None;
    }
    let mut texto = limpar_texto_slack(mensagem.get("text").and_then(Value::as_str).unwrap_or(""));
    let tem_anexo = mensagem.get("files").and_then(Value::as_array).is_some_and(|f| !f.is_empty());
    if texto.is_empty() {
        if !tem_anexo {
            return None;
        }
        texto = "(Enviou um anexo. Veja no Slack.)".to_string();
    }
    Some(RespostaDaThread {
        ts: ts.to_string(),
        usuario: mensagem.get("user").and_then(Value::as_str).map(str::to_string),
        texto: texto.chars().take(MAX_TEXTO).collect(),
        // Bot ou app (ex.: o atendente automático responde "em nome" de um usuário, via app).
        automatica: bot_id.is_some() || mensagem.get("app_id").and_then(Value::as_str).is_some(),
    })
}

static BOT_PROPRIO: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static NOMES_SLACK: std::sync::Mutex<Option<std::collections::HashMap<String, Option<String>>>> = std::sync::Mutex::new(None);

async fn bot_proprio(client: &Client, token: &str) -> Option<String> {
    if let Some(id) = BOT_PROPRIO.lock().ok().and_then(|g| g.clone()) {
        return Some(id);
    }
    let resposta = slack_post(client, token, "auth.test", &json!({})).await.ok()?;
    let id = resposta.get("bot_id").and_then(Value::as_str)?.to_string();
    if let Ok(mut guarda) = BOT_PROPRIO.lock() {
        *guarda = Some(id.clone());
    }
    Some(id)
}

/// Nome de quem respondeu. Precisa do escopo `users:read` no app do Slack; sem ele, `None`
/// (a tela mostra "Suporte"). Fica guardado enquanto o app estiver aberto.
async fn nome_no_slack(client: &Client, token: &str, usuario: &str) -> Option<String> {
    if let Some(nome) = NOMES_SLACK.lock().ok().and_then(|g| g.as_ref().and_then(|m| m.get(usuario).cloned())) {
        return nome;
    }
    let nome = client
        .get(format!("{}/users.info", api_base()))
        .bearer_auth(token)
        .query(&[("user", usuario)])
        .send()
        .await
        .ok()?
        .json::<Value>()
        .await
        .ok()
        .filter(|r| r.get("ok").and_then(Value::as_bool) == Some(true))
        .and_then(|r| {
            let perfil = r.get("user")?.get("profile")?;
            ["display_name", "real_name"]
                .iter()
                .filter_map(|campo| perfil.get(*campo).and_then(Value::as_str))
                .map(str::trim)
                .find(|nome| !nome.is_empty())
                .map(|nome| nome.chars().take(80).collect::<String>())
        });
    if let Ok(mut guarda) = NOMES_SLACK.lock() {
        guarda.get_or_insert_with(Default::default).insert(usuario.to_string(), nome.clone());
    }
    nome
}

#[derive(Debug, Serialize)]
pub struct RespostaNova {
    pub chamado_id: i32,
    pub autor_nome: Option<String>,
    pub texto: String,
    pub automatica: bool,
}

/// Busca na thread de cada chamado aberto do perfil as respostas que ainda não estão no banco.
/// Chamado em segundo plano (a cada poucos segundos): não renova a sessão. Devolve só o que
/// entrou agora, para o aviso; os outros computadores veem pela atualização ao vivo.
#[tauri::command]
#[instrument(skip_all)]
pub async fn sincronizar_suporte(segundo_plano: Option<bool>) -> Result<Vec<RespostaNova>, String> {
    let perfil = perfil_da_leitura(segundo_plano)?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    sincronizar_threads(&pool, perfil.id, None).await
}

const LIMITE_CHAMADOS_POR_CICLO: i64 = 10;
const CHAMADOS_PARA_CONSULTAR: &str =
    "SELECT id, slack_canal, slack_thread_ts FROM suporte_chamados
     WHERE empresa_id = $1 AND profile_id = $2
       AND slack_canal IS NOT NULL AND slack_thread_ts IS NOT NULL
       AND (($3::INTEGER IS NULL AND situacao = 'aberto') OR id = $3)
       AND (consultado_em IS NULL OR consultado_em <= NOW() - INTERVAL '10 seconds')
     ORDER BY consultado_em NULLS FIRST, id LIMIT $4";

async fn sincronizar_threads(
    pool: &sqlx::PgPool,
    perfil_id: i32,
    alvo: Option<i32>,
) -> Result<Vec<RespostaNova>, String> {
    let empresa_id = match empresa_do_suporte(pool, perfil_id).await {
        Ok(empresa_id) => empresa_id,
        // Computador sem token próprio numa empresa sem suporte: nada a consultar (como antes,
        // a leitura periódica fica em silêncio).
        Err(_) if token_local().is_none() => return Ok(Vec::new()),
        Err(erro) => return Err(erro),
    };
    let abertos: Vec<(i32, String, String)> = sqlx::query_as(CHAMADOS_PARA_CONSULTAR)
        .bind(empresa_id)
        .bind(perfil_id)
        .bind(alvo)
        .bind(LIMITE_CHAMADOS_POR_CICLO)
        .fetch_all(pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    if abertos.is_empty() {
        return Ok(Vec::new());
    }
    let Some(token) = token_suporte(pool, empresa_id).await else { return Ok(Vec::new()) };
    let client = cliente_slack()?;
    let bot = bot_proprio(&client, &token).await;
    let mut novas = Vec::new();
    for (chamado_id, canal, thread_ts) in abertos {
        let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
        let turno = sqlx::query(
            "UPDATE suporte_chamados SET consultado_em = NOW()
             WHERE id = $1 AND empresa_id = $2 AND profile_id = $3
               AND ($4 OR situacao = 'aberto')
               AND (consultado_em IS NULL OR consultado_em <= NOW() - INTERVAL '10 seconds')",
        )
        .bind(chamado_id)
        .bind(empresa_id)
        .bind(perfil_id)
        .bind(alvo.is_some())
        .execute(&mut *tx)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
        if turno.rows_affected() == 0 {
            tx.rollback().await.map_err(super::operator_errors::mapear_erro_sql)?;
            continue;
        }

        if !reservar_consulta_slack(&mut *tx).await? {
            tx.rollback().await.map_err(super::operator_errors::mapear_erro_sql)?;
            break;
        }
        tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;

        let ultima_resposta: Option<String> = sqlx::query_scalar(
            "SELECT MAX(slack_ts) FROM suporte_mensagens
             WHERE chamado_id = $1 AND empresa_id = $2 AND autor = 'suporte'",
        )
        .bind(chamado_id)
        .bind(empresa_id)
        .fetch_one(pool)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
        // Uma thread com problema não impede a consulta das outras.
        let (mensagens, pausado) = match mensagens_da_thread(pool, &client, &token, &canal, &thread_ts, ultima_resposta.as_deref()).await {
            Ok(resultado) => resultado,
            Err(erro) => {
                error!("Respostas do chamado #{} não puderam ser lidas: {}", chamado_id, erro);
                continue;
            }
        };
        let mut entrou = false;
        for mensagem in &mensagens {
            let Some(item) = resposta_da_thread(mensagem, &thread_ts, bot.as_deref()) else { continue };
            let ja_existe: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM suporte_mensagens WHERE chamado_id = $1 AND slack_ts = $2)")
                .bind(chamado_id)
                .bind(&item.ts)
                .fetch_one(pool)
                .await
                .map_err(super::operator_errors::mapear_erro_sql)?;
            if ja_existe {
                continue;
            }
            let nome = match item.usuario.as_deref() {
                Some(usuario) => nome_no_slack(&client, &token, usuario).await,
                None => None,
            };
            let inserida: Option<i32> = sqlx::query_scalar(
                "INSERT INTO suporte_mensagens (empresa_id, chamado_id, autor, autor_nome, texto, automatica, slack_ts, criado_em)
                 VALUES ($1, $2, 'suporte', $3, $4, $5, $6, COALESCE(to_timestamp(NULLIF($6, '')::DOUBLE PRECISION), NOW()))
                 ON CONFLICT (chamado_id, slack_ts) DO NOTHING
                 RETURNING id",
            )
            .bind(empresa_id)
            .bind(chamado_id)
            .bind(&nome)
            .bind(&item.texto)
            .bind(item.automatica)
            .bind(&item.ts)
            .fetch_optional(pool)
            .await
            .map_err(super::operator_errors::mapear_erro_sql)?;
            if inserida.is_some() {
                entrou = true;
                novas.push(RespostaNova { chamado_id, autor_nome: nome, texto: item.texto, automatica: item.automatica });
            }
        }
        if entrou {
            sqlx::query("UPDATE suporte_chamados SET atualizado_em = NOW() WHERE id = $1 AND empresa_id = $2")
                .bind(chamado_id)
                .bind(empresa_id)
                .execute(pool)
                .await
                .map_err(super::operator_errors::mapear_erro_sql)?;
        }
        if pausado {
            break;
        }
    }
    Ok(novas)
}

// Margem abaixo do limite Tier 3 do app interno, compartilhada entre estações.
async fn reservar_consulta_slack<'a>(
    executor: impl sqlx::Executor<'a, Database = sqlx::Postgres>,
) -> Result<bool, String> {
    let atualizadas = sqlx::query(
        "UPDATE configuracoes_sistema
         SET suporte_consulta_total = CASE WHEN suporte_consulta_janela > NOW() - INTERVAL '1 minute'
                                           THEN suporte_consulta_total + 1 ELSE 1 END,
             suporte_consulta_janela = CASE WHEN suporte_consulta_janela > NOW() - INTERVAL '1 minute'
                                            THEN suporte_consulta_janela ELSE NOW() END
         WHERE id = 1 AND (suporte_consulta_pausada_ate IS NULL OR suporte_consulta_pausada_ate <= NOW())
           AND (suporte_consulta_janela IS NULL OR suporte_consulta_janela <= NOW() - INTERVAL '1 minute'
                OR suporte_consulta_total < 40)",
    )
    .execute(executor)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    Ok(atualizadas.rows_affected() == 1)
}

fn espera_slack(cabecalhos: &reqwest::header::HeaderMap) -> i64 {
    cabecalhos.get(reqwest::header::RETRY_AFTER)
        .and_then(|valor| valor.to_str().ok())
        .and_then(|valor| valor.parse::<i32>().ok())
        .filter(|segundos| *segundos > 0)
        .map(i64::from)
        .unwrap_or(60)
}

async fn pausar_consulta_slack(pool: &sqlx::PgPool, segundos: i64) -> Result<(), String> {
    sqlx::query(
        "UPDATE configuracoes_sistema
         SET suporte_consulta_pausada_ate = GREATEST(suporte_consulta_pausada_ate, NOW() + ($1::BIGINT * INTERVAL '1 second'))
         WHERE id = 1",
    )
    .bind(segundos)
    .execute(pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    Ok(())
}

/// Todas as mensagens da thread, página por página (o Slack devolve as mais antigas primeiro e
/// pagina por cursor: sem seguir o cursor, respostas depois da primeira página nunca chegariam).
async fn mensagens_da_thread(
    pool: &sqlx::PgPool, client: &Client, token: &str, canal: &str, thread_ts: &str,
    ultima_resposta: Option<&str>,
) -> Result<(Vec<Value>, bool), String> {
    const MAX_PAGINAS: usize = 20;
    let mut mensagens = Vec::new();
    let mut cursor: Option<String> = None;
    for pagina in 0..MAX_PAGINAS {
        if pagina > 0 && !reservar_consulta_slack(pool).await? {
            return Ok((mensagens, true));
        }
        let mut consulta = vec![("channel", canal.to_string()), ("ts", thread_ts.to_string()), ("limit", "200".to_string())];
        if let Some(ultima_resposta) = ultima_resposta {
            consulta.push(("oldest", ultima_resposta.to_string()));
        }
        if let Some(cursor) = cursor.as_ref() {
            consulta.push(("cursor", cursor.clone()));
        }
        let resposta = client
            .get(format!("{}/conversations.replies", api_base()))
            .bearer_auth(token)
            .query(&consulta)
            .send()
            .await
            .map_err(|e| format!("Sem conexão com o Slack: {e}"))?;
        if resposta.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            pausar_consulta_slack(pool, espera_slack(resposta.headers())).await?;
            return Ok((mensagens, true));
        }
        let resposta = resposta.json::<Value>()
            .await
            .map_err(|e| format!("Resposta inválida do Slack: {e}"))?;
        if resposta.get("error").and_then(Value::as_str) == Some("ratelimited") {
            pausar_consulta_slack(pool, 60).await?;
            return Ok((mensagens, true));
        }
        let resposta = conferir(resposta, "conversations.replies")?;
        mensagens.extend(resposta.get("messages").and_then(Value::as_array).cloned().unwrap_or_default());
        cursor = resposta
            .get("response_metadata")
            .and_then(|m| m.get("next_cursor"))
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
            .map(str::to_string);
        if cursor.is_none() {
            break;
        }
    }
    Ok((mensagens, false))
}

/// Chamado aberto do perfil da sessão, com o que é preciso para escrever na thread.
async fn thread_do_chamado(pool: &sqlx::PgPool, empresa_id: i32, profile_id: i32, id: i32) -> Result<(String, String, String), String> {
    let linha: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT situacao, slack_canal, slack_thread_ts FROM suporte_chamados WHERE id = $1 AND empresa_id = $2 AND profile_id = $3",
    )
    .bind(id)
    .bind(empresa_id)
    .bind(profile_id)
    .fetch_optional(pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    let (situacao, canal, thread_ts) = linha.ok_or("Chamado não encontrado.")?;
    let (Some(canal), Some(thread_ts)) = (canal, thread_ts) else {
        return Err("Este chamado não chegou ao Slack. Abra um novo.".to_string());
    };
    Ok((situacao, canal, thread_ts))
}

#[derive(Debug, Deserialize)]
pub struct ResponderChamadoInput {
    pub id: i32,
    pub texto: String,
    #[serde(default)]
    pub imagens: Vec<ImagemChamado>,
}

/// Responde na thread do chamado, pelo AutoOS. Só o dono do chamado e só com ele aberto.
#[tauri::command]
#[instrument(skip_all)]
pub async fn responder_chamado_suporte(input: ResponderChamadoInput) -> Result<ChamadoSuporte, String> {
    let perfil = require_sensitive_access()?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = empresa_do_suporte(&pool, perfil.id).await?;
    let texto = input.texto.trim().to_string();
    if texto.is_empty() || texto.chars().count() > MAX_TEXTO {
        return Err("Escreva a mensagem (até 4000 caracteres).".to_string());
    }
    let imagens = decodificar_imagens(&input.imagens)?;
    let token = token_suporte(&pool, empresa_id).await.ok_or(SUPORTE_NAO_CONFIGURADO)?;
    let (situacao, canal, thread_ts) = thread_do_chamado(&pool, empresa_id, perfil.id, input.id).await?;
    if situacao != "aberto" {
        return Err("Este chamado já foi resolvido. Abra um novo para outro assunto.".to_string());
    }
    let client = cliente_slack()?;
    let postado = slack_post(&client, &token, "chat.postMessage", &json!({ "channel": canal, "thread_ts": thread_ts, "text": texto })).await?;
    let ts = postado.get("ts").and_then(Value::as_str).ok_or("Slack não devolveu a mensagem.")?.to_string();
    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
    sqlx::query(
        "INSERT INTO suporte_mensagens (empresa_id, chamado_id, autor, autor_nome, texto, slack_ts) VALUES ($1, $2, 'pessoa', $3, $4, $5)
         ON CONFLICT (chamado_id, slack_ts) DO NOTHING",
    )
    .bind(empresa_id)
    .bind(input.id)
    .bind(&perfil.nome)
    .bind(&texto)
    .bind(&ts)
    .execute(&mut *tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    sqlx::query("UPDATE suporte_chamados SET atualizado_em = NOW() WHERE id = $1 AND empresa_id = $2")
        .bind(input.id)
        .bind(empresa_id)
        .execute(&mut *tx)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)?;
    tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;
    let mut nao_enviados = Vec::new();
    for (posicao, (nome, bytes)) in imagens.into_iter().enumerate() {
        if let Err(erro) = slack_enviar_arquivo(&client, &token, &canal, &thread_ts, &nome, bytes).await {
            error!("Print da resposta do chamado #{} não foi enviado: {}", input.id, erro);
            nao_enviados.push(posicao);
            let _ = slack_post(
                &client,
                &token,
                "chat.postMessage",
                &json!({ "channel": canal, "thread_ts": thread_ts, "text": format!("(Um print não pôde ser enviado: {erro})") }),
            )
            .await;
        }
    }
    let mut chamado = buscar_chamado(&pool, empresa_id, perfil.id, input.id).await?;
    chamado.prints_nao_enviados = nao_enviados;
    Ok(chamado)
}

/// Texto que vai para a thread quando a pessoa responde "Resolveu" ou "Não resolveu" no AutoOS.
/// Sem menção a ninguém: quem acompanha o canal decide.
pub(crate) fn texto_do_retorno(resolvido: bool, perfil: &str) -> String {
    if resolvido {
        format!("✅ {perfil} marcou no AutoOS que o problema foi resolvido. Chamado encerrado.")
    } else {
        format!("↩️ {perfil} disse no AutoOS que o problema continua.")
    }
}

/// "Resolveu": encerra o chamado e avisa na thread. "Não resolveu": mantém aberto e avisa na
/// thread (a resposta fica na conversa, como as outras mensagens da pessoa).
#[tauri::command]
#[instrument(skip_all)]
pub async fn retorno_chamado_suporte(id: i32, resolvido: bool) -> Result<ChamadoSuporte, String> {
    let perfil = require_sensitive_access()?;
    let pool = get_pool().await.map_err(|e| e.to_string())?;
    let empresa_id = empresa_do_suporte(&pool, perfil.id).await?;
    let token = token_suporte(&pool, empresa_id).await.ok_or(SUPORTE_NAO_CONFIGURADO)?;
    let (situacao, canal, thread_ts) = thread_do_chamado(&pool, empresa_id, perfil.id, id).await?;
    if situacao != "aberto" {
        return Err("Este chamado já foi resolvido.".to_string());
    }
    let texto = texto_do_retorno(resolvido, &perfil.nome);
    let client = cliente_slack()?;
    let postado = slack_post(&client, &token, "chat.postMessage", &json!({ "channel": canal, "thread_ts": thread_ts, "text": texto })).await?;
    let ts = postado.get("ts").and_then(Value::as_str).map(str::to_string);
    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
    sqlx::query(
        "INSERT INTO suporte_mensagens (empresa_id, chamado_id, autor, autor_nome, texto, slack_ts) VALUES ($1, $2, 'pessoa', $3, $4, $5)
         ON CONFLICT (chamado_id, slack_ts) DO NOTHING",
    )
    .bind(empresa_id)
    .bind(id)
    .bind(&perfil.nome)
    .bind(if resolvido { "Resolveu." } else { "Não resolveu." })
    .bind(&ts)
    .execute(&mut *tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    sqlx::query(
        "UPDATE suporte_chamados SET situacao = CASE WHEN $3 THEN 'resolvido' ELSE situacao END, atualizado_em = NOW()
         WHERE id = $1 AND empresa_id = $2",
    )
    .bind(id)
    .bind(empresa_id)
    .bind(resolvido)
    .execute(&mut *tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;
    buscar_chamado(&pool, empresa_id, perfil.id, id).await
}

#[cfg(test)]
mod tests {
    use super::{canal_valido, conferir, decodificar_imagens, montar_mensagem, ImagemChamado};
    use serde_json::json;

    fn destino(perfil: Option<i32>, vinculada: Option<i32>, ativas: i64) -> super::DestinoSuporte {
        super::DestinoSuporte {
            empresa_perfil: perfil,
            empresa_vinculada: vinculada,
            empresas_ativas: ativas,
            canal: None,
        }
    }

    #[test]
    fn empresa_unica_pode_usar_o_canal_legado() {
        let legado = destino(Some(3), None, 1);
        assert_eq!(legado.exigir_empresa_elegivel().unwrap(), 3);
        assert_eq!(legado.empresa_para_salvar(true).unwrap(), 3);
        assert!(destino(None, None, 0).exigir_empresa_elegivel().is_err());
    }

    #[test]
    fn com_varias_empresas_so_a_vinculada_pode_usar_ou_editar_o_canal() {
        assert_eq!(destino(Some(3), Some(3), 2).exigir_empresa_elegivel().unwrap(), 3);
        let outra = destino(Some(4), Some(3), 2);
        assert!(outra.exigir_empresa_elegivel().is_err());
        assert!(outra.empresa_para_salvar(true).is_err());
    }

    #[test]
    fn canal_sem_vinculo_exige_novo_salvamento_por_administrador() {
        let legado = destino(Some(3), None, 2);
        assert_eq!(legado.exigir_empresa_elegivel().unwrap_err(), super::SUPORTE_SEM_VINCULO);
        assert!(legado.empresa_para_salvar(false).is_err());
        assert_eq!(legado.empresa_para_salvar(true).unwrap(), 3);
        assert!(destino(None, None, 2).empresa_para_salvar(true).is_err());
    }

    #[test]
    fn texto_do_slack_fica_legivel() {
        use super::limpar_texto_slack;
        assert_eq!(
            limpar_texto_slack("Olá! Recebi o chamado #101. :slightly_smiling_face: *Sent using* <@U0CE678ML79>"),
            "Olá! Recebi o chamado #101. 🙂"
        );
        // Links ficam no formato do Slack: quem decide se viram clicáveis é a tela (allowlist).
        assert_eq!(
            limpar_texto_slack("Baixe <https://github.com/ph66ng2/AutoOs/releases/download/v0.6.4/x.exe|Baixar AutoOS 0.6.4> e <https://y.com?a=1&amp;b=2>"),
            "Baixe <https://github.com/ph66ng2/AutoOs/releases/download/v0.6.4/x.exe|Baixar AutoOS 0.6.4> e <https://y.com?a=1&amp;b=2>"
        );
        assert_eq!(limpar_texto_slack("<@U123> confere &lt;isto&gt; &amp; aquilo em <#C1|suporte>"), "confere <isto> & aquilo em #suporte");
        assert_eq!(limpar_texto_slack("_não envie_ ainda\n*1.* reabra"), "_não envie_ ainda\n*1.* reabra");
        // "Sent using" no meio do texto não é rodapé.
        assert_eq!(limpar_texto_slack("*Sent using* o app, segue"), "*Sent using* o app, segue");
    }

    #[test]
    fn so_entram_respostas_dos_outros() {
        use super::resposta_da_thread;
        let thread = "1795260633.779869";
        let abertura = json!({"ts": thread, "bot_id": "B0CKWBZTPJM", "text": ":sos: *Chamado #101*"});
        let nosso_print = json!({"ts": "1795260635.1", "bot_id": "B0CKWBZTPJM", "text": "", "files": [{"id": "F1"}]});
        let erykah = json!({"ts": "1795260665.590929", "user": "U0CE63D6T2B", "app_id": "A08SKDT6QUW",
            "text": "Recebi o chamado. *Sent using* <@U0CE678ML79>"});
        let humano = json!({"ts": "1795260700.1", "user": "U0CFFDEPXDW", "text": "Vou olhar, Paulo aqui."});
        let so_anexo = json!({"ts": "1795260701.1", "user": "U0CFFDEPXDW", "text": "", "files": [{"id": "F2"}]});
        let entrou = json!({"ts": "1795260702.1", "user": "U9", "subtype": "channel_join", "text": "entrou"});
        assert!(resposta_da_thread(&abertura, thread, Some("B0CKWBZTPJM")).is_none());
        assert!(resposta_da_thread(&nosso_print, thread, Some("B0CKWBZTPJM")).is_none());
        assert!(resposta_da_thread(&entrou, thread, Some("B0CKWBZTPJM")).is_none());
        let r = resposta_da_thread(&erykah, thread, Some("B0CKWBZTPJM")).unwrap();
        assert_eq!((r.texto.as_str(), r.automatica, r.usuario.as_deref()), ("Recebi o chamado.", true, Some("U0CE63D6T2B")));
        let r = resposta_da_thread(&humano, thread, Some("B0CKWBZTPJM")).unwrap();
        assert!(!r.automatica);
        assert_eq!(resposta_da_thread(&so_anexo, thread, Some("B0CKWBZTPJM")).unwrap().texto, "(Enviou um anexo. Veja no Slack.)");
    }

    #[test]
    fn retorno_sem_mencao() {
        use super::texto_do_retorno;
        assert!(!texto_do_retorno(true, "Ana").contains("<@"));
        assert!(texto_do_retorno(false, "Ana").contains("continua"));
    }

    #[test]
    fn canal_do_slack() {
        assert!(canal_valido("C0CE5M6GTRV"));
        assert!(canal_valido(" C0CE5M6GTRV "));
        assert!(!canal_valido("#suporte-autoos"));
        assert!(!canal_valido("U0CFFDEPXDW"));
        assert!(!canal_valido("C12"));
    }

    #[test]
    fn mensagem_leva_texto_citado_contexto_e_erro() {
        let texto = montar_mensagem(12, "Ivan", "TECNICO", "Não salva\nfica girando", Some("/equipamentos/10"), Some("0.6.4"), Some("AutoOS — relatório de erro"));
        assert!(texto.starts_with(":sos: *Chamado #12* — Ivan (TECNICO)"));
        assert!(texto.contains("> Não salva\n> fica girando"));
        assert!(texto.contains("*Tela:* /equipamentos/10 · *Versão:* 0.6.4"));
        assert!(texto.contains("*Erro:*\n```AutoOS — relatório de erro```"));
        let simples = montar_mensagem(1, "Ana", "ATENDENTE", "Oi", None, None, None);
        assert!(!simples.contains("Tela") && !simples.contains("Erro"));
    }

    #[test]
    fn recusa_do_slack_vira_mensagem_clara() {
        assert!(conferir(json!({ "ok": true, "ts": "1" }), "x").is_ok());
        let erro = conferir(json!({ "ok": false, "error": "not_in_channel" }), "chat.postMessage").unwrap_err();
        assert!(erro.contains("não está no canal"));
    }

    #[test]
    fn prints_tem_limite_e_nome_limpo() {
        let um = ImagemChamado { nome: "../tela 1.png".to_string(), base64: "aGVsbG8=".to_string() };
        let ok = decodificar_imagens(&[um]).unwrap();
        assert_eq!(ok[0].0, "tela1.png");
        assert_eq!(ok[0].1, b"hello");
        let muitos: Vec<ImagemChamado> = (0..4).map(|_| ImagemChamado { nome: "a.png".into(), base64: "aGVsbG8=".into() }).collect();
        assert!(decodificar_imagens(&muitos).is_err());
        assert!(decodificar_imagens(&[ImagemChamado { nome: "a.png".into(), base64: "***".into() }]).is_err());
    }
}

#[cfg(test)]
#[test]
fn relatorio_externo_retem_apenas_metadados_permitidos() {
    let bruto = "Código: AUTOOS:DB:42P01\nRegistro local: mk123456-abc19\nReferência no log: ABCD2345\nData/Hora: 2026-11-22T12:00:00Z\nMensagem: user@example.invalid senha=segredo 12345678901\nResposta original: https://user:senha@example.invalid";
    let tela = tela_do_diagnostico(Some("/equipamentos/12345678901?privado=segredo"));
    let limpo = sanitizar_relatorio(bruto, tela);
    assert!(limpo.contains("Tela: /equipamentos\nCódigo: AUTOOS:DB\nMensagem: Falha no banco de dados."));
    assert!(limpo.contains("2026-11-22T12:00:00.000Z"));
    assert!(limpo.contains("Registro local: mk123456-abc19"));
    assert!(limpo.contains("Referência no log: ABCD2345"));
    for removido in ["42P01", "example.invalid", "senha", "segredo", "12345678901", "privado"] {
        assert!(!limpo.contains(removido), "{removido}");
    }
    assert!(montar_mensagem(1, "Perfil", "Papel", "Texto", tela, None, Some(&limpo)).contains(&limpo));
}


#[cfg(test)]
#[test]
fn lista_de_chamados_mantem_todos_os_abertos_alem_dos_recentes() {
    assert!(LISTAR_CHAMADOS_SQL.contains("c.situacao = 'aberto' OR c.id IN ("));
    assert!(LISTAR_CHAMADOS_SQL.contains("r.empresa_id = $1 AND r.profile_id = $2"));
    assert!(LISTAR_CHAMADOS_SQL.contains("LIMIT $3"));
    assert!(!LISTAR_CHAMADOS_SQL.contains("LIMIT 50"));
    assert_eq!(LIMITE_CHAMADOS_RECENTES, 50);
}

#[cfg(test)]
#[test]
fn espera_da_api_respeita_retry_after() {
    let mut cabecalhos = reqwest::header::HeaderMap::new();
    assert_eq!(espera_slack(&cabecalhos), 60);
    cabecalhos.insert(reqwest::header::RETRY_AFTER, "120".parse().unwrap());
    assert_eq!(espera_slack(&cabecalhos), 120);
    cabecalhos.insert(reqwest::header::RETRY_AFTER, "invalido".parse().unwrap());
    assert_eq!(espera_slack(&cabecalhos), 60);
}
