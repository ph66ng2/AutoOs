import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";
import { distribuirMudancas } from "@/lib/ao-vivo";
import { useHistoricoEquipamentosCliente, usePassagensHistoricoCliente } from "@/hooks/useHistoricoEquipamentosCliente";
import type { PaginaHistoricoCliente } from "@/types";

const db = vi.hoisted(() => ({
  listarHistoricoEquipamentosCliente: vi.fn(),
  listarPassagensHistoricoCliente: vi.fn(),
}));
vi.mock("@/lib/db", () => ({ db }));

function adiado<T>() {
  let resolver!: (valor: T) => void;
  let rejeitar!: (erro: unknown) => void;
  const promessa = new Promise<T>((res, rej) => { resolver = res; rejeitar = rej; });
  return { promessa, resolver, rejeitar };
}

const historico: PaginaHistoricoCliente = {
  nome: "Cliente 1", total_aparelhos: 40, total_os: 6000, total_servicos: 1000,
  total_filtrado: 40, pagina: 2, por_pagina: 25, aparelhos: [],
};

function avisar(tabela: string) {
  distribuirMudancas([{ tabela, id: 10, referencia: null, operacao: "U" }]);
}

describe("leitura do histórico do cliente", () => {
  beforeEach(() => {
    vi.resetAllMocks();
  });

  it("adia a recarga ao vivo até a carga visível e mantém os dados em caso de falha silenciosa", async () => {
    const inicial = adiado<PaginaHistoricoCliente>();
    db.listarHistoricoEquipamentosCliente.mockReturnValueOnce(inicial.promessa)
      .mockRejectedValue(new Error("Acesso sensível bloqueado"));
    const { result } = renderHook(() => useHistoricoEquipamentosCliente(1, 2, ""));

    act(() => avisar("equipamentos"));
    expect(db.listarHistoricoEquipamentosCliente).toHaveBeenCalledTimes(1);
    expect(result.current.loading).toBe(true);

    await act(async () => inicial.resolver(historico));
    expect(db.listarHistoricoEquipamentosCliente).toHaveBeenLastCalledWith(1, 2, "", true);
    expect(result.current.dados?.total_os).toBe(6000);
    expect(result.current.loading).toBe(false);
    expect(result.current.error).toBeNull();
  });

  it("atualiza nome e totais em segundo plano na mesma página com a busca atual", async () => {
    const pendente = adiado<PaginaHistoricoCliente>();
    db.listarHistoricoEquipamentosCliente.mockResolvedValueOnce(historico).mockReturnValueOnce(pendente.promessa);
    const { result } = renderHook(() => useHistoricoEquipamentosCliente(1, 2, "Zebra"));
    await waitFor(() => expect(result.current.dados).toEqual(historico));
    expect(db.listarHistoricoEquipamentosCliente).toHaveBeenLastCalledWith(1, 2, "Zebra");

    act(() => avisar("clientes"));
    expect(db.listarHistoricoEquipamentosCliente).toHaveBeenLastCalledWith(1, 2, "Zebra", true);
    expect(result.current.loading).toBe(false);
    expect(result.current.dados).toEqual(historico);

    await act(async () => pendente.resolver({ ...historico, nome: "Nome atualizado", total_os: 6001, total_filtrado: 35 }));
    expect(result.current.dados).toMatchObject({ nome: "Nome atualizado", total_os: 6001, total_filtrado: 35 });
  });

  it("descarta resposta anterior ao mudar de página ou busca", async () => {
    const paginaAnterior = adiado<PaginaHistoricoCliente>();
    db.listarHistoricoEquipamentosCliente.mockReturnValueOnce(paginaAnterior.promessa)
      .mockResolvedValueOnce({ ...historico, pagina: 1, total_filtrado: 1 });
    const { result, rerender } = renderHook(({ pagina, busca }) => useHistoricoEquipamentosCliente(1, pagina, busca), {
      initialProps: { pagina: 2, busca: "" },
    });
    rerender({ pagina: 1, busca: "OS 12" });
    await waitFor(() => expect(result.current.dados?.total_filtrado).toBe(1));
    await act(async () => paginaAnterior.resolver(historico));
    expect(result.current.dados).toMatchObject({ pagina: 1, total_os: 6000, total_filtrado: 1 });
    expect(db.listarHistoricoEquipamentosCliente).toHaveBeenLastCalledWith(1, 1, "OS 12");
  });

  it("limpa o cliente anterior na troca e descarta seu erro atrasado", async () => {
    const antiga = adiado<PaginaHistoricoCliente>();
    const nova = adiado<PaginaHistoricoCliente>();
    db.listarHistoricoEquipamentosCliente.mockResolvedValueOnce(historico)
      .mockReturnValueOnce(antiga.promessa).mockReturnValueOnce(nova.promessa);
    const { result, rerender } = renderHook(({ id }) => useHistoricoEquipamentosCliente(id, 1, ""), {
      initialProps: { id: 1 },
    });
    await waitFor(() => expect(result.current.dados?.nome).toBe("Cliente 1"));
    act(() => { void result.current.recarregar(); });
    rerender({ id: 2 });

    await act(async () => antiga.rejeitar(new Error("Falha anterior")));
    expect(result.current.dados).toBeNull();
    expect(result.current.error).toBeNull();
    expect(result.current.loading).toBe(true);

    await act(async () => nova.resolver({ ...historico, nome: "Cliente 2" }));
    expect(result.current.dados?.nome).toBe("Cliente 2");
  });

  it("recarrega silenciosamente a página de passagens aberta", async () => {
    db.listarPassagensHistoricoCliente.mockResolvedValue({ pagina: 2, total: 26, por_pagina: 25, passagens: [] });
    const { result } = renderHook(() => usePassagensHistoricoCliente(7, "serial:ZT-1", 2));
    await waitFor(() => expect(result.current.dados?.total).toBe(26));
    await act(async () => avisar("equipamentos"));
    expect(db.listarPassagensHistoricoCliente).toHaveBeenLastCalledWith(7, "serial:ZT-1", 2, true);
    expect(result.current.loading).toBe(false);
  });
});
