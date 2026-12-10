import { describe, it, expect, vi, beforeEach } from "vitest";
import type { Equipamento } from "@/types";

const mockInvoke = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
}));

import { db } from "@/lib/db";
import { registerSensitiveAccessPrompt } from "@/lib/sensitive-action-retry";

describe("db — equipamentos", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("listarNomesTecnicosVerificacoes envia segundoPlano só quando solicitado", async () => {
    mockInvoke.mockResolvedValue([]);
    await db.listarNomesTecnicosVerificacoes(true);
    expect(mockInvoke).toHaveBeenLastCalledWith("listar_nomes_tecnicos_verificacoes", { segundoPlano: true });

    await db.listarNomesTecnicosVerificacoes();
    expect(mockInvoke).toHaveBeenLastCalledWith("listar_nomes_tecnicos_verificacoes", {});
  });

  it("manda paginação, busca e segundoPlano nos comandos do histórico", async () => {
    mockInvoke.mockResolvedValue({});
    await db.listarHistoricoEquipamentosCliente(7, 2, "Oficina", true);
    expect(mockInvoke).toHaveBeenLastCalledWith("listar_historico_equipamentos_cliente", { clienteId: 7, pagina: 2, busca: "Oficina", segundoPlano: true });

    await db.listarPassagensHistoricoCliente(7, "serial:ZT-1", 3);
    expect(mockInvoke).toHaveBeenLastCalledWith("listar_passagens_historico_cliente", { clienteId: 7, chave: "serial:ZT-1", pagina: 3 });

    await db.listarEquipamentosCliente(7, ["Oficina"]);
    expect(mockInvoke).toHaveBeenLastCalledWith("listar_equipamentos_cliente", { clienteId: 7, nomes: ["Oficina"] });
  });

  it("marca verificação, comunicações e imagens como segundo plano quando solicitado", async () => {
    mockInvoke.mockRejectedValue("Acesso sensível bloqueado");
    const prompt = vi.fn().mockResolvedValue(true);
    const unregister = registerSensitiveAccessPrompt(prompt);
    try {
      await expect(db.buscarVerificacao(7, undefined, true)).rejects.toBe("Acesso sensível bloqueado");
      expect(mockInvoke).toHaveBeenLastCalledWith("buscar_verificacao_tecnica", { equipamentoId: 7, segundoPlano: true });
      await expect(db.listarComunicacoes(7, true)).rejects.toBe("Acesso sensível bloqueado");
      expect(mockInvoke).toHaveBeenLastCalledWith("listar_comunicacoes", { equipamentoId: 7, segundoPlano: true });
      await expect(db.listarImagensEquipamento(7, true)).rejects.toBe("Acesso sensível bloqueado");
      expect(mockInvoke).toHaveBeenLastCalledWith("listar_imagens_equipamento", { equipamentoId: 7, segundoPlano: true });
      expect(prompt).not.toHaveBeenCalled();
    } finally {
      unregister();
    }
  });

  it("criarEquipamento envia payload em `input` (contrato Rust)", async () => {
    const payload: Omit<Equipamento, "id"> = {
      serial_number: "SN-UNIT-001",
      marca: "HP",
      modelo: "M404",
      tipo: "IMPRESSORA",
      status: "RECEBIDO",
      defeito_relatado: "Teste",
      data_entrada: "2026-05-05",
      cliente_id: 7,
      cliente_nome: "Cliente Unit",
      cliente_telefone: "11987654321",
      cliente_email: "c@example.com",
    };
    mockInvoke.mockResolvedValue({ ...payload, id: 42 });

    const out = await db.criarEquipamento(payload);

    expect(mockInvoke).toHaveBeenCalledTimes(1);
    expect(mockInvoke).toHaveBeenCalledWith("criar_equipamento", { input: payload });
    expect(out.id).toBe(42);
    expect(out.serial_number).toBe("SN-UNIT-001");
  });

  it("atualizarEquipamento passa id e input", async () => {
    const payload: Omit<Equipamento, "id"> = {
      serial_number: "SN-002",
      marca: "Canon",
      modelo: "MF644",
      tipo: "LASER",
      status: "RECEBIDO",
      defeito_relatado: "x",
      data_entrada: "2026-05-05",
    };
    mockInvoke.mockResolvedValue({ ...payload, id: 3 });

    await db.atualizarEquipamento(3, payload);

    expect(mockInvoke).toHaveBeenCalledWith("atualizar_equipamento", { id: 3, input: payload });
  });

  it("substituirImagensEquipamento envia o snapshot de IDs", async () => {
    mockInvoke.mockResolvedValue([]);
    await db.substituirImagensEquipamento(10, [], [77, 88]);
    expect(mockInvoke).toHaveBeenCalledWith("substituir_imagens_equipamento", {
      equipamentoId: 10,
      imagens: [],
      expectedImageIds: [77, 88],
    });
  });
});
