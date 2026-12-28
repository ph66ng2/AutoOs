/**
 * ╔══════════════════════════════════════════════════════════════╗
 * ║  types/index.ts — Definições Centrais de Tipos e Constantes ║
 * ╠══════════════════════════════════════════════════════════════╣
 * ║  Arquivo central de tipagem do projeto AutoOS.               ║
 * ║  TODAS as interfaces, enums e constantes ficam aqui.         ║
 * ║                                                              ║
 * ║  USADO POR (todos os arquivos do projeto):                   ║
 * ║  - src/lib/db.ts (tipagem dos métodos invoke)                ║
 * ║  - src/lib/validations.ts (schemas Zod usam os tipos)        ║
 * ║  - src/hooks/* (todos os hooks retornam esses tipos)         ║
 * ║  - src/pages/* (Equipamentos, Clientes, Insumos, Dashboard) ║
 * ║  - src/components/* (ClienteSelector, VerificacaoTecnica...) ║
 * ║  - src/lib/whatsapp-service.ts, email-service.ts             ║
 * ║                                                              ║
 * ║  ESPELHA as structs Rust em src-tauri/src/commands.rs        ║
 * ╚══════════════════════════════════════════════════════════════╝
 */

// ─── Status de Equipamento ──────────────────────────────
/**
 * Enum de 12 status do fluxo de manutenção.
 * Fluxo principal: RECEBIDO → EM_VERIFICACAO → VERIFICADO →
 *   AGUARDANDO_APROVACAO → APROVADO → EM_MANUTENCAO → PRONTO → ENTREGUE
 * Fluxos alternativos: REPROVADO, AGUARDANDO_PECA, ORCAMENTO_VENCIDO, ABANDONADO
 *
 * Conecta-se a: STATUS_LABELS, STATUS_COLORS, getProximosStatus() em Equipamentos.tsx
 */
export const STATUS_EQUIPAMENTO = {
  RECEBIDO: "RECEBIDO",
  EM_VERIFICACAO: "EM_VERIFICACAO",
  VERIFICADO: "VERIFICADO",
  AGUARDANDO_APROVACAO: "AGUARDANDO_APROVACAO",
  APROVADO: "APROVADO",
  REPROVADO: "REPROVADO",
  EM_MANUTENCAO: "EM_MANUTENCAO",
  AGUARDANDO_PECA: "AGUARDANDO_PECA",
  PRONTO: "PRONTO",
  ENTREGUE: "ENTREGUE",
  ORCAMENTO_VENCIDO: "ORCAMENTO_VENCIDO",
  ABANDONADO: "ABANDONADO",
} as const;

/** Tipo union de todos os valores de STATUS_EQUIPAMENTO */
export type StatusEquipamento = (typeof STATUS_EQUIPAMENTO)[keyof typeof STATUS_EQUIPAMENTO];

/** Códigos persistidos de forma de pagamento. Mantidos iguais ao contrato Rust/Supabase. */
export const FORMA_PAGAMENTO_CODIGOS = [
  "PIX",
  "BOLETO",
  "CARTAO_CREDITO",
  "CARTAO_DEBITO",
  "DINHEIRO",
  "TRANSFERENCIA",
  "A_COMBINAR",
  "OUTRO",
] as const;

export type FormaPagamentoCodigo = (typeof FORMA_PAGAMENTO_CODIGOS)[number];

export interface FormaPagamento {
  codigo: FormaPagamentoCodigo;
  detalhe?: string | null;
}

/** Rótulos legíveis em PT-BR para cada status. Usado em StatusBadge (Equipamentos.tsx, Clientes.tsx) */
export const STATUS_LABELS: Record<StatusEquipamento, string> = {
  RECEBIDO: "Recebido",
  EM_VERIFICACAO: "Em Verificação",
  VERIFICADO: "Verificado",
  AGUARDANDO_APROVACAO: "Aguardando Aprovação",
  APROVADO: "Aprovado",
  REPROVADO: "Reprovado",
  EM_MANUTENCAO: "Em Manutenção",
  AGUARDANDO_PECA: "Aguardando Peça",
  PRONTO: "Pronto",
  ENTREGUE: "Entregue",
  ORCAMENTO_VENCIDO: "Orçamento Vencido",
  ABANDONADO: "Abandonado",
};

/** Classes CSS Tailwind de cor para cada status. Usado em StatusBadge (Equipamentos.tsx, Clientes.tsx) */
// Uma família de cor por status (src/lib/status-familia.ts); o teste de lá garante que batem.
export const STATUS_COLORS: Record<StatusEquipamento, string> = {
  RECEBIDO: "bg-status-neutral-bg text-status-neutral",
  EM_VERIFICACAO: "bg-status-work-bg text-status-work",
  VERIFICADO: "bg-status-work-bg text-status-work",
  AGUARDANDO_APROVACAO: "bg-status-wait-bg text-status-wait",
  APROVADO: "bg-status-work-bg text-status-work",
  REPROVADO: "bg-status-bad-bg text-status-bad",
  EM_MANUTENCAO: "bg-status-work-bg text-status-work",
  AGUARDANDO_PECA: "bg-status-wait-bg text-status-wait",
  PRONTO: "bg-status-ok-bg text-status-ok",
  ENTREGUE: "bg-status-neutral-bg text-status-neutral",
  ORCAMENTO_VENCIDO: "bg-status-bad-bg text-status-bad",
  ABANDONADO: "bg-status-neutral-bg text-status-neutral",
};

// ─── Interfaces ─────────────────────────────────────────

/**
 * Equipamento em manutenção. Espelha a struct Rust `Equipamento` em commands.rs
 * e a tabela PostgreSQL `equipamentos` (migrações em src-tauri/migrations).
 *
 * Usado por: useEquipamentos hook, Equipamentos.tsx, ClienteSelector.tsx,
 *            WhatsAppService, EmailService, useStatusEquipamento
 */
export interface Equipamento {
  id?: number;
  empresa_id?: number;
  serial_number: string;
  patrimonio?: string;
  marca: string;
  modelo: string;
  tipo: string;
  status: string;
  defeito_relatado?: string;
  acessorios?: string;
  acessorios_outros?: string;
  paginas_impressas?: number;
  tecnologia?: string;
  conectividade?: string;
  data_entrada: string;
  proprietario?: string;
  preco_compra?: number;
  preco_venda?: number;
  observacoes?: string;
  // Dados do cliente
  cliente_id?: number;
  cliente_nome?: string;
  cliente_documento?: string;
  cliente_telefone?: string;
  cliente_email?: string;
  responsavel_contato_id?: number;
  responsavel_nome?: string;
  responsavel_email?: string;
  responsavel_telefone?: string;
  // Controle de orçamento e datas
  prazo_aprovacao?: string;
  data_aprovacao?: string;
  data_reprovacao?: string;
  data_verificacao?: string;
  data_pronto?: string;
  data_saida?: string;
  valor_orcamento?: number;
  valor_final?: number;
  /** Última resposta do cliente ao orçamento que a equipe ainda não aplicou (só em AGUARDANDO_APROVACAO). */
  resposta_cliente?: "APROVAR" | "RECUSAR" | "DESFEITA" | null;
  /** EM_CORRECAO: cliente ainda pode mudar; PROCESSANDO: efetivação automática; PENDENTE_EQUIPE: efetivação falhou. */
  resposta_cliente_situacao?: "EM_CORRECAO" | "PROCESSANDO" | "PENDENTE_EQUIPE" | "AGUARDANDO_EQUIPE" | null;
  // Auditoria
  criado_em?: string;
  atualizado_em?: string;
  /** Técnico da verificação mais recente (só leitura, vem da lista). */
  tecnico_nome?: string | null;
  /** Ordem deste atendimento entre os registros com a mesma série (1 = primeiro). */
  ciclo_serial?: number | null;
  /** Forma de pagamento da verificação mais recente (só leitura). */
  forma_pagamento_codigo?: FormaPagamentoCodigo | null;
}

