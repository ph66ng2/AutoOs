import { useCallback } from "react";
import { baixarCsv } from "@/lib/exportacao-csv";
import type { GastoFixo, GastoVariavel, MesFinancasLido } from "@/types";

export interface MesFinancas {
  /** 1 a 12. */
  mes: number;
  ano: number;
  faturado: number;
  fixo: number;
  variavel: number;
  /** Mês que ainda não chegou: fica vazio no gráfico. */
  futuro: boolean;
}

export type MesLido = Omit<MesFinancas, "fixo">;
export interface AnoLido {
  anterior: MesLido[];
  meses: MesLido[];
  /** Perfil sem empresa ativa: o faturado não pôde ser lido (os variáveis sim). */
  semFaturado: boolean;
}

export const VAZIO: AnoLido = { anterior: [], meses: [], semFaturado: false };

/** Os 24 meses do ano anterior e do escolhido, com os que ainda não chegaram zerados. */
export function montarAno(ano: number, linhas: MesFinancasLido[], anoAtual: number, mesAtual: number): AnoLido {
  const porChave = new Map(linhas.map((l) => [l.ano * 100 + l.mes, l]));
  let semFaturado = false;
  const todos = [ano - 1, ano].flatMap((a) => Array.from({ length: 12 }, (_, i) => {
    const mes = i + 1;
    const futuro = a > anoAtual || (a === anoAtual && mes > mesAtual);
    const linha = porChave.get(a * 100 + mes);
    if (linha && linha.faturado == null) semFaturado = true;
    return {
      mes,
      ano: a,
      futuro,
      faturado: futuro ? 0 : linha?.faturado ?? 0,
      variavel: futuro ? 0 : linha?.variavel ?? 0,
    };
  }));
  return { anterior: todos.slice(0, 12), meses: todos.slice(12), semFaturado };
}

/** Os meses com o total atual dos fixos (o app não guarda histórico dos fixos: todo mês passado
 *  usa o total de hoje, como o gráfico antigo; mês futuro fica zerado). */
export function comFixo(meses: MesLido[], totalFixo: number): MesFinancas[] {
  return meses.map((m) => ({ ...m, fixo: m.futuro ? 0 : totalFixo }));
}

function campoCsv(valor: unknown) {
  const texto = valor == null ? "" : String(valor);
  return `"${texto.replace(/"/g, '""')}"`;
}

/** Baixa os lançamentos do mês em CSV. */
export function useExportarLancamentos() {
  return useCallback(async (mes: number, ano: number, fixos: GastoFixo[], variaveis: GastoVariavel[]) => {
    const linhas = [
      ["tipo", "descricao", "categoria", "data ou vencimento", "valor"].map(campoCsv).join(","),
      ...fixos
        .filter((g) => g.ativo !== false)
        .map((g) => ["fixo", g.nome, g.categoria, g.vencimento_dia ? `dia ${g.vencimento_dia}` : "", g.valor.toFixed(2)].map(campoCsv).join(",")),
      ...variaveis.map((g) => ["variável", g.descricao, g.categoria, g.data, g.valor.toFixed(2)].map(campoCsv).join(",")),
    ];
    const nome = `financas-${ano}-${String(mes).padStart(2, "0")}.csv`;
    return baixarCsv(linhas, nome);
  }, []);
}
