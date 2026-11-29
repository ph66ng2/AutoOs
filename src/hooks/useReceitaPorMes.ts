import type { ReceitaConsumivelEntregue, ReceitaOsEntregue } from "@/types";

export interface ReceitaMes {
  chave: string;
  rotulo: string;
  valor: number;
}

const formatoMes = new Intl.DateTimeFormat("pt-BR", { month: "short", year: "2-digit" });

/** Mês de uma data (YYYY-MM-DD ou timestamp). Data ausente ou inválida não tem mês e fica de fora. */
function mesDaData(texto: string | null | undefined): Omit<ReceitaMes, "valor"> | null {
  if (!texto) return null;
  const data = new Date(texto.length === 10 ? `${texto}T12:00:00` : texto);
  if (Number.isNaN(data.getTime())) return null;
  const chave = `${data.getFullYear()}-${String(data.getMonth() + 1).padStart(2, "0")}`;
  const rotulo = formatoMes.format(data).replace(".", "");
  return { chave, rotulo };
}

/**
 * Faturado de Finanças por mês: OS entregues (na data de saída) mais vendas de consumíveis
 * entregues (na data da entrega). A regra de quais entram está na consulta (SQL_RECEITA_OS_ENTREGUE
 * e SQL_RECEITA_CONSUMIVEIS_ENTREGUES). Aqui só o valor: `valor` já vem como valor final ou, se
 * ele for nulo, do orçamento; zero continua zero. Valor nulo ou data sem mês não é somado.
 */
export function receitaPorMes(
  os: ReadonlyArray<ReceitaOsEntregue>,
  consumiveis: ReadonlyArray<ReceitaConsumivelEntregue> = [],
): ReceitaMes[] {
  const mapa = new Map<string, ReceitaMes>();
  const somar = (data: string | null | undefined, valor: number | null | undefined) => {
    if (valor == null || !Number.isFinite(valor)) return;
    const mes = mesDaData(data);
    if (!mes) return;
    const atual = mapa.get(mes.chave) ?? { ...mes, valor: 0 };
    atual.valor += valor;
    mapa.set(mes.chave, atual);
  };
  for (const eq of os) somar(eq.data_saida, eq.valor);
  for (const venda of consumiveis) somar(venda.data, venda.valor_total);
  return [...mapa.values()].sort((a, b) => a.chave.localeCompare(b.chave));
}
