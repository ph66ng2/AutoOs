//! ╔══════════════════════════════════════════════════════════════╗
//! ║  commands/types.rs — Structs de Entrada e Saída              ║
//! ╠══════════════════════════════════════════════════════════════╣
//! ║  Define todas as structs usadas pelos comandos Tauri:        ║
//! ║  - Input structs (Deserialize) — recebidas do frontend       ║
//! ║  - Output structs (FromRow + Serialize) — enviadas ao frontend║
//! ║  - SQL SELECT constants para cada entidade                   ║
//! ╚══════════════════════════════════════════════════════════════╝

use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaginatedResult<T> {
    pub items: Vec<T>,
    pub total: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub below_minimum: Option<i64>,
}

/// Códigos estáveis usados para persistir a forma de pagamento do orçamento.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FormaPagamentoCodigo {
    Pix,
    Boleto,
    CartaoCredito,
    CartaoDebito,
    Dinheiro,
    Transferencia,
    ACombinar,
    Outro,
}

impl FormaPagamentoCodigo {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pix => "PIX",
            Self::Boleto => "BOLETO",
            Self::CartaoCredito => "CARTAO_CREDITO",
            Self::CartaoDebito => "CARTAO_DEBITO",
            Self::Dinheiro => "DINHEIRO",
            Self::Transferencia => "TRANSFERENCIA",
            Self::ACombinar => "A_COMBINAR",
            Self::Outro => "OUTRO",
        }
    }

    fn exige_detalhe(self) -> bool {
        matches!(self, Self::Outro)
    }
}

/// Forma de pagamento associada a um orçamento.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FormaPagamento {
    pub codigo: FormaPagamentoCodigo,
    #[serde(default)]
    pub detalhe: Option<String>,
}

/// Normaliza e valida os campos opcionais de pagamento usados em verificações.
pub fn normalize_forma_pagamento(
    codigo: Option<&FormaPagamentoCodigo>,
    detalhe: Option<&str>,
) -> Result<(Option<String>, Option<String>), String> {
    let detalhe = detalhe
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    let Some(codigo) = codigo else {
        if detalhe.is_some() {
            return Err("Código da forma de pagamento é obrigatório quando há detalhe.".to_string());
        }
        return Ok((None, None));
    };

    if codigo.exige_detalhe() && detalhe.is_none() {
        return Err("A forma de pagamento OUTRO exige um detalhe não vazio.".to_string());
    }

    Ok((Some(codigo.as_str().to_string()), detalhe))
}

// ═══════════════════════════════════════════════════════════
// Structs de Entrada (Deserialize — recebidas do frontend)
// ═══════════════════════════════════════════════════════════

/// Input para criar/atualizar equipamento.
/// Espelha `Omit<Equipamento, "id">` do frontend (types/index.ts).
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct EquipamentoInput {
    pub serial_number: String,
    pub patrimonio: Option<String>,
    pub marca: String,
    pub modelo: String,
    pub tipo: String,
    pub status: String,
    pub defeito_relatado: Option<String>,
    pub acessorios: Option<String>,
    pub acessorios_outros: Option<String>,
    pub paginas_impressas: Option<i32>,
    pub tecnologia: Option<String>,
    pub conectividade: Option<String>,
    pub data_entrada: String,
    pub proprietario: Option<String>,
    pub preco_compra: Option<f64>,
    pub preco_venda: Option<f64>,
    pub observacoes: Option<String>,
    pub cliente_id: Option<i32>,
    pub cliente_nome: Option<String>,
    pub cliente_telefone: Option<String>,
    pub cliente_email: Option<String>,
    pub empresa_id: Option<i32>,
    pub responsavel_contato_id: Option<i32>,
    pub responsavel_nome: Option<String>,
    pub responsavel_email: Option<String>,
    pub responsavel_telefone: Option<String>,
    pub prazo_aprovacao: Option<String>,
    pub valor_orcamento: Option<f64>,
    pub atualizado_em: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EquipamentoHistoricoEvento {
    pub tipo: String,
    pub data: String,
    pub data_confiavel: bool,
    pub status_anterior: Option<String>,
    pub status: String,
    pub motivo: String,
    pub autor: Option<String>,
}

#[derive(Debug, Deserialize, Default, Clone)]
#[serde(default)]
pub struct EquipamentoImagemInput {
    pub categoria: String,
    pub filename: String,
    pub mime_type: String,
    pub tamanho_bytes: Option<i32>,
    pub largura: Option<i32>,
    pub altura: Option<i32>,
    pub ordem: Option<i32>,
    pub observacao: Option<String>,
    pub storage_path: String,
}

/// Contato inicial exigido na criação de cliente PJ.
#[derive(Debug, Deserialize, Default, Clone)]
#[serde(default)]
pub struct ContatoInicialInput {
    pub nome: String,
    pub telefone: String,
    pub email: Option<String>,
}

/// Input para criar/atualizar cliente (PF ou PJ).
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct ClienteInput {
    pub empresa_id: Option<i32>,
    pub nome: Option<String>,
    pub tipo_pessoa: Option<String>,
    pub documento: Option<String>,
    pub razao_social: Option<String>,
    pub nome_fantasia: Option<String>,
    pub inscricao_estadual: Option<String>,
    pub cpf_cnpj: Option<String>,
    pub telefone: String,
    pub telefone_secundario: Option<String>,
    pub email: Option<String>,
    pub cep: Option<String>,
    pub endereco: Option<String>,
    pub numero: Option<String>,
    pub complemento: Option<String>,
    pub bairro: Option<String>,
    pub cidade: Option<String>,
    pub uf: Option<String>,
    pub receber_email: Option<bool>,
    pub receber_whatsapp: Option<bool>,
    /// `None` preserva o valor salvo na edição; na criação o padrão é `false`.
    pub exige_ordem_compra: Option<bool>,
    pub observacoes: Option<String>,
    pub atualizado_em: Option<String>,
    /// Usado só na criação; obrigatório para PJ.
    pub contato_inicial: Option<ContatoInicialInput>,
}

/// Input para criar/atualizar produto de estoque.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct ProdutoInput {
    pub codigo: String,
    pub nome: String,
    pub descricao: Option<String>,
    pub categoria: String,
    pub quantidade_estoque: i32,
    pub quantidade_minima: Option<i32>,
    pub quantidade_maxima: Option<i32>,
    pub unidade_medida: Option<String>,
    pub localizacao: Option<String>,
    pub preco_custo: f64,
    pub preco_venda: f64,
    pub margem_lucro: Option<f64>,
    pub marca_original: Option<String>,
    pub tipo_cartucho: Option<String>,
    pub cor: Option<String>,
    pub rendimento: Option<i32>,
    pub modelos_compativeis: Option<String>,
    pub fornecedor_principal: Option<String>,
    pub prazo_entrega: Option<i32>,
    pub atualizado_em: Option<String>,
}

