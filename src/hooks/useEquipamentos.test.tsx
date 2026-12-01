import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderHook, act, waitFor } from "@testing-library/react";
import type { Equipamento } from "@/types";

const mockListarPaginados = vi.hoisted(() => vi.fn());
const mockCriar = vi.hoisted(() => vi.fn());
const mockAtualizar = vi.hoisted(() => vi.fn());
const mockDeletar = vi.hoisted(() => vi.fn());
const mockAtualizarStatus = vi.hoisted(() => vi.fn());
const mockContarPorStatus = vi.hoisted(() => vi.fn());

vi.mock("@/lib/db", () => ({
  db: {
    listarEquipamentosPaginados: (...args: unknown[]) => mockListarPaginados(...args),
    criarEquipamento: (...args: unknown[]) => mockCriar(...args),
    atualizarEquipamento: (...args: unknown[]) => mockAtualizar(...args),
    deletarEquipamento: (...args: unknown[]) => mockDeletar(...args),
    atualizarStatusEquipamento: (...args: unknown[]) => mockAtualizarStatus(...args),
    contarEquipamentosPorStatus: (...args: unknown[]) => mockContarPorStatus(...args),
  },
}));

import { useEquipamentos } from "@/hooks/useEquipamentos";
import { distribuirMudancas } from "@/lib/ao-vivo";

const novoEquipamento: Omit<Equipamento, "id"> = {
  serial_number: "SN-HOOK-1",
  marca: "HP",
  modelo: "4004",
  tipo: "LASER",
  status: "RECEBIDO",
  defeito_relatado: "Falha de toner",
  data_entrada: "2026-05-05",
  cliente_id: 1,
  cliente_nome: "Cliente Hook",
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const equipamentoBase: Equipamento = { ...novoEquipamento, id: 1 };

describe("useEquipamentos — botão Atualizar", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockListarPaginados.mockResolvedValue({ items: [], total: 0 });
  });

  it("adia lista e contagens até a visita à lista e preserva a página pedida", async () => {
    const { result, rerender } = renderHook(
      ({ ativa }) => useEquipamentos({ ativa, page: 3 }),
      { initialProps: { ativa: false } },
    );
    await act(async () => { await result.current.atualizarEmSegundoPlano(); });
    expect(mockListarPaginados).not.toHaveBeenCalled();
    expect(result.current.loading).toBe(true);

    rerender({ ativa: true });
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(mockListarPaginados).toHaveBeenCalledTimes(1);
    expect(mockListarPaginados.mock.calls[0][2]).toBe(2);
  });

  it("recarregar logo após uma carga busca de novo, em primeiro plano", async () => {
    mockListarPaginados.mockResolvedValueOnce({ items: [equipamentoBase], total: 1 });
    const { result } = renderHook(() => useEquipamentos({ status: "RECEBIDO" }));
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(mockListarPaginados).toHaveBeenCalledTimes(1);

    mockListarPaginados.mockResolvedValueOnce({ items: [{ ...equipamentoBase, status: "EM_VERIFICACAO" }], total: 1 });
    await act(async () => { await result.current.recarregar(); });

    expect(mockListarPaginados).toHaveBeenCalledTimes(2);
    // Primeiro plano: sem o sinal de segundo plano (pode pedir o PIN se a sessão expirou).
    expect(mockListarPaginados.mock.calls[1]).toHaveLength(5);
    expect(result.current.equipamentos[0]?.status).toBe("EM_VERIFICACAO");
  });
});

