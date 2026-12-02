import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { CargaFinancas, GastoFixo, GastoVariavel, MesFinancasLido, SensitiveAccessStatus } from "@/types";

const mocks = vi.hoisted(() => ({
  carregarFinancas: vi.fn(),
  listarGastosFixos: vi.fn(),
  listarGastosVariaveis: vi.fn(),
  resumoFinancasAno: vi.fn(),
  criarGastoFixo: vi.fn(),
  criarGastoVariavel: vi.fn(),
  atualizarGastoFixo: vi.fn(),
}));
vi.mock("@/lib/db", () => ({ db: mocks }));

import { useFinancas } from "@/hooks/useFinancas";
import { chaveDaSessaoFinancas, definirSessaoFinancas, lerCacheFinancas } from "@/lib/financas-cache";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (erro: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

/** Os 24 meses que o backend devolve para `ano`, com valores por "AAAA-M". */
function anoLido(ano: number, valores: Record<string, Partial<Pick<MesFinancasLido, "faturado" | "variavel">>> = {}): MesFinancasLido[] {
  return [ano - 1, ano].flatMap((a) => Array.from({ length: 12 }, (_, i) => {
    const v = valores[`${a}-${i + 1}`] ?? {};
    return { ano: a, mes: i + 1, faturado: v.faturado === undefined ? 0 : v.faturado, variavel: v.variavel ?? 0 };
  }));
}

const HOJE = new Date("2026-11-18T12:00:00");
const FIXOS: GastoFixo[] = [{ id: 1, nome: "Aluguel", valor: 1000, vencimento_dia: 5, categoria: "Aluguel", ativo: true }];
const variaveisDe = (mes: number, valor = 50): GastoVariavel[] => [{ id: mes, descricao: `v${mes}`, valor, data: `2026-${String(mes).padStart(2, "0")}-02`, categoria: "Outros" }];
const carga = (mes: number, ano: number, extra: Partial<CargaFinancas> = {}): CargaFinancas => ({
  fixos: FIXOS, variaveis: variaveisDe(mes), meses: anoLido(ano, { [`${ano}-3`]: { faturado: 100 } }), ...extra,
});

const statusDe = (perfil: number, permissoes: string[] = ["VIEW_EXPENSES"], unlocked = true) =>
  ({ unlocked, active_profile_id: perfil, active_empresa_id: 1, permissions: permissoes } as unknown as SensitiveAccessStatus);
const SESSAO_A = chaveDaSessaoFinancas(statusDe(1));
const SESSAO_B = chaveDaSessaoFinancas(statusDe(2));

describe("cache de Finanças (stale-while-revalidate)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    definirSessaoFinancas(null);
    mocks.carregarFinancas.mockImplementation(async (mes: number, ano: number) => carga(mes, ano));
    mocks.listarGastosVariaveis.mockImplementation(async (mes: number) => variaveisDe(mes));
  });

  async function abrirEFechar(sessao: string | null) {
    const { result, unmount } = renderHook(() => useFinancas(11, 2026, sessao, HOJE));
    await waitFor(() => expect(result.current.loading.ano).toBe(false));
    unmount();
  }

  it("reabrir mostra o cache no primeiro render e a leitura por trás substitui", async () => {
    await abrirEFechar(SESSAO_A);
    const nova = deferred<CargaFinancas>();
    mocks.carregarFinancas.mockReturnValueOnce(nova.promise);
    const { result } = renderHook(() => useFinancas(11, 2026, SESSAO_A, HOJE));
    // Primeiro render, antes de qualquer resposta: os números do cache, sem "carregando".
    expect(result.current.loading).toEqual({ fixos: false, variaveis: false, ano: false });
    expect(result.current.gastosFixos).toEqual(FIXOS);
    expect(result.current.lido.meses[2]?.faturado).toBe(100);
    // Abrir a tela é ação da pessoa: a leitura renova a sessão (sem segundo plano).
    expect(mocks.carregarFinancas).toHaveBeenLastCalledWith(11, 2026);

    await act(async () => nova.resolve(carga(11, 2026, { meses: anoLido(2026, { "2026-3": { faturado: 300 } }) })));
    expect(result.current.lido.meses[2]?.faturado).toBe(300);
    expect(result.current.loading.ano).toBe(false);
    expect(lerCacheFinancas(SESSAO_A, 11, 2026)?.meses.find((m) => m.ano === 2026 && m.mes === 3)?.faturado).toBe(300);
  });

  it("se a leitura por trás falha, os números do cache saem da tela", async () => {
    await abrirEFechar(SESSAO_A);
    mocks.carregarFinancas.mockRejectedValueOnce(new Error("Perfil sem permissão"));
    const { result } = renderHook(() => useFinancas(11, 2026, SESSAO_A, HOJE));
    expect(result.current.gastosFixos).toEqual(FIXOS);
    await waitFor(() => expect(result.current.erros.ano).not.toBeNull());
    expect(result.current.gastosFixos).toEqual([]);
    expect(result.current.gastosVariaveis).toEqual([]);
    expect(result.current.lido.meses).toEqual([]);
    expect(lerCacheFinancas(SESSAO_A, 11, 2026)).toBeNull();
  });

  it("uma revalidação antiga que falha após sair da tela não apaga o cache da próxima abertura", async () => {
    await abrirEFechar(SESSAO_A);
    const leituraAntiga = deferred<CargaFinancas>();
    mocks.carregarFinancas.mockReturnValueOnce(leituraAntiga.promise);
    const antiga = renderHook(() => useFinancas(11, 2026, SESSAO_A, HOJE));
    expect(antiga.result.current.gastosFixos).toEqual(FIXOS);
    antiga.unmount();

    await act(async () => leituraAntiga.reject(new Error("resposta atrasada da tela anterior")));

    const novaLeitura = deferred<CargaFinancas>();
    mocks.carregarFinancas.mockReturnValueOnce(novaLeitura.promise);
    const atual = renderHook(() => useFinancas(11, 2026, SESSAO_A, HOJE));
    expect(atual.result.current.loading).toEqual({ fixos: false, variaveis: false, ano: false });
    expect(atual.result.current.gastosFixos).toEqual(FIXOS);
    await act(async () => novaLeitura.resolve(carga(11, 2026)));
  });

  it("outro perfil nunca vê o cache do anterior", async () => {
    await abrirEFechar(SESSAO_A);
    const nova = deferred<CargaFinancas>();
    mocks.carregarFinancas.mockReturnValueOnce(nova.promise);
    const { result } = renderHook(() => useFinancas(11, 2026, SESSAO_B, HOJE));
    expect(result.current.loading.fixos).toBe(true);
    expect(result.current.gastosFixos).toEqual([]);
    // E a volta ao perfil A também não acha nada: a troca apagou tudo.
    expect(lerCacheFinancas(SESSAO_A, 11, 2026)).toBeNull();
    await act(async () => nova.resolve(carga(11, 2026)));
  });

  it("bloquear (sessão nula) apaga o cache", async () => {
    await abrirEFechar(SESSAO_A);
    definirSessaoFinancas(chaveDaSessaoFinancas(statusDe(1, ["VIEW_EXPENSES"], false)));
    expect(lerCacheFinancas(SESSAO_A, 11, 2026)).toBeNull();
  });

  it("sem a permissão de gastos não há cache", async () => {
    expect(chaveDaSessaoFinancas(statusDe(1, []))).toBeNull();
    expect(chaveDaSessaoFinancas(statusDe(1, ["VIEW_EXPENSES"], false))).toBeNull();
    expect(chaveDaSessaoFinancas(null)).toBeNull();
    await abrirEFechar(SESSAO_A);
    // Perdeu a permissão: a sessão vira nula e o que estava guardado some.
    definirSessaoFinancas(chaveDaSessaoFinancas(statusDe(1, [])));
    expect(lerCacheFinancas(SESSAO_A, 11, 2026)).toBeNull();
    // Sem sessão nada é guardado.
    await abrirEFechar(null);
    expect(lerCacheFinancas(null, 11, 2026)).toBeNull();
    const { result } = renderHook(() => useFinancas(11, 2026, null, HOJE));
    expect(result.current.loading.fixos).toBe(true);
    await waitFor(() => expect(result.current.loading.fixos).toBe(false));
  });

  it("trocar para um mês já visto mostra o cache na hora e revalida só a lista do mês", async () => {
    const { result, rerender } = renderHook(({ mes }) => useFinancas(mes, 2026, SESSAO_A, HOJE), { initialProps: { mes: 11 } });
    await waitFor(() => expect(result.current.loading.ano).toBe(false));
    rerender({ mes: 10 });
    await waitFor(() => expect(result.current.gastosVariaveis).toEqual(variaveisDe(10)));
    rerender({ mes: 11 });
    const espera = deferred<GastoVariavel[]>();
    mocks.listarGastosVariaveis.mockReturnValueOnce(espera.promise);
    rerender({ mes: 10 });
    expect(result.current.gastosVariaveis).toEqual(variaveisDe(10));
    expect(result.current.loading.variaveis).toBe(false);
    await act(async () => espera.resolve(variaveisDe(10)));
  });
});
