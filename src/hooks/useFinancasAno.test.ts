import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  listarReceitaOsEntregue: vi.fn(),
  listarReceitaConsumiveisEntregues: vi.fn(),
  totalVariavelPorMes: vi.fn(),
}));
vi.mock("@/lib/db", () => ({ db: mocks }));

import { distribuirMudancas } from "@/lib/ao-vivo";
import { useFinancasAno } from "@/hooks/useFinancasAno";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

describe("useFinancasAno", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.listarReceitaConsumiveisEntregues.mockResolvedValue([]);
    mocks.totalVariavelPorMes.mockResolvedValue([]);
  });

  it("ignora a resposta do ano anterior se o ano já mudou", async () => {
    const antiga = deferred<unknown[]>();
    const nova = deferred<unknown[]>();
    mocks.listarReceitaOsEntregue.mockReturnValueOnce(antiga.promise).mockReturnValueOnce(nova.promise);
    const hoje = new Date("2026-11-18T12:00:00");

    const { result, rerender } = renderHook(({ ano }: { ano: number }) => useFinancasAno(ano, 1000, hoje), {
      initialProps: { ano: 2026 },
    });

    await waitFor(() => expect(mocks.listarReceitaOsEntregue).toHaveBeenCalledTimes(1));
    rerender({ ano: 2025 });
    await waitFor(() => expect(mocks.listarReceitaOsEntregue).toHaveBeenCalledTimes(2));

    await act(async () => {
      antiga.resolve([{ data_saida: "2026-11-10", valor: 99999 }]);
      await antiga.promise;
    });

    expect(result.current.meses).toEqual([]);
    expect(result.current.loading).toBe(true);

    await act(async () => {
      nova.resolve([{ data_saida: "2025-06-10", valor: 500 }]);
      await nova.promise;
    });

    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.meses.map((m) => m.ano)).toEqual(Array(12).fill(2025));
    expect(result.current.meses[5]?.faturado).toBe(500);
    expect(result.current.meses.some((m) => m.faturado === 99999)).toBe(false);
  });

  it("atualiza os dois anos em segundo plano e ignora uma leitura ao vivo atrasada", async () => {
    const inicial = { data_saida: "2026-03-10", valor: 100 };
    const atrasada = deferred<unknown[]>();
    const atual = deferred<unknown[]>();
    mocks.listarReceitaOsEntregue.mockResolvedValueOnce([inicial])
      .mockReturnValueOnce(atrasada.promise).mockReturnValueOnce(atual.promise);
    const { result } = renderHook(() => useFinancasAno(2026, 40, new Date("2026-11-18T12:00:00")));
    await waitFor(() => expect(result.current.loading).toBe(false));
    mocks.totalVariavelPorMes.mockClear();

    act(() => distribuirMudancas([{ tabela: "equipamentos", id: 10, referencia: null, operacao: "U" }]));
    act(() => distribuirMudancas([{ tabela: "verificacoes", id: 20, referencia: 10, operacao: "U" }]));
    expect(mocks.listarReceitaOsEntregue).toHaveBeenCalledTimes(3);
    expect(mocks.listarReceitaOsEntregue).toHaveBeenLastCalledWith(2024, 2027, true);
    expect(mocks.totalVariavelPorMes).toHaveBeenCalledTimes(2);
    expect(mocks.totalVariavelPorMes.mock.calls.every((args) => args[2] === true)).toBe(true);
    expect(result.current.loading).toBe(false);
    expect(result.current.meses[2]?.faturado).toBe(100);

    await act(async () => atual.resolve([
      { ...inicial, valor: 250 },
      { ...inicial, data_saida: "2025-03-10", valor: 80 },
    ]));
    await act(async () => atrasada.resolve([]));
    expect(result.current.meses[2]).toMatchObject({ faturado: 250, fixo: 40 });
    expect(result.current.anterior[2]?.faturado).toBe(80);
  });

  it.each([
    ["faturado", "Não foi possível carregar o faturado."],
    ["gastos", "Não foi possível carregar os gastos de alguns meses."],
  ])("mostra a falha silenciosa de %s antes da primeira leitura completa", async (origem, mensagem) => {
    mocks.listarReceitaOsEntregue.mockRejectedValueOnce(new Error("Falha inicial"));
    const { result } = renderHook(() => useFinancasAno(2026, 1000, new Date("2026-11-18T12:00:00")));
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.error).toBe("Não foi possível carregar o faturado.");

    mocks.listarReceitaOsEntregue.mockResolvedValue([]);
    const leitura = origem === "faturado" ? mocks.listarReceitaOsEntregue : mocks.totalVariavelPorMes;
    leitura.mockRejectedValueOnce(new Error("Falha em segundo plano"));
    await act(async () => distribuirMudancas([{ tabela: "equipamentos", id: 10, referencia: null, operacao: "U" }]));
    expect(result.current.loading).toBe(false);
    expect(result.current.error).toBe(mensagem);

  });

  it("avisa quando a leitura dos gastos falha em vez de tratar os meses como zero", async () => {
    mocks.listarReceitaOsEntregue.mockResolvedValue([]);
    mocks.totalVariavelPorMes.mockRejectedValue(new Error("falha nos gastos"));
    const { result } = renderHook(() => useFinancasAno(2026, 1000, new Date("2026-11-18T12:00:00")));
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.error).toBe("Não foi possível carregar os gastos de alguns meses.");
    expect(result.current.meses).toEqual([]);
    expect(result.current.anterior).toEqual([]);
  });

  it("lê os gastos variáveis dos dois anos numa só chamada e ignora meses futuros", async () => {
    mocks.listarReceitaOsEntregue.mockResolvedValue([]);
    mocks.totalVariavelPorMes.mockResolvedValue([
      { ano: 2025, mes: 12, total_variavel: 70 },
      { ano: 2026, mes: 3, total_variavel: 250 },
      { ano: 2026, mes: 12, total_variavel: 999 },
    ]);
    const { result } = renderHook(() => useFinancasAno(2026, 0, new Date("2026-11-18T12:00:00")));
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(mocks.totalVariavelPorMes).toHaveBeenCalledTimes(1);
    expect(mocks.totalVariavelPorMes).toHaveBeenCalledWith(2025, 2026);
    expect(result.current.meses[2]?.variavel).toBe(250);
    expect(result.current.anterior[11]?.variavel).toBe(70);
    expect(result.current.meses[11]).toMatchObject({ futuro: true, variavel: 0 });
  });
  it("soma todas as OS entregues do ano (mais de 50), pedindo o período inteiro ao backend", async () => {
    // 60 OS aprovadas em março: a lista antiga (LIMIT 50) perderia 10 delas.
    mocks.listarReceitaOsEntregue.mockResolvedValue(
      Array.from({ length: 60 }, (_, i) => ({ data_saida: `2026-03-${String((i % 28) + 1).padStart(2, "0")}`, valor: 100 })),
    );
    const hoje = new Date("2026-11-18T12:00:00");
    const { result } = renderHook(() => useFinancasAno(2026, 0, hoje));
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(mocks.listarReceitaOsEntregue).toHaveBeenCalledWith(2024, 2027);
    expect(result.current.meses[2]?.faturado).toBe(6000);
  });