describe("useEquipamentos — registro", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockListarPaginados.mockResolvedValue({ items: [], total: 0 });
    mockAtualizar.mockResolvedValue(equipamentoBase);
    mockDeletar.mockResolvedValue(undefined);
    mockAtualizarStatus.mockResolvedValue(equipamentoBase);
  });

  it("criar chama db.criarEquipamento e recarrega a lista", async () => {
    const persistido: Equipamento = { ...novoEquipamento, id: 100 };
    let lista: Equipamento[] = [];

    mockListarPaginados.mockImplementation(async () => ({ items: [...lista], total: lista.length }));
    mockCriar.mockImplementation(async (payload: Omit<Equipamento, "id">) => {
      lista = [{ ...payload, id: persistido.id }];
      return lista[0]!;
    });

    const { result } = renderHook(() => useEquipamentos());

    await waitFor(() => {
      expect(result.current.loading).toBe(false);
    });

    let out: Awaited<ReturnType<typeof result.current.criar>> | undefined;

    await act(async () => {
      out = await result.current.criar(novoEquipamento);
    });

    expect(out).toEqual({ sucesso: true, data: persistido, recargaSucesso: true });
    expect(mockCriar).toHaveBeenCalledTimes(1);
    expect(mockCriar).toHaveBeenCalledWith(novoEquipamento);
    await waitFor(() => {
      expect(result.current.equipamentos).toEqual([persistido]);
    });
  });

  it("criar devolve erro quando backend falha", async () => {
    mockCriar.mockRejectedValue(new Error("duplicado"));

    const { result } = renderHook(() => useEquipamentos());

    await waitFor(() => {
      expect(result.current.loading).toBe(false);
    });

    let out: Awaited<ReturnType<typeof result.current.criar>> | undefined;

    await act(async () => {
      out = await result.current.criar(novoEquipamento);
    });

    expect(out?.sucesso).toBe(false);
    expect(String(out?.erro)).toContain("duplicado");
  });

  it("período de entrada vai à lista e à contagem junto com status, técnico e página", async () => {
    const { rerender } = renderHook(
      ({ entradaDe }: { entradaDe?: string }) =>
        useEquipamentos({ status: "PRONTO,EM_MANUTENCAO", tecnico: "Ivan", page: 2, entradaDe, entradaAte: "2026-11-30" }),
      { initialProps: { entradaDe: "2026-11-01" as string | undefined } },
    );
    const periodo = { de: "2026-11-01", ate: "2026-11-30" };
    await waitFor(() => {
      expect(mockListarPaginados).toHaveBeenCalledWith(undefined, "PRONTO,EM_MANUTENCAO", 1, "ATUALIZACAO_RECENTE", "Ivan", false, periodo);
    });
    expect(mockContarPorStatus).toHaveBeenCalledWith(undefined, "Ivan", false, periodo);
    rerender({ entradaDe: undefined });
    await waitFor(() => {
      expect(mockListarPaginados).toHaveBeenLastCalledWith(undefined, "PRONTO,EM_MANUTENCAO", 1, "ATUALIZACAO_RECENTE", "Ivan", false, { de: undefined, ate: "2026-11-30" });
    });
  });

  it("envia a ordenação escolhida ao banco ao trocar a visualização", async () => {
    const { rerender } = renderHook(
      ({ ordenacao }: { ordenacao: "ATUALIZACAO_RECENTE" | "CADASTRO_RECENTE" }) =>
        useEquipamentos({ page: 2, ordenacao }),
      { initialProps: { ordenacao: "ATUALIZACAO_RECENTE" as const } },
    );

    await waitFor(() => {
      expect(mockListarPaginados).toHaveBeenCalledWith(undefined, undefined, 1, "ATUALIZACAO_RECENTE", undefined);
    });

    rerender({ ordenacao: "CADASTRO_RECENTE" });
    await waitFor(() => {
      expect(mockListarPaginados).toHaveBeenCalledWith(undefined, undefined, 1, "CADASTRO_RECENTE", undefined);
    });
  });

  it("ignora erro e finally da busca antiga quando o filtro muda", async () => {
    const antiga = deferred<{ items: Equipamento[]; total: number }>();
    const nova = deferred<{ items: Equipamento[]; total: number }>();
    mockListarPaginados
      .mockReturnValueOnce(antiga.promise)
      .mockReturnValueOnce(nova.promise);

    const { result, rerender } = renderHook(
      ({ busca }: { busca: string }) => useEquipamentos({ busca }),
      { initialProps: { busca: "antiga" } },
    );

    await waitFor(() => expect(mockListarPaginados).toHaveBeenCalledTimes(1));
    rerender({ busca: "nova" });
    await waitFor(() => expect(mockListarPaginados).toHaveBeenCalledTimes(2));

    await act(async () => {
      antiga.reject(new Error("falha antiga"));
      await antiga.promise.catch(() => undefined);
    });

    expect(result.current.loading).toBe(true);
    expect(result.current.error).toBeNull();
    expect(result.current.equipamentos).toEqual([]);

    await act(async () => {
      nova.resolve({ items: [equipamentoBase], total: 1 });
      await nova.promise;
    });

    expect(result.current.loading).toBe(false);
    expect(result.current.equipamentos).toEqual([equipamentoBase]);
    expect(result.current.total).toBe(1);
  });

  it("mantém a tabela e loading desligado durante a recarga silenciosa da mutação", async () => {
    const recarga = deferred<{ items: Equipamento[]; total: number }>();
    mockListarPaginados
      .mockResolvedValueOnce({ items: [equipamentoBase], total: 1 })
      .mockReturnValueOnce(recarga.promise);

    const { result } = renderHook(() => useEquipamentos());
    await waitFor(() => expect(result.current.loading).toBe(false));

    let mutacao!: ReturnType<typeof result.current.atualizar>;
    await act(async () => {
      mutacao = result.current.atualizar(1, novoEquipamento);
      await Promise.resolve();
    });

    await waitFor(() => expect(mockListarPaginados).toHaveBeenCalledTimes(2));
    expect(result.current.loading).toBe(false);
    expect(result.current.equipamentos).toEqual([equipamentoBase]);

    await act(async () => {
      recarga.resolve({ items: [{ ...equipamentoBase, modelo: "Atualizado" }], total: 1 });
      await mutacao;
    });

    expect(result.current.equipamentos[0]?.modelo).toBe("Atualizado");
  });

  it("preserva sucesso da escrita e expõe falha da recarga sem perder a lista", async () => {
    mockListarPaginados
      .mockResolvedValueOnce({ items: [equipamentoBase], total: 1 })
      .mockRejectedValueOnce(new Error("falha ao recarregar"));

    const { result } = renderHook(() => useEquipamentos());
    await waitFor(() => expect(result.current.loading).toBe(false));

    let out: Awaited<ReturnType<typeof result.current.atualizar>> | undefined;
    await act(async () => {
      out = await result.current.atualizar(1, novoEquipamento);
    });

    expect(out).toEqual({
      sucesso: true,
      data: equipamentoBase,
      recargaSucesso: false,
      avisoAtualizacao: "falha ao recarregar",
    });
    expect(result.current.error).toBe("falha ao recarregar");
    expect(result.current.equipamentos).toEqual([equipamentoBase]);
    expect(result.current.loading).toBe(false);
  });

  it("não deixa a recarga obsoleta sobrescrever o aviso da gravação mais recente", async () => {
    const recargaAntiga = deferred<{ items: Equipamento[]; total: number }>();
    mockListarPaginados
      .mockResolvedValueOnce({ items: [equipamentoBase], total: 1 })
      .mockReturnValueOnce(recargaAntiga.promise)
      .mockRejectedValueOnce(new Error("falha da gravação mais recente"));
    const { result } = renderHook(() => useEquipamentos());
    await waitFor(() => expect(result.current.loading).toBe(false));

    let primeiraMutacao!: ReturnType<typeof result.current.atualizar>;
    await act(async () => {
      primeiraMutacao = result.current.atualizar(1, novoEquipamento);
      await Promise.resolve();
    });
    await waitFor(() => expect(mockListarPaginados).toHaveBeenCalledTimes(2));

    await act(async () => {
      await result.current.atualizar(1, novoEquipamento);
    });
    expect(result.current.avisoAtualizacao).toBe("falha da gravação mais recente");

    await act(async () => {
      recargaAntiga.reject(new Error("falha obsoleta"));
      await primeiraMutacao;
    });
    expect(result.current.error).toBe("falha da gravação mais recente");
    expect(result.current.avisoAtualizacao).toBe("falha da gravação mais recente");
  });

  it("não inicia recarga nem publica resultado de mutação após desmontar", async () => {
    const escrita = deferred<Equipamento>();
    mockAtualizar.mockReturnValue(escrita.promise);

    const { result, unmount } = renderHook(() => useEquipamentos());
    await waitFor(() => expect(result.current.loading).toBe(false));

    let mutacao!: ReturnType<typeof result.current.atualizar>;
    await act(async () => {
      mutacao = result.current.atualizar(1, novoEquipamento);
      await Promise.resolve();
    });
    unmount();

    escrita.resolve(equipamentoBase);
    await expect(mutacao).resolves.toMatchObject({ sucesso: true, recargaSucesso: false });
    expect(mockListarPaginados).toHaveBeenCalledTimes(1);
  });

  it("mantém o token de concorrência ao atualizar o status", async () => {
    const { result } = renderHook(() => useEquipamentos());
    await waitFor(() => expect(result.current.loading).toBe(false));

    await act(async () => {
      await result.current.atualizarStatus(
        1,
        "EM_VERIFICACAO",
        undefined,
        undefined,
        undefined,
        "2026-10-27T10:00:00Z",
        "Correção solicitada",
      );
    });

    expect(mockAtualizarStatus).toHaveBeenCalledWith(
      1,
      "EM_VERIFICACAO",
      undefined,
      undefined,
      undefined,
      "2026-10-27T10:00:00Z",
      "Correção solicitada",
    );
  });

  it("mudança de outro computador recarrega em silêncio (sem carregando) e destaca a OS nova", async () => {
    mockListarPaginados.mockResolvedValueOnce({ items: [equipamentoBase], total: 1 });
    const { result } = renderHook(() => useEquipamentos());
    await waitFor(() => expect(result.current.loading).toBe(false));

    const recarga = deferred<{ items: Equipamento[]; total: number }>();
    mockListarPaginados.mockReturnValueOnce(recarga.promise);
    act(() => distribuirMudancas([{ tabela: "equipamentos", id: 2, referencia: null, operacao: "I" }]));
    expect(result.current.loading).toBe(false);
    await act(async () => { recarga.resolve({ items: [{ ...equipamentoBase, id: 2 }, equipamentoBase], total: 2 }); });
    await waitFor(() => expect(result.current.equipamentos).toHaveLength(2));
    expect(result.current.loading).toBe(false);
    expect(result.current.destaques.get(2)).toBe("novo");
    // Recarga ao vivo é leitura de segundo plano: não renova a sessão (estação abandonada ainda bloqueia).
    expect(mockListarPaginados.mock.calls.at(-1)?.[5]).toBe(true);
    expect(mockListarPaginados.mock.calls[0]).toHaveLength(5);
  });

  it("recarga ao vivo publica lista, total, contagens e destaque em um render só", async () => {
    const outra: Equipamento = { ...equipamentoBase, id: 3, serial_number: "SN-3" };
    mockListarPaginados.mockResolvedValueOnce({ items: [equipamentoBase, outra], total: 2 });
    mockContarPorStatus.mockResolvedValue({ RECEBIDO: 2 });
    let renders = 0;
    const { result } = renderHook(() => { renders += 1; return useEquipamentos(); });
    await waitFor(() => expect(result.current.contagens).toEqual({ RECEBIDO: 2 }));
    const antes = result.current.equipamentos;

    const alterado = { ...equipamentoBase, status: "EM_VERIFICACAO", atualizado_em: "2026-11-30T10:00:00Z" };
    mockContarPorStatus.mockResolvedValueOnce({ RECEBIDO: 1, EM_VERIFICACAO: 1 });
    mockListarPaginados.mockResolvedValueOnce({ items: [alterado, { ...outra }], total: 2 });
    const rendersAntes = renders;
    await act(async () => { distribuirMudancas([{ tabela: "equipamentos", id: 1, referencia: null, operacao: "U" }]); });
    await waitFor(() => expect(result.current.equipamentos[0].status).toBe("EM_VERIFICACAO"));
    expect(renders - rendersAntes).toBe(1);
    expect(result.current.contagens).toEqual({ RECEBIDO: 1, EM_VERIFICACAO: 1 });
    expect(result.current.destaques.get(1)).toBe("alterado");
    expect(result.current.destaques.has(3)).toBe(false);
    // A OS que não mudou continua sendo o mesmo objeto (a linha memoizada não renderiza).
    expect(result.current.equipamentos[1]).toBe(antes[1]);
  });

  it("recarga ao vivo sem nada novo nesta página não re-renderiza", async () => {
    mockListarPaginados.mockResolvedValueOnce({ items: [equipamentoBase], total: 1 });
    mockContarPorStatus.mockResolvedValue({ RECEBIDO: 1 });
    let renders = 0;
    const { result } = renderHook(() => { renders += 1; return useEquipamentos(); });
    await waitFor(() => expect(result.current.contagens).toEqual({ RECEBIDO: 1 }));
    const antes = result.current.equipamentos;
    const rendersAntes = renders;
    mockListarPaginados.mockResolvedValueOnce({ items: [{ ...equipamentoBase }], total: 1 });
    await act(async () => { distribuirMudancas([{ tabela: "equipamentos", id: 99, referencia: null, operacao: "U" }]); });
    await waitFor(() => expect(mockListarPaginados).toHaveBeenCalledTimes(2));
    await act(async () => { await Promise.resolve(); });
    expect(renders).toBe(rendersAntes);
    expect(result.current.equipamentos).toBe(antes);
    expect(result.current.destaques.size).toBe(0);
  });

  it("troca de filtro não destaca nada, mesmo com itens novos", async () => {
    mockListarPaginados.mockResolvedValueOnce({ items: [equipamentoBase], total: 1 });
    const { result, rerender } = renderHook(({ status }) => useEquipamentos({ status }), { initialProps: { status: "TODOS" } });
    await waitFor(() => expect(result.current.loading).toBe(false));
    mockListarPaginados.mockResolvedValueOnce({ items: [{ ...equipamentoBase, id: 7 }], total: 1 });
    rerender({ status: "PRONTO" });
    await waitFor(() => expect(result.current.equipamentos[0]?.id).toBe(7));
    expect(result.current.destaques.size).toBe(0);
  });

  it("contato alterado em outro computador recarrega em silêncio a busca (lista e pílulas), sem busca não", async () => {
    mockListarPaginados.mockResolvedValue({ items: [], total: 0 });
    const { result, rerender } = renderHook(({ busca }) => useEquipamentos({ busca }), { initialProps: { busca: "" } });
    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(mockListarPaginados).toHaveBeenCalledTimes(1);

    // Sem busca, mudança só de contato não muda nada na lista: não relê.
    await act(async () => {
      distribuirMudancas([{ tabela: "cliente_contatos", id: 9, referencia: 3, operacao: "U" }]);
    });
    expect(mockListarPaginados).toHaveBeenCalledTimes(1);

    rerender({ busca: "Maria Financeiro" });
    await waitFor(() => expect(mockListarPaginados).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(result.current.loading).toBe(false));
    mockContarPorStatus.mockClear();

    mockListarPaginados.mockResolvedValueOnce({ items: [equipamentoBase], total: 1 });
    await act(async () => {
      distribuirMudancas([{ tabela: "cliente_contatos", id: 9, referencia: 3, operacao: "I" }]);
    });
    await waitFor(() => expect(result.current.equipamentos).toEqual([equipamentoBase]));
    expect(result.current.loading).toBe(false);
    const ultima = mockListarPaginados.mock.calls.at(-1);
    expect(ultima?.[0]).toBe("Maria Financeiro");
    expect(ultima?.[5]).toBe(true);
    // Os números das pílulas também relidos em segundo plano, com a mesma busca.
    expect(mockContarPorStatus).toHaveBeenCalledWith("Maria Financeiro", undefined, true);
  });

  it("falha da recarga silenciosa depois da primeira carga mantém a lista sem erro", async () => {
    mockListarPaginados
      .mockResolvedValueOnce({ items: [equipamentoBase], total: 1 })
      .mockRejectedValueOnce("Acesso sensível bloqueado.");
    const { result } = renderHook(() => useEquipamentos());
    await waitFor(() => expect(result.current.loading).toBe(false));

    await act(async () => {
      distribuirMudancas([{ tabela: "equipamentos", id: 1, referencia: null, operacao: "U" }]);
    });
    await waitFor(() => expect(mockListarPaginados).toHaveBeenCalledTimes(2));
    expect(result.current.error).toBeNull();
    expect(result.current.equipamentos).toEqual([equipamentoBase]);
  });

  it("primeira carga com falha mostra o erro e a próxima carga bem-sucedida o limpa", async () => {
    mockListarPaginados
      .mockRejectedValueOnce(new Error("sem conexão"))
      .mockResolvedValueOnce({ items: [equipamentoBase], total: 1 });
    const { result } = renderHook(() => useEquipamentos());
    await waitFor(() => expect(result.current.error).toBe("sem conexão"));

    await act(async () => {
      distribuirMudancas([{ tabela: "equipamentos", id: 1, referencia: null, operacao: "U" }]);
    });
    await waitFor(() => expect(result.current.error).toBeNull());
    expect(result.current.equipamentos).toEqual([equipamentoBase]);
  });
});