export interface AparelhoHistorico {
  chave: string;
  marca: string;
  modelo: string;
  serial: string;
  passagens: number;
  servicos_feitos: number;
  ultima_movimentacao: string;
  status_atual: string;
}

export interface PaginaHistoricoCliente {
  nome: string;
  total_aparelhos: number;
  total_os: number;
  total_servicos: number;
  total_filtrado: number;
  pagina: number;
  por_pagina: number;
  aparelhos: AparelhoHistorico[];
}

export interface PaginaPassagensCliente {
  total: number;
  pagina: number;
  por_pagina: number;
  passagens: Array<Pick<Equipamento, "data_entrada" | "data_saida" | "status" | "defeito_relatado"> & { id: number }>;
}

/** Evento cronológico exibido no histórico operacional do equipamento. */
export interface EquipamentoHistoricoEvento {
  tipo: "ETAPA" | "MUDANCA_STATUS" | "CORRECAO_STATUS";
  data: string;
  data_confiavel?: boolean;
  status_anterior?: string;
  status: string;
  motivo: string;
  autor?: string;
}

export interface PublicStatusLinkInfo {
  status: "ativo" | "expirado" | "revogado";
  createdAt?: string | null;
  expiresAt?: string | null;
  lastAccessAt?: string | null;
}

export interface PublicStatusLinkCreated {
  url: string;
  expiresAt: string;
}

export type DecisaoOrcamento = "APROVAR" | "RECUSAR" | "DESFEITA";

export interface RespostaOrcamentoInfo {
  id: number;
  /** PORTAL_CLIENTE: contato autorizado no Portal do Cliente. PORTAL (link de decisão) e EQUIPE ficaram só no histórico. */
  origem: "PORTAL" | "EQUIPE" | "PORTAL_CLIENTE";
  decisao: DecisaoOrcamento;
  registradaEm: string;
  registradaPor?: string | null;
  motivo?: string | null;
  aplicadaEm?: string | null;
  contato?: string | null;
  aplicadaPeloSistema?: boolean;
  efetivacaoErro?: string | null;
  efetivacaoFalhouEm?: string | null;
  /** Ordem de compra informada pelo cliente ao aprovar no portal. */
  ordemCompra?: string | null;
}

/** `os_aberta` é enfileirado pelo backend ao criar a OS (só envio central com Cloud API). */
export type TipoEnvioWhatsapp = "orcamento_informativo" | "equipamento_pronto" | "os_aberta";

export type EstadoEnvioWhatsapp =
  | "ENFILEIRADA"
  | "ENVIADA"
  | "FALHOU"
  | "INCERTA"
  | "EM_ANDAMENTO"
  | "JA_SOLICITADO"
  | "REQUER_CONFIRMACAO";

/** Resposta do comando central de envio. `ENVIADA` significa aceita pelo provedor, não entregue. */
export interface ResultadoEnvioWhatsapp {
  pedidoId?: number | null;
  tentativaId?: number | null;
  estado: EstadoEnvioWhatsapp;
  ultimoEstado?: string | null;
  mensagem?: string | null;
  senhaRetida?: boolean;
}

export interface DestinatarioOrcamento {
  contatoId: number | null;
  nome: string;
  telefone: string | null;
  email: string | null;
  clienteNome: string;
  clienteDocumento: string;
  origem: "RESPONSAVEL" | "CONTATO" | "CLIENTE";
  portalAcesso: "NENHUM" | "ACOMPANHAR" | "DECIDIR" | null;
  temSenha: boolean;
  usouSenhaAtual: boolean;
  precisaContato: boolean;
}

export interface PreparoAcessoPortal {
  destinatario: DestinatarioOrcamento;
  portalAtivo: boolean;
  credenciais: { usuario: string; senha: string } | null;
  senhaExistente: boolean;
  acessoConcedido: boolean;
}

export interface ContatoInicialInput {
  nome: string;
  telefone: string;
  email?: string | null;
}

export interface EnvioManualOrcamento {
  destinatario: DestinatarioOrcamento;
  assunto: string;
  texto: string;
  temSenha: boolean;
  podeGerarNovaSenha: boolean;
  equipamentoId: number;
}

export interface SolicitarEnvioWhatsappInput {
  equipamento_id: number;
  tipo: TipoEnvioWhatsapp;
  /** Senha do portal gerada na sessão; segue só no pedido e não é registrada. */
  senha_portal?: string;
  /** Gesto explícito do operador: cria outra tentativa do mesmo pedido. */
  reenvio_manual?: boolean;
  /** Confirma que uma tentativa de resultado incerto pode ser repetida. */
  confirmar_incerto?: boolean;
}

export interface SolicitacaoOrcamentoInfo {
  id: number;
  /** DUVIDA com o link aberto; MUDANCA depois da decisão aplicada; NEGOCIAR pelo Portal do Cliente. */
  tipo: "DUVIDA" | "MUDANCA" | "NEGOCIAR";
  mensagem: string;
  criadaEm: string;
  tratadaEm?: string | null;
  contato?: string | null;
  /** Telefone e e-mail que o cliente deixou na solicitação para retorno. */
  contatoTelefone?: string | null;
  contatoEmail?: string | null;
}

export interface PecaBaixadaInfo {
  produtoId: number;
  nome: string;
  quantidade: number;
}

/** O que a aprovação/recusa fez e se a decisão pode ser corrigida (e de que modo). */
export interface AnaliseCorrecaoDecisao {
  status: string;
  podeCorrigir: boolean;
  bloqueios: string[];
  /** O orçamento foi alterado depois da decisão (ajuste anterior à decisão não conta). */
  ajustadoAposDecisao: boolean;
  permiteRestaurar: boolean;
  permiteManter: boolean;
  pagamentoCodigo?: string | null;
  pagamentoDetalhe?: string | null;
  valorAtual?: number | null;
  valorOriginal?: number | null;
  pecasBaixadas: PecaBaixadaInfo[];
  totalBaixado: number;
  exigeDecisaoEstoque: boolean;
}

/** Orçamento já aprovado e alterado: segue aprovado ou pede nova aprovação ao cliente. */
export type ModoAjusteAprovado = "SEM_NOVA_APROVACAO" | "NOVA_APROVACAO";

/** Escolhas do operador ao salvar a alteração do orçamento. */
export interface OpcoesAjusteOrcamento {
  modoAprovado?: ModoAjusteAprovado;
  /** Confirma a devolução ao estoque das peças já baixadas (nova aprovação). */
  devolverEstoque?: boolean;
  /** Confirma que a nova versão anula a resposta do cliente ainda não aplicada. */
  confirmarRespostaPendente?: boolean;
  /** Confirma auto-aprovação de OS só de garantia (R$ 0,00 → APROVADO). */
  confirmarGarantia?: boolean;
}

export interface RespostaPendenteAjuste {
  decisao: "APROVAR" | "RECUSAR";
  contato?: string | null;
  registradaEm: string;
}