it("venda de consumíveis entregue entra no mês da entrega, e um ano só de consumíveis aparece", async () => {
    mocks.listarReceitaOsEntregue.mockResolvedValue([]);
    mocks.listarReceitaConsumiveisEntregues.mockResolvedValue([
      { data: "2026-05-10", valor_total: 250 },
      { data: "2025-03-02", valor_total: 80 },
    ]);
    const { result } = renderHook(() => useFinancasAno(2026, 0, new Date("2026-11-18T12:00:00")));
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(mocks.listarReceitaConsumiveisEntregues).toHaveBeenCalledWith(2024, 2027);
    expect(result.current.meses[4]?.faturado).toBe(250);
    expect(result.current.anterior[2]?.faturado).toBe(80);
    expect(result.current.error).toBeNull();
  });

  it("OS e consumíveis do mesmo mês somam no faturado", async () => {
    mocks.listarReceitaOsEntregue.mockResolvedValue([{ data_saida: "2026-05-02", valor: 1000 }]);
    mocks.listarReceitaConsumiveisEntregues.mockResolvedValue([{ data: "2026-05-20", valor_total: 300 }]);
    const { result } = renderHook(() => useFinancasAno(2026, 0, new Date("2026-11-18T12:00:00")));
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.meses[4]?.faturado).toBe(1300);
  });

  it("sem uma das duas leituras do faturado, mostra o erro e não zera o ano em silêncio", async () => {
    mocks.listarReceitaOsEntregue.mockResolvedValue([]);
    mocks.listarReceitaConsumiveisEntregues.mockRejectedValue(new Error("rede"));
    const { result } = renderHook(() => useFinancasAno(2026, 0, new Date("2026-11-18T12:00:00")));
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.error).toBe("Não foi possível carregar o faturado.");
  });
});
