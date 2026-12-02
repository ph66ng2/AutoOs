import { parseDbTimestampUtc } from "@/lib/date-utils";
export interface MovimentoBancadaData {
  data: string;
  entraram: number;
  entregues: number;
  reprovados: number;
}

export interface MesBancada {
  mes: number; // 1..12
  rotulo: string; // "Jan"
  entraram: number;
  entregues: number;
  reprovados: number;
}

const formatoMesOperacional = new Intl.DateTimeFormat("en-CA", { timeZone: "America/Bahia", year: "numeric", month: "2-digit" });

const MESES = ["Jan", "Fev", "Mar", "Abr", "Mai", "Jun", "Jul", "Ago", "Set", "Out", "Nov", "Dez"];

/** Ano e mês (1..12) de uma data do banco ("2026-11-09", "2026-11-09 17:02:00" ou ISO). */
function anoMes(valor?: string | null): [number, number] | null {
  const texto = valor?.trim() ?? "";
  const calendario = /^(\d{4})-(\d{2})-(\d{2})(?=$|[T ])/.exec(texto);
  if (!calendario) return null;
  const [data, anoCalendario, mesCalendario, diaCalendario] = calendario;
  const mesNumero = Number(mesCalendario);
  if (mesNumero < 1 || mesNumero > 12) return null;
  // A conversão de timestamps pode normalizar dias impossíveis para o mês seguinte.
  if (new Date(`${data}T00:00:00Z`).getUTCDate() !== Number(diaCalendario)) return null;
  // Data só-dia (entrada na bancada) fica no calendário; instante UTC vai para o fuso da operação.
  if (texto === data) return [Number(anoCalendario), mesNumero];
  const instante = parseDbTimestampUtc(texto);
  if (!instante) return null;
  const partes = formatoMesOperacional.formatToParts(instante);
  const ano = Number(partes.find((parte) => parte.type === "year")?.value);
  const mes = Number(partes.find((parte) => parte.type === "month")?.value);
  return Number.isFinite(ano) && Number.isFinite(mes) ? [ano, mes] : null;
}

export function mesesDaBancada(): MesBancada[] {
  return MESES.map((rotulo, indice) => ({ mes: indice + 1, rotulo, entraram: 0, entregues: 0, reprovados: 0 }));
}

/** Converte cada data uma vez; o seletor de mês só consulta a série já calculada. */
export function movimentoDaBancada(datas: readonly MovimentoBancadaData[]): Map<number, MesBancada[]> {
  const anos = new Map<number, MesBancada[]>();
  for (const entrada of datas) {
    const periodo = anoMes(entrada.data);
    if (!periodo) continue;
    const [ano, mes] = periodo;
    let meses = anos.get(ano);
    if (!meses) {
      meses = mesesDaBancada();
      anos.set(ano, meses);
    }
    meses[mes - 1].entraram += entrada.entraram;
    meses[mes - 1].entregues += entrada.entregues;
    meses[mes - 1].reprovados += entrada.reprovados;
  }
  return anos;
}

/** Variação em % de `atual` sobre `anterior`; null quando não há base para comparar. */
export function variacaoPercentual(atual: number, anterior: number): number | null {
  if (anterior <= 0) return null;
  return Math.round(((atual - anterior) / anterior) * 100);
}

/** "Bom dia", "Boa tarde" ou "Boa noite" pela hora local. */
export function saudacao(hora: number): string {
  if (hora < 12) return "Bom dia";
  if (hora < 18) return "Boa tarde";
  return "Boa noite";
}
