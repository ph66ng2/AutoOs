//! Fila de envios de WhatsApp.
//!
//! Toda mensagem (automática ou reenvio manual) entra por `solicitar_envio_whatsapp`: a tela
//! informa só o equipamento e o tipo; o backend busca os dados atualizados, congela o orçamento
//! quando necessário, escolhe o texto e registra cada tentativa. O pedido é único por evento
//! (`envios_whatsapp_pedidos`), e uma tentativa em andamento por pedido impede envio duplicado
//! por clique repetido ou por duas instâncias do AutoOS no mesmo banco.
//!
//! Resultado `INCERTA` (tempo esgotado, erro 5xx, instância interrompida) nunca é repetido sem
//! confirmação explícita: a mensagem pode já ter saído.
//!
//! Contrato com a Cloud API (modelos aprovados na Meta, pt_BR, UTILITY; textos completos em
//! docs/MODELOS_WHATSAPP_META.md). A fila central envia só o componente `body` com os parâmetros
//! na ordem abaixo; os botões "Acompanhar no site" e "Fale com a gente" são URL fixa do modelo e não levam parâmetro.
//! Parâmetro vazio vira "-" no processador.
//!
//! | Evento (`tipo`)         | Modelo                           | Parâmetros                                        |
//! |-------------------------|----------------------------------|---------------------------------------------------|
//! | `os_aberta`             | `os_aberta_v3`                   | contato, equipamento, OS (`#123`)                 |
//! | `orcamento_informativo` | `orcamento_pronto_v3`               | contato, equipamento, total, prazo                |
//! | `orcamento_informativo` | `orcamento_portal_v2`            | contato, empresa, equip., total, prazo, usuário, senha (só com senha nova, envio local) |
//! | `orcamento_informativo` | `orcamento_portal_acompanhar_v2` | idem, contato com acesso Acompanhar               |
//! | `equipamento_pronto`    | `equipamento_pronto_v3`          | contato, equipamento, valor                       |
//!
//! `orcamento_informativo`, `orcamento_portal` e `equipamento_pronto` (modelos) continuam
//! aprovados na Meta só para pedidos antigos ainda na fila: o nome do modelo fica gravado no
//! payload da tentativa no momento do pedido. O canal humano é o botão "Fale com a gente" (página /suporte), nunca em
//! botão direto para wa.me (a Meta recusa); o botão "Fale com a gente" abre https://bmitag.com.br/suporte.
//!
//! `os_aberta` só sai pelo envio central com Cloud API: fora dessa configuração nenhum aviso
//! novo é enviado automaticamente.

use crate::commands::auth::{
    record_security_event, require_active_session_company_id, require_sensitive_access,
};
use crate::commands::orcamento_decisao::obter_ou_criar_versao;
use crate::commands::portal_cliente::{resolver_destinatario_orcamento, SenhaPortal, SENHA_MASCARADA};
use crate::commands::types::WhatsappConfigStored;
use crate::commands::whatsapp::{
    carregar_config_armazenada, despachar_evolution, normalizar_telefone_br, redact_long_hex_values,
    ErroProvedor,
};
use crate::db::get_pool;
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Row, Transaction};
use tracing::{info, instrument};

const PROVEDOR_EVOLUTION: &str = "EVOLUTION";
/// Provedor registrado na tentativa enquanto o processador central ainda não escolheu o transporte.
const PROVEDOR_CENTRAL: &str = "CENTRAL";
/// Uma tentativa `PREPARANDO` mais antiga que isto é de uma instância que parou; vira `INCERTA`.
const TENTATIVA_ABANDONADA_MINUTOS: i32 = 2;
const ERRO_MAX_CHARS: usize = 300;
const VALOR_EQUIPAMENTO_PARA_ENVIO: &str = "COALESCE(
    valor_final,
    valor_orcamento,
    (SELECT v.custo_total FROM verificacoes v
      WHERE v.equipamento_id = equipamentos.id
      ORDER BY v.id DESC LIMIT 1)
)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoEnvio {
    OrcamentoInformativo,
    EquipamentoPronto,
    /// Aviso de abertura da OS. Só pelo envio central com Cloud API.
    OsAberta,
}

impl TipoEnvio {
    fn parse(valor: &str) -> Result<Self, String> {
        match valor {
            "orcamento_informativo" => Ok(Self::OrcamentoInformativo),
            "equipamento_pronto" => Ok(Self::EquipamentoPronto),
            "os_aberta" => Ok(Self::OsAberta),
            _ => Err("Tipo de envio inválido.".to_string()),
        }
    }

    fn como_texto(self) -> &'static str {
        match self {
            Self::OrcamentoInformativo => "orcamento_informativo",
            Self::EquipamentoPronto => "equipamento_pronto",
            Self::OsAberta => "os_aberta",
        }
    }

    /// Tipo mostrado no histórico de comunicações.
    fn tipo_comunicacao(self) -> &'static str {
        match self {
            Self::OrcamentoInformativo => "ORCAMENTO",
            Self::EquipamentoPronto => "PRONTO",
            Self::OsAberta => "OS_ABERTA",
        }
    }
}

/// Etapas em que a OS ainda não passou da recepção: o aviso de OS aberta ("o próximo passo é a
/// análise técnica") ainda é verdadeiro. A mesma regra vale na validação da fila central
/// (`reservar_envios_whatsapp`, migration 0070).
const STATUS_AVISO_OS_ABERTA: [&str; 2] = ["RECEBIDO", "EM_VERIFICACAO"];

fn status_permite_aviso_os_aberta(status: &str) -> bool {
    STATUS_AVISO_OS_ABERTA.contains(&status)
}

/// Chave do evento de abertura: uma por OS, para sempre.
fn chave_evento_os_aberta(equipamento_id: i32) -> String {
    format!("o:{equipamento_id}")
}

/// O aviso de OS aberta só é enviado pelo processador central com a Cloud API.
fn envio_central_cloud(modo: Option<&str>, provedor: Option<&str>) -> bool {
    modo == Some("CENTRAL") && provedor == Some("CLOUD_API")
}

#[derive(Debug, Deserialize)]
pub struct SolicitarEnvioInput {
    pub equipamento_id: i32,
    pub tipo: String,
    /// Gesto explícito do operador: cria outra tentativa do mesmo pedido.
    #[serde(default)]
    pub reenvio_manual: bool,
    /// Confirma que uma tentativa de resultado incerto pode ser repetida.
    #[serde(default)]
    pub confirmar_incerto: bool,
    /// Senha nova do portal, em claro, só para o envio direto deste pedido. Nunca é gravada.
    #[serde(default)]
    pub(crate) senha_portal: Option<SenhaPortal>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResultadoEnvioWhatsapp {
    pub pedido_id: Option<i64>,
    pub tentativa_id: Option<i64>,
    /// `ENVIADA`, `FALHOU`, `INCERTA`, `EM_ANDAMENTO`, `JA_SOLICITADO` ou `REQUER_CONFIRMACAO`.
    pub estado: String,
    /// Estado da última tentativa quando o pedido já existia (`JA_SOLICITADO`).
    pub ultimo_estado: Option<String>,
    pub mensagem: Option<String>,
    /// A senha nova do portal não foi enviada (fila central): o técnico precisa do envio manual.
    #[serde(default)]
    pub senha_retida: bool,
}

// ─── Mensagens ──────────────────────────────────────────────────────────────

/// Mensagem pronta para o provedor. A Evolution usa `texto`; os campos `template`, `parametros`
/// e `url_botao` descrevem o mesmo conteúdo como modelo aprovado para a Cloud API.
#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub(crate) struct MensagemWhatsapp {
    pub template: &'static str,
    pub parametros: Vec<String>,
    /// Parte variável da URL do botão (o token), nunca registrada em log nem em histórico.
    pub url_botao: Option<String>,
    pub texto: String,
    /// Texto gravado no histórico de comunicações, sem token nem URL de decisão.
    pub historico: String,
}

fn formatar_brl(valor: f64) -> String {
    let centavos = (valor.abs() * 100.0).round() as u64;
    let inteiro = (centavos / 100).to_string();
    let mut agrupado = String::new();
    for (indice, digito) in inteiro.chars().enumerate() {
        if indice > 0 && (inteiro.len() - indice).is_multiple_of(3) {
            agrupado.push('.');
        }
        agrupado.push(digito);
    }
    format!("{}R$ {},{:02}", if valor < 0.0 { "-" } else { "" }, agrupado, centavos % 100)
}

/// `2026-10-30` → `30/10/2026`; outros formatos ficam como estão.
fn formatar_data_br(valor: &str) -> String {
    let bytes = valor.as_bytes();
    if valor.len() >= 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && valor[..10].chars().enumerate().all(|(i, c)| matches!(i, 4 | 7) || c.is_ascii_digit())
    {
        format!("{}/{}/{}", &valor[8..10], &valor[5..7], &valor[0..4])
    } else {
        valor.to_string()
    }
}

fn nome_do_equipamento(marca: &str, modelo: &str) -> String {
    format!("{} {}", marca.trim(), modelo.trim()).trim().to_string()
}

pub(crate) fn mensagem_pronto(
    nome: &str,
    marca: &str,
    modelo: &str,
    serial: &str,
    valor: Option<f64>,
) -> MensagemWhatsapp {
    let equipamento = nome_do_equipamento(marca, modelo);
    let valor_texto = valor.filter(|v| *v > 0.0).map(formatar_brl);
    let linha_valor = valor_texto
        .as_ref()
        .map(|v| format!("💰 Valor a pagar: {v}\n"))
        .unwrap_or_default();
    let texto = format!(
        "🎉 *Ótimas notícias, {nome}!*\n\nSeu equipamento está *PRONTO* para retirada! ✅\n\n*EQUIPAMENTO:*\n{equipamento}\nSN: {serial}\n\n{linha_valor}\nTraga documento com foto para retirada.\n\nAguardamos você! 😊"
    );
    MensagemWhatsapp {
        template: TEMPLATE_EQUIPAMENTO_PRONTO,
        parametros: vec![nome.to_string(), equipamento, valor_texto.unwrap_or_default()],
        url_botao: None,
        historico: texto.clone(),
        texto,
    }
}