/// Input para criar/atualizar serviço do catálogo.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct ServicoCatalogoInput {
    pub nome: String,
    pub descricao: Option<String>,
    pub preco_padrao: f64,
    pub pecas_sugeridas: Vec<serde_json::Value>,
    pub atualizado_em: Option<String>,
}

/// Input para registrar movimentação de estoque.
#[derive(Debug, Deserialize)]
pub struct MovimentacaoEstoqueInput {
    pub produto_id: i32,
    pub tipo: String,
    pub quantidade: i32,
    pub origem: String,
    pub referencia: Option<String>,
}

/// Input para salvar verificação técnica.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct VerificacaoInput {
    pub equipamento_id: i32,
    pub empresa_id: Option<i32>,
    pub tecnico_nome: String,
    pub problema_relatado: String,
    pub diagnostico: Option<String>,
    pub itens_verificados: Option<String>,
    pub servicos_necessarios: Option<String>,
    pub pecas_necessarias: Option<String>,
    pub custo_estimado_mao_obra: Option<f64>,
    pub custo_estimado_pecas: Option<f64>,
    pub custo_total: Option<f64>,
    pub tempo_estimado: Option<i32>,
    pub concluida: Option<bool>,
    pub observacoes: Option<String>,
    pub forma_pagamento_codigo: Option<FormaPagamentoCodigo>,
    pub forma_pagamento_detalhe: Option<String>,
    /// Confirma auto-aprovação de OS só de garantia (R$ 0,00 → APROVADO).
    pub confirmar_garantia: bool,
    /// Prazo de aprovação (YYYY-MM-DD). Com ele, a verificação concluída já leva a OS para
    /// AGUARDANDO_APROVACAO com `valor_orcamento` = `custo_total`, na mesma transação dos itens.
    pub enviar_para_aprovacao_prazo: Option<String>,
}

/// Input para cadastro e edição de contato de cliente.
#[derive(Debug, Deserialize, Default, Clone)]
#[serde(default)]
pub struct ClienteContatoInput {
    pub empresa_id: i32,
    pub cliente_id: i32,
    pub nome: String,
    pub email: Option<String>,
    pub telefone: Option<String>,
    pub atualizado_em: Option<String>,
    /// Só o diálogo "Quem recebe o orçamento?" liga isto: nome/e-mail de contato com portal ficam como estão.
    #[serde(default)]
    pub preservar_identidade_portal: bool,
}

/// Input da aprovação transacional de um orçamento.
#[derive(Debug, Deserialize, Clone)]
pub struct AprovarOrcamentoInput {
    pub empresa_id: i32,
    pub equipamento_id: i32,
    pub expected_updated_em: String,
    pub pagamento: FormaPagamento,
    pub servicos_aprovados: Vec<String>,
    /// Decisão explícita permite aprovar orçamentos legados sem serviços detalhados.
    #[serde(default)]
    pub aprovado: Option<bool>,
    /// Id da resposta do cliente que a tela mostrava (0/ausente = nenhuma). Se mudou, a aplicação falha.
    #[serde(default)]
    pub resposta_esperada_id: Option<i64>,
    /// Obrigatório para aplicar uma decisão diferente da registrada pelo cliente.
    #[serde(default)]
    pub motivo_divergencia: Option<String>,
}