/** O que o operador precisa saber antes de salvar uma alteração no orçamento → Rust: analisar_ajuste_orcamento */
export interface AnaliseAjusteOrcamento {
  status: string;
  podePedirNovaAprovacao: boolean;
  jaPublicado: boolean;
  versaoAberta?: number | null;
  respostaPendente?: RespostaPendenteAjuste | null;
  pecasBaixadas: PecaBaixadaInfo[];
  totalBaixado: number;
  exigeDecisaoEstoque: boolean;
}

/** O que aconteceu no portal por causa do ajuste (textos prontos para o operador). */
export interface PortalAjusteInfo {
  acao: "NENHUMA" | "VERSAO_PUBLICADA" | "NOVA_APROVACAO_PUBLICADA" | "VALOR_ATUALIZADO" | "NAO_PUBLICADA";
  versao?: number | null;
  mensagem?: string | null;
  aviso?: string | null;
}

/** Prorroga o prazo de aprovação do orçamento → Rust: prorrogar_prazo_orcamento */
export interface ProrrogarPrazoInput {
  equipamentoId: number;
  /** AAAA-MM-DD */
  novoPrazo: string;
  expectedUpdatedEm: string;
  /** Confirma que a prorrogação anula a resposta do cliente ainda não aplicada. */
  confirmarRespostaPendente?: boolean;
}

export interface ResultadoProrrogacao {
  prorrogado: boolean;
  respostaPendente: RespostaPendenteAjuste | null;
  equipamento: Equipamento | null;
  portal: PortalAjusteInfo;
}

/** RESTAURAR_ORIGINAL volta à versão enviada ao cliente; MANTER_ATUAL desfaz só a decisão. */
export type ModoCorrecaoDecisao = "RESTAURAR_ORIGINAL" | "MANTER_ATUAL";

export interface CorrigirDecisaoInput {
  equipamento_id: number;
  expected_updated_em: string;
  motivo: string;
  devolver_estoque: boolean;
  modo: ModoCorrecaoDecisao;
}

/** Estado do aceite online: versão congelada, link, resposta vigente e histórico. */
export interface DecisaoOrcamentoInfo {
  versaoId: number;
  versao: number;
  valorTotal: number;
  validoAte?: string | null;
  criadaEm: string;
  encerradaMotivo?: string | null;
  /** Respostas pelo Portal do Cliente ligadas para a empresa (`portal_config_empresa`). */
  aceiteOnlineAtivo: boolean;
  resposta?: RespostaOrcamentoInfo | null;
  historico: RespostaOrcamentoInfo[];
  solicitacoes: SolicitacaoOrcamentoInfo[];
  aplicavelAPartirDe?: string | null;
  podeAplicar: boolean;
  /** Resposta do Portal do Cliente: o servidor efetiva sozinho ao fim do prazo de correção. */
  efetivacaoAutomatica?: boolean;
}

/** Liga/desliga do Portal do Cliente (Configurações → Portal do Cliente). */
export interface EstadoPortal {
  portalAtivo: boolean;
  respostasAtivas: boolean;
  /** Respostas vencidas e não aplicadas: o agendamento da efetivação pode estar parado. */
  respostasAtrasadas: number;
}

/** Aviso interno calculado pelo banco (função `avisos_internos`, 0053); "lido" é por perfil. */
export interface AvisoInterno {
  chave: string;
  tipo: "os-nova" | "vence-amanha" | "pronto-parado" | "peca-chegou" | "estoque-baixo" | "venda-aprovada";
  titulo: string;
  detalhe?: string | null;
  equipamentoId?: number | null;
  vendaId?: number | null;
  quando?: string | null;
  lido: boolean;
}

/** Alerta interno persistente gerado pelo Portal do Cliente. */
export interface AlertaPortal {
  id: number;
  equipamentoId?: number | null;
  tipo:
    | "RESPOSTA_RECEBIDA" | "RESPOSTA_ALTERADA" | "RESPOSTA_CANCELADA"
    | "DECISAO_EFETIVADA" | "EFETIVACAO_FALHOU"
    | "NEGOCIACAO_SOLICITADA" | "CORRECAO_SOLICITADA" | "DUVIDA_RECEBIDA"
    | "CODIGO_NAO_ENTREGUE"
    /** Mensagem do cliente no WhatsApp do envio central (webhook, 0069). */
    | "WHATSAPP_RECEBIDO"
    /** Portaria Digital (0074): conversa passada a um responsável, formulário abandonado e número desconectado da Meta. */
    | "PORTARIA_ENCAMINHADA" | "PORTARIA_ABANDONADA" | "PORTARIA_DESCONECTADA";
  titulo: string;
  detalhe?: string | null;
  criadoEm: string;
  lidoEm?: string | null;
  lidoPor?: string | null;
  /** Decisão da resposta ligada ao alerta, para escolher cor e ícone (aceite x recusa). */
  decisao?: "APROVAR" | "RECUSAR" | "DESFEITA" | null;
}

export type AcessoPortalContato = "NENHUM" | "ACOMPANHAR" | "DECIDIR";

export interface OrcamentoPublicado {
  versaoId: number;
  versao: number;
  nova: boolean;
}

export interface ContatoPortalEmpresa {
  nomeExibicao: string;
  whatsapp?: string | null;
  email?: string | null;
  telefone?: string | null;
  horario?: string | null;
  /** Endereço de retirada exibido no portal quando o equipamento está pronto. */
  endereco?: string | null;
  /** Link https do Google Maps (opcional). */
  mapsUrl?: string | null;
}

export const CATEGORIAS_IMAGEM_EQUIPAMENTO = {
  ENTRADA: "ENTRADA",
  SAIDA: "SAIDA",
  VERIFICACAO: "VERIFICACAO",
} as const;

export type EquipamentoImagemCategoria =
  (typeof CATEGORIAS_IMAGEM_EQUIPAMENTO)[keyof typeof CATEGORIAS_IMAGEM_EQUIPAMENTO];

export interface EquipamentoImagem {
  id?: number;
  equipamento_id: number;
  categoria: EquipamentoImagemCategoria;
  filename: string;
  mime_type: string;
  tamanho_bytes: number;
  largura?: number;
  altura?: number;
  ordem: number;
  observacao?: string;
  /** Caminho no bucket `equipamento-imagens` (fotos novas) ou data URI (fotos antigas). */
  storage_path: string;
  criado_em?: string;
  atualizado_em?: string;
  /** Data URI para exibir foto que está no Storage; ausente em foto antiga (use `storage_path`). */
  url_exibicao?: string;
}

export interface EquipamentoImagemInput {
  categoria: EquipamentoImagemCategoria;
  filename: string;
  mime_type: string;
  tamanho_bytes: number;
  largura?: number;
  altura?: number;
  ordem: number;
  observacao?: string;
  storage_path: string;
}

/**
 * Cliente (Pessoa Física ou Jurídica). Espelha a struct Rust `Cliente` em commands.rs
 * e a tabela PostgreSQL `clientes` (migrações em src-tauri/migrations).
 *
 * - PF: campos `nome`, `documento` (CPF)
 * - PJ: campos `razao_social`, `nome_fantasia`, `documento` (CNPJ)
 *
 * Usado por: useClientes hook, Clientes.tsx, ClienteSelector.tsx, Equipamentos.tsx
 */
