//! Fila de envios de WhatsApp.
//!
//! Toda mensagem (automática ou reenvio manual) entra por `solicitar_envio_whatsapp`: a tela
//! informa só o equipamento e o tipo; o backend busca os dados atualizados, congela o orçamento
//! quando necessário, escolhe o texto e registra cada tentativa. O pedido é único por evento
//! (`envios_whatsapp_pedidos`), e uma tentativa em andamento por pedido impede envio duplicado
//! por clique repetido ou por duas instâncias do AutoOS no mesmo banco.
//!
//! O desktop só enfileira (`PENDENTE`): quem envia é o processador central
//! (`supabase/functions/envio-whatsapp`) pela Cloud API oficial da Meta. Uma linha antiga de
//! `envio_whatsapp_config_empresa` com `modo = 'LOCAL'` é tratada como central; o que decide é
//! o provedor `CLOUD_API`.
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
//! | `equipamento_pronto`    | `equipamento_pronto_v3`          | contato, equipamento, valor                       |
//!
//! `orcamento_informativo`, `orcamento_portal` e `equipamento_pronto` (modelos) continuam
//! aprovados na Meta só para pedidos antigos ainda na fila: o nome do modelo fica gravado no
//! payload da tentativa no momento do pedido. O canal humano é o botão "Fale com a gente" (página /suporte), nunca em
//! botão direto para wa.me (a Meta recusa); o botão "Fale com a gente" abre https://bmitag.com.br/suporte.
//!
//! A senha nova do portal nunca entra na fila: o pedido com senha nova é recusado com
//! `senhaRetida` e o técnico usa o envio manual.

use crate::commands::auth::{
    record_security_event, require_active_session_company_id, require_sensitive_access,
};
use crate::commands::orcamento_decisao::obter_ou_criar_versao;
use crate::commands::portal_cliente::{resolver_destinatario_orcamento, SenhaPortal};
use crate::commands::whatsapp::normalizar_telefone_br;
use crate::db::get_pool;
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Row, Transaction};
use tracing::{info, instrument};

/// Provedor registrado na tentativa enquanto o processador central ainda não escolheu o transporte.
const PROVEDOR_CENTRAL: &str = "CENTRAL";
/// Único provedor aceito em `envio_whatsapp_config_empresa`: a Cloud API oficial da Meta.
const PROVEDOR_CLOUD_API: &str = "CLOUD_API";
/// Uma tentativa `PREPARANDO` mais antiga que isto é de uma instância que parou; vira `INCERTA`.
const TENTATIVA_ABANDONADA_MINUTOS: i32 = 2;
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
    /// Aviso de abertura da OS.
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

/// A empresa tem a Cloud API configurada. O `modo` da linha não importa: `LOCAL` é legado e vale
/// como central, porque o desktop não envia mais nada sozinho.
fn cloud_api_configurada(provedor: Option<&str>) -> bool {
    provedor == Some(PROVEDOR_CLOUD_API)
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
    /// Senha nova do portal gerada nesta sessão. Nunca é gravada nem enviada pela fila: a sua
    /// presença só faz o pedido ser recusado com `senha_retida` (o técnico usa o envio manual).
    #[serde(default)]
    pub(crate) senha_portal: Option<SenhaPortal>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResultadoEnvioWhatsapp {
    pub pedido_id: Option<i64>,
    pub tentativa_id: Option<i64>,
    /// `ENFILEIRADA`, `FALHOU`, `EM_ANDAMENTO`, `JA_SOLICITADO` ou `REQUER_CONFIRMACAO`.
    pub estado: String,
    /// Estado da última tentativa quando o pedido já existia (`JA_SOLICITADO`).
    pub ultimo_estado: Option<String>,
    pub mensagem: Option<String>,
    /// A senha nova do portal não foi enviada (fila central): o técnico precisa do envio manual.
    #[serde(default)]
    pub senha_retida: bool,
}

// ─── Mensagens ──────────────────────────────────────────────────────────────

/// Mensagem pronta para a fila central: modelo aprovado da Cloud API com os seus parâmetros e o
/// texto equivalente gravado no histórico de comunicações.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MensagemWhatsapp {
    pub template: &'static str,
    pub parametros: Vec<String>,
    /// Texto gravado no histórico de comunicações.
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
        historico: texto,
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

/// Aviso de OS aberta (modelo `os_aberta_v3` da Cloud API; ver `enfileirar_aviso_os_aberta`).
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
        historico: texto,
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
    /// O contato já tem senha cadastrada (a senha nunca vai na mensagem).
    Portal { nivel: NivelPortal, usuario: String },
}