/// Input para registrar comunicação (email/WhatsApp).
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct ComunicacaoInput {
    pub equipamento_id: i32,
    pub tipo: String,
    pub canal: String,
    pub destinatario: String,
    pub contato: String,
    pub assunto: Option<String>,
    pub mensagem: String,
    pub anexos: Option<String>,
    pub enviado: Option<bool>,
    pub erro: Option<String>,
}

/// Input para configurar SMTP. `Debug` manual: a senha nunca aparece em log.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct SmtpConfigInput {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub from_name: String,
    pub from_email: String,
    pub use_tls: bool,
    pub password: Option<String>,
    pub empresa_atualizado_em: Option<String>,
}

impl std::fmt::Debug for SmtpConfigInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpConfigInput")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("use_tls", &self.use_tls)
            .field("password_informada", &self.password.as_deref().is_some_and(|p| !p.trim().is_empty()))
            .finish_non_exhaustive()
    }
}

/// Campos de uma configuração SMTP sem a senha (só `has_password`).
#[derive(Debug, Serialize, Clone)]
pub struct SmtpConfigPublica {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub from_name: String,
    pub from_email: String,
    pub use_tls: bool,
    pub has_password: bool,
}

/// Config SMTP retornada ao frontend (sem senha). Os campos do topo são os da configuração em
/// uso neste computador (compatível com a tela antiga); `detalhes_origem`, `empresa` e
/// `computador` dizem de onde ela vem e o que existe em cada lugar.
#[derive(Debug, Serialize)]
pub struct SmtpConfigResponse {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub from_name: String,
    pub from_email: String,
    pub use_tls: bool,
    pub has_password: bool,
    pub detalhes_origem: crate::commands::segredos_empresa::DetalhesOrigem,
    pub empresa: Option<SmtpConfigPublica>,
    pub computador: Option<SmtpConfigPublica>,
}

/// Config SMTP armazenada no keyring (com senha). `Debug` manual: a senha nunca aparece em log.
#[derive(Serialize, Deserialize, Clone)]
pub struct SmtpConfigStored {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub from_name: String,
    pub from_email: String,
    pub use_tls: bool,
    pub password: String,
}

impl std::fmt::Debug for SmtpConfigStored {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpConfigStored")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("use_tls", &self.use_tls)
            .finish_non_exhaustive()
    }
}

impl SmtpConfigStored {
    pub fn publica(&self) -> SmtpConfigPublica {
        SmtpConfigPublica {
            host: self.host.clone(),
            port: self.port,
            username: self.username.clone(),
            from_name: self.from_name.clone(),
            from_email: self.from_email.clone(),
            use_tls: self.use_tls,
            has_password: !self.password.is_empty(),
        }
    }
}

/// Anexo enviado por email.
#[derive(Debug, Deserialize)]
pub struct EmailAttachmentInput {
    pub filename: String,
    pub content_type: Option<String>,
    pub bytes: Option<Vec<u8>>,
    pub path: Option<String>,
}

/// Input para envio real de email.
#[derive(Debug, Deserialize)]
pub struct EmailSendInput {
    pub orcamento_equipamento_id: Option<i32>,
    pub equipamento_id: Option<i32>,
    pub destinatario: String,
    pub email: String,
    pub cc: Option<Vec<String>>,
    pub assunto: String,
    pub corpo: String,
    pub corpo_texto: Option<String>,
    pub corpo_html: Option<String>,
    pub anexos: Option<Vec<EmailAttachmentInput>>,
}

/// Input para configurar o provider de WhatsApp.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct WhatsappConfigInput {
    pub provider: String,
    pub api_url: String,
    pub token: Option<String>,
}

/// Configuração de WhatsApp retornada ao frontend (sem token).
#[derive(Debug, Serialize)]
pub struct WhatsappConfigResponse {
    pub provider: String,
    pub api_url: String,
    pub has_token: bool,
}

/// Configuração de WhatsApp armazenada no keyring.
#[derive(Debug, Serialize, Deserialize)]
pub struct WhatsappConfigStored {
    pub provider: String,
    pub api_url: String,
    pub token: String,
}

/// Configuração do Supabase armazenada no keyring.
/// Espelha `SupabaseStorageConfig` do frontend (types/index.ts:666).
#[derive(Debug, Serialize, Deserialize)]
pub struct SupabaseStorageConfig {
    pub supabase_url: String,
    pub supabase_service_key: String,
    #[serde(default)]
    pub empresa_id: Option<String>,
}