/// Endereço do Portal do Cliente citado na mensagem do orçamento.
pub(crate) const PORTAL_URL: &str = "https://status.bmitag.com.br";

/// Modelos da Cloud API (docs/MODELOS_WHATSAPP_META.md).
pub(crate) const TEMPLATE_ORCAMENTO_PRONTO: &str = "orcamento_pronto_v3";
pub(crate) const TEMPLATE_EQUIPAMENTO_PRONTO: &str = "equipamento_pronto_v3";
pub(crate) const TEMPLATE_OS_ABERTA: &str = "os_aberta_v3";

/// Identificador da OS como a tela mostra (`OS #123`).
fn identificador_da_os(equipamento_id: i32) -> String {
    format!("#{equipamento_id}")
}

/// Aviso de OS aberta (modelo `os_aberta_v3` da Cloud API);
/// o envio automático deste aviso exige Cloud API (ver `enfileirar_aviso_os_aberta`).
pub(crate) fn mensagem_os_aberta(nome: &str, marca: &str, modelo: &str, equipamento_id: i32) -> MensagemWhatsapp {
    let equipamento = nome_do_equipamento(marca, modelo);
    let os = identificador_da_os(equipamento_id);
    let descricao = if equipamento.is_empty() { String::new() } else { format!(" {equipamento}") };
    let texto = format!(
        "Olá, {nome}! Recebemos o seu equipamento{descricao} e abrimos a ordem de serviço {os}.\n\nO próximo passo é a análise técnica. Enviaremos o orçamento por aqui assim que ele estiver pronto. Você pode acompanhar cada etapa em {PORTAL_URL}.\n\nAgradecemos a confiança."
    );
    MensagemWhatsapp {
        template: TEMPLATE_OS_ABERTA,
        parametros: vec![nome.to_string(), equipamento, os],
        url_botao: None,
        historico: texto.clone(),
        texto,
    }
}

/// Nível de acesso do contato no Portal do Cliente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NivelPortal {
    Decidir,
    Acompanhar,
}

/// Como o destinatário é orientado a responder ao orçamento.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AcessoMensagem {
    /// Sem acesso ao portal: responde "APROVADO" no WhatsApp.
    Nenhum,
    /// `senha`: `None` quando o contato já tem uma senha cadastrada.
    Portal { nivel: NivelPortal, usuario: String, senha: Option<String> },
}

const SENHA_JA_CADASTRADA: &str = "a que você já tem (esqueceu? fale com a nossa equipe)";

/// `empresa`: (nome, documento já formatado). O `historico` nunca leva a senha nova.
#[allow(clippy::too_many_arguments)]
pub(crate) fn mensagem_informativo(
    contato: &str,
    empresa: Option<(&str, &str)>,
    marca: &str,
    modelo: &str,
    serial: &str,
    snapshot: &serde_json::Value,
    valor_total: f64,
    prazo: Option<&str>,
    acesso: &AcessoMensagem,
) -> MensagemWhatsapp {
    let equipamento = nome_do_equipamento(marca, modelo);
    let servicos = snapshot.get("servicos").and_then(|v| v.as_array()).cloned().unwrap_or_default();

    let mut mao_de_obra = 0.0;
    let mut pecas_total = 0.0;
    let mut linhas_servicos = Vec::new();
    let mut linhas_pecas = Vec::new();
    for servico in &servicos {
        let valor = servico.get("valor").and_then(|v| v.as_f64()).unwrap_or(0.0);
        mao_de_obra += valor;
        let descricao = servico.get("descricao").and_then(|v| v.as_str()).unwrap_or("Serviço");
        linhas_servicos.push(format!("• {descricao}: {}", formatar_brl(valor)));
        for peca in servico.get("pecas").and_then(|v| v.as_array()).into_iter().flatten() {
            let quantidade = peca.get("quantidade").and_then(|v| v.as_i64()).unwrap_or(0);
            let unitario = peca.get("valor_unitario").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let nome_peca = peca.get("nome").and_then(|v| v.as_str()).unwrap_or("Peça");
            pecas_total += quantidade as f64 * unitario;
            linhas_pecas.push(format!("• {nome_peca} (x{quantidade}): {}", formatar_brl(quantidade as f64 * unitario)));
        }
    }
    // Orçamentos antigos sem serviços detalhados trazem só a lista de peças já totalizada.
    if servicos.is_empty() {
        for peca in snapshot.get("pecas").and_then(|v| v.as_array()).into_iter().flatten() {
            let quantidade = peca.get("quantidade").and_then(|v| v.as_i64()).unwrap_or(0);
            let total = peca.get("valorTotal").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let nome_peca = peca.get("nome").and_then(|v| v.as_str()).unwrap_or("Peça");
            linhas_pecas.push(format!("• {nome_peca} (x{quantidade}): {}", formatar_brl(total)));
        }
    }

    let bloco_servicos = if linhas_servicos.is_empty() {
        String::new()
    } else {
        format!("\n*SERVIÇOS:*\n{}", linhas_servicos.join("\n"))
    };
    let bloco_pecas = if linhas_pecas.is_empty() {
        String::new()
    } else {
        format!("\n*PEÇAS:*\n{}", linhas_pecas.join("\n"))
    };
    let bloco_subtotais = if servicos.is_empty() {
        String::new()
    } else {
        format!("Mão de Obra: {}\nPeças: {}\n━━━━━━━━━━━━━━━━━━━━\n", formatar_brl(mao_de_obra), formatar_brl(pecas_total))
    };
    let prazo_texto = prazo.filter(|p| !p.trim().is_empty()).map(formatar_data_br);
    let linha_prazo = prazo_texto
        .as_ref()
        .map(|p| format!("📅 Prazo para aprovação: {p}\n"))
        .unwrap_or_default();

    let linha_empresa = empresa
        .map(|(nome_empresa, documento)| {
            if documento.trim().is_empty() {
                format!("Empresa: {nome_empresa}\n")
            } else {
                format!("Empresa: {nome_empresa} — CNPJ/CPF {documento}\n")
            }
        })
        .unwrap_or_default();

    // `senha_exibida` é o que aparece no texto: a senha real no envio direto, a máscara no histórico.
    let montar_texto = |senha_exibida: Option<&str>| {
        let como_responder = match acesso {
            AcessoMensagem::Nenhum => "Para aprovar, responda *APROVADO*.".to_string(),
            AcessoMensagem::Portal { nivel, usuario, senha } => {
                let senha_linha = match (senha, senha_exibida) {
                    (Some(_), Some(exibida)) => exibida.to_string(),
                    _ => SENHA_JA_CADASTRADA.to_string(),
                };
                let credenciais = format!("Usuário: {usuario}\nSenha: {senha_linha}");
                match nivel {
                    NivelPortal::Decidir => {
                        let guarde = if senha.is_some() { " Guarde a senha e não a compartilhe." } else { "" };
                        format!(
                            "Para aceitar ou recusar, entre no *Portal das Impressoras*: {PORTAL_URL}\n{credenciais}\nQualquer dúvida, entre em contato conosco.{guarde}"
                        )
                    }
                    NivelPortal::Acompanhar => format!(
                        "Você pode acompanhar o orçamento no *Portal das Impressoras*: {PORTAL_URL}\n{credenciais}\nPara aprovar, responda *APROVADO*."
                    ),
                }
            }
        };
        format!(
            "🔧 *Olá, {contato}!*\n{linha_empresa}\nSeu equipamento foi verificado e elaboramos o orçamento:\n\n*EQUIPAMENTO:*\n{equipamento}\nSN: {serial}\n{bloco_servicos}{bloco_pecas}\n\n*ORÇAMENTO:*\n{bloco_subtotais}*TOTAL: {total}*\n\n{linha_prazo}\n{como_responder}\nPara dúvidas, estamos à disposição! 😊",
            total = formatar_brl(valor_total),
        )
    };
    let senha_nova = match acesso {
        AcessoMensagem::Portal { senha: Some(senha), .. } => Some(senha.as_str()),
        _ => None,
    };
    let texto = montar_texto(senha_nova);
    let historico = montar_texto(senha_nova.map(|_| SENHA_MASCARADA));

    // Cloud API: cada texto é um modelo aprovado pela Meta (contrato em docs/MODELOS_WHATSAPP_META.md).
    let total = formatar_brl(valor_total);
    let prazo_param = prazo_texto.unwrap_or_default();
    // Os modelos `_v2` (7 parâmetros) só existem para transmitir senha nova; sem ela valem os aprovados.
    let (template, parametros) = match acesso {
        AcessoMensagem::Portal { nivel, usuario, senha: Some(senha) } => (
            match nivel {
                NivelPortal::Decidir => "orcamento_portal_v2",
                NivelPortal::Acompanhar => "orcamento_portal_acompanhar_v2",
            },
            vec![
                contato.to_string(),
                empresa.map(|(nome_empresa, _)| nome_empresa.to_string()).unwrap_or_default(),
                equipamento,
                total,
                prazo_param,
                usuario.clone(),
                senha.clone(),
            ],
        ),
        // Sem senha nova, todo destinatário recebe o mesmo modelo: ver detalhes no site e
        // responder a mensagem (a equipe registra) ou, com acesso Decidir, decidir pelo portal.
        // `orcamento_portal` e `orcamento_informativo` seguem aprovados na Meta só para os
        // pedidos antigos que ainda estejam na fila com o nome gravado no payload.
        AcessoMensagem::Portal { senha: None, .. } | AcessoMensagem::Nenhum => (
            TEMPLATE_ORCAMENTO_PRONTO,
            vec![contato.to_string(), equipamento, total, prazo_param],
        ),
    };
    MensagemWhatsapp { template, parametros, url_botao: None, texto, historico }
}

/// Fila central: a senha nova não pode ser gravada, então o envio não é enfileirado.
fn central_retem_senha(central: bool, acesso: &AcessoMensagem) -> bool {
    central && matches!(acesso, AcessoMensagem::Portal { senha: Some(_), .. })
}

// ─── Apoio ──────────────────────────────────────────────────────────────────

