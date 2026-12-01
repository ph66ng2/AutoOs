import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { useAtualizacaoAoVivo } from "@/hooks/useAtualizacaoAoVivo";
import { montarAno, VAZIO, type AnoLido } from "@/hooks/useFinancasAno";
import { argSegundoPlano, type MudancaAoVivo } from "@/lib/ao-vivo";
import { db } from "@/lib/db";
import { esquecerMesFinancas, gravarCacheFinancas, lerCacheFinancas, limparCacheFinancas } from "@/lib/financas-cache";
import type { CargaFinancas, GastoFixo, GastoVariavel, GastoVariavelInput, MesFinancasLido } from "@/types";

/** As três partes da tela: fixos ativos, variáveis do mês e os 24 meses do ano. */
export type ParteFinancas = "fixos" | "variaveis" | "ano";
const TODAS: ParteFinancas[] = ["fixos", "variaveis", "ano"];

/**
 * - `visivel`: abertura sem cache, troca de mês/ano sem cache, Recarregar, depois de salvar.
 *   Mostra "carregando" e renova a sessão.
 * - `revalidar`: há dados do cache na tela; lê por trás sem "carregando" (renova a sessão, é uma
 *   ação da pessoa). Se falhar, o que veio do cache sai da tela.
 * - `fundo`: recarga ao vivo/foco. Não renova a sessão; falha mantém o que já estava na tela.
 */
type Modo = "visivel" | "revalidar" | "fundo";

const ERRO_ANO = "Não foi possível carregar o faturado e os gastos do ano.";
const ERRO_SEM_FATURADO = "Não foi possível carregar o faturado.";
const MENSAGEM_ERRO: Record<"fixos" | "variaveis", string> = {
  fixos: "Erro ao carregar gastos fixos",
  variaveis: "Erro ao carregar gastos variáveis",
};

type PorParte<T> = Record<ParteFinancas, T>;
const porParte = <T,>(valor: T): PorParte<T> => ({ fixos: valor, variaveis: valor, ano: valor });

/** Partes que uma mudança ao vivo afeta (lista vazia = recarregar tudo). */
export function partesDasMudancas(mudancas: MudancaAoVivo[]): ParteFinancas[] {
  if (mudancas.length === 0) return TODAS;
  const partes = new Set<ParteFinancas>();
  for (const { tabela } of mudancas) {
    if (tabela === "gastos_fixos") partes.add("fixos");
    else if (tabela === "gastos_variaveis") { partes.add("variaveis"); partes.add("ano"); }
    // O faturado só depende da linha da OS e da venda; `verificacoes` não entra (ver AGENTS.md).
    else if (tabela === "equipamentos" || tabela === "orcamentos_insumos") partes.add("ano");
  }
  return TODAS.filter((p) => partes.has(p));
}

/**
 * Dados da tela de Finanças. A abertura e a troca de ano usam uma leitura só
 * (`carregar_financas`: fixos, variáveis do mês e o ano); trocar só o mês lê só a lista do mês;
 * as recargas ao vivo leem só a parte que mudou (duas ou mais partes viram a leitura única).
 * Com `sessao` (ver `chaveDaSessaoFinancas`), a última leitura de cada mês fica no cache em
 * memória: a tela abre com ela na hora e a leitura nova substitui só se algo mudou.
 * Resposta igual à anterior não troca estado (nem redesenha o gráfico).
 */