export interface Cliente {
  id?: number;
  empresa_id?: number;
  nome?: string;
  tipo_pessoa?: string;        // PF ou PJ
  documento?: string;          // CPF ou CNPJ (sem máscara)
  razao_social?: string;       // PJ
  nome_fantasia?: string;      // PJ
  inscricao_estadual?: string; // PJ
  cpf_cnpj?: string;           // mantido para retrocompatibilidade
  /** Ausente quando o banco guarda NULL (telefone opcional desde a migração 0011). */
  telefone?: string | null;
  telefone_secundario?: string | null;
  email?: string;
  cep?: string;
  endereco?: string;
  numero?: string;
  complemento?: string;
  bairro?: string;
  cidade?: string;
  uf?: string;
  receber_email?: boolean;
  receber_whatsapp?: boolean;
  /** Portal do Cliente: o contato precisa informar o número da OC para aceitar orçamentos. */
  exige_ordem_compra?: boolean;
  observacoes?: string;
  ativo?: boolean;
  criado_em?: string;
  atualizado_em?: string;
  /** Busca: nome do contato que trouxe o cliente, quando os dados do próprio cliente não bateram. */
  contato_encontrado?: string | null;
  /** Só na lista: contato da OS mais recente (ou o primeiro ativo). */
  contato_principal?: string | null;
  /** Só na lista: OS não entregues nem abandonadas. */
  os_abertas?: number | null;
  /** Só na lista: data de entrada da OS mais recente. */
  ultimo_atendimento?: string | null;
}

/**
 * Produto de estoque (insumos: toners, peças, etc).
 * Espelha a struct Rust `Produto` em commands.rs e a tabela `produtos`.
 *
 * Usado por: useInsumos hook, Insumos.tsx
 */
export interface Produto {
  id?: number;
  codigo: string;
  nome: string;
  descricao?: string;
  categoria: string;
  quantidade_estoque: number;
  quantidade_minima: number;
  preco_custo: number;
  preco_venda: number;
  localizacao?: string;
  ativo?: boolean;
  criado_em?: string;
  atualizado_em?: string;
  /** Última movimentação (só na listagem paginada). */
  ultima_mov_tipo?: "ENTRADA" | "SAIDA" | string | null;
  ultima_mov_origem?: string | null;
  ultima_mov_referencia?: string | null;
  ultima_mov_data?: string | null;
}

/** Números do topo de Insumos e peças (Rust: resumo_estoque). */
export interface ResumoEstoque {
  totalItens: number;
  porCategoria: { categoria: string; total: number }[];
  abaixoMinimo: number;
  aguardandoPeca: number;
  /** Só para quem pode consultar despesas; senão null. */
  valorEstoque: number | null;
  saidasMes: number;
  saidasMesOs: number;
  orcamentosAbertos: number;
  orcamentosPorStatus: { status: StatusOrcamentoInsumos; total: number }[];
}

/** Serviço padrão do catálogo para orçamento/verificação técnica. */
/** Filtro da lista de serviços do catálogo. */
export type SituacaoServico = "ATIVOS" | "INATIVOS" | "TODOS";

export interface ServicoCatalogo {
  id?: number;
  nome: string;
  descricao?: string;
  preco_padrao: number;
  pecas_sugeridas?: PecaVinculada[];
  ativo?: boolean;
  criado_em?: string;
  atualizado_em?: string;
}

/** Resposta comum das consultas paginadas no backend. */
export interface PaginatedResult<T> {
  items: T[];
  total: number;
  belowMinimum?: number;
}

/**
 * Movimentação de entrada/saída de estoque.
 * Espelha a tabela `movimentacoes_estoque` em db.rs.
 *
 * Usado por: useInsumos hook (registrarMovimentacao), Insumos.tsx
 */
export interface MovimentacaoEstoque {
  id?: number;
  produto_id: number;
  tipo: "ENTRADA" | "SAIDA";
  quantidade: number;
  origem: "COMPRA" | "VENDA" | "MANUTENCAO" | "AJUSTE" | "PERDA" | "DEVOLUCAO";
  referencia?: string;
  data_hora: string;
  usuario?: string;
  observacoes?: string;
  valor_unitario?: number;
  valor_total?: number;
}

// ─── Verificação Técnica ────────────────────────────────

/** Item individual do checklist de verificação técnica (ex: "Teste de impressão") */
export interface ItemVerificacao {
  id: string;
  nome: string;
  verificado: boolean;
  observacao?: string;
}

/** Serviço necessário identificado na verificação (ex: "Limpeza cabeça térmica") */
export interface ServicoNecessario {
  id: string;
  catalogo_id?: number;
  descricao: string;
  valor: number;
  pecas?: PecaVinculada[];
}

export interface PecaVinculada {
  produto_id: number;
  nome: string;
  quantidade: number;
  valor_unitario: number;
}

/** Peça necessária para reparo (ex: "Cabeça de impressão", qtd: 1, R$ 350) */
export interface PecaNecessaria {
  id: string;
  nome: string;
  quantidade: number;
  valorUnitario: number;
  valorTotal: number;
}

/**
 * Resultado completo da verificação técnica de um equipamento.
 * Espelha a struct Rust `Verificacao` e tabela `verificacoes`.
 * Os campos itens_verificados, servicos_necessarios e pecas_necessarias
 * são JSON strings de ItemVerificacao[], ServicoNecessario[] e PecaNecessaria[].
 *
 * Usado por: VerificacaoTecnica.tsx, useStatusEquipamento, WhatsAppService, EmailService
 */
export interface Verificacao {
  servicos_orcamento_original?: ServicoNecessario[];
  decisoes_servicos?: Array<{ servico_id: string; decisao: "APROVADO" | "REPROVADO" }>;
  id?: number;
  equipamento_id: number;
  empresa_id?: number;
  tecnico_nome: string;
  data_inicio?: string;
  data_fim?: string;
  problema_relatado: string;
  diagnostico?: string;
  itens_verificados?: string;       // JSON string of ItemVerificacao[]
  servicos_necessarios?: string;    // JSON string of ServicoNecessario[]
  pecas_necessarias?: string;       // JSON string of PecaNecessaria[]
  custo_estimado_mao_obra?: number;
  custo_estimado_pecas?: number;
  custo_total?: number;
  tempo_estimado?: number;
  concluida?: boolean;
  observacoes?: string;
  forma_pagamento_codigo?: FormaPagamentoCodigo;
  forma_pagamento_detalhe?: string;
  adjusted_at?: string;
  confirmar_garantia?: boolean;
  /** Só na gravação: com o prazo, a verificação concluída já vai para AGUARDANDO_APROVACAO na mesma transação. */
  enviar_para_aprovacao_prazo?: string;
}

/** Contato operacional pertencente a um cliente dentro de uma empresa. */
export interface ClienteContato {
  id?: number;
  empresa_id: number;
  cliente_id: number;
  nome: string;
  email?: string;
  telefone?: string;
  ativo: boolean;
  /** Acesso ao Portal das Impressoras do Cliente. Alterado só por `definirAcessoPortalContato`. */
  portal_acesso?: AcessoPortalContato;
  /** Quando o operador criou a senha do portal; vazio = sem senha. */
  portal_senha_definida_em?: string | null;
  criado_em?: string;
  atualizado_em?: string;
}

export interface RegularizacaoConflito {
  cliente_id?: number;
  equipamento_id?: number;
  tipo: string;
}

export interface RegularizacaoLegadoPrevia {
  empresa_id: number;
  empresa_nome: string;
  token: string;
  expira_em: string;
  rules_version: number;
  clientes: number;
  equipamentos: number;
  verificacoes: number;
  imagens: number;
  comunicacoes: number;
  equipamentos_sem_cliente: number[];
  contatos_irregulares: number;
  conflitos: RegularizacaoConflito[];
}

export interface RegularizacaoLegadoResultado {
  empresa_id: number;
  clientes: number;
  equipamentos: number;
  verificacoes: number;
  imagens: number;
  comunicacoes: number;
}

