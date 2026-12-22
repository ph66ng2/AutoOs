/**
 * ╔══════════════════════════════════════════════════════════════╗
 * ║  lib/db.ts — Camada de Acesso a Dados (Bridge Tauri)        ║
 * ╠══════════════════════════════════════════════════════════════╣
 * ║  Ponte entre o frontend React e o backend Rust via Tauri.   ║
 * ║  Cada método chama invoke() que executa o comando Rust      ║
 * ║  correspondente registrado em src-tauri/src/commands.rs.    ║
 * ║                                                              ║
 * ║  DEPENDE DE:                                                 ║
 * ║  - @tauri-apps/api/core (invoke)                             ║
 * ║  - types/index.ts (interfaces Equipamento, Cliente, etc.)   ║
 * ║                                                              ║
 * ║  USADO POR (camada de dados central):                        ║
 * ║  - hooks/useEquipamentos.ts → CRUD de equipamentos          ║
 * ║  - hooks/useClientes.ts → CRUD de clientes                  ║
 * ║  - hooks/useInsumos.ts → CRUD de produtos/estoque           ║
 * ║  - hooks/useStatusEquipamento.ts → transições de status     ║
 * ║  - lib/whatsapp-service.ts → registra comunicações          ║
 * ║  - lib/email-service.ts → registra comunicações             ║
 * ║  - pages/Equipamentos.tsx → busca direta de verificações    ║
 * ║  - components/ClienteSelector.tsx → busca/cria clientes     ║
 * ║  - components/HistoricoComunicacoes.tsx → lista comunicações║
 * ╚══════════════════════════════════════════════════════════════╝
 */

import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { emitirOrcamentoPublicado, type ReferenciaPdfPortal } from "@/lib/portal-documentos";
import { withSensitiveAccessRetry } from "@/lib/sensitive-action-retry";
import { reportarFalhaDeComando } from "@/lib/database-health";
import type { MovimentoBancadaData } from "@/lib/inicio";
import type { TecnicoDaEmpresa } from "@/lib/tecnicos";
import type {
  AcessoPortalContato,
  ArquivoDaNotaInput,
  ConteudoArquivoNota,
  DadosXmlNota,
  EdicaoNotaFiscalInput,
  ResultadoArquivoNota,
  FiltroNotasFiscais,
  NovaNotaFiscalInput,
  PaginaNotasFiscais,
  MesFinancasLido,
  CargaFinancas,
  DatabaseInitError,
  AjusteOrcamentoInput,
  AlertaPortal,
  AvisoInterno,
  ContatoPortalEmpresa,
  OrcamentoPublicado,
  OrcamentoPendentePortal,
  PublicacaoLotePortal,
  UsoProdutoOrcamentos,
  AprovarOrcamentoInput,
  ConsumoOrcamento,
  Cliente,
  ContagemClientes,
  FiltroClientes,
  ResumoCliente,
  ResumoEstoque,
  ClienteContato,
  ClienteContatoInput,
  ContatoInicialInput,
  DestinatarioOrcamento,
  PreparoAcessoPortal,
  RegularizacaoLegadoPrevia,
  RegularizacaoLegadoResultado,
  VinculoEmpresaPerfilInput,
  VinculoEmpresaPerfilPrevia,
  VinculoEmpresaPerfilResultado,
  Comunicacao,
  ConfigInatividade,
  DatabaseConnectionConfig,
  DatabaseSchemaStatus,
  Equipamento,
  EquipamentoHistoricoEvento,
  PaginaHistoricoCliente,
  PaginaPassagensCliente,
  EquipamentoImagem,
  EquipamentoImagemInput,
  GastoFixo,
  GastoVariavel,
  GastoVariavelInput,
  ImageMigrationResult,
  LocalSupportBundleResult,
  LocalSupportStatus,
  PostgresBackupResult,
  PostgresRestoreResult,
  PostgresBackupToolsStatus,
  AnaliseCorrecaoDecisao,
  AnaliseAjusteOrcamento,
  PortalAjusteInfo,
  ProrrogarPrazoInput,
  ResultadoProrrogacao,
  CorrigirDecisaoInput,
  DecisaoOrcamentoInfo,
  EstadoPortal,
  PublicStatusLinkCreated,
  ResultadoEnvioWhatsapp,
  SolicitarEnvioWhatsappInput,
  PublicStatusLinkInfo,
  PaginatedResult,
  Produto,
  OrcamentoInsumosDetalhe,
  WhatsappVendaStatus,
  OrcamentoInsumos,
  OrcamentoInsumosInput,
  FiltrosOrcamentosInsumos,
  FormaPagamento,
  EmailSendRequest,
  ResultadoVerificacaoCredenciais,
  ServicoCatalogo,
  SituacaoServico,
  SupabaseStorageConfig,
  Verificacao,
  ModeloMensagem,
  ModeloMensagemInput,
  ConfigSuporte,
  SmtpConfigCompleta,
  SmtpConfigInput,
  ChamadoSuporte,
  MensagemSuporte,
  RespostaNovaSuporte,
  ResponderChamadoInput,
  AbrirChamadoInput,
  CodigoPrimeiroAcesso,
  PersonalizacaoPerfilInput,
  PreparoDesbloqueio,
  SecurityAuditEvent,
  SecurityProfile,
  SecurityProfileInput,
  SensitiveAccessStatus,
} from "@/types";

export interface ImpressoraWindows {
  nome: string;
  padrao: boolean;
}

const invoke = <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
  const chamar = () => (args === undefined ? tauriInvoke<T>(command) : tauriInvoke<T>(command, args));
  // Leitura de segundo plano (recarga ao vivo) nunca abre o diálogo de PIN: com a sessão
  // bloqueada ela só falha, e a tela mantém o que já mostrava.
  const execucao = args?.segundoPlano === true ? chamar() : withSensitiveAccessRetry(chamar);
  return execucao.catch((error: unknown) => {
    // Falha com cara de queda de conexão pede a checagem do banco (useDatabaseHealth).
    reportarFalhaDeComando(command, error);
    throw error;
  });
};

/** Acesso sensível sem repetição: falha volta na hora, o diálogo de PIN não abre. */
const acessoSemRepeticao = <T>(command: string, args?: Record<string, unknown>): Promise<T> =>
  (args === undefined ? tauriInvoke<T>(command) : tauriInvoke<T>(command, args)).catch((error: unknown) => {
    reportarFalhaDeComando(command, error);
    throw error;
  });

/** Acesso sensível com repetição: se a sessão expirou, pede o PIN uma vez e repete o comando. */
const acessoComRepeticao = <T>(command: string, args?: Record<string, unknown>): Promise<T> =>
  withSensitiveAccessRetry(() => acessoSemRepeticao<T>(command, args));

/** Payload esperado pelo Rust em `criar_cliente` / `atualizar_cliente` (parâmetro `input`). */
function clientePersistenciaParaInput(cliente: Omit<Cliente, "id">) {
  return {
    nome: cliente.nome ?? undefined,
    tipo_pessoa: cliente.tipo_pessoa ?? undefined,
    documento: cliente.documento ?? undefined,
    razao_social: cliente.razao_social ?? undefined,
    nome_fantasia: cliente.nome_fantasia ?? undefined,
    inscricao_estadual: cliente.inscricao_estadual ?? undefined,
    cpf_cnpj: cliente.cpf_cnpj ?? undefined,
    telefone: (cliente.telefone ?? "").trim(),
    telefone_secundario: cliente.telefone_secundario ?? undefined,
    email: cliente.email ?? undefined,
    cep: cliente.cep ?? undefined,
    endereco: cliente.endereco ?? undefined,
    numero: cliente.numero ?? undefined,
    complemento: cliente.complemento ?? undefined,
    bairro: cliente.bairro ?? undefined,
    cidade: cliente.cidade ?? undefined,
    uf: cliente.uf ?? undefined,
    // Ausente = backend preserva o valor salvo na edição (padrão true só na criação).
    receber_email: cliente.receber_email ?? undefined,
    receber_whatsapp: cliente.receber_whatsapp ?? undefined,
    exige_ordem_compra: cliente.exige_ordem_compra ?? undefined,
    observacoes: cliente.observacoes ?? undefined,
    empresa_id: cliente.empresa_id ?? undefined,
    atualizado_em: cliente.atualizado_em ?? undefined,
  };
}

/** Só leva o sinal de leitura em segundo plano quando ele vale (não renovar a sessão). */
/** Período pela data de entrada da OS (YYYY-MM-DD, as duas pontas inclusive). */
export interface PeriodoEntrada {
  de?: string;
  ate?: string;
}

/** Só manda as pontas preenchidas: chamadas sem período continuam com os mesmos argumentos. */
function argsPeriodoEntrada(periodo?: PeriodoEntrada): { entradaDe?: string; entradaAte?: string } {
  const de = periodo?.de?.trim();
  const ate = periodo?.ate?.trim();
  return { ...(de ? { entradaDe: de } : {}), ...(ate ? { entradaAte: ate } : {}) };
}

function seSegundoPlano(segundoPlano: boolean): { segundoPlano?: true } {
  return segundoPlano ? { segundoPlano: true } : {};
}

