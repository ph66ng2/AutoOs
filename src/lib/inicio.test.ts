import { describe, expect, it } from "vitest";
import { movimentoDaBancada, saudacao, variacaoPercentual } from "./inicio";
import type { MovimentoBancadaData } from "./inicio";

const dia = (data: string, totais: Partial<Omit<MovimentoBancadaData, "data">> = {}) => ({
  data, entraram: 0, entregues: 0, reprovados: 0, ...totais,
});

describe("movimentoDaBancada", () => {
  it("soma os totais por data em séries de 12 meses por ano", () => {
    const anos = movimentoDaBancada([
      dia("2026-03-02", { entraram: 8 }),
      dia("2026-03-10", { entraram: 2 }),
      dia("2026-04-01 10:00:00", { entregues: 3 }),
      dia("2026-01-03T12:00:00Z", { reprovados: 2 }),
      dia("2025-12-30", { entraram: 5 }),
    ]);
    const meses = anos.get(2026)!;
    expect(meses).toHaveLength(12);
    expect(meses[2]).toMatchObject({ rotulo: "Mar", entraram: 10, entregues: 0, reprovados: 0 });
    expect(meses[3]).toMatchObject({ entregues: 3 });
    expect(meses[0]).toMatchObject({ entraram: 0, reprovados: 2 });
    expect(anos.get(2025)?.[11].entraram).toBe(5);
  });

  it.each(["2026-13-22", "2026-00-22", "2026-02-30"])("ignora a data impossível %s", (data) => {
    const anos = movimentoDaBancada([
      dia(data, { entraram: 4, reprovados: 1 }),
      dia(`${data}T12:00:00Z`, { entregues: 2 }),
      dia("2026-02-28", { entraram: 1 }),
    ]);
    const meses = anos.get(2026)!;
    expect(meses[1].entraram).toBe(1);
    expect(meses.reduce((total, mes) => total + mes.entraram + mes.entregues + mes.reprovados, 0)).toBe(1);
  });

  it("agrupa instante UTC no mês de America/Bahia e preserva data só-dia", () => {
    const meses = movimentoDaBancada([
      dia("2026-12-01T01:00:00Z", { entregues: 1 }),
      dia("2026-12-01", { entraram: 1 }),
    ]).get(2026)!;
    expect(meses[10]).toMatchObject({ rotulo: "Nov", entregues: 1 });
    expect(meses[11]).toMatchObject({ rotulo: "Dez", entraram: 1, entregues: 0 });
  });

  it("conta timestamps do PostgreSQL com deslocamento +00", () => {
    const meses = movimentoDaBancada([
      dia("2026-11-22 11:36:00.123456+00", { entregues: 1 }),
      dia("2026-11-21 14:00:00.5+00", { reprovados: 1 }),
      dia("2026-11-22", { entraram: 2 }),
    ]).get(2026)!;
    expect(meses[10]).toMatchObject({ rotulo: "Nov", entraram: 2, entregues: 1, reprovados: 1 });
  });
});

describe("variacaoPercentual e saudacao", () => {
  it("compara com o mês anterior e cumprimenta pela hora", () => {
    expect(variacaoPercentual(108, 100)).toBe(8);
    expect(variacaoPercentual(5, 0)).toBeNull();
    expect(saudacao(9)).toBe("Bom dia");
    expect(saudacao(14)).toBe("Boa tarde");
    expect(saudacao(20)).toBe("Boa noite");
  });
});