/// Conteúdo que o processador central usa para enviar: parâmetros do modelo e o texto da Evolution.
fn montar_payload(mensagem: &MensagemWhatsapp, nome: &str, telefone: &str, tipo: TipoEnvio) -> serde_json::Value {
    serde_json::json!({
        "template": mensagem.template,
        "parametros": mensagem.parametros,
        "usaLink": mensagem.url_botao.is_some(),
        "texto": mensagem.texto,
        "historico": mensagem.historico,
        "destinatario": nome,
        "contato": telefone,
        "tipoComunicacao": tipo.tipo_comunicacao(),
    })
}

fn mascarar_telefone(telefone: &str) -> String {
    if telefone.len() <= 8 {
        return "****".to_string();
    }
    format!("{}****{}", &telefone[..4], &telefone[telefone.len() - 4..])
}

/// Limita o texto de erro e remove segredos (token da decisão, hex longo, URL de decisão).
fn sanear_erro(texto: &str, segredos: &[&str]) -> String {
    let mut limpo = texto.to_string();
    for segredo in segredos.iter().filter(|s| !s.is_empty()) {
        limpo = limpo.replace(segredo, "[REDACTED]");
    }
    let limpo = redact_long_hex_values(&limpo);
    limpo.chars().take(ERRO_MAX_CHARS).collect()
}

struct DadosEquipamento {
    cliente_id: Option<i32>,
    atualizado_em: Option<String>,
    status: String,
    marca: String,
    modelo: String,
    serial: String,
    nome_destinatario: String,
    telefone: Option<String>,
    valor_final_ou_orcamento: Option<f64>,
    prazo_aprovacao: Option<String>,
    status_alterado_micros: Option<i64>,
    /// Portal e respostas ligados para a empresa.
    portal_ativo: bool,
}