export interface EmpresaVinculoCandidata {
  id: number;
  nome: string;
  email: string;
}

export interface VinculoEmpresaPerfilPrevia {
  perfil_id: number;
  perfil_nome: string;
  empresas_ativas: EmpresaVinculoCandidata[];
}

export interface VinculoEmpresaPerfilInput {
  empresa_id?: number;
  nova_empresa_nome?: string;
  nova_empresa_email?: string;
  nova_empresa_cnpj?: string;
}

export interface VinculoEmpresaPerfilResultado {
  empresa_id: number;
  empresa_nome: string;
  empresa_criada: boolean;
}

export type ClienteContatoInput = Omit<ClienteContato, "id" | "ativo" | "portal_acesso" | "portal_senha_definida_em" | "criado_em" | "atualizado_em"> & {
  atualizado_em?: string;
  /** Só o diálogo "Quem recebe o orçamento?" envia: nome/e-mail de contato com portal não mudam. */
  preservar_identidade_portal?: boolean;
};

// ─── Comunicações ───────────────────────────────────────

/**
 * Registro de comunicação (email/WhatsApp) enviada ao cliente.
 * Espelha a struct Rust `Comunicacao` e tabela `comunicacoes`.
 *
 * tipo: ORCAMENTO | PRONTO | LEMBRETE | MANUAL
 * canal: EMAIL | WHATSAPP
 *
 * Usado por: HistoricoComunicacoes.tsx, WhatsAppService, EmailService
 */
export interface Comunicacao {
  id?: number;
  empresa_id?: number;
  equipamento_id: number;
  tipo: string;    // ORCAMENTO, PRONTO, LEMBRETE, MANUAL
  canal: string;   // EMAIL, WHATSAPP
  destinatario: string;
  contato: string;
  assunto?: string;
  mensagem: string;
  anexos?: string;
  enviado?: boolean;
  data_envio?: string;
  erro?: string;
  criado_em?: string;
}

// ─── SMTP ──────────────────────────────────────────────

export interface SmtpConfig {
  host: string;
  port: number;
  username: string;
  from_name: string;
  from_email: string;
  use_tls: boolean;
  has_password?: boolean;
}

export interface SmtpConfigInput extends SmtpConfig {
  password?: string;
  empresa_atualizado_em?: string | null;
}

/** De onde vem a configuração em uso neste computador. */
export type OrigemConfig = "empresa" | "computador";

/** Origem e situação de uma integração (SMTP, Slack). Nunca traz o segredo. */
export interface DetalhesOrigem {
  origem: OrigemConfig | null;
  /** A empresa tem o segredo gravado (cifrado) no banco. */
  empresa_configurada: boolean;
  /** Este computador consegue ler a configuração da empresa. */
  empresa_disponivel: boolean;
  empresa_indisponivel_motivo: string | null;
  empresa_atualizado_em: string | null;
  empresa_atualizado_por: string | null;
  /** O cofre deste computador tem a configuração (com senha/token). */
  neste_computador: boolean;
  /** Este computador pode gravar a configuração da empresa (tem a chave). */
  chave_disponivel: boolean;
}

/** Resposta de carregar_config_smtp: a configuração em uso no topo (compatível). */
export interface SmtpConfigCompleta extends SmtpConfig {
  detalhes_origem?: DetalhesOrigem;
  empresa?: SmtpConfig | null;
  computador?: SmtpConfig | null;
}

export interface PhotoTunnelConfig {
  has_token?: boolean;
  env_override?: boolean;
  public_host: string;
}

export interface PhotoTunnelConfigInput {
  token?: string;
}

export interface EmailAttachment {
  filename: string;
  content_type?: string;
  bytes?: number[];
  path?: string;
}

export interface EmailSendRequest {
  orcamento_equipamento_id?: number;
  equipamento_id?: number;
  destinatario: string;
  email: string;
  cc?: string[];
  assunto: string;
  corpo: string;
  corpo_texto?: string;
  corpo_html?: string;
  anexos?: EmailAttachment[];
}

export interface WhatsappSendRequest {
  contato: string;
  mensagem: string;
}

export interface ResultadoAutomacao {
  sucesso: boolean;
  erro?: string;
  mensagem?: string;
  envioManual?: EnvioManualOrcamento;
  canais?: {
    whatsapp?: { enviado: boolean; erro?: string };
    email?: { enviado: boolean; erro?: string };
  };
}

export const SENSITIVE_PERMISSIONS = {
  COMMUNICATION_SETTINGS: "COMMUNICATION_SETTINGS",
  DELETE_RECORDS: "DELETE_RECORDS",
  FINANCIAL_ACTIONS: "FINANCIAL_ACTIONS",
  STOCK_CONTROL: "STOCK_CONTROL",
  PREPARE_QUOTES: "PREPARE_QUOTES",
  MANAGE_PROFILES: "MANAGE_PROFILES",
  MANAGE_STATUS_LINKS: "MANAGE_STATUS_LINKS",
  VIEW_EXPENSES: "VIEW_EXPENSES",
} as const;

export type SensitivePermission = (typeof SENSITIVE_PERMISSIONS)[keyof typeof SENSITIVE_PERMISSIONS];

export const SENSITIVE_PERMISSION_LABELS: Record<SensitivePermission, string> = {
  COMMUNICATION_SETTINGS: "configurar comunicação externa e ligar ou desligar o portal",
  DELETE_RECORDS: "excluir registros",
  FINANCIAL_ACTIONS: "ações financeiras",
  STOCK_CONTROL: "movimentar e editar estoque",
  PREPARE_QUOTES: "orçamentos",
  MANAGE_PROFILES: "gerenciar perfis e auditoria",
  MANAGE_STATUS_LINKS: "gerenciar acessos do portal",
  VIEW_EXPENSES: "visualizar gastos e despesas",
};

export interface SecurityProfile {
  id: number;
  nome: string;
  role: string;
  permissions: SensitivePermission[];
  pin_configured: boolean;
  pin_required?: boolean;
  is_default: boolean;
  ativo: boolean;
  avatar_icone?: string | null;
  avatar_cor?: string | null;
  tema?: "light" | "dark" | "system" | null;
  /** Ainda não passou pelo primeiro acesso (nome, visual). */
  onboarding_pendente?: boolean;
  /** Permissões que o tour já apresentou; `null` = nunca viu o tour. */
  tour_permissoes_vistas?: SensitivePermission[] | null;
  /** E-mail profissional (cópia dos e-mails da OS, PDF). Vazio em perfis antigos até alguém preencher. */
  email_profissional?: string | null;
  /** Aparece na lista de técnicos da OS. */
  atende_tecnico?: boolean;
  /** Tipos de aviso desligados pelo perfil (0054); vazio = recebe tudo. */
  avisos_desligados?: string[];
}

export interface CodigoPrimeiroAcesso {
  profile_id: number;
  nome: string;
  /** Formato XXX-XXX. */
  codigo: string;
  expira_em: string;
}

export interface PersonalizacaoPerfilInput {
  nome: string;
  /** O próprio dono preenche ou troca; omitido mantém o atual. */
  email_profissional?: string;
  avatar_icone: string | null;
  avatar_cor: string | null;
  tema: "light" | "dark" | "system" | null;
  concluir_onboarding: boolean;
}

export interface SecurityProfileInput {
  nome: string;
  role: string;
  permissions: SensitivePermission[];
  /** Obrigatório ao criar e ao editar pela Equipe. */
  email_profissional: string;
  atende_tecnico: boolean;
}

