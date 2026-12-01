import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { argSegundoPlano } from "@/lib/ao-vivo";
import { useAtualizacaoAoVivo } from "@/hooks/useAtualizacaoAoVivo";
import { db } from "@/lib/db";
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

type MesLido = Omit<MesFinancas, "fixo">;
interface AnoLido {
  anterior: MesLido[];
  meses: MesLido[];
  /** Perfil sem empresa ativa: o faturado não pôde ser lido (os variáveis sim). */
  semFaturado: boolean;
}

const VAZIO: AnoLido = { anterior: [], meses: [], semFaturado: false };

function mesmosMeses(a: MesLido[], b: MesLido[]) {
  return a.length === b.length && a.every((m, i) => {
    const o = b[i];
    return m.ano === o.ano && m.mes === o.mes && m.faturado === o.faturado && m.variavel === o.variavel && m.futuro === o.futuro;
  });
}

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

/**
 * Finanças de um ano e do anterior, mês a mês: faturado (OS entregues na data de saída e
 * vendas de consumíveis entregues na data da entrega), gastos variáveis do mês e o total dos
 * fixos ativos. O app não guarda histórico dos fixos, então todo mês passado usa o total de hoje,
 * como o gráfico antigo. Uma só leitura (`resumo_financas_ano`) traz os 24 meses já somados.
 * Recarga ao vivo que devolve os mesmos números não muda estado (nem redesenha o gráfico).
 */
export function useFinancasAno(ano: number, totalFixo: number, hoje = new Date()) {
  const [lido, setLido] = useState<AnoLido>(VAZIO);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const pedido = useRef(0);
  const ultimoLido = useRef<AnoLido>(VAZIO);
  const carregouUmaVez = useRef(false);
  const cargaVisivelPendente = useRef(false);
  // Mudança chegou durante a carga visível: o SELECT dela pode ter rodado antes do COMMIT remoto.
  const recargaPendente = useRef(false);
  const [tick, setTick] = useState(0);
  const recarregar = useCallback(() => setTick((n) => n + 1), []);
  const anoAtual = hoje.getFullYear();
  const mesAtual = hoje.getMonth() + 1;

  const carregar = useCallback(async ({ silencioso = false } = {}) => {
    if (silencioso && cargaVisivelPendente.current) {
      recargaPendente.current = true;
      return;
    }
    const meu = ++pedido.current;
    if (!silencioso) {
      cargaVisivelPendente.current = true;
      setLoading(true);
      setError(null);
    }
    try {
      let linhas: MesFinancasLido[] | null = null;
      try {
        linhas = await db.resumoFinancasAno(ano, ...argSegundoPlano(silencioso));
      } catch {
        linhas = null;
      }
      if (meu !== pedido.current) return;
      const preservarDados = silencioso && carregouUmaVez.current;
      if (linhas == null) {
        if (preservarDados) return;
        ultimoLido.current = VAZIO;
        setLido(VAZIO);
        setError("Não foi possível carregar o faturado e os gastos do ano.");
        return;
      }
      const novo = montarAno(ano, linhas, anoAtual, mesAtual);
      if (novo.semFaturado && preservarDados) return;
      if (!novo.semFaturado) carregouUmaVez.current = true;
      const atual = ultimoLido.current;
      if (atual.semFaturado !== novo.semFaturado || !mesmosMeses(atual.meses, novo.meses) || !mesmosMeses(atual.anterior, novo.anterior)) {
        ultimoLido.current = novo;
        setLido(novo);
      }
      setError(novo.semFaturado ? "Não foi possível carregar o faturado." : null);
    } finally {
      if (meu === pedido.current) {
        cargaVisivelPendente.current = false;
        setLoading(false);
        if (!silencioso && recargaPendente.current) {
          recargaPendente.current = false;
          void carregar({ silencioso: true });
        }
      }
    }
  }, [ano, anoAtual, mesAtual]);

  useEffect(() => {
    void carregar();
    return () => {
      ++pedido.current;
      cargaVisivelPendente.current = false;
      recargaPendente.current = false;
    };
  }, [carregar, tick]);

  // O faturado só depende da linha da OS (status, saída, valores): a verificação que muda o
  // orçamento grava a OS na mesma transação, então `verificacoes` não precisa recarregar o ano.
  useAtualizacaoAoVivo(["equipamentos", "gastos_variaveis", "orcamentos_insumos"], () => {
    void carregar({ silencioso: true });
  });

  // O total atual dos fixos vem da lista de gastos. Uma mudança nele recalcula os saldos
  // sem disparar outra leitura do ano ou renovar a sessão.
  const meses = useMemo(() => lido.meses.map((m) => ({ ...m, fixo: m.futuro ? 0 : totalFixo })), [lido.meses, totalFixo]);
  const anterior = useMemo(() => lido.anterior.map((m) => ({ ...m, fixo: m.futuro ? 0 : totalFixo })), [lido.anterior, totalFixo]);
  return { meses, anterior, loading, error, recarregar };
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