/// Input para envio de mensagem de WhatsApp via provider HTTP.
#[derive(Debug, Deserialize)]
pub struct WhatsappSendInput {
    pub contato: String,
    pub mensagem: String,
}

// ═══════════════════════════════════════════════════════════
// Structs de Saída (FromRow + Serialize — enviadas ao frontend)
// ═══════════════════════════════════════════════════════════

/// Equipamento completo retornado ao frontend.
#[derive(Debug, Serialize, FromRow)]
pub struct EquipamentoRow {
    pub id: i32,
    pub empresa_id: Option<i32>,
    pub serial_number: String,
    pub patrimonio: Option<String>,
    pub marca: String,
    pub modelo: String,
    pub tipo: String,
    pub status: Option<String>,
    pub defeito_relatado: Option<String>,
    pub acessorios: Option<String>,
    pub acessorios_outros: Option<String>,
    pub paginas_impressas: Option<i32>,
    pub tecnologia: Option<String>,
    pub conectividade: Option<String>,
    pub data_entrada: String,
    pub proprietario: Option<String>,
    pub preco_compra: Option<f64>,
    pub preco_venda: Option<f64>,
    pub observacoes: Option<String>,
    pub cliente_id: Option<i32>,
    pub cliente_nome: Option<String>,
    pub cliente_documento: Option<String>,
    pub cliente_telefone: Option<String>,
    pub cliente_email: Option<String>,
    pub responsavel_contato_id: Option<i32>,
    pub responsavel_nome: Option<String>,
    pub responsavel_email: Option<String>,
    pub responsavel_telefone: Option<String>,
    pub prazo_aprovacao: Option<String>,
    pub data_aprovacao: Option<String>,
    pub data_reprovacao: Option<String>,
    pub data_verificacao: Option<String>,
    pub data_pronto: Option<String>,
    pub data_saida: Option<String>,
    pub valor_orcamento: Option<f64>,
    pub valor_final: Option<f64>,
    /// Última resposta do cliente ainda não aplicada pela equipe; só em AGUARDANDO_APROVACAO.
    pub resposta_cliente: Option<String>,
    /// Situação da `resposta_cliente`: `EM_CORRECAO` (cliente ainda pode mudar), `PROCESSANDO`
    /// (efetivação automática a caminho), `PENDENTE_EQUIPE` (efetivação falhou) ou `AGUARDANDO_EQUIPE`.
    pub resposta_cliente_situacao: Option<String>,
    pub criado_em: Option<String>,
    pub atualizado_em: Option<String>,
    /// Técnico da verificação mais recente (vem do EQUIPAMENTO_SELECT; ausente em SELECTs próprios).
    #[sqlx(default)]
    pub tecnico_nome: Option<String>,
    /// Ordem deste atendimento entre os registros com o mesmo número de série (1 = primeiro).
    #[sqlx(default)]
    pub ciclo_serial: Option<i32>,
    /// Forma de pagamento combinada na verificação mais recente (mostrada no Balcão).
    #[sqlx(default)]
    pub forma_pagamento_codigo: Option<String>,
}

/// Quantos equipamentos há em cada status, já com busca e técnico aplicados.
#[derive(Debug, Serialize, FromRow)]
pub struct ContagemStatusRow {
    pub status: String,
    pub total: i64,
}

#[derive(Debug, Serialize, FromRow)]
pub struct EquipamentoImagemRow {
    pub id: i32,
    pub equipamento_id: i32,
    pub categoria: String,
    pub filename: String,
    pub mime_type: String,
    pub tamanho_bytes: i32,
    pub largura: Option<i32>,
    pub altura: Option<i32>,
    pub ordem: i32,
    pub observacao: Option<String>,
    pub storage_path: String,
    pub criado_em: Option<String>,
    pub atualizado_em: Option<String>,
}

/// Cliente completo retornado ao frontend (PF/PJ).
#[derive(Debug, Serialize, FromRow)]
pub struct ClienteRow {
    pub id: i32,
    pub empresa_id: Option<i32>,
    pub nome: Option<String>,
    pub tipo_pessoa: Option<String>,
    pub documento: Option<String>,
    pub razao_social: Option<String>,
    pub nome_fantasia: Option<String>,
    pub inscricao_estadual: Option<String>,
    pub cpf_cnpj: Option<String>,
    /// Nulo desde a migração 0011. `String` faz o sqlx falhar a lista inteira.
    pub telefone: Option<String>,
    pub telefone_secundario: Option<String>,
    pub email: Option<String>,
    pub cep: Option<String>,
    pub endereco: Option<String>,
    pub numero: Option<String>,
    pub complemento: Option<String>,
    pub bairro: Option<String>,
    pub cidade: Option<String>,
    pub uf: Option<String>,
    pub receber_email: Option<bool>,
    pub receber_whatsapp: Option<bool>,
    pub exige_ordem_compra: Option<bool>,
    pub observacoes: Option<String>,
    pub ativo: Option<bool>,
    pub criado_em: Option<String>,
    pub atualizado_em: Option<String>,
    /// Contato que fez o cliente aparecer na busca. Só vem preenchido em `listar_clientes` e
    /// `listar_clientes_paginados` com busca. `default` é obrigatório: sem ele, `buscar_cliente` quebra.
    #[sqlx(default)]
    pub contato_encontrado: Option<String>,
    /// Contato da OS mais recente (ou o primeiro ativo). Só na lista.
    #[sqlx(default)]
    pub contato_principal: Option<String>,
    /// OS não entregues nem abandonadas. Só na lista.
    #[sqlx(default)]
    pub os_abertas: Option<i64>,
    /// Data de entrada da OS mais recente. Só na lista.
    #[sqlx(default)]
    pub ultimo_atendimento: Option<String>,
}