export interface SecurityAuditEvent {
  id: number;
  event_type: string;
  profile_id?: number | null;
  profile_name?: string | null;
  details?: string | null;
  success: boolean;
  created_at?: string | null;
}

export interface SensitiveAccessStatus {
  pin_configured: boolean;
  unlocked: boolean;
  expires_at?: string | null;
  active_profile_id?: number | null;
  active_empresa_id?: number | null;
  active_profile_name?: string | null;
  active_role?: string | null;
  permissions: SensitivePermission[];
  can_manage_profiles: boolean;
  profiles: SecurityProfile[];
  /** O cofre de senhas do sistema não respondeu: `pin_configured` é desconhecido. */
  keyring_bloqueado?: boolean;
  pin_no_banco?: boolean;
}

/**
 * Leitura leve feita ao confirmar a tela de entrar (`preparar_desbloqueio`): o perfil ativo e se
 * ele tem PIN, lidos na hora, sem o status completo.
 */
export interface PreparoDesbloqueio {
  active_profile_id: number;
  nome: string;
  role: string;
  pin_configured: boolean;
  pin_required: boolean;
  /** O cofre de senhas do sistema não respondeu: `pin_configured` é desconhecido. */
  keyring_bloqueado: boolean;
  pin_no_banco?: boolean;
}

export interface DatabaseMigrationStatus {
  version: number;
  description: string;
  installed_on?: string | null;
  success: boolean;
  applied: boolean;
}

export interface DatabaseSchemaStatus {
  database_name: string;
  schema_name: string;
  latest_known_version?: number | null;
  latest_applied_version?: number | null;
  applied_count: number;
  known_count: number;
  pending_count: number;
  migrations: DatabaseMigrationStatus[];
}

export interface PostgresBackupToolsStatus {
  database_name: string;
  host?: string | null;
  port?: number | null;
  backup_directory: string;
  exige_pin: boolean;
  pg_dump_available: boolean;
  pg_restore_available: boolean;
  psql_available: boolean;
}

export interface PostgresBackupResult {
  file_name: string;
  file_path: string;
  created_at: string;
}

export interface PostgresRestoreResult {
  file_path: string;
  restored_with: string;
  restored_at: string;
}

export interface SupportFileSummary {
  file_name: string;
  file_path: string;
  size_bytes: number;
  modified_at?: string | null;
}

export interface LocalHousekeepingStatus {
  temp_files_removed: number;
  log_files_removed: number;
  support_files_removed: number;
}

export interface WindowsBundleReadiness {
  product_name: string;
  version: string;
  identifier: string;
  targets: string;
  has_certificate_thumbprint: boolean;
  has_timestamp_url: boolean;
  icon_count: number;
  blockers: string[];
}

export interface LocalSupportStatus {
  product_name: string;
  app_version: string;
  app_identifier: string;
  target_os: string;
  build_profile: string;
  log_directory: string;
  support_directory: string;
  temp_directory: string;
  backup_directory: string;
  capability_permissions: string[];
  capability_review: string;
  recent_log_files: SupportFileSummary[];
  recent_support_files: SupportFileSummary[];
  recent_temp_files: SupportFileSummary[];
  schema_status?: DatabaseSchemaStatus | null;
  schema_error?: string | null;
  backup_tools_status?: PostgresBackupToolsStatus | null;
  backup_tools_error?: string | null;
  windows_bundle: WindowsBundleReadiness;
  housekeeping: LocalHousekeepingStatus;
}

export interface LocalSupportBundleResult {
  file_name: string;
  file_path: string;
  created_at: string;
}

// ─── Gastos Fixos e Variáveis ───────────────────────────

/**
 * Categorias válidas para gastos fixos e variáveis.
 * Espelha os nomes seedados em gastos_fixos na migration 0006.
 */
export type GastosFixosCategoria =
  | 'Aluguel'
  | 'Energia'
  | 'Internet'
  | 'Fornecedores'
  | 'Folha'
  | 'Outros';

/**
 * Gasto fixo (despesa recorrente). Espelha a struct Rust `GastoFixoRow`
 * e a tabela PostgreSQL `gastos_fixos` (migration 0006).
 */
export interface GastoFixo {
  id?: number;
  nome: string;
  valor: number;
  vencimento_dia?: number;
  categoria: GastosFixosCategoria;
  ativo?: boolean;
  criado_em?: string;
  atualizado_em?: string;
}

/**
 * Gasto variável (despesa avulsa). Espelha a struct Rust `GastoVariavelRow`
 * e a tabela PostgreSQL `gastos_variaveis` (migration 0006).
 */
export interface GastoVariavel {
  id?: number;
  descricao: string;
  valor: number;
  data: string;
  categoria: GastosFixosCategoria;
  nota?: string;
  referencia_id?: number;
  criado_em?: string;
  atualizado_em?: string;
}

/**
 * Input para criar gasto variável.
 * Espelha a struct Rust `GastoVariavelInput`.
 */
export interface GastoVariavelInput {
  descricao: string;
  valor: number;
  data: string;
  categoria: GastosFixosCategoria;
  nota?: string;
  referencia_id?: number;
}

// ─── Checklist padrão ───────────────────────────────────

/**
 * Checklist padrão de 7 itens para verificação técnica de impressoras.
 * Usado em VerificacaoTecnica.tsx para inicializar o formulário.
 */
export const CHECKLIST_PADRAO: ItemVerificacao[] = [
  { id: "1", nome: "Teste de impressão", verificado: false },
  { id: "2", nome: "Verificação de cabeça de impressão", verificado: false },
  { id: "3", nome: "Teste de conectividade (USB/WiFi)", verificado: false },
  { id: "4", nome: "Verificação de alimentação de papel", verificado: false },
  { id: "5", nome: "Limpeza interna", verificado: false },
  { id: "6", nome: "Verificação de cartuchos/toner", verificado: false },
  { id: "7", nome: "Teste de scanner (se multifuncional)", verificado: false },
];

export interface DatabaseConnectionConfig {
  host: string;
  port: number;
  database: string;
  username: string;
  password: string;
  connection_url?: string;
}

/** Espelha `DatabaseErrorKind` em `src-tauri/src/db.rs`. */
export type DatabaseErrorKind =
  | "nao_configurado"
  | "configuracao_invalida"
  | "credencial"
  | "incompativel"
  | "rede"
  | "capacidade"
  | "desconhecido";

export interface DatabaseInitError {
  tipo: DatabaseErrorKind;
  mensagem: string;
}

/** Configuração de bloqueio por inatividade. Espelha a struct/config do backend. */
export interface ConfigInatividade {
  inactivity_lock_enabled: boolean;
}

/** Resultado da verificação de credenciais do banco de dados. */
export interface ResultadoVerificacaoCredenciais {
  success: boolean;
  error?: string;
}

export interface SupabaseStorageConfig {
  supabase_url: string;
  supabase_service_key: string;
  empresa_id?: string;
}

export interface ImageMigrationResult {
  migrated: number;
  skipped: number;
  errors: string[];
}

/**
 * Input para ajuste de orçamento/serviços de verificação técnica.
 * Espelha os parâmetros do comando Rust `atualizar_servicos_verificacao`.
 * Os arrays servicos/pecas são serializados como JSON strings no invoke wrapper.
 */
export interface AjusteOrcamentoInput {
  equipamento_id: number;
  empresa_id?: number;
  servicos: ServicoNecessario[];
  pecas: PecaNecessaria[];
  custo_total: number;
  observacoes?: string;
  forma_pagamento_codigo?: FormaPagamentoCodigo;
  forma_pagamento_detalhe?: string;
  divergence?: boolean;
  cliente_aprovou_alteracao?: boolean;
  expected_updated_em?: string;
  opcoes?: OpcoesAjusteOrcamento;
}