async fn carregar_equipamento(
    tx: &mut Transaction<'_, Postgres>,
    empresa_id: i32,
    equipamento_id: i32,
) -> Result<DadosEquipamento, String> {
    let map = super::operator_errors::mapear_erro_sql;
    let query = format!(
        "SELECT cliente_id, atualizado_em::TEXT AS atualizado_em, COALESCE(status, '') AS status, COALESCE(marca, '') AS marca, COALESCE(modelo, '') AS modelo,
                COALESCE(serial_number, '') AS serial,
                -- Nome e telefone vêm da mesma pessoa: sem telefone do responsável, a mensagem vai
                -- para o cliente e o cumprimenta, não ao responsável.
                CASE WHEN NULLIF(BTRIM(responsavel_telefone), '') IS NOT NULL
                     THEN COALESCE(NULLIF(BTRIM(responsavel_nome), ''), NULLIF(BTRIM(cliente_nome), ''), 'Cliente')
                     ELSE COALESCE(NULLIF(BTRIM(cliente_nome), ''), 'Cliente')
                END AS nome,
                COALESCE(NULLIF(BTRIM(responsavel_telefone), ''), NULLIF(BTRIM(cliente_telefone), '')) AS telefone,
                {VALOR_EQUIPAMENTO_PARA_ENVIO}::FLOAT8 AS valor,
                prazo_aprovacao,
                (EXTRACT(EPOCH FROM status_alterado_em) * 1000000)::BIGINT AS micros,
                public.autoos_portal_respostas_ligadas(equipamentos.empresa_id) AS portal_ativo
         FROM equipamentos
         WHERE id = $1 AND empresa_id = $2
         FOR UPDATE OF equipamentos"
    );
    let row = sqlx::query(sqlx::AssertSqlSafe(&*query))
        .bind(equipamento_id)
        .bind(empresa_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(map)?
        .ok_or_else(|| "Equipamento não encontrado na empresa do perfil ativo.".to_string())?;
    Ok(DadosEquipamento {
        cliente_id: row.try_get("cliente_id").map_err(map)?,
        atualizado_em: row.try_get("atualizado_em").map_err(map)?,
        status: row.try_get("status").map_err(map)?,
        marca: row.try_get("marca").map_err(map)?,
        modelo: row.try_get("modelo").map_err(map)?,
        serial: row.try_get("serial").map_err(map)?,
        nome_destinatario: row.try_get("nome").map_err(map)?,
        telefone: row.try_get("telefone").map_err(map)?,
        valor_final_ou_orcamento: row.try_get("valor").map_err(map)?,
        prazo_aprovacao: row.try_get("prazo_aprovacao").map_err(map)?,
        status_alterado_micros: row.try_get("micros").map_err(map)?,
        portal_ativo: row.try_get("portal_ativo").map_err(map)?,
    })
}

/// Tudo o que a fase de envio precisa depois que a reserva foi confirmada.
struct EnvioPreparado {
    pedido_id: i64,
    tentativa_id: i64,
    config: WhatsappConfigStored,
    telefone: String,
    nome_destinatario: String,
    mensagem: MensagemWhatsapp,
}

enum Reserva {
    Resposta(ResultadoEnvioWhatsapp),
    /// Recusado sem rastro: a transação é desfeita (nenhum pedido, versão ou tentativa fica gravado).
    Recusada(ResultadoEnvioWhatsapp),
    /// A tentativa já nasceu `FALHOU` (sem telefone, sem configuração): só falta o histórico.
    FalhaImediata {
        resposta: ResultadoEnvioWhatsapp,
        nome_destinatario: String,
        telefone_ou_vazio: String,
        erro: String,
    },
    Enviar(Box<EnvioPreparado>),
}

#[allow(clippy::too_many_arguments)]
async fn reservar(
    tx: &mut Transaction<'_, Postgres>,
    empresa_id: i32,
    profile_id: i32,
    tipo: TipoEnvio,
    input: &SolicitarEnvioInput,
) -> Result<Reserva, String> {
    let map = super::operator_errors::mapear_erro_sql;
    let equipamento = carregar_equipamento(tx, empresa_id, input.equipamento_id).await?;

    // Opt-in do cliente, mesma regra do aviso de OS aberta: só a recusa explícita
    // (clientes.receber_whatsapp = false) bloqueia; sem cliente vinculado vale o padrão (aceita).
    // Nada é gravado (pedido, versão ou tentativa). Vale também para o reenvio manual.
    if !matches!(tipo, TipoEnvio::OsAberta) && cliente_recusou_whatsapp(tx, empresa_id, equipamento.cliente_id).await? {
        return Ok(Reserva::Recusada(ResultadoEnvioWhatsapp {
            pedido_id: None,
            tentativa_id: None,
            estado: "FALHOU".to_string(),
            ultimo_estado: None,
            mensagem: Some("O cliente optou por não receber mensagens automáticas por WhatsApp.".to_string()),
            senha_retida: false,
        }));
    }

    // Identidade do evento.
    let (chave_evento, versao_id) = match tipo {
        TipoEnvio::OrcamentoInformativo => {
            if equipamento.status != "AGUARDANDO_APROVACAO" {
                return Err("O orçamento só pode ser enviado enquanto aguarda aprovação.".to_string());
            }
            let versao = obter_ou_criar_versao(tx, empresa_id, input.equipamento_id, profile_id).await?;
            (format!("v:{}", versao.id), Some(versao.id))
        }
        TipoEnvio::EquipamentoPronto => {
            if equipamento.status != "PRONTO" {
                return Err("O aviso de equipamento pronto só pode ser enviado quando ele está PRONTO.".to_string());
            }
            let micros = equipamento.status_alterado_micros.ok_or_else(|| {
                "Não há data confiável da mudança para PRONTO neste atendimento. Use o contato manual.".to_string()
            })?;
            (format!("s:{micros}"), None)
        }
        TipoEnvio::OsAberta => {
            if !status_permite_aviso_os_aberta(&equipamento.status) {
                return Err("O aviso de OS aberta só pode ser enviado antes da conclusão da análise técnica.".to_string());
            }
            // Fora do envio central com Cloud API este aviso não existe. Nada é gravado.
            let (modo, provedor) = modo_envio_da_empresa(tx, empresa_id).await?;
            if !envio_central_cloud(modo.as_deref(), provedor.as_deref()) {
                return Ok(Reserva::Recusada(ResultadoEnvioWhatsapp {
                    pedido_id: None,
                    tentativa_id: None,
                    estado: "FALHOU".to_string(),
                    ultimo_estado: None,
                    mensagem: Some("O aviso de OS aberta só é enviado pelo envio central (Cloud API).".to_string()),
                    senha_retida: false,
                }));
            }
            (chave_evento_os_aberta(input.equipamento_id), None)
        }
    };

    let pedido_id: i64 = match sqlx::query_scalar(
        "INSERT INTO envios_whatsapp_pedidos
            (empresa_id, equipamento_id, tipo, chave_evento, versao_id, criado_por_profile_id)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (empresa_id, equipamento_id, tipo, chave_evento) DO NOTHING
         RETURNING id",
    )
    .bind(empresa_id)
    .bind(input.equipamento_id)
    .bind(tipo.como_texto())
    .bind(&chave_evento)
    .bind(versao_id)
    .bind(profile_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(map)?
    {
        Some(id) => id,
        None => sqlx::query_scalar(
            "SELECT id FROM envios_whatsapp_pedidos
             WHERE empresa_id = $1 AND equipamento_id = $2 AND tipo = $3 AND chave_evento = $4",
        )
        .bind(empresa_id)
        .bind(input.equipamento_id)
        .bind(tipo.como_texto())
        .bind(&chave_evento)
        .fetch_one(&mut **tx)
        .await
        .map_err(map)?,
    };

    // Serializa instâncias concorrentes sobre o mesmo pedido.
    sqlx::query("SELECT id FROM envios_whatsapp_pedidos WHERE id = $1 FOR UPDATE")
        .bind(pedido_id)
        .execute(&mut **tx)
        .await
        .map_err(map)?;

    let ultima: Option<(i64, i32, String, bool)> = sqlx::query_as(
        "SELECT id, numero, estado,
                (COALESCE(reservado_em, criado_em) < NOW() - make_interval(mins => $2)) AS abandonada
         FROM envios_whatsapp_tentativas
         WHERE pedido_id = $1
         ORDER BY numero DESC
         LIMIT 1",
    )
    .bind(pedido_id)
    .bind(TENTATIVA_ABANDONADA_MINUTOS)
    .fetch_optional(&mut **tx)
    .await
    .map_err(map)?;

    let mut numero = 1;
    let mut origem = if input.reenvio_manual { "REENVIO_MANUAL" } else { "AUTOMATICO" };
    if let Some((ultima_id, ultimo_numero, mut ultimo_estado, abandonada)) = ultima {
        if ultimo_estado == "PENDENTE" {
            return Ok(Reserva::Resposta(ResultadoEnvioWhatsapp {
                pedido_id: Some(pedido_id),
                tentativa_id: Some(ultima_id),
                estado: "EM_ANDAMENTO".to_string(),
                ultimo_estado: Some(ultimo_estado),
                mensagem: Some("Esta mensagem já está na fila de envio.".to_string()),
                senha_retida: false,
            }));
        }
        if ultimo_estado == "PREPARANDO" {
            if !abandonada {
                return Ok(Reserva::Resposta(ResultadoEnvioWhatsapp {
                    pedido_id: Some(pedido_id),
                    tentativa_id: Some(ultima_id),
                    estado: "EM_ANDAMENTO".to_string(),
                    ultimo_estado: Some(ultimo_estado),
                    mensagem: Some("Já existe um envio em andamento para este evento.".to_string()),
                    senha_retida: false,
                }));
            }
            // A instância que reservou parou antes de registrar o resultado: pode ter enviado.
            sqlx::query(
                "UPDATE envios_whatsapp_tentativas
                 SET estado = 'INCERTA', finalizado_em = NOW(),
                     erro_resumo = 'O AutoOS foi interrompido durante o envio. A mensagem pode ter sido enviada.'
                 WHERE id = $1 AND estado = 'PREPARANDO'",
            )
            .bind(ultima_id)
            .execute(&mut **tx)
            .await
            .map_err(map)?;
            ultimo_estado = "INCERTA".to_string();
        }
        if !input.reenvio_manual {
            return Ok(Reserva::Resposta(ResultadoEnvioWhatsapp {
                pedido_id: Some(pedido_id),
                tentativa_id: Some(ultima_id),
                estado: "JA_SOLICITADO".to_string(),
                ultimo_estado: Some(ultimo_estado),
                mensagem: Some("Este evento já foi solicitado e não será enviado de novo automaticamente.".to_string()),
                senha_retida: false,
            }));
        }
        if ultimo_estado == "INCERTA" && !input.confirmar_incerto {
            return Ok(Reserva::Resposta(ResultadoEnvioWhatsapp {
                pedido_id: Some(pedido_id),
                tentativa_id: Some(ultima_id),
                estado: "REQUER_CONFIRMACAO".to_string(),
                ultimo_estado: Some(ultimo_estado),
                mensagem: Some("O resultado do envio anterior é incerto: a mensagem pode já ter chegado ao cliente. Confirme para enviar de novo.".to_string()),
                senha_retida: false,
            }));
        }
        numero = ultimo_numero + 1;
        origem = "REENVIO_MANUAL";
    }

    // O orçamento vai ao contato resolvido pelo portal; o aviso de pronto mantém a regra anterior.
    let destinatario = if matches!(tipo, TipoEnvio::OrcamentoInformativo) {
        Some(resolver_destinatario_orcamento(&mut **tx, empresa_id, input.equipamento_id).await?)
    } else {
        None
    };
    let (nome, telefone_bruto) = match &destinatario {
        Some(d) => (d.nome.clone(), d.telefone.clone()),
        None => (equipamento.nome_destinatario.clone(), equipamento.telefone.clone()),
    };

    // Destino e configuração antes de gerar qualquer link.
    let telefone = match telefone_bruto.as_deref().map(normalizar_telefone_br) {
        Some(Ok(telefone)) => telefone,
        Some(Err(_)) | None => {
            return registrar_falha_imediata(
                tx, empresa_id, profile_id, pedido_id, numero, origem, nome, String::new(),
                "Cliente sem telefone válido cadastrado para este atendimento.",
            )
            .await;
        }
    };
    // Modo da empresa: sem linha de configuração o envio segue local (computador que clicou).
    let central = modo_envio_da_empresa(tx, empresa_id).await?.0.as_deref() == Some("CENTRAL");

    // No modo central a configuração e o token ficam no processador, não neste computador.
    let config = if central {
        None
    } else {
        Some(match carregar_config_armazenada()? {
            Some(config) if config.provider.trim().eq_ignore_ascii_case(PROVEDOR_EVOLUTION) => config,
            Some(_) => {
                return registrar_falha_imediata(
                    tx, empresa_id, profile_id, pedido_id, numero, origem, nome, telefone,
                    "Provider de WhatsApp não suportado.",
                )
                .await;
            }
            None => {
                return registrar_falha_imediata(
                    tx, empresa_id, profile_id, pedido_id, numero, origem, nome, telefone,
                    "Configure o WhatsApp primeiro",
                )
                .await;
            }
        })
    };

    // Texto a partir dos dados atuais e, no orçamento, da versão congelada.
    let mensagem = match tipo {
        TipoEnvio::OsAberta => {
            mensagem_os_aberta(&nome, &equipamento.marca, &equipamento.modelo, input.equipamento_id)
        }
        TipoEnvio::EquipamentoPronto => mensagem_pronto(
            &nome,
            &equipamento.marca,
            &equipamento.modelo,
            &equipamento.serial,
            equipamento.valor_final_ou_orcamento,
        ),
        TipoEnvio::OrcamentoInformativo => {
            let (snapshot_texto, valor): (String, f64) = sqlx::query_as(
                "SELECT snapshot::TEXT, valor_total::FLOAT8 FROM orcamento_versoes WHERE id = $1",
            )
            .bind(versao_id)
            .fetch_one(&mut **tx)
            .await
            .map_err(map)?;
            let snapshot: serde_json::Value =
                serde_json::from_str(&snapshot_texto).map_err(|_| "Versão do orçamento inválida.".to_string())?;
            let d = destinatario.as_ref().ok_or_else(|| "Destinatário do orçamento não resolvido.".to_string())?;
            let nivel = match d.portal_acesso.as_deref() {
                Some("DECIDIR") => Some(NivelPortal::Decidir),
                Some("ACOMPANHAR") => Some(NivelPortal::Acompanhar),
                _ => None,
            };
            let acesso = match (&input.senha_portal, nivel) {
                (Some(senha), Some(nivel)) if d.contato_id.is_some() && equipamento.portal_ativo => {
                    AcessoMensagem::Portal {
                        nivel,
                        usuario: d.cliente_documento.clone(),
                        senha: Some(senha.expor().to_string()),
                    }
                }
                (_, Some(nivel)) if equipamento.portal_ativo && d.tem_senha => AcessoMensagem::Portal {
                    nivel,
                    usuario: d.cliente_documento.clone(),
                    senha: None,
                },
                _ => AcessoMensagem::Nenhum,
            };
            // Fila central: a senha em claro não pode ser gravada; o técnico faz o envio manual.
            if central_retem_senha(central, &acesso) {
                return Ok(Reserva::Recusada(ResultadoEnvioWhatsapp {
                    pedido_id: None,
                    tentativa_id: None,
                    estado: "FALHOU".to_string(),
                    ultimo_estado: None,
                    mensagem: Some("O envio central não leva a senha do portal. Use o envio manual.".to_string()),
                    senha_retida: true,
                }));
            }
            mensagem_informativo(
                &nome,
                Some((&d.cliente_nome, &d.cliente_documento)),
                &equipamento.marca,
                &equipamento.modelo,
                &equipamento.serial,
                &snapshot,
                valor,
                equipamento.prazo_aprovacao.as_deref(),
                &acesso,
            )
        }
    };

    // O conteúdo só é gravado na fila central; no envio local o texto não vai para o banco.
    let payload = central.then(|| montar_payload(&mensagem, &nome, &telefone, tipo).to_string());
    let tentativa_id: i64 = match sqlx::query_scalar(
        "INSERT INTO envios_whatsapp_tentativas
            (pedido_id, empresa_id, numero, origem, estado, provedor, destino_final,
             link_decisao_id, criado_por_profile_id, reservado_em, mensagem_payload)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9,
                 CASE WHEN $5 = 'PREPARANDO' THEN NOW() END, $10::TEXT::JSONB)
         RETURNING id",
    )
    .bind(pedido_id)
    .bind(empresa_id)
    .bind(numero)
    .bind(origem)
    .bind(if central { "PENDENTE" } else { "PREPARANDO" })
    .bind(if central { PROVEDOR_CENTRAL } else { PROVEDOR_EVOLUTION })
    .bind(mascarar_telefone(&telefone))
    .bind(None::<i64>)
    .bind(profile_id)
    .bind(payload)
    .fetch_one(&mut **tx)
    .await
    {
        Ok(id) => id,
        Err(sqlx::Error::Database(erro)) if erro.is_unique_violation() => {
            return Ok(Reserva::Resposta(ResultadoEnvioWhatsapp {
                pedido_id: Some(pedido_id),
                tentativa_id: None,
                estado: "EM_ANDAMENTO".to_string(),
                ultimo_estado: Some("PREPARANDO".to_string()),
                mensagem: Some("Já existe um envio em andamento para este evento.".to_string()),
                senha_retida: false,
            }));
        }
        Err(erro) => return Err(map(erro)),
    };

    let Some(config) = config else {
        // Modo central: a tentativa fica na fila e o processador faz o resto.
        return Ok(Reserva::Resposta(ResultadoEnvioWhatsapp {
            pedido_id: Some(pedido_id),
            tentativa_id: Some(tentativa_id),
            estado: "ENFILEIRADA".to_string(),
            ultimo_estado: None,
            mensagem: Some("Mensagem na fila; será enviada em instantes.".to_string()),
            senha_retida: false,
        }));
    };

    Ok(Reserva::Enviar(Box::new(EnvioPreparado {
        pedido_id,
        tentativa_id,
        config,
        telefone,
        nome_destinatario: nome,
        mensagem,
    })))
}

/// (modo, provedor) da empresa em `envio_whatsapp_config_empresa`; `(None, None)` sem configuração.
async fn modo_envio_da_empresa(
    tx: &mut Transaction<'_, Postgres>,
    empresa_id: i32,
) -> Result<(Option<String>, Option<String>), String> {
    let linha: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT modo, provedor FROM envio_whatsapp_config_empresa WHERE empresa_id = $1",
    )
    .bind(empresa_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    Ok(linha.map_or((None, None), |(modo, provedor)| (Some(modo), provedor)))
}

#[allow(clippy::too_many_arguments)]
async fn registrar_falha_imediata(
    tx: &mut Transaction<'_, Postgres>,
    empresa_id: i32,
    profile_id: i32,
    pedido_id: i64,
    numero: i32,
    origem: &str,
    nome_destinatario: String,
    telefone: String,
    erro: &str,
) -> Result<Reserva, String> {
    let tentativa_id: i64 = sqlx::query_scalar(
        "INSERT INTO envios_whatsapp_tentativas
            (pedido_id, empresa_id, numero, origem, estado, provedor, destino_final,
             erro_resumo, finalizado_em, criado_por_profile_id)
         VALUES ($1, $2, $3, $4, 'FALHOU', $5, $6, $7, NOW(), $8)
         RETURNING id",
    )
    .bind(pedido_id)
    .bind(empresa_id)
    .bind(numero)
    .bind(origem)
    .bind(PROVEDOR_EVOLUTION)
    .bind(if telefone.is_empty() { None } else { Some(mascarar_telefone(&telefone)) })
    .bind(erro)
    .bind(profile_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    Ok(Reserva::FalhaImediata {
        resposta: ResultadoEnvioWhatsapp {
            pedido_id: Some(pedido_id),
            senha_retida: false,
            tentativa_id: Some(tentativa_id),
            estado: "FALHOU".to_string(),
            ultimo_estado: None,
            mensagem: Some(erro.to_string()),
        },
        nome_destinatario,
        telefone_ou_vazio: telefone,
        erro: erro.to_string(),
    })
}

#[allow(clippy::too_many_arguments)]
async fn registrar_historico(
    pool: &sqlx::PgPool,
    empresa_id: i32,
    equipamento_id: i32,
    tipo: TipoEnvio,
    destinatario: &str,
    contato: &str,
    mensagem: &str,
    enviado: bool,
    erro: Option<&str>,
) {
    // O histórico visível é complementar: falhar aqui não pode esconder o resultado do envio,
    // que já está nas tabelas da fila.
    let resultado = sqlx::query(
        "INSERT INTO comunicacoes
            (empresa_id, equipamento_id, tipo, canal, destinatario, contato, mensagem,
             enviado, data_envio, erro)
         VALUES ($1, $2, $3, 'WHATSAPP', $4, $5, $6, $7, CASE WHEN $7 THEN NOW() END, $8)",
    )
    .bind(empresa_id)
    .bind(equipamento_id)
    .bind(tipo.tipo_comunicacao())
    .bind(if destinatario.trim().is_empty() { "Cliente" } else { destinatario })
    .bind(if contato.is_empty() { "-" } else { contato })
    .bind(mensagem)
    .bind(enviado)
    .bind(erro)
    .execute(pool)
    .await;
    if let Err(erro) = resultado {
        tracing::warn!("Falha ao gravar o histórico do envio de WhatsApp: {}", erro);
    }
}

/// Único ponto de entrada para enviar WhatsApp ao cliente.
#[tauri::command]
#[instrument(skip_all, fields(equipamento_id = input.equipamento_id, tipo = %input.tipo, manual = input.reenvio_manual))]
pub async fn solicitar_envio_whatsapp(input: SolicitarEnvioInput) -> Result<ResultadoEnvioWhatsapp, String> {
    let tipo = TipoEnvio::parse(&input.tipo)?;
    let actor = require_sensitive_access()?;
    let pool = get_pool().await.map_err(|error| error.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;

    let mut tx = pool.begin().await.map_err(super::operator_errors::mapear_erro_sql)?;
    let reserva = reservar(&mut tx, empresa_id, actor.id, tipo, &input).await;
    let reserva = match reserva {
        Ok(Reserva::Recusada(resposta)) => {
            let _ = tx.rollback().await;
            return Ok(resposta);
        }
        Ok(reserva) => {
            tx.commit().await.map_err(super::operator_errors::mapear_erro_sql)?;
            reserva
        }
        Err(erro) => {
            // Erros de validação não deixam pedido, versão nem link pela metade.
            let _ = tx.rollback().await;
            return Err(erro);
        }
    };

    let preparado = match reserva {
        Reserva::Resposta(resposta) => return Ok(resposta),
        Reserva::Recusada(resposta) => return Ok(resposta),
        Reserva::FalhaImediata { resposta, nome_destinatario, telefone_ou_vazio, erro } => {
            registrar_historico(
                &pool, empresa_id, input.equipamento_id, tipo, &nome_destinatario,
                &telefone_ou_vazio, "Envio de WhatsApp não realizado.", false, Some(&erro),
            )
            .await;
            auditar(&actor, tipo, &resposta, input.equipamento_id).await;
            return Ok(resposta);
        }
        Reserva::Enviar(preparado) => *preparado,
    };

    // A chamada ao provedor acontece fora de qualquer transação.
    let segredos: [&str; 1] = [input.senha_portal.as_ref().map(SenhaPortal::expor).unwrap_or_default()];
    let resultado = despachar_evolution(&preparado.config, &preparado.telefone, &preparado.mensagem.texto).await;
    let (estado, mensagem_externa, erro) = match resultado {
        Ok(id_externo) => ("ENVIADA", id_externo, None),
        Err(ErroProvedor::Falhou(texto)) => ("FALHOU", None, Some(sanear_erro(&texto, &segredos))),
        Err(ErroProvedor::Incerto(texto)) => ("INCERTA", None, Some(sanear_erro(&texto, &segredos))),
    };

    sqlx::query(
        "UPDATE envios_whatsapp_tentativas
         SET estado = $2, finalizado_em = NOW(), mensagem_externa_id = $3, erro_resumo = $4
         WHERE id = $1 AND estado = 'PREPARANDO'",
    )
    .bind(preparado.tentativa_id)
    .bind(estado)
    .bind(&mensagem_externa)
    .bind(&erro)
    .execute(&pool)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;

    registrar_historico(
        &pool,
        empresa_id,
        input.equipamento_id,
        tipo,
        &preparado.nome_destinatario,
        &preparado.telefone,
        &preparado.mensagem.historico,
        estado == "ENVIADA",
        erro.as_deref(),
    )
    .await;

    let resposta = ResultadoEnvioWhatsapp {
        pedido_id: Some(preparado.pedido_id),
        tentativa_id: Some(preparado.tentativa_id),
        estado: estado.to_string(),
        ultimo_estado: None,
        mensagem: erro,
        senha_retida: false,
    };
    auditar(&actor, tipo, &resposta, input.equipamento_id).await;
    info!("Envio de WhatsApp {} concluído: {}", tipo.como_texto(), estado);
    Ok(resposta)
}

/// Aviso automático de OS aberta, chamado por `criar_equipamento` depois que a OS já foi gravada.
///
/// Best effort: nunca devolve erro, nunca desfaz a OS e não mostra nada na tela. Só enfileira no
/// envio central com Cloud API, com a OS ainda na recepção, o cliente aceitando WhatsApp
/// (`clientes.receber_whatsapp`) e um telefone válido; nos outros casos não grava nada. No modo
/// fora do central com Cloud API nada é enviado. A chave `o:<id>` garante no máximo um pedido por OS.
pub(crate) async fn enfileirar_aviso_os_aberta(pool: &sqlx::PgPool, empresa_id: i32, equipamento_id: i32) {
    match tentar_aviso_os_aberta(pool, empresa_id, equipamento_id).await {
        Ok(Some(estado)) => info!("Aviso de OS aberta do equipamento {}: {}", equipamento_id, estado),
        Ok(None) => {}
        Err(erro) => tracing::warn!("Aviso de OS aberta não enfileirado (equipamento {}): {}", equipamento_id, erro),
    }
}

async fn tentar_aviso_os_aberta(
    pool: &sqlx::PgPool,
    empresa_id: i32,
    equipamento_id: i32,
) -> Result<Option<String>, String> {
    let actor = crate::commands::auth::require_sensitive_access_without_touch()?;
    let map = super::operator_errors::mapear_erro_sql;
    // Mesmas regras de telefone que `carregar_equipamento` usa na reserva.
    // (status, telefone, receber_whatsapp, modo, provedor)
    type Previa = (String, Option<String>, Option<bool>, Option<String>, Option<String>);
    let previa: Option<Previa> = sqlx::query_as(
        "SELECT COALESCE(e.status, ''),
                COALESCE(NULLIF(BTRIM(e.responsavel_telefone), ''), NULLIF(BTRIM(e.cliente_telefone), '')),
                c.receber_whatsapp, cfg.modo, cfg.provedor
         FROM equipamentos e
         LEFT JOIN clientes c ON c.id = e.cliente_id AND c.empresa_id = e.empresa_id
         LEFT JOIN envio_whatsapp_config_empresa cfg ON cfg.empresa_id = e.empresa_id
         WHERE e.id = $1 AND e.empresa_id = $2",
    )
    .bind(equipamento_id)
    .bind(empresa_id)
    .fetch_optional(pool)
    .await
    .map_err(map)?;
    let Some((status, telefone, receber_whatsapp, modo, provedor)) = previa else {
        return Ok(None);
    };
    if !aviso_os_aberta_aplicavel(&status, telefone.as_deref(), receber_whatsapp, modo.as_deref(), provedor.as_deref()) {
        return Ok(None);
    }

    let input = SolicitarEnvioInput {
        equipamento_id,
        tipo: TipoEnvio::OsAberta.como_texto().to_string(),
        reenvio_manual: false,
        confirmar_incerto: false,
        senha_portal: None,
    };
    let mut tx = pool.begin().await.map_err(map)?;
    match reservar(&mut tx, empresa_id, actor.id, TipoEnvio::OsAberta, &input).await {
        Ok(Reserva::Resposta(resposta)) => {
            tx.commit().await.map_err(map)?;
            Ok(Some(resposta.estado))
        }
        // Recusa, falha imediata ou envio local: nada fica gravado e nada aparece na tela.
        Ok(_) => {
            let _ = tx.rollback().await;
            Ok(None)
        }
        Err(erro) => {
            let _ = tx.rollback().await;
            Err(erro)
        }
    }
}

/// `true` só quando o cliente da OS recusou WhatsApp explicitamente.
async fn cliente_recusou_whatsapp(
    tx: &mut Transaction<'_, Postgres>,
    empresa_id: i32,
    cliente_id: Option<i32>,
) -> Result<bool, String> {
    let Some(cliente_id) = cliente_id else { return Ok(false) };
    let receber: Option<Option<bool>> = sqlx::query_scalar(
        "SELECT receber_whatsapp FROM clientes WHERE id = $1 AND empresa_id = $2",
    )
    .bind(cliente_id)
    .bind(empresa_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    Ok(receber == Some(Some(false)))
}

/// Pré-condições do aviso automático de OS aberta (sem gravar nada quando falham).
fn aviso_os_aberta_aplicavel(
    status: &str,
    telefone: Option<&str>,
    receber_whatsapp: Option<bool>,
    modo: Option<&str>,
    provedor: Option<&str>,
) -> bool {
    envio_central_cloud(modo, provedor)
        && status_permite_aviso_os_aberta(status)
        // Sem cliente vinculado vale o padrão da coluna (aceita); só a recusa explícita bloqueia.
        && receber_whatsapp != Some(false)
        && telefone.is_some_and(|t| normalizar_telefone_br(t).is_ok())
}

#[derive(Debug, Deserialize)]
pub struct SolicitarAvisoProntoGrupo {
    pub equipamentos: Vec<VersaoAvisoPronto>,
    pub cliente_id: i32,
    pub telefone: String,
    /// "Tentar novamente" depois de uma falha definitiva do lote inteiro.
    #[serde(default)]
    pub retentar: bool,
}

#[derive(Debug, Deserialize)]
pub struct VersaoAvisoPronto {
    pub id: i32,
    pub atualizado_em: Option<String>,
}

fn linha_aviso_pronto(id: i32, equipamento: &DadosEquipamento) -> String {
    let nome = nome_do_equipamento(&equipamento.marca, &equipamento.modelo);
    let serie = equipamento.serial.trim();
    let valor = equipamento.valor_final_ou_orcamento.filter(|v| *v > 0.0);
    let serie = if serie.is_empty() { String::new() } else { format!(" · SN {serie}") };
    let valor = valor.map(|v| format!(" · {}", formatar_brl(v))).unwrap_or_default();
    format!("• {nome}{serie} (OS #{id}){valor}")
}

fn ids_aviso_pronto(mut ids: Vec<i32>) -> Result<Vec<i32>, String> {
    if ids.is_empty() || ids.len() > 30 || ids.iter().any(|id| *id <= 0) {
        return Err("Selecione de 1 a 30 OS válidas por aviso.".to_string());
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

/// Decide a retentativa de um lote a partir da última tentativa de cada OS (`None` = OS sem pedido).
/// Retentar só vale quando TODAS as OS têm a última tentativa FALHOU; todas novas é um envio normal.
/// ENVIADA, INCERTA, PREPARANDO, PENDENTE ou um conjunto misto nunca são reenviados por aqui.
/// Devolve `true` quando o lote deve ser reservado como reenvio manual.
fn decidir_retentativa(retentar: bool, ultimas: &[Option<String>]) -> Result<bool, String> {
    if !retentar || ultimas.iter().all(|u| u.is_none()) {
        return Ok(false);
    }
    if ultimas.iter().all(|u| u.as_deref() == Some("FALHOU")) {
        return Ok(true);
    }
    Err("Só dá para tentar de novo quando todas as OS do aviso falharam. Reabra os avisos e confira o WhatsApp.".to_string())
}

async fn ultima_tentativa_do_evento(
    tx: &mut Transaction<'_, Postgres>,
    empresa_id: i32,
    equipamento_id: i32,
    tipo: TipoEnvio,
    chave_evento: &str,
) -> Result<Option<String>, String> {
    // Trava o pedido (se existir) na mesma ordem e com o mesmo lock que `reservar` usa.
    let linha: Option<Option<String>> = sqlx::query_scalar(
        "SELECT t.estado FROM envios_whatsapp_pedidos p
         LEFT JOIN envios_whatsapp_tentativas t ON t.pedido_id = p.id
         WHERE p.empresa_id = $1 AND p.equipamento_id = $2 AND p.tipo = $3 AND p.chave_evento = $4
         ORDER BY t.numero DESC NULLS LAST
         LIMIT 1
         FOR UPDATE OF p",
    )
    .bind(empresa_id)
    .bind(equipamento_id)
    .bind(tipo.como_texto())
    .bind(chave_evento)
    .fetch_optional(&mut **tx)
    .await
    .map_err(super::operator_errors::mapear_erro_sql)?;
    Ok(linha.flatten())
}

/// Um aviso local via Evolution, com uma reserva auditável por OS no mesmo envio.
#[tauri::command]
#[instrument(skip_all)]
pub async fn solicitar_aviso_pronto_grupo(
    input: SolicitarAvisoProntoGrupo,
) -> Result<ResultadoEnvioWhatsapp, String> {
    let actor = require_sensitive_access()?;
    let ids = ids_aviso_pronto(input.equipamentos.iter().map(|eq| eq.id).collect())?;
    let telefone = normalizar_telefone_br(&input.telefone)?;
    let pool = get_pool().await.map_err(|error| error.to_string())?;
    let empresa_id = require_active_session_company_id(&pool).await?;
    let map = super::operator_errors::mapear_erro_sql;
    let mut tx = pool.begin().await.map_err(map)?;
    let tipo = TipoEnvio::EquipamentoPronto;

    // Retentativa: com as OS travadas em ordem crescente, todas precisam ter falhado de vez.
    let mut reenvio = false;
    if input.retentar {
        let mut ultimas = Vec::with_capacity(ids.len());
        for id in &ids {
            let equipamento = carregar_equipamento(&mut tx, empresa_id, *id).await?;
            let chave = equipamento.status_alterado_micros.map(|micros| format!("s:{micros}"));
            ultimas.push(match chave {
                Some(chave) => ultima_tentativa_do_evento(&mut tx, empresa_id, *id, tipo, &chave).await?,
                None => None,
            });
        }
        reenvio = decidir_retentativa(true, &ultimas)?;
    }

    // Ordem estável de locks: lotes concorrentes podem compartilhar algumas OS.
    let mut linhas = Vec::with_capacity(ids.len());
    let mut reservas = Vec::with_capacity(ids.len());
    for id in ids {
        let equipamento = carregar_equipamento(&mut tx, empresa_id, id).await?;
        let telefone_atual = equipamento.telefone.as_deref().and_then(|t| normalizar_telefone_br(t).ok());
        let revisao_confere = input.equipamentos.iter()
            .any(|eq| eq.id == id && eq.atualizado_em == equipamento.atualizado_em);
        if equipamento.cliente_id != Some(input.cliente_id)
            || telefone_atual.as_deref() != Some(telefone.as_str())
            || !revisao_confere
        {
            return Err("O atendimento mudou. Reabra os avisos para conferir os dados atualizados.".to_string());
        }
        let pedido = SolicitarEnvioInput {
            equipamento_id: id,
            tipo: tipo.como_texto().to_owned(),
            reenvio_manual: reenvio,
            confirmar_incerto: false,
            senha_portal: None,
        };
        let pronto = match reservar(&mut tx, empresa_id, actor.id, tipo, &pedido).await? {
            Reserva::Enviar(pronto) => pronto,
            Reserva::Resposta(resposta) | Reserva::Recusada(resposta) | Reserva::FalhaImediata { resposta, .. } => {
                let mensagem = if resposta.estado == "ENFILEIRADA" {
                    "O provedor central precisa de um modelo de aviso em grupo. Use Abrir no WhatsApp.".to_string()
                } else {
                    resposta.mensagem.unwrap_or_else(|| "Uma das OS não pode ser avisada por este lote.".to_string())
                };
                return Ok(ResultadoEnvioWhatsapp {
                    pedido_id: None, tentativa_id: None, estado: "FALHOU".to_owned(),
                    ultimo_estado: resposta.ultimo_estado,
                    mensagem: Some(format!("OS #{id}: {mensagem}")), senha_retida: false,
                });
            }
        };
        linhas.push(linha_aviso_pronto(id, &equipamento));
        reservas.push((id, pronto));
    }

    let primeiro = &reservas[0].1;
    let nome = &primeiro.nome_destinatario;
    let abertura = if linhas.len() == 1 {
        "Seu equipamento está *PRONTO* para retirada:".to_string()
    } else {
        format!("Seus {} equipamentos estão *PRONTOS* para retirada:", linhas.len())
    };
    let texto = format!("Olá, {nome}!\n\n{abertura}\n{}\n\nTraga documento com foto para retirada.", linhas.join("\n"));
    tx.commit().await.map_err(map)?;
    let (estado, id_externo, erro) = match despachar_evolution(&primeiro.config, &telefone, &texto).await {
        Ok(id) => ("ENVIADA", id, None),
        Err(ErroProvedor::Falhou(erro)) => ("FALHOU", None, Some(sanear_erro(&erro, &[]))),
        Err(ErroProvedor::Incerto(erro)) => ("INCERTA", None, Some(sanear_erro(&erro, &[]))),
    };
    let tentativas: Vec<i64> = reservas.iter().map(|(_, preparo)| preparo.tentativa_id).collect();
    let atualizado = sqlx::query(
        "UPDATE envios_whatsapp_tentativas
         SET estado = $2, finalizado_em = NOW(), mensagem_externa_id = $3, erro_resumo = $4
         WHERE id = ANY($1) AND empresa_id = $5 AND estado = 'PREPARANDO'",
    )
    .bind(&tentativas)
    .bind(estado)
    .bind(&id_externo)
    .bind(&erro)
    .bind(empresa_id)
    .execute(&pool)
    .await;
    if !matches!(atualizado, Ok(ref contagem) if contagem.rows_affected() == tentativas.len() as u64) {
        return Err("Não foi possível confirmar o envio do lote. Confira o WhatsApp antes de reenviar.".to_string());
    }
    for (id, preparo) in &reservas {
        registrar_historico(
            &pool, empresa_id, *id, tipo, nome, &telefone, &texto, estado == "ENVIADA", erro.as_deref(),
        ).await;
        auditar(&actor, tipo, &ResultadoEnvioWhatsapp {
            pedido_id: Some(preparo.pedido_id), tentativa_id: Some(preparo.tentativa_id),
            estado: estado.to_owned(), ultimo_estado: None, mensagem: None, senha_retida: false,
        }, *id).await;
    }
    Ok(ResultadoEnvioWhatsapp {
        pedido_id: None, tentativa_id: None, estado: estado.to_owned(),
        ultimo_estado: None, mensagem: erro, senha_retida: false,
    })
}

async fn auditar(
    actor: &crate::commands::auth::SecurityProfileSummary,
    tipo: TipoEnvio,
    resposta: &ResultadoEnvioWhatsapp,
    equipamento_id: i32,
) {
    record_security_event(
        if resposta.estado == "ENVIADA" { "WHATSAPP_SENT" } else { "WHATSAPP_SEND_FAILED" },
        Some(actor),
        format!(
            "equipamento_id={}; tipo={}; pedido_id={}; tentativa_id={}; estado={}",
            equipamento_id,
            tipo.como_texto(),
            resposta.pedido_id.unwrap_or(0),
            resposta.tentativa_id.unwrap_or(0),
            resposta.estado,
        ),
        resposta.estado == "ENVIADA",
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valor_do_aviso_usa_a_verificacao_mais_recente_como_fallback() {
        assert!(VALOR_EQUIPAMENTO_PARA_ENVIO.contains("valor_final,"));
        assert!(VALOR_EQUIPAMENTO_PARA_ENVIO.contains("valor_orcamento,"));
        assert!(VALOR_EQUIPAMENTO_PARA_ENVIO.contains("FROM verificacoes v"));
        assert!(VALOR_EQUIPAMENTO_PARA_ENVIO.contains("ORDER BY v.id DESC LIMIT 1"));
        assert!(VALOR_EQUIPAMENTO_PARA_ENVIO.contains("v.equipamento_id = equipamentos.id"));
    }

    #[test]
    fn retentativa_so_quando_todas_falharam() {
        let f = || Some("FALHOU".to_string());
        let e = || Some("ENVIADA".to_string());
        assert_eq!(decidir_retentativa(true, &[f(), f()]), Ok(true));
        assert_eq!(decidir_retentativa(false, &[f(), f()]), Ok(false));
        assert_eq!(decidir_retentativa(true, &[None, None]), Ok(false));
        for ruim in [vec![f(), e()], vec![f(), None], vec![f(), Some("INCERTA".into())], vec![f(), Some("PREPARANDO".into())], vec![f(), Some("PENDENTE".into())]] {
            assert!(decidir_retentativa(true, &ruim).is_err(), "{ruim:?}");
        }
    }

    #[test]
    fn ids_do_lote_sao_ordenados_e_sem_repeticoes() {
        assert_eq!(ids_aviso_pronto(vec![3, 1, 3, 2]).unwrap(), vec![1, 2, 3]);
        assert!(ids_aviso_pronto(vec![]).is_err());
        assert!(ids_aviso_pronto(vec![0]).is_err());
        assert!(ids_aviso_pronto((1..=31).collect()).is_err());
    }

    #[test]
    fn money_uses_brazilian_format() {
        assert_eq!(formatar_brl(250.0), "R$ 250,00");
        assert_eq!(formatar_brl(1234.5), "R$ 1.234,50");
        assert_eq!(formatar_brl(1234567.891), "R$ 1.234.567,89");
        assert_eq!(formatar_brl(0.0), "R$ 0,00");
    }

    #[test]
    fn dates_are_formatted_only_when_iso() {
        assert_eq!(formatar_data_br("2026-10-30"), "30/10/2026");
        assert_eq!(formatar_data_br("2026-10-30T10:00:00Z"), "30/10/2026");
        assert_eq!(formatar_data_br("amanhã"), "amanhã");
    }

    #[test]
    fn event_types_round_trip_and_reject_unknown() {
        for tipo in ["orcamento_informativo", "equipamento_pronto", "os_aberta"] {
            assert_eq!(TipoEnvio::parse(tipo).unwrap().como_texto(), tipo);
        }
        // O link de decisão individual foi substituído pelo Portal do Cliente.
        assert!(TipoEnvio::parse("orcamento_decisao").is_err());
        assert!(TipoEnvio::parse("codigo_verificacao").is_err());
        assert!(TipoEnvio::parse("").is_err());
    }

    fn portal(nivel: NivelPortal, senha: Option<&str>) -> AcessoMensagem {
        AcessoMensagem::Portal {
            nivel,
            usuario: "12.345.678/0001-90".to_string(),
            senha: senha.map(str::to_string),
        }
    }

    fn vazio() -> serde_json::Value {
        serde_json::json!({ "servicos": [], "pecas": [] })
    }

    #[test]
    fn informative_message_is_built_from_the_frozen_snapshot() {
        let snapshot = serde_json::json!({
            "servicos": [{
                "descricao": "Troca da cabeça", "valor": 20.0,
                "pecas": [{ "nome": "Cabeça", "quantidade": 2, "valor_unitario": 10.0 }]
            }],
            "pecas": []
        });
        let mensagem = mensagem_informativo(
            "Maria", None, "Zebra", "ZT230", "SN1", &snapshot, 40.0, Some("2026-10-30"), &AcessoMensagem::Nenhum,
        );
        assert!(mensagem.texto.contains("Olá, Maria!"));
        assert!(mensagem.texto.contains("• Troca da cabeça: R$ 20,00"));
        assert!(mensagem.texto.contains("• Cabeça (x2): R$ 20,00"));
        assert!(mensagem.texto.contains("*TOTAL: R$ 40,00*"));
        assert!(mensagem.texto.contains("Prazo para aprovação: 30/10/2026"));
        assert_eq!(mensagem.parametros[3], "30/10/2026");
    }

    #[test]
    fn budget_without_portal_access_asks_for_aprovado() {
        let m = mensagem_informativo(
            "Ana", Some(("Gráfica X", "12.345.678/0001-90")), "Zebra", "ZT230", "SN1", &vazio(), 40.0, None,
            &AcessoMensagem::Nenhum,
        );
        assert!(m.texto.contains("Empresa: Gráfica X — CNPJ/CPF 12.345.678/0001-90"));
        assert!(m.texto.contains("Para aprovar, responda *APROVADO*."));
        assert!(!m.texto.contains("status.bmitag.com.br"));
        assert_eq!(m.template, "orcamento_pronto_v3");
        assert_eq!(m.parametros.len(), 4);
    }

    #[test]
    fn decision_portal_message_has_new_password_in_text_but_not_in_history() {
        let senha = "Kp7m-Tx4q-9Wbd";
        let m = mensagem_informativo(
            "Ana", Some(("Gráfica X", "12.345.678/0001-90")), "Zebra", "ZT230", "SN1", &vazio(), 40.0,
            Some("2026-10-29"), &portal(NivelPortal::Decidir, Some(senha)),
        );
        assert!(m.texto.contains("https://status.bmitag.com.br"));
        assert!(m.texto.contains("Usuário: 12.345.678/0001-90"));
        assert!(m.texto.contains(&format!("Senha: {senha}")));
        assert!(m.texto.contains("Para aceitar ou recusar"));
        assert!(m.texto.contains("Guarde a senha e não a compartilhe."));
        assert!(!m.historico.contains(senha));
        assert!(m.historico.contains(&format!("Senha: {SENHA_MASCARADA}")));
        assert_eq!(m.template, "orcamento_portal_v2");
        assert_eq!(
            m.parametros,
            vec!["Ana", "Gráfica X", "Zebra ZT230", "R$ 40,00", "29/10/2026", "12.345.678/0001-90", senha]
        );
    }

    #[test]
    fn existing_password_is_never_shown_and_uses_the_approved_template() {
        let m = mensagem_informativo(
            "Ana", Some(("Gráfica X", "12.345.678/0001-90")), "Zebra", "ZT230", "SN1", &vazio(), 40.0, None,
            &portal(NivelPortal::Decidir, None),
        );
        assert!(m.texto.contains("Senha: a que você já tem (esqueceu? fale com a nossa equipe)"));
        assert!(!m.texto.contains("Guarde a senha"));
        assert_eq!(m.template, "orcamento_pronto_v3");
        assert_eq!(m.parametros, vec!["Ana", "Zebra ZT230", "R$ 40,00", ""]);
        assert!(m.historico.contains("a que você já tem"));
    }

    #[test]
    fn follow_only_variant_still_asks_for_aprovado() {
        let m = mensagem_informativo(
            "Ana", Some(("Gráfica X", "12.345.678/0001-90")), "Zebra", "ZT230", "SN1", &vazio(), 40.0, None,
            &portal(NivelPortal::Acompanhar, Some("Kp7m-Tx4q-9Wbd")),
        );
        let sem_senha_nova = mensagem_informativo(
            "Ana", Some(("Gráfica X", "12.345.678/0001-90")), "Zebra", "ZT230", "SN1", &vazio(), 40.0, None,
            &portal(NivelPortal::Acompanhar, None),
        );
        assert_eq!(sem_senha_nova.template, "orcamento_pronto_v3");
        assert_eq!(sem_senha_nova.parametros, vec!["Ana", "Zebra ZT230", "R$ 40,00", ""]);
        assert!(m.texto.contains("Você pode acompanhar o orçamento no *Portal das Impressoras*"));
        assert!(m.texto.contains("Para aprovar, responda *APROVADO*."));
        assert!(!m.texto.contains("Para aceitar ou recusar"));
        assert!(!m.historico.contains("Kp7m-Tx4q-9Wbd"));
        assert_eq!(m.template, "orcamento_portal_acompanhar_v2");
        assert_eq!(m.parametros.len(), 7);
    }

    #[test]
    fn central_mode_withholds_only_a_new_password() {
        assert!(central_retem_senha(true, &portal(NivelPortal::Decidir, Some("x"))));
        assert!(!central_retem_senha(true, &portal(NivelPortal::Decidir, None)));
        assert!(!central_retem_senha(true, &AcessoMensagem::Nenhum));
        assert!(!central_retem_senha(false, &portal(NivelPortal::Decidir, Some("x"))));
    }

    #[test]
    fn password_is_scrubbed_from_provider_errors() {
        let erro = sanear_erro("rejeitado: Senha: Kp7m-Tx4q-9Wbd", &["Kp7m-Tx4q-9Wbd"]);
        assert!(!erro.contains("Kp7m-Tx4q-9Wbd"));
        assert_eq!(format!("{:?}", serde_json::from_str::<SenhaPortal>("\"segredo\"").unwrap()), "***");
    }

    #[test]
    fn ready_message_omits_the_value_when_unknown() {
        let sem_valor = mensagem_pronto("Maria", "Zebra", "ZT230", "SN1", None);
        assert!(!sem_valor.texto.contains("Valor a pagar"));
        let com_valor = mensagem_pronto("Maria", "Zebra", "ZT230", "SN1", Some(99.9));
        assert!(com_valor.texto.contains("Valor a pagar: R$ 99,90"));
        assert_eq!(com_valor.template, "equipamento_pronto_v3");
        assert_eq!(com_valor.parametros, vec!["Maria", "Zebra ZT230", "R$ 99,90"]);
        assert_eq!(sem_valor.parametros, vec!["Maria", "Zebra ZT230", ""]);
    }

    #[test]
    fn budget_without_new_password_uses_orcamento_pronto_for_every_recipient() {
        let total = |acesso: &AcessoMensagem| {
            mensagem_informativo(
                "Ana", Some(("Gráfica X", "1")), "Zebra", "ZT230", "SN1", &vazio(), 1250.0, Some("2026-10-29"), acesso,
            )
        };
        for acesso in [
            AcessoMensagem::Nenhum,
            portal(NivelPortal::Decidir, None),
            portal(NivelPortal::Acompanhar, None),
        ] {
            let m = total(&acesso);
            assert_eq!(m.template, TEMPLATE_ORCAMENTO_PRONTO, "{acesso:?}");
            assert_eq!(m.parametros, vec!["Ana", "Zebra ZT230", "R$ 1.250,00", "29/10/2026"], "{acesso:?}");
        }
        // Os modelos com senha nova não mudam.
        assert_eq!(total(&portal(NivelPortal::Decidir, Some("x"))).template, "orcamento_portal_v2");
        assert_eq!(total(&portal(NivelPortal::Acompanhar, Some("x"))).template, "orcamento_portal_acompanhar_v2");
    }

    #[test]
    fn os_aberta_message_matches_the_template_contract() {
        let m = mensagem_os_aberta("Maria", "Zebra", "GC420t", 1234);
        assert_eq!(m.template, "os_aberta_v3");
        assert_eq!(m.parametros, vec!["Maria", "Zebra GC420t", "#1234"]);
        assert!(m.url_botao.is_none());
        assert!(m.texto.contains("ordem de serviço #1234"));
        assert!(m.texto.contains(PORTAL_URL));
        assert_eq!(m.texto, m.historico);
        // Sem emoji nem marcação de negrito no texto novo.
        assert!(m.texto.chars().all(|c| (c as u32) < 0x2000 || c == '\u{2013}'), "{}", m.texto);
        assert!(!m.texto.contains('*'));
        let sem_nome = mensagem_os_aberta("Maria", " ", "", 7);
        assert_eq!(sem_nome.parametros[1], "");
        assert!(sem_nome.texto.contains("Recebemos o seu equipamento e abrimos"));
        assert_eq!(TipoEnvio::OsAberta.tipo_comunicacao(), "OS_ABERTA");
    }

    #[test]
    fn os_aberta_only_before_the_technical_analysis_and_only_central_cloud() {
        assert!(status_permite_aviso_os_aberta("RECEBIDO"));
        assert!(status_permite_aviso_os_aberta("EM_VERIFICACAO"));
        for status in ["VERIFICADO", "AGUARDANDO_APROVACAO", "APROVADO", "PRONTO", "ENTREGUE", ""] {
            assert!(!status_permite_aviso_os_aberta(status), "{status}");
        }
        assert_eq!(chave_evento_os_aberta(42), "o:42");
        assert!(envio_central_cloud(Some("CENTRAL"), Some("CLOUD_API")));
        assert!(!envio_central_cloud(Some("CENTRAL"), Some("EVOLUTION")));
        assert!(!envio_central_cloud(Some("LOCAL"), Some("CLOUD_API")));
        assert!(!envio_central_cloud(None, None));

        let ok = |status, tel, receber, modo, provedor| aviso_os_aberta_aplicavel(status, tel, receber, modo, provedor);
        let c = Some("CENTRAL");
        let cloud = Some("CLOUD_API");
        assert!(ok("RECEBIDO", Some("(71) 99999-8888"), Some(true), c, cloud));
        assert!(ok("RECEBIDO", Some("71999998888"), None, c, cloud), "sem cliente vale o padrão da coluna");
        assert!(!ok("RECEBIDO", Some("71999998888"), Some(false), c, cloud), "cliente recusou WhatsApp");
        assert!(!ok("RECEBIDO", None, Some(true), c, cloud), "sem telefone");
        assert!(!ok("RECEBIDO", Some("123"), Some(true), c, cloud), "telefone inválido");
        assert!(!ok("PRONTO", Some("71999998888"), Some(true), c, cloud));
        assert!(!ok("RECEBIDO", Some("71999998888"), Some(true), None, None), "fora do central com Cloud API não envia");
        assert!(!ok("RECEBIDO", Some("71999998888"), Some(true), c, Some("EVOLUTION")));
    }

    /// Lê os corpos dos modelos em docs/MODELOS_WHATSAPP_META.md (bloco após `<!-- modelo:x -->`).
    fn corpo_do_modelo(doc: &str, nome: &str) -> String {
        let marca = format!("<!-- modelo:{nome} -->");
        let depois = doc.split(&marca).nth(1).unwrap_or_else(|| panic!("modelo {nome} ausente da doc"));
        let bloco = depois.split("```").nth(1).unwrap_or_else(|| panic!("modelo {nome} sem bloco"));
        bloco.trim().to_string()
    }

    fn variaveis(corpo: &str) -> Vec<usize> {
        let mut encontradas: Vec<usize> = corpo
            .split("{{")
            .skip(1)
            .filter_map(|parte| parte.split("}}").next()?.parse().ok())
            .collect();
        encontradas.sort_unstable();
        encontradas.dedup();
        encontradas
    }

    const DOC_MODELOS: &str = include_str!("../../../docs/MODELOS_WHATSAPP_META.md");

    #[test]
    fn modelos_do_contrato_batem_com_a_documentacao() {
        let snapshot = vazio();
        let empresa = Some(("Gráfica X", "1"));
        let casos = [
            mensagem_os_aberta("Ana", "Zebra", "ZT230", 1),
            mensagem_pronto("Ana", "Zebra", "ZT230", "SN", Some(1.0)),
            mensagem_informativo("Ana", empresa, "Zebra", "ZT230", "SN", &snapshot, 1.0, None, &AcessoMensagem::Nenhum),
            mensagem_informativo("Ana", empresa, "Zebra", "ZT230", "SN", &snapshot, 1.0, None, &portal(NivelPortal::Decidir, Some("s"))),
            mensagem_informativo("Ana", empresa, "Zebra", "ZT230", "SN", &snapshot, 1.0, None, &portal(NivelPortal::Acompanhar, Some("s"))),
        ];
        for m in &casos {
            let corpo = corpo_do_modelo(DOC_MODELOS, m.template);
            let esperado: Vec<usize> = (1..=m.parametros.len()).collect();
            assert_eq!(variaveis(&corpo), esperado, "modelo {}", m.template);
        }
    }

    #[test]
    fn texto_do_orcamento_pronto_promete_so_o_registro_pela_equipe() {
        let corpo = corpo_do_modelo(DOC_MODELOS, TEMPLATE_ORCAMENTO_PRONTO);
        assert!(corpo.contains("responda esta mensagem com a sua decisão e a nossa equipe registra"));
        for promessa in ["aprovado automaticamente", "será aprovado", "APROVADO"] {
            assert!(!corpo.contains(promessa), "{promessa}");
        }
        for modelo in [TEMPLATE_OS_ABERTA, TEMPLATE_EQUIPAMENTO_PRONTO, TEMPLATE_ORCAMENTO_PRONTO] {
            let corpo = corpo_do_modelo(DOC_MODELOS, modelo);
            assert!(corpo.contains("botão Fale com a gente"), "{modelo}: canal humano é o botão da página de suporte");
            assert!(!corpo.contains("98165"), "{modelo}: sem telefone no texto");
            assert!(!corpo.contains("wa.me"), "{modelo}");
            assert!(!corpo.contains('*'), "{modelo}");
        }

        // O webhook só registra a resposta e avisa a equipe: nunca muda a OS nem o orçamento.
        let webhook = include_str!("../../migrations/0069_webhook_whatsapp_cloud.sql");
        let funcao = webhook
            .split("CREATE OR REPLACE FUNCTION public.whatsapp_webhook_registrar_mensagem(")
            .nth(1)
            .and_then(|resto| resto.split("$$;").next())
            .expect("função do webhook");
        assert!(funcao.contains("INSERT INTO public.comunicacoes"));
        assert!(funcao.contains("'RESPOSTA_CLIENTE'"));
        assert!(funcao.contains("'WHATSAPP_RECEBIDO'"));
        for proibido in ["UPDATE public.equipamentos", "UPDATE equipamentos", "orcamento_respostas", "aprovar_orcamento", "APROVADO"] {
            assert!(!funcao.contains(proibido), "{proibido}");
        }
    }

    #[test]
    fn phone_is_masked_and_errors_are_scrubbed() {
        assert_eq!(mascarar_telefone("5571999998888"), "5571****8888");
        assert_eq!(mascarar_telefone("1234"), "****");

        let token = "cd".repeat(32);
        let url = format!("https://status.bmitag.com.br/#/o/{token}");
        let erro = sanear_erro(&format!("falhou ao entregar {url} e {token}"), &[&token, &url]);
        assert!(!erro.contains(&token));
        assert!(erro.contains("[REDACTED]"));
        assert!(sanear_erro(&"x".repeat(1000), &[]).chars().count() <= ERRO_MAX_CHARS);
    }
}
