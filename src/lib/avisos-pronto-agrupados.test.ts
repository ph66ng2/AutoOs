import { describe, expect, it } from "vitest";
import { agruparAvisosPronto, textoAvisoAgrupado } from "./avisos-pronto-agrupados";
import type { Equipamento } from "@/types";

const eq = (parcial: Partial<Equipamento>): Equipamento => ({
  id: 1,
  empresa_id: 7,
  marca: "Zebra",
  modelo: "ZD220",
  serial_number: "SN1",
  tipo: "Impressora",
  status: "PRONTO",
  data_entrada: "2026-11-01",
  ...parcial,
} as Equipamento);

// Fixtures: empresa X (cliente 10, responsável Ana) e empresa Y (cliente 20, telefone do cadastro).
const x1 = eq({ id: 101, cliente_id: 10, cliente_nome: "Empresa X", responsavel_nome: "Ana", responsavel_telefone: "(71) 99111-1111", cliente_telefone: "7133330000" });
const x2 = eq({ id: 102, cliente_id: 10, cliente_nome: "Empresa X", responsavel_nome: "Ana", responsavel_telefone: "71991111111", serial_number: "SN2", valor_orcamento: 250 });
const x3 = eq({ id: 103, cliente_id: 10, cliente_nome: "Empresa X", responsavel_nome: "Bruno", responsavel_telefone: "71992222222" });
const y1 = eq({ id: 201, cliente_id: 20, cliente_nome: "Empresa Y", cliente_telefone: "71993333333" });
// Mesmo telefone da Ana, mas outro cliente: não pode entrar no aviso da Empresa X.
const y2 = eq({ id: 202, cliente_id: 20, cliente_nome: "Empresa Y", responsavel_nome: "Ana", responsavel_telefone: "71991111111" });

describe("agruparAvisosPronto", () => {
  it("junta só as OS do mesmo cliente e do mesmo destinatário", () => {
    const { avisos } = agruparAvisosPronto([y2, x2, y1, x1, x3]);
    const porChave = Object.fromEntries(avisos.map((a) => [a.chave, a.equipamentos.map((e) => e.id)]));
    expect(porChave).toEqual({
      "7|c10|5571991111111": [101, 102],
      "7|c10|5571992222222": [103],
      "7|c20|5571993333333": [201],
      "7|c20|5571991111111": [202],
    });
  });

  it("o texto de um aviso lista apenas os equipamentos daquele vínculo", () => {
    const { avisos } = agruparAvisosPronto([x1, x2, y1, y2]);
    const anaX = avisos.find((a) => a.chave === "7|c10|5571991111111")!;
    expect(anaX.texto).toContain("OS #101");
    expect(anaX.texto).toContain("OS #102");
    expect(anaX.texto).not.toContain("OS #201");
    expect(anaX.texto).not.toContain("OS #202");
    expect(anaX.link).toMatch(/^https:\/\/wa\.me\/5571991111111\?text=/);
    expect(anaX.telefone).toBe("(71) 99111-1111");
  });

  it("deixa de fora OS fora de Pronto e sem telefone discável", () => {
    const semFone = eq({ id: 301, cliente_id: 30, cliente_nome: "Empresa Z" });
    const manutencao = eq({ id: 302, cliente_id: 10, status: "EM_MANUTENCAO", responsavel_telefone: "71991111111" });
    const r = agruparAvisosPronto([semFone, manutencao, x1]);
    expect(r.avisos).toHaveLength(1);
    expect(r.semTelefone.map((e) => e.id)).toEqual([301]);
    expect(r.foraDePronto).toBe(1);
  });

  it("nunca junta OS de empresas diferentes no mesmo aviso", () => {
    const outraEmpresa = { ...x2, id: 999, empresa_id: 8 } as Equipamento;
    const { avisos } = agruparAvisosPronto([x1, outraEmpresa]);
    expect(avisos.map((a) => a.equipamentos.map((e) => e.id))).toEqual([[101], [999]]);
  });

  it("mantém o valor final explícito de zero", () => {
    expect(textoAvisoAgrupado("Ana", [{ ...x2, valor_final: 0 }])).not.toContain("R$");
  });

  it("texto no singular e no plural", () => {
    expect(textoAvisoAgrupado("Ana", [x1])).toContain("Seu equipamento está *PRONTO*");
    const plural = textoAvisoAgrupado("Ana", [x1, x2]);
    expect(plural).toContain("Seus 2 equipamentos estão *PRONTOS*");
    expect(plural).toContain("R$");
  });
});