export interface ConsumoOrcamento {
  verificacao_id: number;
  servico_id: string;
  produto_id: number;
  nome: string;
  quantidade_aprovada: number;
  quantidade_baixada: number;
}

/** Payload da operação atômica de aprovação de orçamento. */
export interface AprovarOrcamentoInput {
  empresa_id: number;
  equipamento_id: number;
  expected_updated_em: string;
  pagamento: FormaPagamento;
  servicos_aprovados: string[];
  /** Necessário para distinguir aprovação de reprovação quando não há serviços detalhados. */
  aprovado?: boolean;
  /** Id da resposta do cliente exibida na tela (0/ausente = nenhuma). Se mudou, a aplicação é recusada. */
  resposta_esperada_id?: number;
  /** Motivo exigido para aplicar uma decisão diferente da registrada pelo cliente. */
  motivo_divergencia?: string;
}

// ─── Orçamento de venda avulsa de insumos (OI-<n>) ───────────────────────────

export const STATUS_ORCAMENTO_INSUMOS = [
  "RASCUNHO",
  "ENVIADO",
  "APROVADO",
  "REPROVADO",
  "CANCELADO",
  "ENTREGUE",
] as const;

export type StatusOrcamentoInsumos = (typeof STATUS_ORCAMENTO_INSUMOS)[number];

/** Item do orçamento, com nome e categoria copiados do produto no momento do orçamento. */
export interface OrcamentoInsumosItem {
  id: number;
  orcamento_id: number;
  produto_id: number;
  descricao: string;
  categoria: string;
  quantidade: number;
  valor_unitario: number;
  valor_total: number;
  /** Saldo atual do produto (pode ter mudado desde que o orçamento foi feito). */
  saldo_estoque?: number | null;
}

/** Cabeçalho vindo do Rust (`OrcamentoInsumosRow`). Os valores já vêm calculados pelo backend. */
export interface OrcamentoInsumos {
  id: number;
  empresa_id: number;
  numero: number;
  /** "OI-12" */
  numero_exibicao: string;
  /** Categorias dos itens, em minúsculas ("etiqueta, ribbon"). */
  categorias_itens?: string | null;
  cliente_id: number;
  cliente_nome?: string | null;
  cliente_documento?: string | null;
  cliente_email?: string | null;
  cliente_telefone?: string | null;
  cliente_receber_email?: boolean | null;
  cliente_receber_whatsapp?: boolean | null;
  contato_id?: number | null;
  contato_nome?: string | null;
  contato_email?: string | null;
  contato_telefone?: string | null;
  status: StatusOrcamentoInsumos;
  /** AAAA-MM-DD */
  validade?: string | null;
  observacoes?: string | null;
  desconto: number;
  valor_subtotal: number;
  valor_total: number;
  forma_pagamento_codigo?: FormaPagamentoCodigo | null;
  forma_pagamento_detalhe?: string | null;
  criado_por_profile_id?: number | null;
  criado_em: string;
  /** Token de concorrência: devolva-o ao salvar, enviar, aprovar, cancelar... */
  atualizado_em: string;
  enviado_em?: string | null;
  decidido_em?: string | null;
  entregue_em?: string | null;
  total_itens: number;
}

export interface WhatsappVendaStatus {
  motivo: string | null;
  versao: string;
  nome: string;
  numero: string;
  telefone: string | null;
  janela_ate: string | null;
  tentativa: {
    id: number;
    estado: "PENDENTE" | "PREPARANDO" | "ENVIADA" | "INCERTA" | "FALHOU";
    erro: string | null;
    caminho: "LIVRE" | "MODELO" | null;
    motivo_modelo: "JANELA_FECHADA" | "META_131047" | null;
    resumido: boolean | null;
    entrega: "ENVIADA" | "ENTREGUE" | "LIDA" | "FALHOU" | null;
    erro_entrega: string | null;
    data: string;
    texto: string | null;
  } | null;
}

export interface OrcamentoInsumosDetalhe extends OrcamentoInsumos {
  itens: OrcamentoInsumosItem[];
}

export interface OrcamentoInsumosItemInput {
  produto_id: number;
  quantidade: number;
  valor_unitario: number;
}

export interface OrcamentoInsumosInput {
  cliente_id: number;
  contato_id?: number | null;
  validade?: string | null;
  observacoes?: string | null;
  desconto?: number;
  itens: OrcamentoInsumosItemInput[];
  /** Obrigatório ao atualizar. */
  atualizado_em?: string;
}

export interface FiltrosOrcamentosInsumos {
  status?: StatusOrcamentoInsumos | "TODOS";
  cliente_id?: number | null;
  busca?: string;
  /** Página iniciando em 0. */
  page?: number;
  /** "Minhas": só os orçamentos criados por este perfil. */
  criado_por_profile_id?: number | null;
  /** Período pela data de registro (YYYY-MM-DD), incluso nos dois limites. */
  criado_de?: string | null;
  criado_ate?: string | null;
}

/** Onde uma peça ainda é usada antes de ser excluída (inativada). */
export interface UsoProdutoOrcamentos {
  os_em_aberto: string[];
  os_baixa_pendente: string[];
  orcamentos_insumos: string[];
}

/** OS aguardando aprovação sem orçamento publicado no portal. */
export interface OrcamentoPendentePortal {
  equipamento_id: number;
  descricao: string;
  prazo_aprovacao?: string | null;
}

export interface FalhaPublicacaoPortal {
  equipamento_id: number;
  descricao: string;
  motivo: string;
}

export interface PublicacaoLotePortal {
  publicados: number[];
  falhas: FalhaPublicacaoPortal[];
}

/** Filtros da lista de clientes. */
export type FiltroClientes = "TODOS" | "EMPRESAS" | "PESSOAS" | "COM_OS_ABERTA" | "PORTAL_ATIVO";

/** Quantos clientes cada filtro mostra, com a busca aplicada. */
export interface ContagemClientes {
  todos: number;
  empresas: number;
  pessoas: number;
  comOsAberta: number;
  portalAtivo: number;
}

/** Números do painel do cliente. `faturado` só vem para quem tem a permissão de Finanças. */
export interface ResumoCliente {
  osAbertas: number;
  noAno: number;
  faturado?: number | null;
}

/** Mensagem pronta de WhatsApp da empresa (0058). */
export interface ModeloMensagem {
  id: number;
  titulo: string;
  texto: string;
  ordem: number;
  /** Token de concorrência (edição só grava se ninguém mudou depois). */
  atualizado_em: string;
}

export interface ModeloMensagemInput {
  id?: number | null;
  titulo: string;
  texto: string;
  ordem?: number | null;
  /** Obrigatório ao alterar: o `atualizado_em` de quando a edição abriu. */
  atualizado_em?: string | null;
}

/** Suporte pelo Slack (0059). */
export interface ConfigSuporte {
  empresa_elegivel: boolean;
  /** Há um token do bot em uso neste computador (da empresa ou do cofre local). */
  token_neste_computador: boolean;
  canal: string | null;
  /** Origem do token e configuração da empresa; só para quem configura integrações. */
  detalhes_origem?: DetalhesOrigem | null;
}

export interface ChamadoSuporte {
  id: number;
  texto: string;
  situacao: "aberto" | "resolvido";
  criado_em: string;
  atualizado_em: string;
  /** Quantas respostas do suporte já chegaram. */
  respostas: number;
  /** Só no envio: posições dos prints que não chegaram ao Slack (a mensagem chegou). */
  prints_nao_enviados?: number[];
}