export function useFinancas(mes: number, ano: number, sessao: string | null, hoje = new Date()) {
  const anoAtual = hoje.getFullYear();
  const mesAtual = hoje.getMonth() + 1;
  const montar = (anoLido: number, linhas: MesFinancasLido[]) => montarAno(anoLido, linhas, anoAtual, mesAtual);

  // Estado inicial já do cache: com acerto, o primeiro quadro tem os números (sem esqueleto).
  const [inicial] = useState(() => lerCacheFinancas(sessao, mes, ano));
  const [fixos, setFixos] = useState<GastoFixo[]>(() => inicial?.fixos ?? []);
  const [variaveis, setVariaveis] = useState<GastoVariavel[]>(() => inicial?.variaveis ?? []);
  const [lido, setLido] = useState<AnoLido>(() => (inicial ? montar(ano, inicial.meses) : VAZIO));
  const [loading, setLoading] = useState<PorParte<boolean>>(() => porParte(!inicial));
  const [erros, setErros] = useState<PorParte<string | null>>(() => porParte(null));
  const [erroAnoTexto, setErroAnoTexto] = useState<string | null>(() =>
    inicial && montar(ano, inicial.meses).semFaturado ? ERRO_SEM_FATURADO : null);

  const params = useRef({ mes, ano, sessao, anoAtual, mesAtual });
  params.current = { mes, ano, sessao, anoAtual, mesAtual };

  // Guardas por parte: número do pedido em voo, carga visível pendente, recarga ao vivo adiada.
  const seq = useRef(0);
  const pedido = useRef<PorParte<number>>(porParte(0));
  const visivelPendente = useRef<PorParte<boolean>>(porParte(false));
  const carregouUmaVez = useRef<PorParte<boolean>>(porParte(Boolean(inicial)));
  const recargaPendente = useRef(new Set<ParteFinancas>());
  // O que está na tela, em texto (comparação barata) e cru (para o cache), com a origem de cada parte.
  const textoFixos = useRef<string | null>(inicial ? JSON.stringify(inicial.fixos) : null);
  const textoVariaveis = useRef<string | null>(inicial ? JSON.stringify(inicial.variaveis) : null);
  const ultimoLido = useRef<AnoLido>(lido);
  const naTela = useRef<{ fixos: GastoFixo[] | null; variaveis: GastoVariavel[] | null; variaveisDe: string | null; meses: MesFinancasLido[] | null; mesesDe: number | null }>(
    inicial
      ? { fixos: inicial.fixos, variaveis: inicial.variaveis, variaveisDe: `${ano}-${mes}`, meses: inicial.meses, mesesDe: ano }
      : { fixos: null, variaveis: null, variaveisDe: null, meses: null, mesesDe: null },
  );
  const montado = useRef(true);

  const definirLoading = (partes: ParteFinancas[], valor: boolean) => {
    setLoading((atual) => (partes.every((p) => atual[p] === valor) ? atual : { ...atual, ...Object.fromEntries(partes.map((p) => [p, valor])) }));
  };
  const definirErro = (parte: ParteFinancas, valor: string | null) => {
    setErros((atual) => (atual[parte] === valor ? atual : { ...atual, [parte]: valor }));
  };

  const aplicarFixos = (lista: GastoFixo[]) => {
    const texto = JSON.stringify(lista);
    naTela.current.fixos = lista;
    if (texto !== textoFixos.current) {
      textoFixos.current = texto;
      setFixos(lista);
    }
  };
  const aplicarVariaveis = (lista: GastoVariavel[], de: string) => {
    const texto = JSON.stringify(lista);
    naTela.current.variaveis = lista;
    naTela.current.variaveisDe = de;
    if (texto !== textoVariaveis.current) {
      textoVariaveis.current = texto;
      setVariaveis(lista);
    }
  };
  const aplicarAno = (novo: AnoLido) => {
    const atual = ultimoLido.current;
    if (atual.semFaturado !== novo.semFaturado || !mesmosMeses(atual.meses, novo.meses) || !mesmosMeses(atual.anterior, novo.anterior)) {
      ultimoLido.current = novo;
      setLido(novo);
    }
  };

  /** Grava no cache quando as três partes na tela são do mês/ano atual. */
  const guardarNoCache = () => {
    const { mes: m, ano: a, sessao: s } = params.current;
    const t = naTela.current;
    if (!t.fixos || !t.variaveis || !t.meses || t.variaveisDe !== `${a}-${m}` || t.mesesDe !== a) return;
    gravarCacheFinancas(s, m, a, { fixos: t.fixos, variaveis: t.variaveis, meses: t.meses });
  };

  const ler = useCallback(async (pedidas: ParteFinancas[], modo: Modo): Promise<void> => {
    let alvo = pedidas;
    if (modo === "fundo") {
      // Mudança chegou durante a carga visível: o SELECT dela pode ter rodado antes do COMMIT remoto.
      for (const p of alvo) if (visivelPendente.current[p]) recargaPendente.current.add(p);
      alvo = alvo.filter((p) => !visivelPendente.current[p]);
    }
    if (alvo.length === 0) return;
    const unica = alvo.length > 1;
    // A leitura única traz as três partes: todas passam a esperar por ela (menos as que têm
    // carga visível em andamento, numa recarga de fundo).
    if (unica) alvo = modo === "fundo" ? TODAS.filter((p) => !visivelPendente.current[p]) : TODAS;
    const { mes: m, ano: a, anoAtual: aa, mesAtual: ma } = params.current;
    const meu = ++seq.current;
    for (const p of alvo) pedido.current[p] = meu;
    if (modo !== "fundo") {
      for (const p of alvo) visivelPendente.current[p] = true;
      // Só as partes pedidas mostram "carregando" (a leitura única também traz as outras).
      if (modo === "visivel") definirLoading(alvo.filter((p) => pedidas.includes(p)), true);
      for (const p of alvo) definirErro(p, null);
      if (alvo.includes("ano") && modo === "visivel") setErroAnoTexto(null);
    }
    const segundoPlano = modo === "fundo";
    const minha = (p: ParteFinancas) => montado.current && pedido.current[p] === meu;
    try {
      let carga: Partial<CargaFinancas>;
      if (unica) carga = await db.carregarFinancas(m, a, ...argSegundoPlano(segundoPlano));
      else if (alvo[0] === "fixos") carga = { fixos: await db.listarGastosFixos(...argSegundoPlano(segundoPlano)) };
      else if (alvo[0] === "variaveis") carga = { variaveis: await db.listarGastosVariaveis(m, a, ...argSegundoPlano(segundoPlano)) };
      else carga = { meses: await db.resumoFinancasAno(a, ...argSegundoPlano(segundoPlano)) };

      if (carga.fixos && minha("fixos")) {
        aplicarFixos(carga.fixos);
        carregouUmaVez.current.fixos = true;
        definirErro("fixos", null);
      }
      if (carga.variaveis && minha("variaveis")) {
        aplicarVariaveis(carga.variaveis, `${a}-${m}`);
        carregouUmaVez.current.variaveis = true;
        definirErro("variaveis", null);
      }
      if (carga.meses && minha("ano")) {
        const novo = montarAno(a, carga.meses, aa, ma);
        // Sem faturado numa recarga de fundo: fica o que já estava na tela.
        if (!(novo.semFaturado && modo === "fundo" && carregouUmaVez.current.ano)) {
          if (!novo.semFaturado) carregouUmaVez.current.ano = true;
          naTela.current.meses = carga.meses;
          naTela.current.mesesDe = a;
          aplicarAno(novo);
          setErroAnoTexto(novo.semFaturado ? ERRO_SEM_FATURADO : null);
        }
      }
      if (alvo.some(minha)) guardarNoCache();
    } catch (err) {
      // Só uma falha ainda pertencente a esta tela pode invalidar o cache. Uma promessa antiga
      // pode rejeitar depois do unmount e não deve apagar os dados da próxima abertura.
      const pedidoAtual = alvo.some(minha);
      if (pedidoAtual) esquecerMesFinancas(m, a);
      for (const p of alvo) {
        if (!minha(p)) continue;
        if (modo === "fundo" && carregouUmaVez.current[p]) continue;
        if (modo === "revalidar") {
          // Os números vieram do cache e não se confirmaram: saem da tela.
          carregouUmaVez.current[p] = false;
          if (p === "fixos") { naTela.current.fixos = null; textoFixos.current = null; setFixos([]); }
          if (p === "variaveis") { naTela.current.variaveis = null; textoVariaveis.current = null; setVariaveis([]); }
        }
        if (p === "ano") {
          naTela.current.meses = null;
          ultimoLido.current = VAZIO;
          setLido(VAZIO);
          setErroAnoTexto(ERRO_ANO);
        } else {
          definirErro(p, String(err) || MENSAGEM_ERRO[p]);
          console.error(MENSAGEM_ERRO[p], err);
        }
      }
    } finally {
      const minhas = alvo.filter(minha);
      if (minhas.length > 0 && modo !== "fundo") {
        for (const p of minhas) visivelPendente.current[p] = false;
        definirLoading(minhas, false);
        const adiadas = TODAS.filter((p) => recargaPendente.current.has(p) && !visivelPendente.current[p]);
        for (const p of adiadas) recargaPendente.current.delete(p);
        if (adiadas.length > 0) void ler(adiadas, "fundo");
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- tudo o que muda vem por refs
  }, []);

  // Abertura e troca de mês/ano/sessão. Layout effect: o acerto no cache entra antes da pintura.
  const anterior = useRef<{ mes: number; ano: number; sessao: string | null } | null>(null);
  useLayoutEffect(() => {
    montado.current = true;
    const antes = anterior.current;
    anterior.current = { mes, ano, sessao };
    const primeira = antes === null;
    if (primeira && inicial) {
      void ler(TODAS, "revalidar");
      return;
    }
    if (!primeira && antes.mes === mes && antes.ano === ano && antes.sessao === sessao) return;
    const soMes = !primeira && antes.ano === ano && antes.sessao === sessao;
    const partes: ParteFinancas[] = soMes ? ["variaveis"] : primeira || antes.sessao !== sessao ? TODAS : ["variaveis", "ano"];
    const doCache = lerCacheFinancas(sessao, mes, ano);
    if (doCache) {
      // Os fixos não dependem do mês: com a sessão igual, os da tela são os mais novos.
      if (partes.includes("fixos")) { aplicarFixos(doCache.fixos); carregouUmaVez.current.fixos = true; }
      aplicarVariaveis(doCache.variaveis, `${ano}-${mes}`);
      carregouUmaVez.current.variaveis = true;
      if (partes.includes("ano")) {
        const novo = montarAno(ano, doCache.meses, anoAtual, mesAtual);
        naTela.current.meses = doCache.meses;
        naTela.current.mesesDe = ano;
        carregouUmaVez.current.ano = !novo.semFaturado;
        aplicarAno(novo);
        setErroAnoTexto(novo.semFaturado ? ERRO_SEM_FATURADO : null);
      }
      definirLoading(partes, false);
      void ler(partes, "revalidar");
    } else {
      void ler(partes, "visivel");
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- reage só a mês, ano e sessão
  }, [mes, ano, sessao]);

  useLayoutEffect(() => () => {
    montado.current = false;
    recargaPendente.current.clear();
    anterior.current = null;
    for (const p of TODAS) visivelPendente.current[p] = false;
  }, []);

  useAtualizacaoAoVivo(["gastos_fixos", "gastos_variaveis", "equipamentos", "orcamentos_insumos"], (mudancas) => {
    const partes = partesDasMudancas(mudancas);
    if (partes.length > 0) void ler(partes, "fundo");
  });

  const recarregar = useCallback(() => ler(TODAS, "visivel"), [ler]);

  const salvar = useCallback(async (gravar: () => Promise<unknown>, partes: ParteFinancas[]) => {
    try {
      await gravar();
    } catch (err: any) {
      return { sucesso: false as const, erro: err?.toString() };
    }
    // Qualquer mês guardado pode conter o gasto alterado.
    limparCacheFinancas();
    await ler(partes, "visivel");
    return { sucesso: true as const };
  }, [ler]);

  const criarGastoFixoMutation = useCallback((input: Omit<GastoFixo, "id">) =>
    salvar(() => db.criarGastoFixo(input), ["fixos"]), [salvar]);
  const atualizarGastoFixoMutation = useCallback((id: number, input: Omit<GastoFixo, "id">) =>
    salvar(() => db.atualizarGastoFixo(id, input), ["fixos"]), [salvar]);
  const criarGastoVariavelMutation = useCallback((input: GastoVariavelInput) =>
    salvar(() => db.criarGastoVariavel(input), ["variaveis", "ano"]), [salvar]);

  return {
    gastosFixos: fixos,
    gastosVariaveis: variaveis,
    lido,
    loading,
    erros: { ...erros, ano: erroAnoTexto },
    recarregar,
    criarGastoFixoMutation,
    atualizarGastoFixoMutation,
    criarGastoVariavelMutation,
  };
}

function mesmosMeses(a: AnoLido["meses"], b: AnoLido["meses"]) {
  return a.length === b.length && a.every((m, i) => {
    const o = b[i];
    return m.ano === o.ano && m.mes === o.mes && m.faturado === o.faturado && m.variavel === o.variavel && m.futuro === o.futuro;
  });
}
