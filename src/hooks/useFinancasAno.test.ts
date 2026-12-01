import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MesFinancasLido } from "@/types";

const mocks = vi.hoisted(() => ({
  resumoFinancasAno: vi.fn(),
}));
vi.mock("@/lib/db", () => ({ db: mocks }));

import { distribuirMudancas } from "@/lib/ao-vivo";
import { montarAno, useFinancasAno } from "@/hooks/useFinancasAno";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

/** Os 24 meses que o backend devolve para `ano`, com valores por "AAAA-M". */
function anoLido(ano: number, valores: Record<string, Partial<Pick<MesFinancasLido, "faturado" | "variavel">>> = {}): MesFinancasLido[] {
  return [ano - 1, ano].flatMap((a) => Array.from({ length: 12 }, (_, i) => {
    const v = valores[`${a}-${i + 1}`] ?? {};
    return { ano: a, mes: i + 1, faturado: v.faturado === undefined ? 0 : v.faturado, variavel: v.variavel ?? 0 };
  }));
}

const HOJE = new Date("2026-11-18T12:00:00");

describe("useFinancasAno", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.resumoFinancasAno.mockImplementation(async (ano: number) => anoLido(ano));
  });

  it("lê os 24 meses numa só chamada e ignora meses futuros", async () => {
    mocks.resumoFinancasAno.mockResolvedValue(anoLido(2026, {
      "2025-12": { variavel: 70, faturado: 10 },
      "2026-3": { variavel: 250, faturado: 1300 },
      "2026-12": { variavel: 999, faturado: 999 },
    }));
    const { result } = renderHook(() => useFinancasAno(2026, 40, HOJE));
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(mocks.resumoFinancasAno).toHaveBeenCalledTimes(1);
    expect(mocks.resumoFinancasAno).toHaveBeenCalledWith(2026);
    expect(result.current.meses[2]).toMatchObject({ ano: 2026, mes: 3, variavel: 250, faturado: 1300, fixo: 40 });
    expect(result.current.anterior[11]).toMatchObject({ ano: 2025, mes: 12, variavel: 70, faturado: 10 });
    expect(result.current.meses[11]).toMatchObject({ futuro: true, variavel: 0, faturado: 0, fixo: 0 });
    expect(result.current.error).toBeNull();
  });

  it("ignora a resposta do ano anterior se o ano já mudou", async () => {
    const antiga = deferred<MesFinancasLido[]>();
    const nova = deferred<MesFinancasLido[]>();
    mocks.resumoFinancasAno.mockReturnValueOnce(antiga.promise).mockReturnValueOnce(nova.promise);

    const { result, rerender } = renderHook(({ ano }: { ano: number }) => useFinancasAno(ano, 1000, HOJE), {
      initialProps: { ano: 2026 },
    });

    await waitFor(() => expect(mocks.resumoFinancasAno).toHaveBeenCalledTimes(1));
    rerender({ ano: 2025 });
    await waitFor(() => expect(mocks.resumoFinancasAno).toHaveBeenCalledTimes(2));

    await act(async () => {
      antiga.resolve(anoLido(2026, { "2026-11": { faturado: 99999 } }));
      await antiga.promise;
    });

    expect(result.current.meses).toEqual([]);
    expect(result.current.loading).toBe(true);

    await act(async () => {
      nova.resolve(anoLido(2025, { "2025-6": { faturado: 500 } }));
      await nova.promise;
    });

    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.meses.map((m) => m.ano)).toEqual(Array(12).fill(2025));
    expect(result.current.meses[5]?.faturado).toBe(500);
    expect(result.current.meses.some((m) => m.faturado === 99999)).toBe(false);
  });

  it("atualiza em segundo plano e ignora uma leitura ao vivo atrasada", async () => {
    const atrasada = deferred<MesFinancasLido[]>();
    const atual = deferred<MesFinancasLido[]>();
    mocks.resumoFinancasAno.mockResolvedValueOnce(anoLido(2026, { "2026-3": { faturado: 100 } }))
      .mockReturnValueOnce(atrasada.promise).mockReturnValueOnce(atual.promise);
    const { result } = renderHook(() => useFinancasAno(2026, 40, HOJE));
    await waitFor(() => expect(result.current.loading).toBe(false));

    act(() => distribuirMudancas([{ tabela: "equipamentos", id: 10, referencia: null, operacao: "U" }]));
    act(() => distribuirMudancas([{ tabela: "orcamentos_insumos", id: 20, referencia: null, operacao: "U" }]));
    expect(mocks.resumoFinancasAno).toHaveBeenCalledTimes(3);
    expect(mocks.resumoFinancasAno).toHaveBeenLastCalledWith(2026, true);
    expect(result.current.loading).toBe(false);
    expect(result.current.meses[2]?.faturado).toBe(100);

    await act(async () => atual.resolve(anoLido(2026, { "2026-3": { faturado: 250 }, "2025-3": { faturado: 80 } })));
    await act(async () => atrasada.resolve(anoLido(2026)));
    expect(result.current.meses[2]).toMatchObject({ faturado: 250, fixo: 40 });
    expect(result.current.anterior[2]?.faturado).toBe(80);
  });

  it("recarga ao vivo com os mesmos números não troca os arrays (o gráfico não redesenha)", async () => {
    mocks.resumoFinancasAno.mockResolvedValue(anoLido(2026, { "2026-3": { faturado: 100, variavel: 5 } }));
    const { result } = renderHook(() => useFinancasAno(2026, 40, HOJE));
    await waitFor(() => expect(result.current.loading).toBe(false));
    const { meses, anterior } = result.current;

    await act(async () => distribuirMudancas([{ tabela: "equipamentos", id: 10, referencia: null, operacao: "U" }]));
    await waitFor(() => expect(mocks.resumoFinancasAno).toHaveBeenCalledTimes(2));
    expect(result.current.meses).toBe(meses);
    expect(result.current.anterior).toBe(anterior);
  });

  it("mudança só em verificações não relê o ano (o faturado vem da linha da OS)", async () => {
    const { result } = renderHook(() => useFinancasAno(2026, 0, HOJE));
    await waitFor(() => expect(result.current.loading).toBe(false));
    act(() => distribuirMudancas([{ tabela: "verificacoes", id: 20, referencia: 10, operacao: "U" }]));
    expect(mocks.resumoFinancasAno).toHaveBeenCalledTimes(1);
  });

  it("falha antes da primeira leitura mostra o erro; depois, a falha em segundo plano mantém os dados", async () => {
    mocks.resumoFinancasAno.mockRejectedValueOnce(new Error("Falha inicial"));
    const { result } = renderHook(() => useFinancasAno(2026, 1000, HOJE));
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.error).toBe("Não foi possível carregar o faturado e os gastos do ano.");
    expect(result.current.meses).toEqual([]);

    mocks.resumoFinancasAno.mockResolvedValueOnce(anoLido(2026, { "2026-5": { faturado: 300 } }));
    await act(async () => distribuirMudancas([{ tabela: "equipamentos", id: 10, referencia: null, operacao: "U" }]));
    expect(result.current.error).toBeNull();
    expect(result.current.meses[4]?.faturado).toBe(300);

    mocks.resumoFinancasAno.mockRejectedValueOnce(new Error("Falha em segundo plano"));
    await act(async () => distribuirMudancas([{ tabela: "gastos_variaveis", id: null, referencia: null, operacao: "I" }]));
    expect(result.current.error).toBeNull();
    expect(result.current.meses[4]?.faturado).toBe(300);
  });

  it("perfil sem empresa ativa: mostra os variáveis e avisa que o faturado não carregou", async () => {
    mocks.resumoFinancasAno.mockResolvedValue(anoLido(2026, { "2026-3": { variavel: 250 } }).map((m) => ({ ...m, faturado: null })));
    const { result } = renderHook(() => useFinancasAno(2026, 0, HOJE));
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.error).toBe("Não foi possível carregar o faturado.");
    expect(result.current.meses[2]).toMatchObject({ variavel: 250, faturado: 0 });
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
