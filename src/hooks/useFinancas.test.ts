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

import { distribuirMudancas, recarregarTodas } from "@/lib/ao-vivo";
import { montarAno } from "@/hooks/useFinancasAno";
import { partesDasMudancas, useFinancas } from "@/hooks/useFinancas";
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

describe("useFinancas", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    definirSessaoFinancas(null);
    mocks.carregarFinancas.mockImplementation(async (mes: number, ano: number) => carga(mes, ano));
    mocks.listarGastosFixos.mockResolvedValue(FIXOS);
    mocks.listarGastosVariaveis.mockImplementation(async (mes: number) => variaveisDe(mes));
    mocks.resumoFinancasAno.mockImplementation(async (ano: number) => anoLido(ano, { [`${ano}-3`]: { faturado: 100 } }));
  });

  it("abre com uma leitura só e ignora meses futuros", async () => {
    const { result } = renderHook(() => useFinancas(11, 2026, null, HOJE));
    await waitFor(() => expect(result.current.loading).toEqual({ fixos: false, variaveis: false, ano: false }));
    expect(mocks.carregarFinancas).toHaveBeenCalledTimes(1);
    expect(mocks.carregarFinancas).toHaveBeenCalledWith(11, 2026);
    expect(mocks.listarGastosFixos).not.toHaveBeenCalled();
    expect(result.current.gastosFixos).toEqual(FIXOS);
    expect(result.current.gastosVariaveis).toEqual(variaveisDe(11));
    expect(result.current.lido.meses[2]).toMatchObject({ faturado: 100 });
    expect(result.current.lido.meses[11]).toMatchObject({ futuro: true, faturado: 0 });
    expect(result.current.erros).toEqual({ fixos: null, variaveis: null, ano: null });
  });

  it("trocar o mês lê só a lista do mês; trocar o ano usa a leitura única", async () => {
    const { result, rerender } = renderHook(({ mes, ano }) => useFinancas(mes, ano, null, HOJE), { initialProps: { mes: 11, ano: 2026 } });
    await waitFor(() => expect(result.current.loading.variaveis).toBe(false));
    rerender({ mes: 10, ano: 2026 });
    await waitFor(() => expect(result.current.gastosVariaveis).toEqual(variaveisDe(10)));
    expect(mocks.listarGastosVariaveis).toHaveBeenCalledWith(10, 2026);
    expect(mocks.carregarFinancas).toHaveBeenCalledTimes(1);
    expect(mocks.resumoFinancasAno).not.toHaveBeenCalled();

    rerender({ mes: 12, ano: 2025 });
    await waitFor(() => expect(mocks.carregarFinancas).toHaveBeenLastCalledWith(12, 2025));
    await waitFor(() => expect(result.current.lido.meses[0]?.ano).toBe(2025));
    expect(mocks.carregarFinancas).toHaveBeenCalledTimes(2);
  });

  it("ignora a resposta do ano anterior se o ano já mudou", async () => {
    const antiga = deferred<CargaFinancas>();
    const nova = deferred<CargaFinancas>();
    mocks.carregarFinancas.mockReturnValueOnce(antiga.promise).mockReturnValueOnce(nova.promise);
    const { result, rerender } = renderHook(({ ano }) => useFinancas(6, ano, null, HOJE), { initialProps: { ano: 2026 } });
    await waitFor(() => expect(mocks.carregarFinancas).toHaveBeenCalledTimes(1));
    rerender({ ano: 2025 });
    await waitFor(() => expect(mocks.carregarFinancas).toHaveBeenCalledTimes(2));

    await act(async () => antiga.resolve(carga(6, 2026, { meses: anoLido(2026, { "2026-11": { faturado: 99999 } }) })));
    expect(result.current.lido.meses).toEqual([]);
    expect(result.current.loading.ano).toBe(true);

    await act(async () => nova.resolve(carga(6, 2025, { meses: anoLido(2025, { "2025-6": { faturado: 500 } }) })));
    await waitFor(() => expect(result.current.loading.ano).toBe(false));
    expect(result.current.lido.meses[5]?.faturado).toBe(500);
    expect(result.current.lido.meses.some((m) => m.faturado === 99999)).toBe(false);
  });

  it("ao vivo lê só a parte que mudou, em segundo plano, e ignora leitura atrasada", async () => {
    const { result } = renderHook(() => useFinancas(11, 2026, null, HOJE));
    await waitFor(() => expect(result.current.loading.ano).toBe(false));
    const atrasada = deferred<MesFinancasLido[]>();
    const atual = deferred<MesFinancasLido[]>();
    mocks.resumoFinancasAno.mockReturnValueOnce(atrasada.promise).mockReturnValueOnce(atual.promise);

    act(() => distribuirMudancas([{ tabela: "equipamentos", id: 10, referencia: null, operacao: "U" }]));
    act(() => distribuirMudancas([{ tabela: "orcamentos_insumos", id: 20, referencia: null, operacao: "U" }]));
    expect(mocks.resumoFinancasAno).toHaveBeenCalledTimes(2);
    expect(mocks.resumoFinancasAno).toHaveBeenLastCalledWith(2026, true);
    expect(result.current.loading.ano).toBe(false);

    await act(async () => atual.resolve(anoLido(2026, { "2026-3": { faturado: 250 } })));
    await act(async () => atrasada.resolve(anoLido(2026)));
    expect(result.current.lido.meses[2]?.faturado).toBe(250);

    act(() => distribuirMudancas([{ tabela: "verificacoes", id: 20, referencia: 10, operacao: "U" }]));
    expect(mocks.resumoFinancasAno).toHaveBeenCalledTimes(2);
  });

  it("recarga ao vivo com os mesmos números não troca estado", async () => {
    const { result } = renderHook(() => useFinancas(11, 2026, null, HOJE));
    await waitFor(() => expect(result.current.loading.ano).toBe(false));
    const { lido, gastosFixos, gastosVariaveis } = result.current;
    await act(async () => recarregarTodas());
    expect(mocks.carregarFinancas).toHaveBeenLastCalledWith(11, 2026, true);
    expect(result.current.lido).toBe(lido);
    expect(result.current.gastosFixos).toBe(gastosFixos);
    expect(result.current.gastosVariaveis).toBe(gastosVariaveis);
  });

  it("mudança durante a carga visível recarrega depois dela", async () => {
    const primeira = deferred<CargaFinancas>();
    mocks.carregarFinancas.mockReturnValueOnce(primeira.promise);
    const { result } = renderHook(() => useFinancas(11, 2026, null, HOJE));
    act(() => distribuirMudancas([{ tabela: "gastos_fixos", id: null, referencia: null, operacao: "U" }]));
    expect(mocks.listarGastosFixos).not.toHaveBeenCalled();
    await act(async () => primeira.resolve(carga(11, 2026)));
    await waitFor(() => expect(mocks.listarGastosFixos).toHaveBeenCalledWith(true));
    expect(result.current.loading.fixos).toBe(false);
  });

  it("falha antes da primeira leitura mostra o erro; depois, a falha em segundo plano mantém os dados", async () => {
    mocks.carregarFinancas.mockRejectedValueOnce(new Error("Falha inicial"));
    const { result } = renderHook(() => useFinancas(11, 2026, null, HOJE));
    await waitFor(() => expect(result.current.loading.ano).toBe(false));
    expect(result.current.erros.ano).toBe("Não foi possível carregar o faturado e os gastos do ano.");
    expect(result.current.erros.fixos).toContain("Falha inicial");

    await act(async () => recarregarTodas());
    expect(result.current.erros).toEqual({ fixos: null, variaveis: null, ano: null });
    expect(result.current.lido.meses[2]?.faturado).toBe(100);

    mocks.carregarFinancas.mockRejectedValueOnce(new Error("Falha em segundo plano"));
    await act(async () => distribuirMudancas([{ tabela: "gastos_variaveis", id: null, referencia: null, operacao: "I" }]));
    expect(result.current.erros).toEqual({ fixos: null, variaveis: null, ano: null });
    expect(result.current.lido.meses[2]?.faturado).toBe(100);
    expect(result.current.gastosFixos).toEqual(FIXOS);
  });

  it("perfil sem empresa ativa: mostra os variáveis e avisa que o faturado não carregou", async () => {
    mocks.carregarFinancas.mockResolvedValue(carga(11, 2026, { meses: anoLido(2026, { "2026-3": { variavel: 250 } }).map((m) => ({ ...m, faturado: null })) }));
    const { result } = renderHook(() => useFinancas(11, 2026, null, HOJE));
    await waitFor(() => expect(result.current.loading.ano).toBe(false));
    expect(result.current.erros.ano).toBe("Não foi possível carregar o faturado.");
    expect(result.current.lido.meses[2]).toMatchObject({ variavel: 250, faturado: 0 });
  });

  it("salvar um variável relê lista e ano numa leitura e esquece o cache", async () => {
    const { result } = renderHook(() => useFinancas(11, 2026, SESSAO_A, HOJE));
    await waitFor(() => expect(result.current.loading.ano).toBe(false));
    expect(lerCacheFinancas(SESSAO_A, 10, 2026)).toBeNull();
    expect(lerCacheFinancas(SESSAO_A, 11, 2026)).not.toBeNull();
    mocks.criarGastoVariavel.mockResolvedValue({});
    const novo = deferred<CargaFinancas>();
    mocks.carregarFinancas.mockReturnValueOnce(novo.promise);
    let fim!: Promise<unknown>;
    await act(async () => {
      fim = result.current.criarGastoVariavelMutation({ descricao: "x", valor: 1, data: "2026-11-03", categoria: "Outros" });
      await new Promise((r) => setTimeout(r, 0));
    });
    // Durante a releitura, o mês guardado já não vale.
    expect(lerCacheFinancas(SESSAO_A, 11, 2026)).toBeNull();
    await act(async () => { novo.resolve(carga(11, 2026, { variaveis: variaveisDe(11, 77) })); await fim; });
    expect(mocks.carregarFinancas).toHaveBeenLastCalledWith(11, 2026);
    expect(result.current.gastosVariaveis[0]?.valor).toBe(77);
    expect(lerCacheFinancas(SESSAO_A, 11, 2026)?.variaveis[0]?.valor).toBe(77);
  });
});