/// Quantos clientes cada filtro da lista mostra, já com a busca aplicada.
#[derive(Debug, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ContagemClientes {
    pub todos: i64,
    pub empresas: i64,
    pub pessoas: i64,
    pub com_os_aberta: i64,
    pub portal_ativo: i64,
}

/// Números do painel do cliente. `faturado` só vem para quem tem VIEW_EXPENSES.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumoCliente {
    pub os_abertas: i64,
    pub no_ano: i64,
    pub faturado: Option<f64>,
}

/// Produto completo retornado ao frontend.
#[derive(Debug, Serialize, FromRow)]
pub struct ProdutoRow {
    pub id: i32,
    pub codigo: String,
    pub nome: String,
    pub descricao: Option<String>,
    pub categoria: String,
    pub quantidade_estoque: Option<i32>,
    pub quantidade_minima: Option<i32>,
    pub quantidade_maxima: Option<i32>,
    pub unidade_medida: Option<String>,
    pub localizacao: Option<String>,
    pub preco_custo: Option<f64>,
    pub preco_venda: Option<f64>,
    pub margem_lucro: Option<f64>,
    pub marca_original: Option<String>,
    pub tipo_cartucho: Option<String>,
    pub cor: Option<String>,
    pub rendimento: Option<i32>,
    pub modelos_compativeis: Option<String>,
    pub fornecedor_principal: Option<String>,
    pub prazo_entrega: Option<i32>,
    pub ativo: Option<bool>,
    pub criado_em: Option<String>,
    pub atualizado_em: Option<String>,
    /// Última movimentação do item: preenchida só na listagem paginada, por uma segunda consulta.
    #[sqlx(default)]
    pub ultima_mov_tipo: Option<String>,
    #[sqlx(default)]
    pub ultima_mov_origem: Option<String>,
    #[sqlx(default)]
    pub ultima_mov_referencia: Option<String>,
    #[sqlx(default)]
    pub ultima_mov_data: Option<String>,
}

/// Quantos itens ativos há em uma categoria de estoque.
#[derive(Debug, Serialize, Deserialize, FromRow)]
pub struct ContagemCategoriaEstoque {
    pub categoria: String,
    pub total: i64,
}

/// Números do topo de Insumos e peças.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumoEstoque {
    pub total_itens: i64,
    pub por_categoria: Vec<ContagemCategoriaEstoque>,
    pub abaixo_minimo: i64,
    /// OS paradas em "Aguardando peça".
    pub aguardando_peca: i64,
    /// Soma de saldo × preço de custo; só para quem pode consultar despesas.
    pub valor_estoque: Option<f64>,
    pub saidas_mes: i64,
    /// Saídas do mês feitas pela manutenção de uma OS.
    pub saidas_mes_os: i64,
    /// Orçamentos de insumos em rascunho, enviados ou aprovados (ainda não entregues).
    pub orcamentos_abertos: i64,
    pub orcamentos_por_status: Vec<ContagemStatusOrcamento>,
}

/// Quantos orçamentos de insumos há em cada situação.
#[derive(Debug, Serialize, Deserialize, FromRow)]
pub struct ContagemStatusOrcamento {
    pub status: String,
    pub total: i64,
}

/// Serviço padrão retornado ao frontend para seleção na verificação técnica.
#[derive(Debug, Serialize, FromRow)]
pub struct ServicoCatalogoRow {
    pub id: i32,
    pub nome: String,
    pub descricao: Option<String>,
    pub preco_padrao: Option<f64>,
    pub pecas_sugeridas: serde_json::Value,
    pub ativo: Option<bool>,
    pub criado_em: Option<String>,
    pub atualizado_em: Option<String>,
}