const SENHA_JA_CADASTRADA: &str = "a que você já tem (esqueceu? fale com a nossa equipe)";

/// `empresa`: (nome, documento já formatado).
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

    let como_responder = match acesso {
        AcessoMensagem::Nenhum => "Para aprovar, responda *APROVADO*.".to_string(),
        AcessoMensagem::Portal { nivel, usuario } => {
            let credenciais = format!("Usuário: {usuario}\nSenha: {SENHA_JA_CADASTRADA}");
            match nivel {
                NivelPortal::Decidir => format!(
                    "Para aceitar ou recusar, entre no *Portal das Impressoras*: {PORTAL_URL}\n{credenciais}\nQualquer dúvida, entre em contato conosco."
                ),
                NivelPortal::Acompanhar => format!(
                    "Você pode acompanhar o orçamento no *Portal das Impressoras*: {PORTAL_URL}\n{credenciais}\nPara aprovar, responda *APROVADO*."
                ),
            }
        }
    };
    let total = formatar_brl(valor_total);
    let historico = format!(
        "🔧 *Olá, {contato}!*\n{linha_empresa}\nSeu equipamento foi verificado e elaboramos o orçamento:\n\n*EQUIPAMENTO:*\n{equipamento}\nSN: {serial}\n{bloco_servicos}{bloco_pecas}\n\n*ORÇAMENTO:*\n{bloco_subtotais}*TOTAL: {total}*\n\n{linha_prazo}\n{como_responder}\nPara dúvidas, estamos à disposição! 😊",
    );

    // Cloud API: modelo aprovado pela Meta (contrato em docs/MODELOS_WHATSAPP_META.md). Todo
    // destinatário recebe o mesmo modelo: ver detalhes no site e responder a mensagem (a equipe
    // registra) ou, com acesso Decidir, decidir pelo portal. `orcamento_portal` e
    // `orcamento_informativo` seguem aprovados na Meta só para pedidos antigos ainda na fila com
    // o nome gravado no payload.
    MensagemWhatsapp {
        template: TEMPLATE_ORCAMENTO_PRONTO,
        parametros: vec![contato.to_string(), equipamento, total, prazo_texto.unwrap_or_default()],
        historico,
    }
}

/// A senha nova do portal não pode ser gravada na fila: o pedido não é enfileirado e o técnico
/// usa o envio manual. Só vale quando ela seria usada (contato com acesso e portal ligado).
fn fila_retem_senha(senha_nova: bool, nivel: Option<NivelPortal>, tem_contato: bool, portal_ativo: bool) -> bool {
    senha_nova && nivel.is_some() && tem_contato && portal_ativo
}

// ─── Apoio ──────────────────────────────────────────────────────────────────