describe("partesDasMudancas", () => {
  it("mapeia tabelas para as partes da tela", () => {
    expect(partesDasMudancas([])).toEqual(["fixos", "variaveis", "ano"]);
    const m = (tabela: string) => ({ tabela, id: null, referencia: null, operacao: "U" as const });
    expect(partesDasMudancas([m("gastos_fixos")])).toEqual(["fixos"]);
    expect(partesDasMudancas([m("gastos_variaveis")])).toEqual(["variaveis", "ano"]);
    expect(partesDasMudancas([m("equipamentos"), m("orcamentos_insumos")])).toEqual(["ano"]);
    expect(partesDasMudancas([m("verificacoes")])).toEqual([]);
  });
});

describe("montarAno", () => {
  it("meses ausentes na resposta ficam zerados e os futuros sempre zerados", () => {
    const ano = montarAno(2026, [{ ano: 2026, mes: 1, faturado: 10, variavel: 2 }, { ano: 2026, mes: 12, faturado: 9, variavel: 9 }], 2026, 11);
    expect(ano.anterior).toHaveLength(12);
    expect(ano.meses[0]).toMatchObject({ faturado: 10, variavel: 2, futuro: false });
    expect(ano.meses[1]).toMatchObject({ faturado: 0, variavel: 0 });
    expect(ano.meses[11]).toMatchObject({ faturado: 0, variavel: 0, futuro: true });
    expect(ano.semFaturado).toBe(false);
  });
});