/// Verificação técnica completa retornada ao frontend.
#[derive(Debug, Serialize, FromRow)]
pub struct VerificacaoRow {
    pub id: i32,
    pub equipamento_id: i32,
    pub empresa_id: Option<i32>,
    pub servicos_orcamento_original: Option<serde_json::Value>,
    pub decisoes_servicos: serde_json::Value,
    pub tecnico_nome: String,
    pub data_inicio: Option<String>,
    pub data_fim: Option<String>,
    pub problema_relatado: String,
    pub diagnostico: Option<String>,
    pub itens_verificados: Option<String>,
    pub servicos_necessarios: Option<String>,
    pub pecas_necessarias: Option<String>,
    pub custo_estimado_mao_obra: Option<f64>,
    pub custo_estimado_pecas: Option<f64>,
    pub custo_total: Option<f64>,
    pub tempo_estimado: Option<i32>,
    pub concluida: Option<bool>,
    pub observacoes: Option<String>,
    pub forma_pagamento_codigo: Option<String>,
    pub forma_pagamento_detalhe: Option<String>,
}

/// Contato ativo/inativo pertencente a um cliente e empresa.
#[derive(Debug, Serialize, FromRow, Clone)]
pub struct ClienteContato {
    pub id: i32,
    pub empresa_id: i32,
    pub cliente_id: i32,
    pub nome: String,
    pub email: Option<String>,
    pub telefone: Option<String>,
    pub ativo: bool,
    /// `NENHUM`, `ACOMPANHAR` ou `DECIDIR` (Portal das Impressoras do Cliente).
    pub portal_acesso: String,
    /// Quando o operador definiu a senha do portal (`None` = sem senha). O hash nunca sai do banco.
    pub portal_senha_definida_em: Option<String>,
    pub criado_em: String,
    pub atualizado_em: String,
}

/// Comunicação completa retornada ao frontend.
#[derive(Debug, Serialize, FromRow)]
pub struct ComunicacaoRow {
    pub id: i32,
    pub empresa_id: Option<i32>,
    pub equipamento_id: i32,
    pub tipo: String,
    pub canal: String,
    pub destinatario: String,
    pub contato: String,
    pub assunto: Option<String>,
    pub mensagem: String,
    pub anexos: Option<String>,
    pub enviado: Option<bool>,
    pub data_envio: Option<String>,
    pub erro: Option<String>,
    pub criado_em: Option<String>,
}

/// Resultado do registro de uma nova empresa (multi-tenant).
#[derive(Debug, Serialize)]
pub struct RegistroEmpresaResult {
    pub empresa_id: i32,
    pub status: String,
    pub mensagem: String,
}

/// Resultado do login de empresa (multi-tenant).
#[derive(Debug, Serialize)]
pub struct LoginEmpresaResult {
    pub empresa_id: i32,
    pub nome: String,
    pub status: String,
}

// ═══════════════════════════════════════════════════════════
// SQL SELECT base para cada entidade (com casts de tipo)
// ═══════════════════════════════════════════════════════════

pub const EQUIPAMENTO_SELECT: &str = "
    SELECT id, empresa_id, serial_number, patrimonio, marca, modelo, tipo, status,
           defeito_relatado, acessorios, acessorios_outros,
           paginas_impressas, tecnologia, conectividade, data_entrada, proprietario,
           preco_compra::FLOAT8 as preco_compra, preco_venda::FLOAT8 as preco_venda,
           observacoes, cliente_id, cliente_nome,
           (SELECT COALESCE(c.documento, c.cpf_cnpj)
              FROM clientes c
             WHERE c.id = equipamentos.cliente_id
               AND c.empresa_id IS NOT DISTINCT FROM equipamentos.empresa_id) AS cliente_documento,
           cliente_telefone, cliente_email,
           responsavel_contato_id, responsavel_nome, responsavel_email, responsavel_telefone,
           prazo_aprovacao, data_aprovacao, data_reprovacao, data_verificacao,
           data_pronto, data_saida,
           COALESCE(
               valor_orcamento,
               (
                   SELECT v.custo_total
                   FROM verificacoes v
                   WHERE v.equipamento_id = equipamentos.id
                   ORDER BY v.id DESC
                   LIMIT 1
               )
           )::FLOAT8 as valor_orcamento,
           valor_final::FLOAT8 as valor_final,
           -- Resposta do cliente ao orçamento ainda não aplicada pela equipe (APROVAR, RECUSAR ou DESFEITA).
           CASE WHEN equipamentos.status = 'AGUARDANDO_APROVACAO' THEN (
               SELECT r.decisao
                 FROM orcamento_respostas r
                 JOIN orcamento_versoes v ON v.id = r.versao_id AND v.empresa_id = r.empresa_id
                WHERE r.equipamento_id = equipamentos.id
                  AND r.empresa_id = equipamentos.empresa_id
                  AND v.encerrada_em IS NULL
                  AND NOT EXISTS (
                      SELECT 1 FROM orcamento_respostas aplicada
                       WHERE aplicada.versao_id = v.id AND aplicada.aplicada_em IS NOT NULL
                  )
                ORDER BY r.id DESC
                LIMIT 1
           ) END AS resposta_cliente,
           CASE WHEN equipamentos.status = 'AGUARDANDO_APROVACAO' THEN (
               SELECT autoos_portal_estado_resposta(r.origem, r.decisao, r.registrada_em, r.aplicada_em,
                                                    r.efetivacao_falhou_em, FALSE)
                 FROM orcamento_respostas r
                 JOIN orcamento_versoes v ON v.id = r.versao_id AND v.empresa_id = r.empresa_id
                WHERE r.equipamento_id = equipamentos.id
                  AND r.empresa_id = equipamentos.empresa_id
                  AND v.encerrada_em IS NULL
                  AND NOT EXISTS (
                      SELECT 1 FROM orcamento_respostas aplicada
                       WHERE aplicada.versao_id = v.id AND aplicada.aplicada_em IS NOT NULL
                  )
                ORDER BY r.id DESC
                LIMIT 1
           ) END AS resposta_cliente_situacao,
           criado_em::TEXT as criado_em, atualizado_em::TEXT as atualizado_em,
           (
               SELECT NULLIF(TRIM(v.tecnico_nome), '')
                 FROM verificacoes v
                WHERE v.equipamento_id = equipamentos.id
                ORDER BY v.id DESC
                LIMIT 1
           ) AS tecnico_nome,
           (
               SELECT COUNT(*)::INT4
                 FROM equipamentos ciclo
                WHERE ciclo.empresa_id IS NOT DISTINCT FROM equipamentos.empresa_id
                  AND LOWER(ciclo.serial_number) = LOWER(equipamentos.serial_number)
                  AND ciclo.id <= equipamentos.id
           ) AS ciclo_serial,
           (
               SELECT v.forma_pagamento_codigo
                 FROM verificacoes v
                WHERE v.equipamento_id = equipamentos.id
                ORDER BY v.id DESC
                LIMIT 1
           ) AS forma_pagamento_codigo
    FROM equipamentos";

    pub const EQUIPAMENTO_IMAGEM_SELECT: &str = "
        SELECT id, equipamento_id, categoria, filename, mime_type,
            tamanho_bytes, largura, altura, ordem, observacao, storage_path,
            criado_em::TEXT as criado_em, atualizado_em::TEXT as atualizado_em
        FROM equipamento_imagens";

