import { preparoDoStatus } from "./preparo-desbloqueio";
/** Mock com dados de demonstração: Contatos, Alterar Orçamento e PDF. */

import { invokeLote } from "./lote-equipamentos-fixtures";

export class Resource {}

/** Stub exigido por @tauri-apps/plugin-notification (sem plugins no navegador de teste). */
export class PluginListener {
  async unregister(): Promise<void> {}
}
/** CPF/CNPJ sem máscara, com as letras do CNPJ alfanumérico em maiúsculas (como o backend busca). */
const semMascara = (valor: string) => valor.replace(/[^0-9a-z]/gi, "").toUpperCase();

export async function addPluginListener(): Promise<PluginListener> {
  return new PluginListener();
}

export class Channel<T> {
  onmessage: ((message: T) => void) | null = null;
}

export function isTauri(): boolean {
  return false;
}

/** `?lote`: lista de Equipamentos com as fixtures das empresas X e Y (QA de filtros e lote). */
const loteDemo = typeof window !== "undefined" && new URLSearchParams(window.location.search).has("lote");

const estoqueDemo = typeof window !== "undefined" && new URLSearchParams(window.location.search).has("estoque");

const agora = "2026-09-17T15:00:00Z";

const status = {
  pin_configured: true,
  unlocked: true,
  expires_at: null,
  active_profile_id: 1,
  active_profile_name: "Atendente BMITAG",
  active_role: "ATENDENTE",
  permissions: ["FINANCIAL_ACTIONS", "VIEW_EXPENSES", "STOCK_CONTROL"],
  can_manage_profiles: false,
  profiles: [
    { id: 1, nome: "Atendente BMITAG", role: "ATENDENTE", permissions: [], pin_configured: true, pin_required: true, is_default: true, ativo: true, email_profissional: "atendimento@empresa.test", atende_tecnico: false },
    { id: 2, nome: "Ivan Santos", role: "TECNICO", permissions: [], pin_configured: true, pin_required: true, is_default: false, ativo: true, email_profissional: "ivan@empresa.test", atende_tecnico: true },
  ],
};

const cliente = {
  id: 11,
  empresa_id: 7,
  tipo_pessoa: "PJ",
  nome: "BMITAG Identificação",
  razao_social: "BMITAG Identificação Ltda",
  nome_fantasia: "BMITAG",
  documento: "12345678000199",
  cpf_cnpj: "12345678000199",
  telefone: "7133334444",
  email: "contato@bmitag.com.br",
  cidade: "Salvador",
  uf: "BA",
  ativo: true,
  criado_em: agora,
  atualizado_em: agora,
};

let proximoContatoId = 22;
const contatos = [
  {
    id: 21,
    empresa_id: 7,
    cliente_id: 11,
    nome: "Ana Souza",
    email: "ana.souza@bmitag.com.br",
    telefone: "71988887777",
    ativo: true,
    criado_em: agora,
    atualizado_em: agora,
  },
];

const equipamento = {
  id: 10,
  empresa_id: 7,
  serial_number: "ZD620-8841",
  patrimonio: "PAT-441",
  marca: "Zebra",
  modelo: "ZD620",
  tipo: "Impressora de Código de Barra",
  status: estoqueDemo ? "AGUARDANDO_APROVACAO" : "EM_MANUTENCAO",
  defeito_relatado: "Não imprime etiquetas",
  data_entrada: "2026-09-10",
  cliente_id: 11,
  cliente_nome: "BMITAG",
  cliente_telefone: "7133334444",
  cliente_email: "contato@bmitag.com.br",
  responsavel_contato_id: 21,
  responsavel_nome: "Ana Souza",
  responsavel_email: "ana.souza@bmitag.com.br",
  responsavel_telefone: "71988887777",
  valor_orcamento: 0,
  prazo_aprovacao: "2026-09-20",
  atualizado_em: agora,
};

let verificacao = {
  id: 100,
  equipamento_id: 10,
  empresa_id: 7,
  tecnico_nome: "Ivan",
  problema_relatado: "Não imprime etiquetas",
  diagnostico: "Firmware desatualizado e sensor de gap descalibrado.",
  servicos_necessarios: JSON.stringify(estoqueDemo ? [
    { id: "head", descricao: "Troca da cabeça de impressão", valor: 100, pecas: [{ produto_id: 1, nome: "Cabeça GC420t", quantidade: 1, valor_unitario: 450 }] },
    { id: "feed", descricao: "Troca do botão feed", valor: 50, pecas: [{ produto_id: 2, nome: "Botão feed", quantidade: 1, valor_unitario: 30 }] },
  ] : [
    { id: "s1", descricao: "Atualização do Firmware", valor: 120 },
  ]),
  pecas_necessarias: "[]",
  custo_total: estoqueDemo ? 630 : 0,
  tempo_estimado: 4,
  concluida: true,
  observacoes: "Cliente pediu retorno rápido.",
  adjusted_at: null,
};