/// Conteúdo que o processador central usa para enviar: modelo, parâmetros e o texto do histórico.
fn montar_payload(mensagem: &MensagemWhatsapp, nome: &str, telefone: &str, tipo: TipoEnvio) -> serde_json::Value {
    serde_json::json!({
        "template": mensagem.template,
        "parametros": mensagem.parametros,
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

struct DadosEquipamento {
    cliente_id: Option<i32>,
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
        "SELECT cliente_id, COALESCE(status, '') AS status, COALESCE(marca, '') AS marca, COALESCE(modelo, '') AS modelo,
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
    if cliente_recusou_whatsapp(tx, empresa_id, equipamento.cliente_id).await? {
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
            // Sem a Cloud API configurada este aviso não existe. Nada é gravado.
            if !cloud_api_configurada(provedor_da_empresa(tx, empresa_id).await?.as_deref()) {
                return Ok(Reserva::Recusada(ResultadoEnvioWhatsapp {
                    pedido_id: None,
                    tentativa_id: None,
                    estado: "FALHOU".to_string(),
                    ultimo_estado: None,
                    mensagem: Some("O aviso de OS aberta só é enviado com a API oficial do WhatsApp configurada.".to_string()),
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
    // Sem a Cloud API configurada para a empresa não há quem envie: a tentativa nasce FALHOU.
    if !cloud_api_configurada(provedor_da_empresa(tx, empresa_id).await?.as_deref()) {
        return registrar_falha_imediata(
            tx, empresa_id, profile_id, pedido_id, numero, origem, nome, telefone,
            "O WhatsApp da empresa não está configurado (API oficial da Meta).",
        )
        .await;
    }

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
            // A senha em claro não pode ser gravada na fila; o técnico faz o envio manual.
            if fila_retem_senha(input.senha_portal.is_some(), nivel, d.contato_id.is_some(), equipamento.portal_ativo) {
                return Ok(Reserva::Recusada(ResultadoEnvioWhatsapp {
                    pedido_id: None,
                    tentativa_id: None,
                    estado: "FALHOU".to_string(),
                    ultimo_estado: None,
                    mensagem: Some("O envio pelo WhatsApp não leva a senha do portal. Use o envio manual.".to_string()),
                    senha_retida: true,
                }));
            }
            let acesso = match nivel {
                Some(nivel) if equipamento.portal_ativo && d.tem_senha => AcessoMensagem::Portal {
                    nivel,
                    usuario: d.cliente_documento.clone(),
                },
                _ => AcessoMensagem::Nenhum,
            };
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

    // A tentativa entra na fila com o conteúdo que o processador central precisa.
    let payload = montar_payload(&mensagem, &nome, &telefone, tipo).to_string();
    let tentativa_id: i64 = match sqlx::query_scalar(
        "INSERT INTO envios_whatsapp_tentativas
            (pedido_id, empresa_id, numero, origem, estado, provedor, destino_final,
             criado_por_profile_id, mensagem_payload)
         VALUES ($1, $2, $3, $4, 'PENDENTE', $5, $6, $7, $8::TEXT::JSONB)
         RETURNING id",
    )
    .bind(pedido_id)
    .bind(empresa_id)
    .bind(numero)
    .bind(origem)
    .bind(PROVEDOR_CENTRAL)
    .bind(mascarar_telefone(&telefone))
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
                ultimo_estado: Some("PENDENTE".to_string()),
                mensagem: Some("Já existe um envio em andamento para este evento.".to_string()),
                senha_retida: false,
            }));
        }
        Err(erro) => return Err(map(erro)),
    };

    // A tentativa fica na fila e o processador central faz o resto.
    Ok(Reserva::Resposta(ResultadoEnvioWhatsapp {
        pedido_id: Some(pedido_id),
        tentativa_id: Some(tentativa_id),
        estado: "ENFILEIRADA".to_string(),
        ultimo_estado: None,
        mensagem: Some("Mensagem na fila; será enviada em instantes.".to_string()),
        senha_retida: false,
    }))
}

/// Provedor da empresa em `envio_whatsapp_config_empresa`; `None` sem configuração. O `modo`
/// (`LOCAL` legado ou `CENTRAL`) é ignorado.
async fn provedor_da_empresa(
    tx: &mut Transaction<'_, Postgres>,
    empresa_id: i32,
) -> Result<Option<String>, String> {
    sqlx::query_scalar("SELECT provedor FROM envio_whatsapp_config_empresa WHERE empresa_id = $1")
        .bind(empresa_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(super::operator_errors::mapear_erro_sql)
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
    .bind(PROVEDOR_CENTRAL)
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

    match reserva {
        Reserva::Resposta(resposta) | Reserva::Recusada(resposta) => Ok(resposta),
        Reserva::FalhaImediata { resposta, nome_destinatario, telefone_ou_vazio, erro } => {
            registrar_historico(
                &pool, empresa_id, input.equipamento_id, tipo, &nome_destinatario,
                &telefone_ou_vazio, "Envio de WhatsApp não realizado.", false, Some(&erro),
            )
            .await;
            auditar(&actor, tipo, &resposta, input.equipamento_id).await;
            Ok(resposta)
        }
    }
}

/// Aviso automático de OS aberta, chamado por `criar_equipamento` depois que a OS já foi gravada.
///
/// Best effort: nunca devolve erro, nunca desfaz a OS e não mostra nada na tela. Só enfileira com
/// a Cloud API configurada para a empresa, com a OS ainda na recepção, o cliente aceitando
/// WhatsApp (`clientes.receber_whatsapp`) e um telefone válido; nos outros casos não grava nada.
/// A chave `o:<id>` garante no máximo um pedido por OS.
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
    // (status, telefone, receber_whatsapp, provedor)
    type Previa = (String, Option<String>, Option<bool>, Option<String>);
    let previa: Option<Previa> = sqlx::query_as(
        "SELECT COALESCE(e.status, ''),
                COALESCE(NULLIF(BTRIM(e.responsavel_telefone), ''), NULLIF(BTRIM(e.cliente_telefone), '')),
                c.receber_whatsapp, cfg.provedor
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
    let Some((status, telefone, receber_whatsapp, provedor)) = previa else {
        return Ok(None);
    };
    if !aviso_os_aberta_aplicavel(&status, telefone.as_deref(), receber_whatsapp, provedor.as_deref()) {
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
        // Recusa ou falha imediata: nada fica gravado e nada aparece na tela.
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
    provedor: Option<&str>,
) -> bool {
    cloud_api_configurada(provedor)
        && status_permite_aviso_os_aberta(status)
        // Sem cliente vinculado vale o padrão da coluna (aceita); só a recusa explícita bloqueia.
        && receber_whatsapp != Some(false)
        && telefone.is_some_and(|t| normalizar_telefone_br(t).is_ok())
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

    fn portal(nivel: NivelPortal) -> AcessoMensagem {
        AcessoMensagem::Portal { nivel, usuario: "12.345.678/0001-90".to_string() }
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
        assert!(mensagem.historico.contains("Olá, Maria!"));
        assert!(mensagem.historico.contains("• Troca da cabeça: R$ 20,00"));
        assert!(mensagem.historico.contains("• Cabeça (x2): R$ 20,00"));
        assert!(mensagem.historico.contains("*TOTAL: R$ 40,00*"));
        assert!(mensagem.historico.contains("Prazo para aprovação: 30/10/2026"));
        assert_eq!(mensagem.parametros[3], "30/10/2026");
    }

    #[test]
    fn budget_without_portal_access_asks_for_aprovado() {
        let m = mensagem_informativo(
            "Ana", Some(("Gráfica X", "12.345.678/0001-90")), "Zebra", "ZT230", "SN1", &vazio(), 40.0, None,
            &AcessoMensagem::Nenhum,
        );
        assert!(m.historico.contains("Empresa: Gráfica X — CNPJ/CPF 12.345.678/0001-90"));
        assert!(m.historico.contains("Para aprovar, responda *APROVADO*."));
        assert!(!m.historico.contains("status.bmitag.com.br"));
        assert_eq!(m.template, "orcamento_pronto_v3");
        assert_eq!(m.parametros.len(), 4);
    }

    #[test]
    fn existing_password_is_never_shown_and_uses_the_approved_template() {
        let m = mensagem_informativo(
            "Ana", Some(("Gráfica X", "12.345.678/0001-90")), "Zebra", "ZT230", "SN1", &vazio(), 40.0, None,
            &portal(NivelPortal::Decidir),
        );
        assert!(m.historico.contains("Senha: a que você já tem (esqueceu? fale com a nossa equipe)"));
        assert!(m.historico.contains("Para aceitar ou recusar"));
        assert!(m.historico.contains("https://status.bmitag.com.br"));
        assert_eq!(m.template, "orcamento_pronto_v3");
        assert_eq!(m.parametros, vec!["Ana", "Zebra ZT230", "R$ 40,00", ""]);
        assert!(m.historico.contains("a que você já tem"));
    }

    #[test]
    fn follow_only_variant_still_asks_for_aprovado() {
        let m = mensagem_informativo(
            "Ana", Some(("Gráfica X", "12.345.678/0001-90")), "Zebra", "ZT230", "SN1", &vazio(), 40.0, None,
            &portal(NivelPortal::Acompanhar),
        );
        assert_eq!(m.template, "orcamento_pronto_v3");
        assert_eq!(m.parametros, vec!["Ana", "Zebra ZT230", "R$ 40,00", ""]);
        assert!(m.historico.contains("Você pode acompanhar o orçamento no *Portal das Impressoras*"));
        assert!(m.historico.contains("Para aprovar, responda *APROVADO*."));
        assert!(!m.historico.contains("Para aceitar ou recusar"));
    }

    #[test]
    fn queue_withholds_only_a_new_password_that_would_be_used() {
        assert!(fila_retem_senha(true, Some(NivelPortal::Decidir), true, true));
        assert!(fila_retem_senha(true, Some(NivelPortal::Acompanhar), true, true));
        assert!(!fila_retem_senha(false, Some(NivelPortal::Decidir), true, true));
        assert!(!fila_retem_senha(true, None, true, true), "contato sem acesso ao portal");
        assert!(!fila_retem_senha(true, Some(NivelPortal::Decidir), false, true), "sem contato");
        assert!(!fila_retem_senha(true, Some(NivelPortal::Decidir), true, false), "portal desligado");
        assert_eq!(format!("{:?}", serde_json::from_str::<SenhaPortal>("\"segredo\"").unwrap()), "***");
    }

    #[test]
    fn ready_message_omits_the_value_when_unknown() {
        let sem_valor = mensagem_pronto("Maria", "Zebra", "ZT230", "SN1", None);
        assert!(!sem_valor.historico.contains("Valor a pagar"));
        let com_valor = mensagem_pronto("Maria", "Zebra", "ZT230", "SN1", Some(99.9));
        assert!(com_valor.historico.contains("Valor a pagar: R$ 99,90"));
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
            portal(NivelPortal::Decidir),
            portal(NivelPortal::Acompanhar),
        ] {
            let m = total(&acesso);
            assert_eq!(m.template, TEMPLATE_ORCAMENTO_PRONTO, "{acesso:?}");
            assert_eq!(m.parametros, vec!["Ana", "Zebra ZT230", "R$ 1.250,00", "29/10/2026"], "{acesso:?}");
        }
    }

    #[test]
    fn os_aberta_message_matches_the_template_contract() {
        let m = mensagem_os_aberta("Maria", "Zebra", "GC420t", 1234);
        assert_eq!(m.template, "os_aberta_v3");
        assert_eq!(m.parametros, vec!["Maria", "Zebra GC420t", "#1234"]);
        assert!(m.historico.contains("ordem de serviço #1234"));
        assert!(m.historico.contains(PORTAL_URL));
        // Sem emoji nem marcação de negrito no texto novo.
        assert!(m.historico.chars().all(|c| (c as u32) < 0x2000 || c == '\u{2013}'), "{}", m.historico);
        assert!(!m.historico.contains('*'));
        let sem_nome = mensagem_os_aberta("Maria", " ", "", 7);
        assert_eq!(sem_nome.parametros[1], "");
        assert!(sem_nome.historico.contains("Recebemos o seu equipamento e abrimos"));
        assert_eq!(TipoEnvio::OsAberta.tipo_comunicacao(), "OS_ABERTA");
    }

    #[test]
    fn os_aberta_only_before_the_technical_analysis_and_only_with_cloud_api() {
        assert!(status_permite_aviso_os_aberta("RECEBIDO"));
        assert!(status_permite_aviso_os_aberta("EM_VERIFICACAO"));
        for status in ["VERIFICADO", "AGUARDANDO_APROVACAO", "APROVADO", "PRONTO", "ENTREGUE", ""] {
            assert!(!status_permite_aviso_os_aberta(status), "{status}");
        }
        assert_eq!(chave_evento_os_aberta(42), "o:42");
        assert!(cloud_api_configurada(Some("CLOUD_API")));
        // Provedor legado ou empresa sem configuração: ninguém envia.
        assert!(!cloud_api_configurada(Some("EVOLUTION")));
        assert!(!cloud_api_configurada(None));

        let ok = |status, tel, receber, provedor| aviso_os_aberta_aplicavel(status, tel, receber, provedor);
        let cloud = Some("CLOUD_API");
        assert!(ok("RECEBIDO", Some("(71) 99999-8888"), Some(true), cloud));
        assert!(ok("RECEBIDO", Some("71999998888"), None, cloud), "sem cliente vale o padrão da coluna");
        assert!(!ok("RECEBIDO", Some("71999998888"), Some(false), cloud), "cliente recusou WhatsApp");
        assert!(!ok("RECEBIDO", None, Some(true), cloud), "sem telefone");
        assert!(!ok("RECEBIDO", Some("123"), Some(true), cloud), "telefone inválido");
        assert!(!ok("PRONTO", Some("71999998888"), Some(true), cloud));
        assert!(!ok("RECEBIDO", Some("71999998888"), Some(true), None), "sem configuração não envia");
        assert!(!ok("RECEBIDO", Some("71999998888"), Some(true), Some("EVOLUTION")));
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
    fn phone_is_masked() {
        assert_eq!(mascarar_telefone("5571999998888"), "5571****8888");
        assert_eq!(mascarar_telefone("1234"), "****");
    }

    #[test]
    fn payload_carries_template_parameters_and_history_only() {
        let m = mensagem_pronto("Ana", "Zebra", "ZT230", "SN", Some(10.0));
        let payload = montar_payload(&m, "Ana", "5571999998888", TipoEnvio::EquipamentoPronto);
        assert_eq!(payload["template"], "equipamento_pronto_v3");
        assert_eq!(payload["parametros"], serde_json::json!(["Ana", "Zebra ZT230", "R$ 10,00"]));
        assert_eq!(payload["contato"], "5571999998888");
        assert_eq!(payload["tipoComunicacao"], "PRONTO");
        assert!(payload.get("texto").is_none());
        assert!(payload.get("usaLink").is_none());
    }
}