export const db = {
  /** Reconecta com a configuração de banco já salva. `null` significa que conectou. */
  tentarReconectarBanco: () => invoke<DatabaseInitError | null>("tentar_reconectar_banco"),
  obterErroInicializacaoBanco: () => invoke<DatabaseInitError | null>("obter_erro_inicializacao_banco"),
  /** Checagem rápida com o app aberto (`SELECT 1`). `null` quando o banco respondeu. */
  verificarSaudeBanco: () => invoke<DatabaseInitError | null>("verificar_saude_banco"),
  getSeenReleaseHighlights: () => invoke<string | null>("get_seen_release_highlights"),
  markReleaseHighlightsSeen: () => invoke<void>("mark_release_highlights_seen"),

  // ─── Equipamentos ─────────────────────────────────────

  /** Lista equipamentos com filtro opcional de busca e status → Rust: listar_equipamentos */
  async listarEquipamentos(busca?: string, status?: string, segundoPlano = false): Promise<Equipamento[]> {
    return invoke<Equipamento[]>("listar_equipamentos", { busca, status, ...seSegundoPlano(segundoPlano) });
  },

  /** Equipamentos de um cliente por cliente_id (nomes só para legados sem cliente_id) → Rust: listar_equipamentos_cliente */
  async listarEquipamentosCliente(clienteId: number, nomes: string[] = [], segundoPlano = false): Promise<Equipamento[]> {
    return invoke<Equipamento[]>("listar_equipamentos_cliente", { clienteId, nomes, ...seSegundoPlano(segundoPlano) });
  },

  /** Página de aparelhos e totais do histórico, resolvidos no PostgreSQL. */
  async listarHistoricoEquipamentosCliente(clienteId: number, pagina: number, busca: string, segundoPlano = false): Promise<PaginaHistoricoCliente> {
    return invoke<PaginaHistoricoCliente>("listar_historico_equipamentos_cliente", { clienteId, pagina, busca, ...seSegundoPlano(segundoPlano) });
  },

  async listarPassagensHistoricoCliente(clienteId: number, chave: string, pagina: number, segundoPlano = false): Promise<PaginaPassagensCliente> {
    return invoke<PaginaPassagensCliente>("listar_passagens_historico_cliente", { clienteId, chave, pagina, ...seSegundoPlano(segundoPlano) });
  },

  /** `periodo`: data de entrada entre `de` e `ate` (YYYY-MM-DD, inclusive); só vai ao backend quando há alguma ponta. */
  async listarEquipamentosPaginados(busca: string | undefined, status: string | undefined, page: number, ordenacao: "ATUALIZACAO_RECENTE" | "CADASTRO_RECENTE" = "ATUALIZACAO_RECENTE", tecnico?: string, segundoPlano = false, periodo?: PeriodoEntrada): Promise<PaginatedResult<Equipamento>> {
    return invoke<PaginatedResult<Equipamento>>("listar_equipamentos_paginados", { busca: busca ?? null, status: status ?? null, page, ordenacao, tecnico: tecnico ?? null, ...argsPeriodoEntrada(periodo), ...seSegundoPlano(segundoPlano) });
  },

  /** Nome da empresa da sessão (topo do menu) → Rust: obter_empresa_ativa */
  async obterEmpresaAtiva(): Promise<string> {
    return invoke<string>("obter_empresa_ativa");
  },

  /** Total por status com a mesma busca/técnico da lista (números das pílulas) → Rust: contar_equipamentos_por_status */
  async contarEquipamentosPorStatus(busca?: string, tecnico?: string, segundoPlano = false, periodo?: PeriodoEntrada): Promise<Record<string, number>> {
    const linhas = await invoke<Array<{ status: string; total: number }>>("contar_equipamentos_por_status", { busca: busca ?? null, tecnico: tecnico ?? null, ...argsPeriodoEntrada(periodo), ...seSegundoPlano(segundoPlano) });
    return Object.fromEntries(linhas.map((linha) => [linha.status, Number(linha.total)]));
  },

  /** Nomes de técnico já gravados nas verificações (filtro de técnico) → Rust: listar_nomes_tecnicos_verificacoes */
  async listarNomesTecnicosVerificacoes(segundoPlano = false): Promise<string[]> {
    return invoke<string[]>("listar_nomes_tecnicos_verificacoes", seSegundoPlano(segundoPlano));
  },

  /** Busca equipamento por ID → Rust: buscar_equipamento */
  /** Técnicos da empresa da sessão (perfis ativos com "faz atendimento técnico"); não renova a sessão. */
  async listarTecnicosDaEmpresa(): Promise<TecnicoDaEmpresa[]> {
    return invoke<TecnicoDaEmpresa[]>("listar_tecnicos_da_empresa");
  },

  /** Se os e-mails da empresa da sessão levam a cópia da gerência (lib/copia-gerencia); não renova a sessão. */
  async copiaGerenciaDaEmpresa(): Promise<boolean> {
    return invoke<boolean>("copia_gerencia_da_empresa");
  },

  /** Totais de movimento da bancada por data original nos anos pedidos → Rust: listar_movimento_bancada */
  async listarMovimentoBancada(anoInicio: number, anoFim: number, segundoPlano = false): Promise<MovimentoBancadaData[]> {
    return invoke("listar_movimento_bancada", { anoInicio, anoFim, ...seSegundoPlano(segundoPlano) });
  },

  async buscarEquipamento(id: number, segundoPlano = false): Promise<Equipamento> {
    return invoke<Equipamento>("buscar_equipamento", { id, ...seSegundoPlano(segundoPlano) });
  },

  /** Busca equipamentos por número de série (case-insensitive) → Rust: buscar_equipamentos_por_serial */
  async buscarEquipamentosPorSerial(serial: string): Promise<Equipamento[]> {
    return invoke<Equipamento[]>("buscar_equipamentos_por_serial", { serial });
  },

  /** Cria novo equipamento → Rust: criar_equipamento. Retorna o registro persistido */
  async criarEquipamento(equipamento: Omit<Equipamento, "id">): Promise<Equipamento> {
    return invoke<Equipamento>("criar_equipamento", { input: equipamento });
  },

  /** Atualiza equipamento existente → Rust: atualizar_equipamento */
  async atualizarEquipamento(id: number, equipamento: Omit<Equipamento, "id">): Promise<Equipamento> {
    return invoke<Equipamento>("atualizar_equipamento", { id, input: equipamento });
  },

  /** Deleta equipamento → Rust: deletar_equipamento */
  async deletarEquipamento(id: number): Promise<void> {
    return invoke<void>("deletar_equipamento", { id });
  },

  /**
   * Atualiza status + campos extras do equipamento → Rust: atualizar_status_equipamento.
   * O Rust grava automaticamente a data correspondente ao status (data_verificacao, data_aprovacao, etc).
   */
  async atualizarStatusEquipamento(
    id: number,
    novoStatus: string,
    valorOrcamento?: number,
    prazoAprovacao?: string,
    valorFinal?: number,
    expectedUpdatedEm?: string,
    motivoCorrecao?: string,
  ): Promise<void> {
    return invoke<void>("atualizar_status_equipamento", {
      id,
      novoStatus,
      valorOrcamento: valorOrcamento ?? null,
      prazoAprovacao: prazoAprovacao ?? null,
      valorFinal: valorFinal ?? null,
      expectedUpdatedEm: expectedUpdatedEm ?? null,
      motivoCorrecao: motivoCorrecao ?? null,
    });
  },

  // ─── Clientes ─────────────────────────────────────────

  /** Lista clientes com busca por nome/CPF/CNPJ/telefone/email → Rust: listar_clientes */
  async listarClientes(busca?: string): Promise<Cliente[]> {
    return invoke<Cliente[]>("listar_clientes", { busca: busca ?? null });
  },

  async listarClientesPaginados(busca: string | undefined, page: number, filtro?: FiltroClientes, segundoPlano = false): Promise<PaginatedResult<Cliente>> {
    return invoke<PaginatedResult<Cliente>>("listar_clientes_paginados", {
      busca: busca ?? null,
      page,
      filtro: filtro && filtro !== "TODOS" ? filtro : null,
      ...seSegundoPlano(segundoPlano),
    });
  },

  /** Contagem de cada filtro da lista de clientes → Rust: contar_clientes_por_filtro */
  async contarClientesPorFiltro(busca?: string, segundoPlano = false): Promise<ContagemClientes> {
    return invoke<ContagemClientes>("contar_clientes_por_filtro", { busca: busca ?? null, ...seSegundoPlano(segundoPlano) });
  },

  /** Números do painel do cliente → Rust: resumo_cliente (faturado só com permissão de Finanças) */
  async resumoCliente(clienteId: number, segundoPlano = false): Promise<ResumoCliente> {
    return invoke<ResumoCliente>("resumo_cliente", { clienteId, ...seSegundoPlano(segundoPlano) });
  },

  /** Busca cliente por ID → Rust: buscar_cliente */
  async buscarCliente(id: number, segundoPlano = false): Promise<Cliente> {
    return invoke<Cliente>("buscar_cliente", { id, ...seSegundoPlano(segundoPlano) });
  },

  /** Cria novo cliente (PF ou PJ) → Rust: criar_cliente. Retorna o registro persistido */
  async criarCliente(cliente: Omit<Cliente, "id">, contatoInicial?: ContatoInicialInput): Promise<Cliente> {
    const input = contatoInicial
      ? { ...clientePersistenciaParaInput(cliente), contato_inicial: contatoInicial }
      : clientePersistenciaParaInput(cliente);
    return invoke<Cliente>("criar_cliente", { input });
  },

  /** Destinatário do orçamento da OS → Rust: obter_destinatario_orcamento */
  async obterDestinatarioOrcamento(equipamentoId: number): Promise<DestinatarioOrcamento> {
    return invoke<DestinatarioOrcamento>("obter_destinatario_orcamento", { equipamentoId });
  },

  /** Prepara acesso ao portal (e senha, se preciso) → Rust: preparar_acesso_portal */
  async prepararAcessoPortal(equipamentoId: number, forcarNovaSenha = false): Promise<PreparoAcessoPortal> {
    return invoke<PreparoAcessoPortal>("preparar_acesso_portal", { equipamentoId, forcarNovaSenha });
  },

  /** Define o contato responsável pela OS → Rust: definir_responsavel_equipamento */
  async definirResponsavelEquipamento(
    equipamentoId: number,
    contatoId: number,
    expectedUpdatedEm: string,
  ): Promise<Equipamento> {
    return invoke<Equipamento>("definir_responsavel_equipamento", { equipamentoId, contatoId, expectedUpdatedEm });
  },

  /** Atualiza cliente existente → Rust: atualizar_cliente */
  async atualizarCliente(id: number, cliente: Omit<Cliente, "id">, contatoInicial?: ContatoInicialInput): Promise<void> {
    const input = contatoInicial
      ? { ...clientePersistenciaParaInput(cliente), contato_inicial: contatoInicial }
      : clientePersistenciaParaInput(cliente);
    return invoke<void>("atualizar_cliente", { id, input });
  },

  /** Deleta cliente → Rust: deletar_cliente */
  async deletarCliente(id: number): Promise<void> {
    return invoke<void>("deletar_cliente", { id });
  },

  /** Gera uma prévia imutável dos cadastros legados elegíveis e conflitos. */
  async previsualizarRegularizacaoLegados(): Promise<RegularizacaoLegadoPrevia> {
    return invoke<RegularizacaoLegadoPrevia>("previsualizar_regularizacao_legados");
  },

  async previsualizarVinculoEmpresaPerfil(): Promise<VinculoEmpresaPerfilPrevia> {
    return invoke<VinculoEmpresaPerfilPrevia>("previsualizar_vinculo_empresa_perfil");
  },

  async vincularPerfilAtivoEmpresa(input: VinculoEmpresaPerfilInput, pinAdministrativo: string): Promise<VinculoEmpresaPerfilResultado> {
    return invoke<VinculoEmpresaPerfilResultado>("vincular_perfil_ativo_empresa", { input, pinAdministrativo });
  },

  async executarRegularizacaoLegados(tokenDaPrevia: string, pinAdministrativo: string): Promise<RegularizacaoLegadoResultado> {
    return invoke<RegularizacaoLegadoResultado>("executar_regularizacao_legados", { tokenDaPrevia, pinAdministrativo });
  },

  /** Consulta dados públicos do CNPJ no backend, sem depender das regras de rede do WebView. */
  async consultarCnpj(cnpj: string): Promise<unknown> {
    return invoke<unknown>("consultar_cnpj", { cnpj });
  },

  // ─── Contatos de cliente ─────────────────────────────

  /** Lista contatos ativos do cliente dentro da empresa informada. */
  async listarClienteContatos(clienteId: number, empresaId: number, segundoPlano = false): Promise<ClienteContato[]> {
    return invoke<ClienteContato[]>("listar_cliente_contatos", { clienteId, empresaId, ...seSegundoPlano(segundoPlano) });
  },

  /** Cria um contato explicitamente vinculado a cliente e empresa. */
  async criarClienteContato(input: ClienteContatoInput): Promise<ClienteContato> {
    return invoke<ClienteContato>("criar_cliente_contato", { input });
  },

  /** Atualiza um contato ativo; o backend valida o tenant e o token de concorrência opcional. */
  async atualizarClienteContato(id: number, input: ClienteContatoInput): Promise<ClienteContato> {
    return invoke<ClienteContato>("atualizar_cliente_contato", { id, input });
  },

  /** Inativa um contato sem exclusão física. */
  async inativarClienteContato(id: number, empresaId: number): Promise<ClienteContato> {
    return invoke<ClienteContato>("inativar_cliente_contato", { id, empresaId });
  },

  // ─── Verificações ─────────────────────────────────────

  /** Salva resultado da verificação técnica → Rust: salvar_verificacao_tecnica */
  async salvarVerificacao(verificacao: Omit<Verificacao, "id">) {
    return invoke<{ equipamento: Equipamento; verificacao: Verificacao }>("salvar_verificacao_tecnica", { input: verificacao });
  },

  /** Busca última verificação de um equipamento → Rust: buscar_verificacao_tecnica */
  async buscarVerificacao(equipamentoId: number, empresaId?: number, segundoPlano = false): Promise<Verificacao | null> {
    return invoke<Verificacao | null>("buscar_verificacao_tecnica", {
      equipamentoId,
      ...(empresaId === undefined ? {} : { empresaId }),
      ...seSegundoPlano(segundoPlano),
    });
  },

  /** Lista etapas e mudanças de status auditadas no tenant do perfil ativo. */
  async listarHistoricoEquipamento(equipamentoId: number, segundoPlano = false): Promise<EquipamentoHistoricoEvento[]> {
    return invoke<EquipamentoHistoricoEvento[]>("listar_historico_equipamento", { equipamentoId, ...seSegundoPlano(segundoPlano) });
  },

  async obterLinkStatusPublico(equipamentoId: number): Promise<PublicStatusLinkInfo | null> {
    return invoke<PublicStatusLinkInfo | null>("obter_link_status_publico", { equipamentoId });
  },

  async criarLinkStatusPublico(equipamentoId: number): Promise<PublicStatusLinkCreated> {
    return invoke<PublicStatusLinkCreated>("criar_link_status_publico", { equipamentoId });
  },

  async revogarLinkStatusPublico(equipamentoId: number): Promise<boolean> {
    return invoke<boolean>("revogar_link_status_publico", { equipamentoId });
  },

  // ─── Portal das Impressoras do Cliente ─────────────────
  async listarAlertasPortal(apenasNaoLidos: boolean, limite = 50): Promise<AlertaPortal[]> {
    return invoke<AlertaPortal[]>("listar_alertas_portal", { apenasNaoLidos, limite });
  },

  /** `aposId`: só os alertas com id maior (chegaram depois da última abertura do sino). */
  async contarAlertasPortalNaoLidos(aposId?: number): Promise<number> {
    return invoke<number>("contar_alertas_portal_nao_lidos", aposId != null ? { aposId } : {});
  },

  /** Sem `alertaId`, marca todos os não lidos da empresa ativa. */
  /** Avisos internos do perfil da sessão (nova OS, vence amanhã, pronto parado…) → Rust: listar_avisos_internos */
  async listarAvisosInternos(): Promise<AvisoInterno[]> {
    return invoke<AvisoInterno[]>("listar_avisos_internos");
  },

  /** Tipos de aviso que o perfil da sessão não quer receber → Rust: salvar_avisos_desligados */
  async salvarAvisosDesligados(tipos: string[]): Promise<string[]> {
    return invoke<string[]>("salvar_avisos_desligados", { tipos });
  },

  /** Marca avisos internos como lidos para o perfil da sessão → Rust: marcar_avisos_lidos */
  async marcarAvisosLidos(chaves: string[]): Promise<number> {
    return invoke<number>("marcar_avisos_lidos", { chaves });
  },

  async marcarAlertasPortalLidos(alertaId?: number): Promise<number> {
    return invoke<number>("marcar_alertas_portal_lidos", { alertaId: alertaId ?? null });
  },

  async definirAcessoPortalContato(contatoId: number, acesso: AcessoPortalContato): Promise<ClienteContato> {
    return invoke<ClienteContato>("definir_acesso_portal_contato", { contatoId, acesso });
  },

  /** `senha = null` remove a senha. A senha não volta do backend; só a data em que foi criada. */
  async definirSenhaPortalContato(contatoId: number, senha: string | null): Promise<ClienteContato> {
    return invoke<ClienteContato>("definir_senha_portal_contato", { contatoId, senha });
  },

  /** Senha atual do portal do contato (definida pela equipe a partir da 0064), ou null → Rust: ver_senha_portal_contato */
  async verSenhaPortalContato(contatoId: number): Promise<string | null> {
    return invoke<string | null>("ver_senha_portal_contato", { contatoId });
  },

  async obterVersaoDocumentoPortal(equipamentoId: number): Promise<DecisaoOrcamentoInfo | null> {
    return tauriInvoke<DecisaoOrcamentoInfo | null>("obter_decisao_orcamento", { equipamentoId });
  },

  async publicarDocumentoPortal(equipamentoId: number, bytes: Uint8Array, referencia: ReferenciaPdfPortal): Promise<number[]> {
    // Upload opcional: não abre diálogo de PIN ao expirar a sessão no meio da emissão.
    return tauriInvoke<number[]>("publicar_documento_portal", { equipamentoId, bytes: Array.from(bytes), ...referencia });
  },

  async publicarOrcamentoPortal(equipamentoId: number): Promise<OrcamentoPublicado> {
    const resultado = await invoke<OrcamentoPublicado>("publicar_orcamento_portal", { equipamentoId });
    void emitirOrcamentoPublicado(equipamentoId);
    return resultado;
  },

  /** Prorroga o prazo de aprovação do orçamento → Rust: prorrogar_prazo_orcamento */
  async prorrogarPrazoOrcamento(input: ProrrogarPrazoInput): Promise<ResultadoProrrogacao> {
    return invoke<ResultadoProrrogacao>("prorrogar_prazo_orcamento", { input });
  },

  async obterContatoPortalEmpresa(): Promise<ContatoPortalEmpresa | null> {
    return invoke<ContatoPortalEmpresa | null>("obter_contato_portal_empresa");
  },

  async obterEstadoPortal(): Promise<EstadoPortal> {
    return invoke<EstadoPortal>("obter_estado_portal");
  },

  async definirEstadoPortal(portalAtivo: boolean, respostasAtivas: boolean): Promise<EstadoPortal> {
    return invoke<EstadoPortal>("definir_estado_portal", { portalAtivo, respostasAtivas });
  },

  async listarOrcamentosPendentesPortal(): Promise<OrcamentoPendentePortal[]> {
    return invoke<OrcamentoPendentePortal[]>("listar_orcamentos_pendentes_portal");
  },

  async publicarOrcamentosPendentesPortal(): Promise<PublicacaoLotePortal> {
    const resultado = await invoke<PublicacaoLotePortal>("publicar_orcamentos_pendentes_portal");
    for (const id of resultado.publicados) void emitirOrcamentoPublicado(id);
    return resultado;
  },

  async salvarContatoPortalEmpresa(input: ContatoPortalEmpresa): Promise<ContatoPortalEmpresa> {
    return invoke<ContatoPortalEmpresa>("salvar_contato_portal_empresa", { input });
  },

  /** `segundoPlano`: recarga automática (ao vivo, alerta do portal), não renova a sessão. */
  async obterDecisaoOrcamento(equipamentoId: number, segundoPlano = false): Promise<DecisaoOrcamentoInfo | null> {
    return invoke<DecisaoOrcamentoInfo | null>("obter_decisao_orcamento", { equipamentoId, ...seSegundoPlano(segundoPlano) });
  },

  /** Único ponto de envio de WhatsApp ao cliente → Rust: solicitar_envio_whatsapp */
  async solicitarEnvioWhatsapp(input: SolicitarEnvioWhatsappInput): Promise<ResultadoEnvioWhatsapp> {
    const resultado = await invoke<ResultadoEnvioWhatsapp>("solicitar_envio_whatsapp", { input });
    if (input.tipo === "orcamento_informativo") void emitirOrcamentoPublicado(input.equipamento_id);
    return resultado;
  },

  async marcarSolicitacaoOrcamentoTratada(solicitacaoId: number): Promise<boolean> {
    return invoke<boolean>("marcar_solicitacao_orcamento_tratada", { solicitacaoId });
  },

  /** Mostra o que a aprovação fez (pagamento, valores, peças baixadas) → Rust: analisar_correcao_decisao */
  async analisarCorrecaoDecisao(equipamentoId: number): Promise<AnaliseCorrecaoDecisao> {
    return invoke<AnaliseCorrecaoDecisao>("analisar_correcao_decisao", { equipamentoId });
  },

  /** Reabre o orçamento desfazendo pagamento, serviços e (com confirmação) baixas de estoque. */
  async corrigirDecisaoOrcamento(input: CorrigirDecisaoInput): Promise<Equipamento & { portal?: PortalAjusteInfo }> {
    return invoke<Equipamento & { portal?: PortalAjusteInfo }>("corrigir_decisao_orcamento", { input });
  },

  async gerarQrLinkStatusPublico(url: string): Promise<string> {
    return invoke<string>("gerar_qr_link_status_publico", { url });
  },

  /** Lista imagens vinculadas a um equipamento → Rust: listar_imagens_equipamento */
  async listarImagensEquipamento(equipamentoId: number, segundoPlano = false): Promise<EquipamentoImagem[]> {
    return invoke<EquipamentoImagem[]>("listar_imagens_equipamento", { equipamentoId, ...seSegundoPlano(segundoPlano) });
  },

  /** Substitui integralmente o conjunto de imagens de um equipamento */
  async substituirImagensEquipamento(
    equipamentoId: number,
    imagens: EquipamentoImagemInput[],
    expectedImageIds: number[],
  ): Promise<EquipamentoImagem[]> {
    return invoke<EquipamentoImagem[]>("substituir_imagens_equipamento", {
      equipamentoId,
      imagens,
      expectedImageIds,
    });
  },

  /** Adiciona uma única imagem ao equipamento → Rust: adicionar_imagem_equipamento */
  async adicionarImagemEquipamento(
    equipamentoId: number,
    imagem: EquipamentoImagemInput
  ): Promise<EquipamentoImagem> {
    return invoke<EquipamentoImagem>("adicionar_imagem_equipamento", {
      equipamentoId,
      imagem,
    });
  },

  /** Remove uma única imagem do equipamento → Rust: remover_imagem_equipamento */
  async removerImagemEquipamento(imagemId: number): Promise<void> {
    return invoke<void>("remover_imagem_equipamento", { imagemId });
  },

  // ─── Comunicações ─────────────────────────────────────

  /** Registra envio de comunicação (WhatsApp/Email) → Rust: registrar_comunicacao */
  async registrarComunicacao(comunicacao: Omit<Comunicacao, "id">): Promise<Comunicacao> {
    return invoke<Comunicacao>("registrar_comunicacao", { input: comunicacao });
  },

  /** Lista comunicações de um equipamento (ordenadas por data DESC) → Rust: listar_comunicacoes */
  async listarComunicacoes(equipamentoId: number, segundoPlano = false): Promise<Comunicacao[]> {
    return invoke<Comunicacao[]>("listar_comunicacoes", { equipamentoId, ...seSegundoPlano(segundoPlano) });
  },

  // ─── Produtos ─────────────────────────────────────────

  /** Lista produtos com filtro de busca, categoria e estoque baixo → Rust: listar_produtos */
  async listarProdutos(
    busca?: string,
    categoria?: string,
    apenasEstoqueBaixo?: boolean,
    page = 0,
    segundoPlano = false,
  ): Promise<Produto[]> {
    return invoke<Produto[]>("listar_produtos", {
      page,
      busca: busca ?? null,
      categoria: categoria ?? null,
      apenasEstoqueBaixo: apenasEstoqueBaixo || false,
      ...seSegundoPlano(segundoPlano),
    });
  },

  /** Números do topo de Insumos e peças → Rust: resumo_estoque */
  async resumoEstoque(segundoPlano = false): Promise<ResumoEstoque> {
    return invoke<ResumoEstoque>("resumo_estoque", seSegundoPlano(segundoPlano));
  },

  async listarProdutosPaginados(
    busca: string | undefined,
    categoria: string | undefined,
    apenasEstoqueBaixo: boolean,
    page: number,
    segundoPlano = false,
  ): Promise<PaginatedResult<Produto>> {
    return invoke<PaginatedResult<Produto>>("listar_produtos_paginados", {
      page,
      busca: busca ?? null,
      categoria: categoria ?? null,
      apenasEstoqueBaixo,
      ...seSegundoPlano(segundoPlano),
    });
  },

  /** Cria novo produto → Rust: criar_produto */
  /** Busca um produto do estoque → Rust: buscar_produto */
  async buscarProduto(id: number): Promise<Produto> {
    return invoke<Produto>("buscar_produto", { id });
  },

  async criarProduto(produto: Omit<Produto, "id">): Promise<Produto> {
    return invoke<Produto>("criar_produto", { input: produto });
  },

  /** Atualiza produto → Rust: atualizar_produto */
  async atualizarProduto(id: number, produto: Omit<Produto, "id">): Promise<Produto> {
    return invoke<Produto>("atualizar_produto", { id, input: produto });
  },

  /** Onde a peça ainda é usada (OS e orçamentos de insumos em aberto) → Rust: uso_produto_em_orcamentos */
  async usoProdutoEmOrcamentos(id: number): Promise<UsoProdutoOrcamentos> {
    return invoke<UsoProdutoOrcamentos>("uso_produto_em_orcamentos", { id });
  },

  /** Soft delete de produto (ativo = 0) → Rust: deletar_produto */
  async deletarProduto(id: number): Promise<void> {
    return invoke<void>("deletar_produto", { id });
  },

  /**
   * Registra movimentação de estoque (ENTRADA/SAIDA) → Rust: registrar_movimentacao_estoque.
   * O Rust automaticamente atualiza quantidade_estoque do produto.
   */
  async registrarMovimentacao(
    produtoId: number,
    tipo: string,
    quantidade: number,
    origem: string,
    referencia?: string
  ): Promise<void> {
    return invoke<void>("registrar_movimentacao_estoque", {
      input: {
        produto_id: produtoId,
        tipo,
        quantidade,
        origem,
        referencia: referencia ?? null,
      },
    });
  },

  // ─── Orçamento de venda avulsa de insumos (OI-<n>) ───────────

  /** Lista orçamentos de insumos da empresa → Rust: listar_orcamentos_insumos */
  async listarOrcamentosInsumos(filtros: FiltrosOrcamentosInsumos = {}, segundoPlano = false): Promise<PaginatedResult<OrcamentoInsumos>> {
    return invoke<PaginatedResult<OrcamentoInsumos>>("listar_orcamentos_insumos", {
      filtros: {
        status: filtros.status && filtros.status !== "TODOS" ? filtros.status : null,
        cliente_id: filtros.cliente_id ?? null,
        busca: filtros.busca?.trim() || null,
        page: filtros.page ?? 0,
        criado_por_profile_id: filtros.criado_por_profile_id ?? null,
        criado_de: filtros.criado_de || null,
        criado_ate: filtros.criado_ate || null,
      },
      ...seSegundoPlano(segundoPlano),
    });
  },

  /** Total por situação com a mesma busca e período da lista (números das pílulas) → Rust: contar_orcamentos_insumos_por_status */
  async contarOrcamentosInsumosPorStatus(
    busca?: string,
    segundoPlano = false,
    criadoPor: number | null = null,
    periodo: { criado_de?: string | null; criado_ate?: string | null } = {},
  ): Promise<Record<string, number>> {
    const linhas = await invoke<Array<{ status: string; total: number }>>("contar_orcamentos_insumos_por_status", {
      filtros: {
        status: null,
        cliente_id: null,
        busca: busca?.trim() || null,
        page: 0,
        criado_por_profile_id: criadoPor,
        criado_de: periodo.criado_de || null,
        criado_ate: periodo.criado_ate || null,
      },
      ...seSegundoPlano(segundoPlano),
    });
    return Object.fromEntries(linhas.map((linha) => [linha.status, Number(linha.total)]));
  },

  async obterOrcamentoInsumos(id: number, segundoPlano = false): Promise<OrcamentoInsumosDetalhe> {
    return invoke<OrcamentoInsumosDetalhe>("obter_orcamento_insumos", { id, ...seSegundoPlano(segundoPlano) });
  },

  async criarOrcamentoInsumos(input: OrcamentoInsumosInput): Promise<OrcamentoInsumosDetalhe> {
    return invoke<OrcamentoInsumosDetalhe>("criar_orcamento_insumos", { input });
  },

  async atualizarOrcamentoInsumos(id: number, input: OrcamentoInsumosInput): Promise<OrcamentoInsumosDetalhe> {
    return invoke<OrcamentoInsumosDetalhe>("atualizar_orcamento_insumos", { id, input });
  },

  async obterWhatsappVenda(id: number, segundoPlano = false): Promise<WhatsappVendaStatus> {
    return invoke<WhatsappVendaStatus>("obter_whatsapp_venda", { id, ...seSegundoPlano(segundoPlano) });
  },

  async solicitarWhatsappVenda(
    id: number, atualizadoEm: string, texto: string, tentativaVista: number | null, confirmarIncerta: boolean,
  ): Promise<number> {
    return invoke<number>("solicitar_whatsapp_venda", {
      input: { id, atualizado_em: atualizadoEm, texto, tentativa_vista: tentativaVista, confirmar_incerta: confirmarIncerta },
    });
  },

  /** Marca como enviado ao cliente (o canal só vai para a auditoria). */
  async marcarOrcamentoInsumosEnviado(
    id: number,
    atualizadoEm: string,
    canal: "EMAIL" | "WHATSAPP" | "PDF",
  ): Promise<OrcamentoInsumosDetalhe> {
    return invoke<OrcamentoInsumosDetalhe>("marcar_orcamento_insumos_enviado", {
      input: { id, atualizado_em: atualizadoEm, canal },
    });
  },

  /** Aprova e baixa o estoque; sem pagamento vira "A combinar". */
  async aprovarOrcamentoInsumos(
    id: number,
    atualizadoEm: string,
    pagamento?: FormaPagamento,
  ): Promise<OrcamentoInsumosDetalhe> {
    return invoke<OrcamentoInsumosDetalhe>("aprovar_orcamento_insumos", {
      input: { id, atualizado_em: atualizadoEm, pagamento: pagamento ?? null },
    });
  },

  async reprovarOrcamentoInsumos(id: number, atualizadoEm: string): Promise<OrcamentoInsumosDetalhe> {
    return invoke<OrcamentoInsumosDetalhe>("reprovar_orcamento_insumos", {
      input: { id, atualizado_em: atualizadoEm },
    });
  },

  /** Cancelar um aprovado devolve o estoque e exige `confirmarDevolucaoEstoque`. */
  async cancelarOrcamentoInsumos(
    id: number,
    atualizadoEm: string,
    confirmarDevolucaoEstoque = false,
  ): Promise<OrcamentoInsumosDetalhe> {
    return invoke<OrcamentoInsumosDetalhe>("cancelar_orcamento_insumos", {
      input: { id, atualizado_em: atualizadoEm, confirmar_devolucao_estoque: confirmarDevolucaoEstoque },
    });
  },

  /** Exclui de vez um orçamento CANCELADO (itens juntos; estoque intocado). */
  async excluirOrcamentoInsumos(id: number, atualizadoEm: string): Promise<void> {
    return invoke<void>("excluir_orcamento_insumos", {
      input: { id, atualizado_em: atualizadoEm },
    });
  },

  async marcarOrcamentoInsumosEntregue(id: number, atualizadoEm: string): Promise<OrcamentoInsumosDetalhe> {
    return invoke<OrcamentoInsumosDetalhe>("marcar_orcamento_insumos_entregue", {
      input: { id, atualizado_em: atualizadoEm },
    });
  },

  /** Envio direto de e-mail (SMTP configurado) → Rust: enviar_email */
  async enviarEmail(input: EmailSendRequest): Promise<void> {
    return invoke<void>("enviar_email", { input });
  },

  // ─── Serviços de Catálogo ─────────────────────────────

  /** Lista serviços padrão com busca opcional. */
  async listarServicos(busca?: string, apenasAtivos = true): Promise<ServicoCatalogo[]> {
    return invoke<ServicoCatalogo[]>("listar_servicos", {
      busca: busca ?? null,
      apenasAtivos,
    });
  },

  /** Lista o catálogo por situação: ativos, só os inativos (para reativar) ou todos. */
  async listarServicosPaginados(busca: string | undefined, situacao: SituacaoServico, page: number, segundoPlano = false): Promise<PaginatedResult<ServicoCatalogo>> {
    return invoke<PaginatedResult<ServicoCatalogo>>("listar_servicos_paginados", {
      busca: busca ?? null,
      apenasAtivos: situacao === "ATIVOS",
      apenasInativos: situacao === "INATIVOS",
      page,
      ...seSegundoPlano(segundoPlano),
    });
  },

  /** Busca serviço por ID. */
  async buscarServico(id: number): Promise<ServicoCatalogo> {
    return invoke<ServicoCatalogo>("buscar_servico", { id });
  },

  /** Cria novo serviço de catálogo. */
  async criarServico(servico: Omit<ServicoCatalogo, "id">): Promise<ServicoCatalogo> {
    return invoke<ServicoCatalogo>("criar_servico", { input: servico });
  },

  /** Atualiza serviço de catálogo existente. */
  async atualizarServico(id: number, servico: Omit<ServicoCatalogo, "id">): Promise<ServicoCatalogo> {
    return invoke<ServicoCatalogo>("atualizar_servico", { id, input: servico });
  },

  /** Desativa serviço de catálogo. */
  async deletarServico(id: number): Promise<void> {
    return invoke<void>("deletar_servico", { id });
  },

  /** Números dos filtros de Serviços → Rust: contar_servicos. */
  async contarServicos(busca?: string, segundoPlano = false): Promise<{ ativos: number; inativos: number }> {
    const contagem = await invoke<{ ativos: number; inativos: number }>("contar_servicos", { busca: busca ?? null, ...seSegundoPlano(segundoPlano) });
    return { ativos: Number(contagem.ativos), inativos: Number(contagem.inativos) };
  },

  /** Reativa serviço desativado → Rust: reativar_servico. */
  async reativarServico(id: number): Promise<ServicoCatalogo> {
    return invoke<ServicoCatalogo>("reativar_servico", { id });
  },

  // ─── Gastos Fixos e Variáveis ───────────────────────────

  /** Lista todos os gastos fixos ativos → Rust: listar_gastos_fixos */
  async listarGastosFixos(segundoPlano = false): Promise<GastoFixo[]> {
    return invoke<GastoFixo[]>("listar_gastos_fixos", segundoPlano ? seSegundoPlano(true) : undefined);
  },

  /** Cria novo gasto fixo → Rust: criar_gasto_fixo. Retorna o registro persistido */
  async criarGastoFixo(input: Omit<GastoFixo, "id">): Promise<GastoFixo> {
    return invoke<GastoFixo>("criar_gasto_fixo", { input });
  },

  /** Atualiza gasto fixo existente → Rust: atualizar_gasto_fixo */
  async atualizarGastoFixo(id: number, input: Omit<GastoFixo, "id">): Promise<GastoFixo> {
    return invoke<GastoFixo>("atualizar_gasto_fixo", { id, input });
  },

  /** Lista gastos variáveis de um mês/ano → Rust: listar_gastos_variaveis */
  async listarGastosVariaveis(mes: number, ano: number, segundoPlano = false): Promise<GastoVariavel[]> {
    return invoke<GastoVariavel[]>("listar_gastos_variaveis", { mes, ano, ...seSegundoPlano(segundoPlano) });
  },

  /** Cria novo gasto variável → Rust: criar_gasto_variavel. Retorna o registro persistido */
  async criarGastoVariavel(input: GastoVariavelInput): Promise<GastoVariavel> {
    return invoke<GastoVariavel>("criar_gasto_variavel", { input });
  },

  /** Abertura de Finanças: fixos ativos, variáveis do mês e os 24 meses do ano, numa só leitura → Rust: carregar_financas */
  async carregarFinancas(mes: number, ano: number, segundoPlano = false): Promise<CargaFinancas> {
    return invoke<CargaFinancas>("carregar_financas", { mes, ano, ...seSegundoPlano(segundoPlano) });
  },

  /** Finanças do ano e do anterior, mês a mês (faturado de OS e consumíveis entregues, total variável), numa só leitura → Rust: resumo_financas_ano */
  async resumoFinancasAno(ano: number, segundoPlano = false): Promise<MesFinancasLido[]> {
    return invoke<MesFinancasLido[]>("resumo_financas_ano", { ano, ...seSegundoPlano(segundoPlano) });
  },

  // ─── Notas fiscais ─────────────────────────────────────

  /** Uma página de notas da empresa (10 por página) → Rust: listar_notas_fiscais (VIEW_EXPENSES) */
  async listarNotasFiscais(filtro: FiltroNotasFiscais, segundoPlano = false): Promise<PaginaNotasFiscais> {
    return invoke<PaginaNotasFiscais>("listar_notas_fiscais", { filtro, ...seSegundoPlano(segundoPlano) });
  },

  /** Lê o XML para conferir antes de salvar. Falha = aviso; o cadastro segue à mão. */
  async lerXmlNotaFiscal(conteudoBase64: string): Promise<DadosXmlNota> {
    return invoke<DadosXmlNota>("ler_xml_nota_fiscal", { conteudoBase64 });
  },

  /** Lê o PDF (DANFE/DANFSe) para preencher quando não há XML. Falha = aviso; o cadastro segue à mão. */
  async lerPdfNotaFiscal(conteudoBase64: string): Promise<DadosXmlNota> {
    return invoke<DadosXmlNota>("ler_pdf_nota_fiscal", { conteudoBase64 });
  },

  /** Envia os arquivos ao armazenamento e grava a nota → Rust: anexar_nota_fiscal. Retorna o id. */
  async anexarNotaFiscal(input: NovaNotaFiscalInput): Promise<number> {
    return invoke<number>("anexar_nota_fiscal", { input });
  },

  /** Edita os dados de uma nota salva (auditado; recusa se outro computador editou antes) → Rust: editar_nota_fiscal */
  async editarNotaFiscal(input: EdicaoNotaFiscalInput): Promise<void> {
    return invoke<void>("editar_nota_fiscal", { input });
  },

  /** Acrescenta o PDF/XML que falta ou troca o existente; XML novo atualiza os campos que vieram do XML → Rust: acrescentar_arquivo_nota_fiscal */
  async acrescentarArquivoNotaFiscal(input: ArquivoDaNotaInput): Promise<ResultadoArquivoNota> {
    return invoke<ResultadoArquivoNota>("acrescentar_arquivo_nota_fiscal", { input });
  },

  /** Apaga a nota e os arquivos (auditado) → Rust: excluir_nota_fiscal */
  async excluirNotaFiscal(id: number): Promise<void> {
    return invoke<void>("excluir_nota_fiscal", { id });
  },

  /** Conteúdo do arquivo para a prévia (PDF) → Rust: abrir_arquivo_nota_fiscal */
  async abrirArquivoNotaFiscal(arquivoId: number): Promise<ConteudoArquivoNota> {
    return invoke<ConteudoArquivoNota>("abrir_arquivo_nota_fiscal", { arquivoId });
  },

  /** Salva em Documentos/AutoOS/NotasFiscais e mostra a pasta → Rust: baixar_arquivo_nota_fiscal */
  async baixarArquivoNotaFiscal(arquivoId: number): Promise<string> {
    return invoke<string>("baixar_arquivo_nota_fiscal", { arquivoId });
  },

  /** Consulta a versão do schema e as migrações conhecidas/aplicadas → Rust: obter_status_schema_banco */
  async obterStatusSchemaBanco(): Promise<DatabaseSchemaStatus> {
    return invoke<DatabaseSchemaStatus>("obter_status_schema_banco");
  },

  /** Consulta se pg_dump/pg_restore/psql estão disponíveis e onde o app gravará os backups */
  async obterStatusFerramentasBackupPostgres(): Promise<PostgresBackupToolsStatus> {
    return invoke<PostgresBackupToolsStatus>("obter_status_ferramentas_backup_postgres");
  },

  /** Gera um backup .dump do PostgreSQL usando pg_dump */
  async gerarBackupPostgres(adminPin?: string): Promise<PostgresBackupResult> {
    return invoke<PostgresBackupResult>("gerar_backup_postgres", { adminPin });
  },

  /** Restaura um backup PostgreSQL .dump ou .sql */
  async restaurarBackupPostgres(filePath: string, confirmacao: string, adminPin: string): Promise<PostgresRestoreResult> {
    return invoke<PostgresRestoreResult>("restaurar_backup_postgres", { filePath, confirmacao, adminPin });
  },

  /** Consulta o snapshot local mínimo de suporte/observabilidade */
  async obterDiagnosticoSuporteLocal(): Promise<LocalSupportStatus> {
    return invoke<LocalSupportStatus>("obter_diagnostico_suporte_local");
  },

  /** Exporta um pacote JSON com diagnóstico local para suporte */
  async exportarPacoteSuporteLocal(): Promise<LocalSupportBundleResult> {
    return invoke<LocalSupportBundleResult>("exportar_pacote_suporte_local");
  },

  /** Gera QR code com token de upload para foto via dispositivo móvel → Rust: gerar_qr_upload */
  async gerarQrUpload(
    equipamentoId: number,
    categoria: string,
    port: number,
  ): Promise<{ qr_svg: string; url: string; token: string; via_tunnel?: boolean }> {
    return invoke<{ qr_svg: string; url: string; token: string; via_tunnel?: boolean }>("gerar_qr_upload", {
      equipamentoId,
      categoria,
      port,
    });
  },

  /** Inicia o servidor HTTP local para recebimento de fotos via celular → Rust: start_photo_server */
  async startPhotoServer(port: number): Promise<string> {
    return invoke<string>("start_photo_server", { port });
  },

  /** Para o servidor HTTP local de fotos → Rust: stop_photo_server */
  async stopPhotoServer(): Promise<void> {
    return invoke<void>("stop_photo_server");
  },

  /** Status do token de upload sem HTTP (o CSP bloqueia localhost:8765) → Rust: consultar_status_foto */
  async consultarStatusFoto(token: string): Promise<{
    valid: boolean;
    used: boolean;
    count: number;
    image_data?: Array<{ bytes: number[]; filename: string; mime_type: string }>;
  }> {
    return invoke("consultar_status_foto", { token });
  },

  // ─── Arquivo Temporário ────────────────────────────────

  /**
   * Salva bytes em arquivo temporário → Rust: salvar_arquivo_temp.
   * @returns Caminho absoluto do arquivo salvo
   */
  async salvarArquivoTemp(bytes: number[], filename: string): Promise<string> {
    return invoke<string>("salvar_arquivo_temp", { bytes, filename });
  },

  /** Salva o CSV e o mostra no gerenciador de arquivos. */
  async salvarExportacaoCsv(bytes: number[], filename: string): Promise<string> {
    return invoke<string>("salvar_exportacao_csv", { bytes, filename });
  },

  /**
   * Copia um arquivo já gerado pelo app para o diretório temporário do AutoOS,
   * de forma que ele possa ser anexado em emails (apenas anexos vindos do
   * diretório temporário são aceitos pelo backend SMTP).
   * @returns Caminho absoluto do arquivo no diretório temporário.
   */
  async copiarAnexoEmailParaTemp(origem: string, filename: string): Promise<string> {
    return invoke<string>("copiar_anexo_email_para_temp", { origem, filename });
  },

  /**
   * Remove um anexo previamente salvo no diretório temporário do AutoOS,
   * tipicamente após o envio do email.
   */
  async removerAnexoEmailTemp(path: string): Promise<void> {
    await invoke<void>("remover_anexo_email_temp", { path });
  },

  // ─── Documentos de Equipamento ─────────────────────────

  /**
   * Verifica se um documento PDF já existe no diretório de documentos.
   */
  async verificarDocumentoExiste(nomeArquivo: string): Promise<boolean> {
    return invoke<boolean>("verificar_documento_existe", { nomeArquivo });
  },

  /**
   * Abre um documento PDF existente no gerenciador de arquivos.
   */
  async abrirDocumento(nomeArquivo: string): Promise<string> {
    return invoke<string>("abrir_documento", { nomeArquivo });
  },

  /** Abre a página clássica de Impressoras e Faxes do Painel de Controle no Windows. */
  async abrirPainelImpressorasWindows(): Promise<void> {
    return invoke<void>("abrir_painel_impressoras_windows");
  },

  async listarImpressorasWindows(): Promise<ImpressoraWindows[]> {
    return invoke<ImpressoraWindows[]>("listar_impressoras_windows");
  },

  async imprimirTesteBmitag(input: {
    impressora: string;
    logo_png: number[];
    atendimento?: number;
    equipamento: string;
    serial: string;
    tecnico: string;
  }): Promise<void> {
    return invoke<void>("imprimir_teste_bmitag", { input });
  },

  /** Abre URL no navegador padrão do sistema → Rust: abrir_url */
  /** Mensagens prontas de WhatsApp da empresa → Rust: listar_modelos_mensagem */
  async listarModelosMensagem(segundoPlano = false): Promise<ModeloMensagem[]> {
    return invoke<ModeloMensagem[]>("listar_modelos_mensagem", seSegundoPlano(segundoPlano));
  },

  /** Cria ou altera uma mensagem pronta (permissão de comunicação) → Rust: salvar_modelo_mensagem */
  async salvarModeloMensagem(input: ModeloMensagemInput): Promise<ModeloMensagem> {
    return invoke<ModeloMensagem>("salvar_modelo_mensagem", { input: { id: input.id ?? null, titulo: input.titulo, texto: input.texto, ordem: input.ordem ?? null, atualizado_em: input.atualizado_em ?? null } });
  },

  /** Exclui uma mensagem pronta (permissão de comunicação) → Rust: excluir_modelo_mensagem */
  async excluirModeloMensagem(id: number): Promise<void> {
    return invoke<void>("excluir_modelo_mensagem", { id });
  },

  /** Suporte: canal (empresa) e se este computador tem o token → Rust: obter_config_suporte */
  async obterConfigSuporte(): Promise<ConfigSuporte> {
    return invoke<ConfigSuporte>("obter_config_suporte");
  },

  /** Grava canal e, se informado, o token do bot neste computador → Rust: salvar_config_suporte */
  async salvarConfigSuporte(canal: string, token?: string | null): Promise<ConfigSuporte> {
    return invoke<ConfigSuporte>("salvar_config_suporte", { input: { canal, token: token?.trim() || null } });
  },

  /** Grava canal e token do bot na configuração da empresa (cifrado) → Rust: salvar_config_suporte */
  async salvarConfigSuporteEmpresa(canal: string, token: string | null | undefined, empresaAtualizadoEm: string | null): Promise<ConfigSuporte> {
    return invoke<ConfigSuporte>("salvar_config_suporte", { input: { canal, token: token?.trim() || null, destino: "empresa", empresa_atualizado_em: empresaAtualizadoEm } });
  },

  /** Copia o token do cofre deste computador para a empresa → Rust: promover_token_suporte_local */
  async promoverTokenSuporteLocal(empresaAtualizadoEm: string | null): Promise<ConfigSuporte> {
    return invoke<ConfigSuporte>("promover_token_suporte_local", { empresaAtualizadoEm });
  },

  /** Configuração SMTP (sem senha): em uso, da empresa e deste computador → Rust: carregar_config_smtp */
  async carregarConfigSmtp(): Promise<SmtpConfigCompleta> {
    return invoke<SmtpConfigCompleta>("carregar_config_smtp");
  },

  /** Grava o SMTP no cofre deste computador → Rust: salvar_config_smtp */
  async salvarConfigSmtp(config: SmtpConfigInput): Promise<boolean> {
    return invoke<boolean>("salvar_config_smtp", { config });
  },

  /** Grava o SMTP da empresa (senha cifrada; em branco mantém) → Rust: salvar_config_smtp_empresa */
  async salvarConfigSmtpEmpresa(config: SmtpConfigInput): Promise<SmtpConfigCompleta> {
    return invoke<SmtpConfigCompleta>("salvar_config_smtp_empresa", { config });
  },

  /** Copia o SMTP do cofre deste computador para a empresa → Rust: promover_config_smtp_local */
  async promoverConfigSmtpLocal(empresaAtualizadoEm: string | null): Promise<SmtpConfigCompleta> {
    return invoke<SmtpConfigCompleta>("promover_config_smtp_local", { empresaAtualizadoEm });
  },

  /** Abre um chamado no canal do Slack → Rust: abrir_chamado_suporte */
  async abrirChamadoSuporte(input: AbrirChamadoInput): Promise<ChamadoSuporte> {
    return invoke<ChamadoSuporte>("abrir_chamado_suporte", { input });
  },

  /** Chamados do perfil da sessão → Rust: listar_chamados_suporte */
  async listarChamadosSuporte(segundoPlano = false): Promise<ChamadoSuporte[]> {
    return invoke<ChamadoSuporte[]>("listar_chamados_suporte", seSegundoPlano(segundoPlano));
  },

  /** Um chamado do perfil da sessão pelo id (fora da lista) → Rust: buscar_chamado_suporte */
  async buscarChamadoSuporte(id: number, segundoPlano = false): Promise<ChamadoSuporte> {
    return invoke<ChamadoSuporte>("buscar_chamado_suporte", { id, ...seSegundoPlano(segundoPlano) });
  },

  /** Conversa de um chamado → Rust: listar_mensagens_chamado */
  /** Traz da thread do Slack as respostas novas dos chamados abertos do perfil (segundo plano) → Rust: sincronizar_suporte */
  async sincronizarSuporte(): Promise<RespostaNovaSuporte[]> {
    return invoke<RespostaNovaSuporte[]>("sincronizar_suporte", seSegundoPlano(true));
  },

  /** Responde na thread do chamado → Rust: responder_chamado_suporte */
  async responderChamadoSuporte(input: ResponderChamadoInput): Promise<ChamadoSuporte> {
    return invoke<ChamadoSuporte>("responder_chamado_suporte", { input });
  },

  /** "Resolveu" (encerra) ou "Não resolveu" (avisa na thread) → Rust: retorno_chamado_suporte */
  async retornoChamadoSuporte(id: number, resolvido: boolean): Promise<ChamadoSuporte> {
    return invoke<ChamadoSuporte>("retorno_chamado_suporte", { id, resolvido });
  },

  async listarMensagensChamado(id: number, segundoPlano = false): Promise<MensagemSuporte[]> {
    return invoke<MensagemSuporte[]>("listar_mensagens_chamado", { id, ...seSegundoPlano(segundoPlano) });
  },

  async abrirUrl(url: string): Promise<void> {
    return invoke<void>("abrir_url", { url });
  },

  // ─── Configurações de Inatividade ─────────────────────

  /** Verifica se o bloqueio por inatividade está ativo → Rust: verificar_config_inatividade */
  async verificarConfigInatividade(): Promise<ConfigInatividade> {
    const enabled = await invoke<boolean>("verificar_config_inatividade");
    return { inactivity_lock_enabled: enabled };
  },

  /** Salva configuração de bloqueio por inatividade → Rust: salvar_config_inatividade */
  /** Prazo de garantia dos serviços em dias, contados de quando ficou pronta → Rust: obter_garantia_servicos_dias */
  async obterGarantiaServicosDias(): Promise<number> {
    return invoke<number>("obter_garantia_servicos_dias");
  },

  /** Altera o prazo de garantia (administrador) → Rust: salvar_garantia_servicos_dias */
  async salvarGarantiaServicosDias(dias: number): Promise<number> {
    return invoke<number>("salvar_garantia_servicos_dias", { dias });
  },

  async salvarConfigInatividade(enabled: boolean): Promise<ConfigInatividade> {
    const result = await invoke<boolean>("salvar_config_inatividade", { enabled });
    return { inactivity_lock_enabled: result };
  },

  // ─── Credenciais do Banco (Recuperação de PIN) ────────

  /** Testa credenciais PostgreSQL contra o banco → Rust: verificar_credenciais_banco */
  async verificarCredenciaisBanco(
    creds: DatabaseConnectionConfig | string
  ): Promise<ResultadoVerificacaoCredenciais> {
    try {
      const credenciais = typeof creds === "string" ? {
        host: "",
        port: 0,
        database: "",
        username: "",
        password: creds,
      } : {
        host: creds.host,
        port: creds.port,
        database: creds.database,
        username: creds.username,
        password: creds.password,
      };
      const success = await invoke<boolean>("verificar_credenciais_banco", credenciais);
      return { success };
    } catch (e) {
      return { success: false, error: String(e) };
    }
  },

  /** Exclui um perfil permanentemente com verificação dupla → Rust: deletar_perfil */
  async deletarPerfil(
    profileId: number,
    adminPin: string,
    dbPassword: string
  ): Promise<{ success: boolean; error?: string }> {
    try {
      // Destino vazio: o backend prova a senha só contra o banco ativo do aplicativo.
      const success = await invoke<boolean>("deletar_perfil", {
        profileId,
        adminPin,
        dbUsername: "",
        dbPassword,
        dbHost: "",
        dbPort: 0,
        dbName: "",
      });
      return { success };
    } catch (e) {
      return { success: false, error: String(e) };
    }
  },

  /** Redefine PIN de um perfil via credenciais do banco → Rust: redefinir_pin_via_db */
  async redefinirPinViaDb(
    creds: DatabaseConnectionConfig | string,
    profileId: number,
    newPin: string
  ): Promise<ResultadoVerificacaoCredenciais> {
    try {
      const credenciais = typeof creds === "string" ? {
        host: "",
        port: 0,
        database: "",
        username: "",
        password: creds,
      } : {
        host: creds.host,
        port: creds.port,
        database: creds.database,
        username: creds.username,
        password: creds.password,
      };
      const success = await invoke<boolean>("redefinir_pin_via_db", { ...credenciais, profileId, newPin });
      return { success };
    } catch (e) {
      return { success: false, error: String(e) };
    }
  },

  // ─── Serviços de Verificação (Orçamento) ──────────────

  /**
   * Atualiza serviços/peças/custo de uma verificação técnica → Rust: atualizar_servicos_verificacao.
   * Serializa os arrays de serviços e peças como JSON strings para o backend.
   */
  async atualizarServicosVerificacao(
    input: AjusteOrcamentoInput,
    profileId: number
  ): Promise<Verificacao & { portal?: PortalAjusteInfo }> {
    const payload = {
      equipamentoId: input.equipamento_id,
      servicosJson: JSON.stringify(input.servicos),
      pecasJson: JSON.stringify(input.pecas),
      custoTotal: input.custo_total,
      profileId,
      divergence: input.divergence ?? false,
      clienteAprovouAlteracao: input.cliente_aprovou_alteracao ?? false,
      expectedUpdatedEm: input.expected_updated_em ?? null,
      ...(input.observacoes === undefined ? {} : { observacoes: input.observacoes }),
      ...(input.forma_pagamento_codigo === undefined
        ? {}
        : { formaPagamentoCodigo: input.forma_pagamento_codigo }),
      ...(input.forma_pagamento_detalhe === undefined
        ? {}
        : { formaPagamentoDetalhe: input.forma_pagamento_detalhe }),
      ...(input.empresa_id === undefined ? {} : { empresaId: input.empresa_id }),
      ...(input.opcoes === undefined ? {} : { opcoes: input.opcoes }),
    };
    const resultado = await invoke<Verificacao & { portal?: PortalAjusteInfo }>("atualizar_servicos_verificacao", { ...payload });
    void emitirOrcamentoPublicado(input.equipamento_id);
    return resultado;
  },

  /** Situação do portal e do estoque antes de salvar uma alteração no orçamento → Rust: analisar_ajuste_orcamento */
  async analisarAjusteOrcamento(equipamentoId: number): Promise<AnaliseAjusteOrcamento> {
    return invoke<AnaliseAjusteOrcamento>("analisar_ajuste_orcamento", { equipamentoId });
  },

  /** Aprova orçamento, pagamento e status APROVADO atomicamente no backend. */
  async aprovarOrcamento(input: AprovarOrcamentoInput): Promise<Equipamento> {
    return invoke<Equipamento>("aprovar_orcamento", { input });
  },

  /** Peças com baixa pendente (só quais são; sem permissão de estoque) → Rust: listar_pecas_baixa_pendente */
  async listarPecasBaixaPendente(equipamentoId: number, segundoPlano = false): Promise<Array<{ servico_id: string; produto_id: number }>> {
    return invoke<Array<{ servico_id: string; produto_id: number }>>("listar_pecas_baixa_pendente", { equipamentoId, ...seSegundoPlano(segundoPlano) });
  },

  async listarConsumosOrcamento(equipamentoId: number): Promise<ConsumoOrcamento[]> {
    return invoke<ConsumoOrcamento[]>("listar_consumos_orcamento", { equipamentoId });
  },

  async baixarPecasPendentes(equipamentoId: number): Promise<number> {
    return invoke<number>("baixar_pecas_pendentes", { equipamentoId });
  },

  /** Lista serviços ativos do catálogo (apenas leitura) → Rust: listar_servicos_catalogo_ativos */
  async listarServicosCatalogoAtivos(): Promise<ServicoCatalogo[]> {
    return invoke<ServicoCatalogo[]>("listar_servicos_catalogo_ativos");
  },

  // ─── Supabase / Storage Config ──────────────────────

  async salvarConfigStorage(config: SupabaseStorageConfig): Promise<boolean> {
    return invoke<boolean>("salvar_config_storage", { config });
  },

  async carregarConfigStorage(): Promise<SupabaseStorageConfig | null> {
    return invoke<SupabaseStorageConfig | null>("carregar_config_storage");
  },

  async migrateImagesToStorage(): Promise<ImageMigrationResult> {
    return invoke<ImageMigrationResult>("migrate_images_to_storage");
  },

  async generateEnrollmentCode(): Promise<string> {
    return invoke<string>("generate_enrollment_code");
  },

  async validateEnrollmentCode(code: string): Promise<{ enrollment_id: number; empresa_id: number }> {
    return invoke<{ enrollment_id: number; empresa_id: number }>("validate_enrollment_code", { code });
  },

  async provisionPinWithEnrollment(params: {
    enrollmentCode: string;
    pin: string;
    profileName: string;
  }): Promise<{ success: boolean; profileId: number }> {
    return invoke<{ success: boolean; profileId: number }>("provision_pin_with_enrollment", {
      enrollmentCode: params.enrollmentCode,
      pin: params.pin,
      profileName: params.profileName,
    });
  },
  portariaObterConfig: (empresaId:number) => invoke<import("@/types").PortariaConfig|null>("portaria_obter_config", { empresaId }),
  portariaSalvarConfig: (input:import("@/types").PortariaConfigInput) => invoke<import("@/types").PortariaConfig>("portaria_salvar_config", { input }),
  portariaListarSessoes: (empresaId:number, estadoFiltro?:string, busca?:string, limite?:number, offset?:number, segundoPlano = false) => invoke<import("@/types").PortariaSessaoResumo[]>("portaria_listar_sessoes", { empresaId, estadoFiltro:estadoFiltro??null, busca:busca??null, limite:limite??null, offset:offset??null, ...seSegundoPlano(segundoPlano) }),
  portariaEncerrarAtendimento: (empresaId:number, sessaoId:number, profileId:number) => invoke<string>("portaria_encerrar_atendimento", { empresaId, sessaoId, profileId }),
  portariaListarAssuntos: (empresaId:number) => invoke<import("@/types").PortariaAssunto[]>("portaria_listar_assuntos", { empresaId }),
  portariaSalvarAssunto: (input:import("@/types").PortariaAssuntoInput) => invoke<import("@/types").PortariaAssunto>("portaria_salvar_assunto", { input }),
  portariaListarConcorrentes: (empresaId:number) => invoke<import("@/types").PortariaConcorrente[]>("portaria_listar_concorrentes", { empresaId }),
  portariaAdicionarConcorrente: (empresaId:number, cnpj:string, nome:string|null, observacao:string|null, profileId:number) => invoke<import("@/types").PortariaConcorrente>("portaria_adicionar_concorrente", { empresaId, cnpj, nome, observacao, profileId }),
  portariaRemoverConcorrente: (empresaId:number,id:number) => invoke<void>("portaria_remover_concorrente", { empresaId,id }),
  portariaListarContatos: (empresaId:number,busca?:string,limite?:number,offset?:number,segundoPlano = false) => invoke<import("@/types").PaginaContatosPortaria>("portaria_listar_contatos", { empresaId,busca:busca??null,limite:limite??null,offset:offset??null,...seSegundoPlano(segundoPlano) }),
  portariaExcluirContato: (empresaId:number,contatoId:number) => invoke<void>("portaria_excluir_contato", { empresaId,contatoId }),
};