const catalogo = [
  { id: 1, nome: "Atualização do Firmware", preco_padrao: 120, ativo: true },
  { id: 2, nome: "Calibração de sensor", preco_padrao: 80, ativo: true },
  { id: 3, nome: "Limpeza preventiva", preco_padrao: 60, ativo: true },
];

export async function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (loteDemo) {
    const lote = invokeLote(command, args);
    if (lote.tratado) return lote.valor as T;
  }
  switch (command) {
    case "verificar_status_banco":
      return true as T;
    case "preparar_desbloqueio":
      return preparoDoStatus(status) as T;
    case "get_sensitive_access_status":
    case "set_active_security_profile":
    case "unlock_sensitive_access":
      return status as T;
    case "lock_sensitive_access":
      return true as T;
    case "salvar_tema_perfil": {
      const perfil = status.profiles.find((item: { id: number }) => item.id === status.active_profile_id) as { tema?: unknown } | undefined;
      if (perfil) perfil.tema = args?.tema;
      return status as T;
    }
    case "verificar_config_inatividade":
      return false as T;
    case "listar_clientes":
      return [cliente] as T;
    case "listar_clientes_paginados": {
      const page = Math.max(0, Number(args?.page ?? 0));
      const busca = String(args?.busca ?? "").toLowerCase();
      const buscaDocumento = semMascara(busca);
      const documento = semMascara(String(cliente.documento ?? ""));
      const textoCliente = `${cliente.nome} ${cliente.razao_social} ${cliente.documento}`.toLowerCase();
      const pesquisaDocumento = /^(?=.*\d)[0-9a-z\s.\-/]+$/.test(busca) && buscaDocumento.length >= 3;
      const items = !busca || textoCliente.includes(busca) || (pesquisaDocumento && documento.includes(buscaDocumento))
        ? [cliente]
        : [];
      return { items: items.slice(page * 10, (page + 1) * 10), total: items.length } as T;
    }
    case "buscar_cliente":
      return cliente as T;
    case "listar_tecnicos_da_empresa":
      return status.profiles.filter((p) => p.ativo && p.atende_tecnico) as T;
    case "listar_equipamentos_cliente":
    case "listar_receita_aprovada":
      return [equipamento] as T;
    case "listar_movimento_bancada":
      return [{ data: equipamento.data_entrada, entraram: 1, entregues: 0, reprovados: 0 }] as T;
    case "listar_equipamentos": {
      const statusFiltro = args?.status as string | undefined;
      if (statusFiltro && statusFiltro !== "TODOS" && equipamento.status !== statusFiltro) {
        return [] as T;
      }
      return [equipamento] as T;
    }
    case "listar_equipamentos_paginados": {
      const statusFiltro = args?.status as string | undefined;
      const busca = String(args?.busca ?? "").toLowerCase();
      const matchesStatus = !statusFiltro || statusFiltro === "TODOS" || equipamento.status === statusFiltro;
      const textoEquipamento = `${equipamento.serial_number} ${equipamento.patrimonio} ${equipamento.marca} ${equipamento.modelo} ${equipamento.cliente_nome} ${cliente.nome} ${cliente.documento}`.toLowerCase();
      const buscaDocumento = semMascara(busca);
      const documentoCliente = semMascara(String(cliente.documento ?? ""));
      const pesquisaDocumento = /^(?=.*\d)[0-9a-z\s.\-/]+$/.test(busca) && buscaDocumento.length >= 3;
      const matchesSearch = !busca || textoEquipamento.includes(busca) || (pesquisaDocumento && documentoCliente.includes(buscaDocumento));
      const items = matchesStatus && matchesSearch ? [equipamento] : [];
      return { items: items.slice(Number(args?.page ?? 0) * 10, (Number(args?.page ?? 0) + 1) * 10), total: items.length } as T;
    }
    case "buscar_equipamento":
      return equipamento as T;
    case "buscar_equipamentos_por_serial": {
      const serie = String(args?.serial ?? "").toUpperCase();
      // Serial de impressora já entregue (retorno dentro da garantia) para a Nova entrada.
      if (serie.startsWith("GC420")) {
        const saida = new Date(Date.now() - 23 * 86_400_000).toISOString().slice(0, 10);
        return [{
          ...equipamento, id: 7, serial_number: "GC420T-0001", marca: "Zebra", modelo: "GC420T", patrimonio: "PAT-120",
          status: "ENTREGUE", data_entrada: "2026-09-02", data_pronto: saida, data_saida: saida, defeito_relatado: "Etiqueta saindo torta",
        }] as T;
      }
      return [equipamento] as T;
    }
    case "obter_garantia_servicos_dias":
      return 90 as T;
    case "obter_config_suporte":
      return { token_neste_computador: true, canal: "C0CE5M6GTRV" } as T;
    case "listar_chamados_suporte":
      return [
        { id: 12, texto: "A OS do Mercado Bom Preço não salva, fica girando.", situacao: "aberto", criado_em: agora, atualizado_em: agora, respostas: 1 },
        { id: 9, texto: "Como reenviar o orçamento por e-mail?", situacao: "resolvido", criado_em: "2026-09-10T12:00:00Z", atualizado_em: "2026-09-10T12:20:00Z", respostas: 2 },
      ] as T;
    case "listar_mensagens_chamado":
      return [
        { id: 1, autor: "pessoa", autor_nome: "Atendente", texto: "A OS do Mercado Bom Preço não salva, fica girando.", automatica: false, criado_em: agora },
        { id: 2, autor: "suporte", autor_nome: "Erykah", texto: "Isso costuma ser outro computador alterando a mesma OS. Recarregue a OS e salve de novo.", automatica: true, criado_em: agora },
        { id: 3, autor: "suporte", autor_nome: "Erykah", texto: "Achei a causa e já corrigi. Instale a versão nova:\n<https://github.com/ph66ng2/AutoOs/releases/download/v0.6.4/AutoOS_0.6.4_x64-setup.exe|Baixar AutoOS 0.6.4>\nDepois de instalar, abra a OS de novo.", automatica: true, criado_em: agora },
      ] as T;
    case "sincronizar_suporte":
      return [] as T;
    case "responder_chamado_suporte":
    case "retorno_chamado_suporte":
      return { id: 12, texto: "A OS do Mercado Bom Preço não salva, fica girando.", situacao: args?.resolvido ? "resolvido" : "aberto", criado_em: agora, atualizado_em: agora, respostas: 1 } as T;
    case "listar_modelos_mensagem":
      return [
        { id: 1, titulo: "Equipamento pronto", texto: "Olá, {contato}! O equipamento {equipamento} (OS {os}) está pronto para retirada.", ordem: 1, atualizado_em: agora },
        { id: 2, titulo: "Lembrete de retirada", texto: "Olá, {contato}! Lembrando que o equipamento {equipamento} (OS {os}) continua aguardando retirada.", ordem: 2, atualizado_em: agora },
        { id: 3, titulo: "Orçamento enviado", texto: "Olá, {contato}! Enviamos o orçamento do equipamento {equipamento} (OS {os}).", ordem: 3, atualizado_em: agora },
      ] as T;
    case "listar_cliente_contatos":
      return contatos.filter((c) => c.ativo) as T;
    case "criar_cliente_contato": {
      const input = (args?.input ?? args ?? {}) as Record<string, string | number>;
      const novo = {
        id: proximoContatoId++,
        empresa_id: Number(input.empresa_id ?? 7),
        cliente_id: Number(input.cliente_id ?? 11),
        nome: String(input.nome ?? "Contato"),
        email: input.email ? String(input.email) : undefined,
        telefone: input.telefone ? String(input.telefone) : undefined,
        ativo: true,
        criado_em: agora,
        atualizado_em: agora,
      };
      contatos.push(novo);
      return novo as T;
    }
    case "atualizar_cliente_contato": {
      const id = Number(args?.id ?? 0);
      const input = (args?.input ?? args ?? {}) as Record<string, string | number>;
      const idx = contatos.findIndex((c) => c.id === id);
      if (idx < 0) throw new Error("Contato não encontrado");
      contatos[idx] = {
        ...contatos[idx],
        nome: String(input.nome ?? contatos[idx].nome),
        email: input.email ? String(input.email) : contatos[idx].email,
        telefone: input.telefone ? String(input.telefone) : contatos[idx].telefone,
        atualizado_em: agora,
      };
      return contatos[idx] as T;
    }
    case "buscar_verificacao_tecnica":
      return verificacao as T;
    case "listar_servicos_catalogo_ativos":
      return catalogo as T;
    case "contar_equipamentos_por_status":
      return [{ status: equipamento.status, total: 1 }] as T;
    case "contar_servicos":
      return { ativos: catalogo.filter((item) => item.ativo !== false).length, inativos: catalogo.filter((item) => item.ativo === false).length } as T;
    case "obter_empresa_ativa":
      return "Sua empresa" as T;
    case "listar_pecas_baixa_pendente":
      return [] as T;
    case "listar_alertas_portal":
      return [] as T;
    case "listar_avisos_internos":
      return [
        { chave: "os-nova:1", tipo: "os-nova", titulo: "Nova OS para você: Zebra ZD620", detalhe: "BMITAG · Não puxa a etiqueta", equipamentoId: 1, lido: false, quando: new Date().toISOString() },
        { chave: "estoque-baixo:demo", tipo: "estoque-baixo", titulo: "2 itens com estoque baixo", detalhe: "Cabeça GC420t, Botão feed", lido: false, quando: new Date(Date.now() - 3_600_000).toISOString() },
      ] as T;
    case "marcar_avisos_lidos":
      return 1 as T;
    case "contar_alertas_portal_nao_lidos":
      return 0 as T;
    case "listar_servicos_paginados": {
      const page = Math.max(0, Number(args?.page ?? 0));
      const busca = String(args?.busca ?? "").toLowerCase();
      const items = catalogo
        .filter((item) => !busca || item.nome.toLowerCase().includes(busca))
        .filter((item) => (args?.apenasInativos ? item.ativo === false : args?.apenasAtivos === false || item.ativo !== false));
      return { items: items.slice(page * 10, (page + 1) * 10), total: items.length } as T;
    }
    case "atualizar_servicos_verificacao": {
      const custo = Number(args?.custoTotal ?? 120);
      equipamento.valor_orcamento = custo;
      verificacao = {
        ...verificacao,
        custo_total: custo,
        servicos_necessarios: String(args?.servicosJson ?? verificacao.servicos_necessarios),
        adjusted_at: agora,
      };
      return verificacao as T;
    }
    case "listar_produtos":
      return (estoqueDemo ? [
        { id: 1, nome: "Cabeça GC420t", codigo: "CAB-420", categoria: "PEÇA", quantidade_estoque: 0, preco_venda: 450, ativo: true },
        { id: 2, nome: "Botão feed", codigo: "FEED", categoria: "PEÇA", quantidade_estoque: 3, preco_venda: 30, ativo: true },
      ] : []) as T;
    case "listar_produtos_paginados": {
      const todos = estoqueDemo ? [
        { id: 1, nome: "Cabeça GC420t", codigo: "CAB-420", categoria: "PEÇA", quantidade_estoque: 0, quantidade_minima: 1, preco_venda: 450, ativo: true },
        { id: 2, nome: "Botão feed", codigo: "FEED", categoria: "PEÇA", quantidade_estoque: 3, quantidade_minima: 1, preco_venda: 30, ativo: true },
      ] : [];
      const busca = String(args?.busca ?? "").toLowerCase();
      const categoria = String(args?.categoria ?? "TODOS");
      const baixo = Boolean(args?.apenasEstoqueBaixo);
      const items = todos.filter((item) =>
        (!busca || `${item.nome} ${item.codigo}`.toLowerCase().includes(busca)) &&
        (categoria === "TODOS" || !categoria || item.categoria === categoria) &&
        (!baixo || item.quantidade_estoque < item.quantidade_minima),
      );
      const page = Math.max(0, Number(args?.page ?? 0));
      const belowMinimum = todos.filter((item) => item.quantidade_estoque < item.quantidade_minima).length;
      return { items: items.slice(page * 10, (page + 1) * 10), total: items.length, belowMinimum } as T;
    }
    case "listar_imagens_equipamento":
    case "listar_historico_equipamento":
    case "listar_comunicacoes":
    case "list_security_profiles":
      return [] as T;
    case "carregar_config_banco":
    case "obter_config_banco_atual":
    case "obter_erro_inicializacao_banco":
      return null as T;
    default:
      return undefined as T;
  }
}