// ═══════════════════════════════════════════════════════════════
// Structs de Gastos
// ═══════════════════════════════════════════════════════════════

/// Input para criar/atualizar gasto fixo.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct GastoFixoInput {
    pub nome: String,
    pub valor: f64,
    pub vencimento_dia: Option<i32>,
    pub categoria: String,
    pub ativo: Option<bool>,
}

/// Input para criar gasto variável.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct GastoVariavelInput {
    pub descricao: String,
    pub valor: f64,
    pub data: String,
    pub categoria: String,
    pub nota: Option<String>,
    pub referencia_id: Option<i32>,
}

/// `FLOAT8` vindo de um `json_agg` do PostgreSQL: número, ou `"NaN"`/`"Infinity"`/`"-Infinity"`
/// (o `to_json` põe os não finitos entre aspas), ou `null`. Não finito e nulo viram NaN, que o
/// serde devolve ao frontend como `null`, igual à leitura linha a linha.
pub(crate) fn f64_do_json<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::Number(numero) => numero.as_f64().unwrap_or(f64::NAN),
        serde_json::Value::String(texto) => texto.parse::<f64>().unwrap_or(f64::NAN),
        _ => f64::NAN,
    })
}

/// Gasto fixo completo retornado ao frontend.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct GastoFixoRow {
    pub id: i32,
    pub nome: String,
    #[serde(deserialize_with = "f64_do_json")]
    pub valor: f64,
    pub vencimento_dia: Option<i32>,
    pub categoria: String,
    pub ativo: Option<bool>,
    pub criado_em: Option<String>,
    pub atualizado_em: Option<String>,
}

/// Gasto variável completo retornado ao frontend.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct GastoVariavelRow {
    pub id: i32,
    pub descricao: String,
    #[serde(deserialize_with = "f64_do_json")]
    pub valor: f64,
    pub data: String,
    pub categoria: String,
    pub nota: Option<String>,
    pub referencia_id: Option<i32>,
    pub criado_em: Option<String>,
    pub atualizado_em: Option<String>,
}


pub const GASTO_FIXO_SELECT: &str = "
    SELECT id, nome,
           valor::FLOAT8 as valor,
           vencimento_dia, categoria, ativo,
           criado_em::TEXT as criado_em, atualizado_em::TEXT as atualizado_em
    FROM gastos_fixos";

pub const GASTO_VARIAVEL_SELECT: &str = "
    SELECT id, descricao,
           valor::FLOAT8 as valor,
           data::TEXT as data,
           categoria, nota, referencia_id,
           criado_em::TEXT as criado_em, atualizado_em::TEXT as atualizado_em
    FROM gastos_variaveis";