/** Resposta da thread do Slack que acabou de entrar (para o aviso). */
export interface RespostaNovaSuporte {
  chamado_id: number;
  autor_nome: string | null;
  texto: string;
  automatica: boolean;
}

export interface ResponderChamadoInput {
  id: number;
  texto: string;
  imagens: { nome: string; base64: string }[];
}

export interface MensagemSuporte {
  id: number;
  autor: "pessoa" | "suporte";
  autor_nome: string | null;
  texto: string;
  /** Resposta do atendimento automático. */
  automatica: boolean;
  criado_em: string;
}

export interface AbrirChamadoInput {
  texto: string;
  tela?: string | null;
  versao?: string | null;
  relatorio_erro?: string | null;
  /** Prints em base64 (sem o prefixo data:), até 3. */
  imagens: { nome: string; base64: string }[];
}

/** Um mês de Finanças vindo do banco (resumo_financas_ano). `faturado` é nulo quando o perfil não tem empresa ativa. */
export interface MesFinancasLido {
  ano: number;
  mes: number;
  faturado: number | null;
  variavel: number;
}

/** Abertura de Finanças numa só leitura (Rust: `carregar_financas`). */
export interface CargaFinancas {
  fixos: GastoFixo[];
  variaveis: GastoVariavel[];
  meses: MesFinancasLido[];
}

// ─── Notas fiscais (migration 0076) ─────────────────────────────────────────

export type TipoDocumentoNota = "NFE" | "NFCE" | "NFSE" | "OUTRO";

/** Campos que o XML preenche (Rust: `CAMPOS_DO_XML`). */
export type CampoDoXmlNota =
  | "numero"
  | "serie"
  | "chave_acesso"
  | "valor_total"
  | "data_emissao"
  | "emitente_nome"
  | "emitente_documento";

/** Arquivo de uma nota. Os bytes ficam no armazenamento; o banco só tem o caminho. */
export interface ArquivoNotaFiscal {
  id: number;
  tipo: "PDF" | "XML";
  nome_original: string;
  tamanho_bytes: number;
}

export interface NotaFiscal {
  id: number;
  equipamento_id: number | null;
  /** "OS #12 Zebra ZT230". */
  equipamento_resumo: string | null;
  cliente_id: number | null;
  cliente_nome: string | null;
  tipo_documento: TipoDocumentoNota;
  numero: string | null;
  serie: string | null;
  chave_acesso: string | null;
  valor_total: number | null;
  /** AAAA-MM-DD. */
  data_emissao: string | null;
  emitente_nome: string | null;
  emitente_documento: string | null;
  observacao: string | null;
  criado_por_nome: string | null;
  criado_em: string | null;
  atualizado_em: string | null;
  /** Campos cujo valor veio do XML atual; os outros foram digitados ou editados à mão. */
  campos_do_xml: CampoDoXmlNota[];
  arquivos: ArquivoNotaFiscal[];
}

export interface PaginaNotasFiscais {
  itens: NotaFiscal[];
  total: number;
}

export interface FiltroNotasFiscais {
  busca?: string;
  /** AAAA-MM-DD, inclusivo. */
  de?: string;
  ate?: string;
  equipamento_id?: number;
  cliente_id?: number;
  pagina?: number;
}

/** Campos lidos do XML (Rust: `ler_xml_nota_fiscal`). Valor como texto ("467.40"). */
export interface DadosXmlNota {
  tipo_documento: TipoDocumentoNota;
  numero: string | null;
  serie: string | null;
  chave_acesso: string | null;
  valor_total: string | null;
  data_emissao: string | null;
  emitente_nome: string | null;
  emitente_documento: string | null;
  avisos: string[];
}

export interface NovaNotaFiscalInput {
  equipamento_id?: number | null;
  cliente_id?: number | null;
  tipo_documento: TipoDocumentoNota;
  numero: string;
  serie?: string | null;
  chave_acesso?: string | null;
  valor_total?: number | null;
  data_emissao?: string | null;
  emitente_nome?: string | null;
  emitente_documento?: string | null;
  observacao?: string | null;
  /** Conteúdo em base64 (sem o prefixo data:). No máximo um PDF e um XML. */
  arquivos: { nome: string; conteudo_base64: string }[];
}

/** Edição de uma nota salva (Rust: `editar_nota_fiscal`). `versao` = `atualizado_em` mostrado. */
export interface EdicaoNotaFiscalInput extends Omit<NovaNotaFiscalInput, "arquivos"> {
  id: number;
  versao: string | null;
}

/** Acrescentar o PDF/XML que falta ou trocar o existente (Rust: `acrescentar_arquivo_nota_fiscal`). */
export interface ArquivoDaNotaInput {
  nota_id: number;
  /** `atualizado_em` que a tela mostrou: se a nota mudou depois, o backend recusa (não troca às cegas). */
  versao: string | null;
  arquivo: { nome: string; conteudo_base64: string };
  substituir: boolean;
}

export interface ResultadoArquivoNota {
  campos_atualizados: string[];
  avisos: string[];
}

export interface ConteudoArquivoNota {
  nome: string;
  mime_type: string;
  conteudo_base64: string;
}


export interface PortariaConfig { empresaId:number; phoneNumberId:string; wabaId:string|null; flowId:string|null; ativa:boolean; modoObservacao:boolean; fuso:string; horario:unknown; feriados:string[]; atrasoPrimeiraRespostaS:number; sessaoExpiraHoras:number; lembreteAposMin:number; retencaoMeses:number; criadoEm:string; atualizadoEm:string }
/** `atualizadoEm` = token da configuração carregada (null só na primeira gravação). */
export type PortariaConfigInput = Omit<PortariaConfig, "criadoEm"|"atualizadoEm"> & { atualizadoEm: string|null };
export interface PortariaAssunto { id:number; empresaId:number; codigo:string; rotulo:string; descricao:string|null; responsaveis:string[]; whatsappEncaminhamentoNome:string|null; whatsappEncaminhamentoTelefone:string|null; ordem:number; ativo:boolean; atualizadoEm?:string }
/** `esperadoAtualizadoEm` = token do assunto carregado; `null` só para assunto novo. */
export type PortariaAssuntoInput = Omit<PortariaAssunto,"id"|"atualizadoEm"> & { esperadoAtualizadoEm?:string|null };
export interface PortariaConcorrente { id:number; empresaId:number; cnpj:string; nome:string|null; observacao:string|null; criadoEm:string }
export interface PortariaContato { id:number; empresaId:number; cnpj:string|null; razaoSocial:string|null; nomeFantasia:string|null; situacaoCnpj:string|null; nomeContato:string|null; whatsappContato:string|null; marcacoes:string[]; verificadoEm:string|null; criadoEm:string; atualizadoEm:string }
/** Uma página de `portaria_listar_contatos`; `tem_mais` diz se há contatos depois desta página. */
export interface PaginaContatosPortaria { itens:PortariaContato[]; tem_mais:boolean }
export interface PortariaSessaoResumo { id:number; empresaId:number; protocolo:string; estado:string; telefoneWa:string|null; nomePerfil:string|null; cnpj:string|null; razaoSocial:string|null; nomeContato:string|null; whatsappContato:string|null; situacaoCnpj:string|null; assuntoCodigo:string|null; problemaDescricao:string|null; responsaveis:string[]|null; marcacoes:string[]; reconhecidoAutoos:boolean; ultimaEntradaEm:string; encaminhadaEm:string|null; pendentes:number }