/**
 * IPCs de acesso sensível (PIN, sessão, perfis, auditoria). `sensitive-access.ts` só delega aqui.
 * Os modos são os de antes: os métodos "sem repetição" (status, PIN, desbloqueio, bloqueio,
 * troca de perfil ativo, personalização sem PIN, código de primeiro acesso) nunca abrem o
 * diálogo de PIN; os demais usam `acessoComRepeticao`.
 */
export const dbAcesso = {
  status: () => acessoSemRepeticao<SensitiveAccessStatus>("get_sensitive_access_status"),

  prepararDesbloqueio: () => acessoSemRepeticao<PreparoDesbloqueio>("preparar_desbloqueio"),

  /** Deixa as conexões do login prontas enquanto a pessoa digita o PIN. Sem dados; falha é silenciosa. */
  aquecerConexao: () => tauriInvoke<boolean>("aquecer_conexao_login").catch(() => false),

  configurarPin: (pin: string, pinAtual?: string) =>
    acessoSemRepeticao<SensitiveAccessStatus>("configure_sensitive_pin", { pin, currentPin: pinAtual ?? null }),

  desbloquear: (pin: string) => acessoSemRepeticao<SensitiveAccessStatus>("unlock_sensitive_access", { pin }),

  desbloquearSemPin: () => acessoSemRepeticao<SensitiveAccessStatus>("unlock_session_without_pin"),

  bloquear: () => acessoSemRepeticao<boolean>("lock_sensitive_access"),

  definirPerfilAtivo: (profileId: number, pin: string, confirmPin?: string) =>
    acessoSemRepeticao<SensitiveAccessStatus>("set_active_security_profile", { profileId, pin, confirmPin: confirmPin ?? null }),

  ativarPerfilComCodigo: (profileId: number, codigo: string, pin: string, confirmPin: string) =>
    acessoSemRepeticao<SensitiveAccessStatus>("ativar_perfil_com_codigo", { profileId, codigo, pin, confirmPin }),

  salvarPersonalizacaoSemPin: (input: PersonalizacaoPerfilInput) =>
    acessoSemRepeticao<SensitiveAccessStatus>("salvar_personalizacao_perfil", { input }),

  criarPerfil: (input: SecurityProfileInput, pin: string) =>
    acessoComRepeticao<SensitiveAccessStatus>("create_security_profile", { input, pin }),

  atualizarPerfil: (profileId: number, input: SecurityProfileInput, adminPin: string) =>
    acessoComRepeticao<SensitiveAccessStatus>("update_security_profile", { profileId, input, adminPin }),

  listarPerfis: (includeInactive: boolean) =>
    acessoComRepeticao<SecurityProfile[]>("list_security_profiles", { includeInactive }),

  desativarPerfil: (profileId: number) =>
    acessoComRepeticao<SensitiveAccessStatus>("deactivate_security_profile", { profileId }),

  reativarPerfil: (profileId: number) =>
    acessoComRepeticao<SensitiveAccessStatus>("reactivate_security_profile", { profileId }),

  // Destino vazio: o backend prova a senha só contra o banco ativo do aplicativo.
  deletarPerfil: (profileId: number, adminPin: string, dbPassword: string) =>
    acessoComRepeticao<boolean>("deletar_perfil", {
      profileId,
      adminPin,
      dbUsername: "",
      dbPassword,
      dbHost: "",
      dbPort: 0,
      dbName: "",
    }),

  registrarExportacaoAuditoria: (params: { search?: string; outcome?: string; profileId?: number; exportedCount: number }) =>
    acessoComRepeticao<boolean>("register_security_audit_export", {
      search: params.search ?? null,
      outcome: params.outcome ?? null,
      profileId: params.profileId ?? null,
      exportedCount: params.exportedCount,
    }),

  listarEventosAuditoria: (limit: number) =>
    acessoComRepeticao<SecurityAuditEvent[]>("list_security_audit_events", { limit }),

  criarPerfilComCodigo: (input: SecurityProfileInput, adminPin: string) =>
    acessoComRepeticao<CodigoPrimeiroAcesso>("criar_perfil_com_codigo", { input, adminPin }),

  gerarCodigoPrimeiroAcesso: (profileId: number, adminPin: string) =>
    acessoComRepeticao<CodigoPrimeiroAcesso>("gerar_codigo_primeiro_acesso", { profileId, adminPin }),

  salvarPersonalizacao: (input: PersonalizacaoPerfilInput) =>
    acessoComRepeticao<SensitiveAccessStatus>("salvar_personalizacao_perfil", { input }),

  salvarTema: (tema: "light" | "dark" | "system") =>
    acessoComRepeticao<SensitiveAccessStatus>("salvar_tema_perfil", { tema }),

  registrarTourVisto: () => acessoComRepeticao<SensitiveAccessStatus>("registrar_tour_visto"),

  listarMinhasAcoes: (limit: number) =>
    acessoComRepeticao<SecurityAuditEvent[]>("listar_minhas_acoes", { limit }),
};