pub const CLIENTE_SELECT: &str = "
    SELECT id, empresa_id, nome, tipo_pessoa, documento, razao_social, nome_fantasia,
           inscricao_estadual, cpf_cnpj, telefone, telefone_secundario, email,
           cep, endereco, numero, complemento, bairro, cidade, uf,
           receber_email, receber_whatsapp, exige_ordem_compra, observacoes, ativo,
           criado_em::TEXT as criado_em, atualizado_em::TEXT as atualizado_em
    FROM clientes";

/// Mesma lista de colunas de `CLIENTE_SELECT`, sem `SELECT` e sem `FROM`.
pub const CLIENTE_COLUNAS: &str = "id, empresa_id, nome, tipo_pessoa, documento, razao_social, nome_fantasia,
           inscricao_estadual, cpf_cnpj, telefone, telefone_secundario, email,
           cep, endereco, numero, complemento, bairro, cidade, uf,
           receber_email, receber_whatsapp, exige_ordem_compra, observacoes, ativo,
           criado_em::TEXT as criado_em, atualizado_em::TEXT as atualizado_em";

pub const PRODUTO_SELECT: &str = "
    SELECT id, codigo, nome, descricao, categoria,
           quantidade_estoque, quantidade_minima, quantidade_maxima,
           unidade_medida, localizacao,
           preco_custo::FLOAT8 as preco_custo, preco_venda::FLOAT8 as preco_venda,
           margem_lucro::FLOAT8 as margem_lucro,
           marca_original, tipo_cartucho, cor, rendimento, modelos_compativeis,
           fornecedor_principal, prazo_entrega, ativo,
           criado_em::TEXT as criado_em, atualizado_em::TEXT as atualizado_em
    FROM produtos";

pub const SERVICO_CATALOGO_SELECT: &str = "
    SELECT id, nome, descricao, preco_padrao::FLOAT8 as preco_padrao,
           pecas_sugeridas,
           ativo, criado_em::TEXT as criado_em, atualizado_em::TEXT as atualizado_em
    FROM servicos_catalogo";

pub const VERIFICACAO_SELECT: &str = "
    SELECT id, equipamento_id, empresa_id, tecnico_nome,
           servicos_orcamento_original,
           COALESCE((SELECT jsonb_agg(jsonb_build_object('servico_id', d.servico_id, 'decisao', d.decisao))
                     FROM orcamento_servicos_decisao d WHERE d.verificacao_id = verificacoes.id), '[]'::jsonb) as decisoes_servicos,
           data_inicio::TEXT as data_inicio, data_fim::TEXT as data_fim,
           problema_relatado, diagnostico,
           itens_verificados, servicos_necessarios, pecas_necessarias,
           custo_estimado_mao_obra::FLOAT8 as custo_estimado_mao_obra,
           custo_estimado_pecas::FLOAT8 as custo_estimado_pecas,
           custo_total::FLOAT8 as custo_total,
           tempo_estimado, concluida, observacoes,
           forma_pagamento_codigo, forma_pagamento_detalhe
    FROM verificacoes";

pub const CLIENTE_CONTATO_SELECT: &str = "
    SELECT id, empresa_id, cliente_id, nome, email, telefone, ativo, portal_acesso,
           portal_senha_definida_em::TEXT AS portal_senha_definida_em,
           criado_em::TEXT as criado_em, atualizado_em::TEXT as atualizado_em
    FROM cliente_contatos";

pub const COMUNICACAO_SELECT: &str = "
    SELECT id, empresa_id, equipamento_id, tipo, canal, destinatario, contato,
           assunto, mensagem, anexos, enviado,
           data_envio::TEXT as data_envio, erro,
           criado_em::TEXT as criado_em
    FROM comunicacoes";

#[cfg(test)]
mod tests {
    use super::{normalize_forma_pagamento, FormaPagamentoCodigo};

    #[test]
    fn normalizes_supported_payment_codes() {
        let (codigo, detalhe) = normalize_forma_pagamento(
            Some(&FormaPagamentoCodigo::CartaoCredito),
            Some("  "),
        )
        .expect("código conhecido deve ser aceito");

        assert_eq!(codigo.as_deref(), Some("CARTAO_CREDITO"));
        assert_eq!(detalhe, None);
    }

    #[test]
    fn requires_non_blank_detail_for_outro() {
        assert!(normalize_forma_pagamento(Some(&FormaPagamentoCodigo::Outro), Some("  ")).is_err());
        assert_eq!(
            normalize_forma_pagamento(Some(&FormaPagamentoCodigo::Outro), Some("  Contrato  "))
                .expect("detalhe preenchido deve ser aceito"),
            (Some("OUTRO".to_string()), Some("Contrato".to_string()))
        );
    }

    #[test]
    fn rejects_detail_without_payment_code() {
        assert!(normalize_forma_pagamento(None, Some("sem código")).is_err());
        assert_eq!(normalize_forma_pagamento(None, None).unwrap(), (None, None));
    }
}
