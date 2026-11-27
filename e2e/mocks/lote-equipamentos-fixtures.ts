/**
 * Fixtures da lista de Equipamentos para QA de filtro de período, menu de status, seleção e
 * ações em lote (mock de demonstração com `?lote` na URL). Duas empresas-cliente fictícias,
 * X e Y, sem integração de WhatsApp: nada sai do navegador de teste.
 */
type Linha = Record<string, unknown> & { id: number; status: string; data_entrada: string };

const agora = "2026-11-27T12:00:00Z";

const base = (id: number, status: string, data_entrada: string, cliente: "X" | "Y", extra: Record<string, unknown> = {}): Linha => ({
  id,
  empresa_id: 7,
  serial_number: `SN-${cliente}${id}`,
  patrimonio: null,
  marca: id % 2 ? "Zebra" : "Elgin",
  modelo: id % 2 ? "ZD220" : "L42 Pro",
  tipo: "Impressora de etiquetas",
  status,
  defeito_relatado: "Não puxa a etiqueta",
  data_entrada,
  cliente_id: cliente === "X" ? 10 : 20,
  cliente_nome: cliente === "X" ? "Empresa X Ltda" : "Empresa Y Comércio",
  cliente_telefone: cliente === "X" ? "7133330000" : "71993333333",
  responsavel_nome: cliente === "X" ? "Ana (X)" : null,
  responsavel_telefone: cliente === "X" ? "71991111111" : null,
  valor_orcamento: 180 + id,
  tecnico_nome: "Ivan Santos",
  criado_em: `${data_entrada}T09:00:00Z`,
  atualizado_em: `${agora}#${id}`,
  ...extra,
});

export const equipamentosLote: Linha[] = [
  base(1, "EM_MANUTENCAO", "2026-11-03", "X"),
  base(2, "EM_MANUTENCAO", "2026-11-05", "X"),
  base(3, "EM_MANUTENCAO", "2026-11-10", "Y"),
  base(4, "PRONTO", "2026-11-12", "X"),
  base(5, "PRONTO", "2026-11-12", "Y"),
  base(6, "PRONTO", "2026-11-14", "X", { responsavel_nome: "Bruno (X)", responsavel_telefone: "71992222222" }),
  base(7, "RECEBIDO", "2026-11-20", "Y"),
  base(8, "AGUARDANDO_APROVACAO", "2026-11-21", "X"),
  base(9, "AGUARDANDO_PECA", "2026-10-28", "Y"),
  base(10, "ENTREGUE", "2026-10-15", "X"),
  base(11, "REPROVADO", "2026-10-02", "Y"),
  base(12, "EM_VERIFICACAO", "2026-11-25", "X"),
  base(13, "PRONTO", "2026-11-26", "Y", { cliente_telefone: null }),
];

const dataIso = (valor: string) => valor.slice(0, 10);

function filtrar(args?: Record<string, unknown>, comStatus = true) {
  const status = String(args?.status ?? "").split(",").map((s) => s.trim()).filter((s) => s && s !== "TODOS");
  const busca = String(args?.busca ?? "").toLowerCase();
  const de = args?.entradaDe as string | undefined;
  const ate = args?.entradaAte as string | undefined;
  return equipamentosLote.filter((eq) =>
    (!comStatus || status.length === 0 || status.includes(eq.status))
    && (!busca || `${eq.serial_number} ${eq.marca} ${eq.modelo} ${eq.cliente_nome}`.toLowerCase().includes(busca))
    && (!de || dataIso(eq.data_entrada) >= de)
    && (!ate || dataIso(eq.data_entrada) <= ate));
}

/**
 * Registro dos comandos de escrita, para o teste conferir que nada foi enviado: sai no console
 * da página com o prefixo "[lote]" (o roteiro de QA lê de lá).
 */
let escritas = 0;
function registrar(comando: string, args?: Record<string, unknown>) {
  escritas += 1;
  console.info(`[lote] ${JSON.stringify({ comando, args })}`);
}

export function invokeLote(command: string, args?: Record<string, unknown>): { tratado: boolean; valor?: unknown } {
  switch (command) {
    case "listar_equipamentos_paginados": {
      const page = Math.max(0, Number(args?.page ?? 0));
      const itens = filtrar(args);
      return { tratado: true, valor: { items: structuredClone(itens.slice(page * 10, (page + 1) * 10)), total: itens.length } };
    }
    case "contar_equipamentos_por_status": {
      const totais = new Map<string, number>();
      for (const eq of filtrar(args, false)) totais.set(eq.status, (totais.get(eq.status) ?? 0) + 1);
      return { tratado: true, valor: [...totais].map(([status, total]) => ({ status, total })) };
    }
    case "buscar_equipamento":
      return { tratado: true, valor: structuredClone(equipamentosLote.find((eq) => eq.id === args?.id)) };
    case "atualizar_status_equipamento": {
      registrar(command, args);
      const eq = equipamentosLote.find((item) => item.id === args?.id);
      if (eq) {
        eq.status = String(args?.novoStatus);
        eq.atualizado_em = `${agora}#${eq.id}-${escritas}`;
      }
      return { tratado: true, valor: structuredClone(eq) };
    }
    case "solicitar_envio_whatsapp":
    case "enviar_whatsapp":
      registrar(command, args);
      return { tratado: true, valor: { estado: "FALHOU", mensagem: "WhatsApp não configurado (QA)" } };
    case "abrir_url":
      registrar(command, args);
      return { tratado: true, valor: undefined };
    default:
      return { tratado: false };
  }
}
