import { describe, expect, it } from "vitest";
import { receitaPorMes } from "./useReceitaPorMes";

const os = (data_saida: string | null, valor: number | null) => ({ data_saida, valor });
const venda = (data: string, valor_total: number) => ({ data, valor_total });
const porMes = (meses: ReturnType<typeof receitaPorMes>) => meses.map((m) => [m.chave, m.valor]);

describe("receitaPorMes — faturado de Finanças", () => {
  it("conta a OS no mês da saída (entrega), não no da aprovação", () => {
    // A consulta só traz OS ENTREGUE; a data que vale é data_saida.
    expect(porMes(receitaPorMes([os("2026-11-05", 300)]))).toEqual([["2026-11", 300]]);
  });

  it("soma por mês e não conta sem valor nem sem data", () => {
    const meses = receitaPorMes([
      os("2026-10-03", 100),
      os("2026-10-20", 50),
      os("2026-11-01", null),
      os(null, 999),
      os("", 999),
      os("31/12/2026", 999),
    ]);
    expect(porMes(meses)).toEqual([["2026-10", 150]]);
  });

  it("valor zero explícito fica zero (o valor já chega como final, sem trocar por orçamento)", () => {
    expect(porMes(receitaPorMes([os("2026-11-02", 0)]))).toEqual([["2026-11", 0]]);
  });

  it("aceita timestamp com fuso, como o NOW()::TEXT gravado pelo app", () => {
    expect(porMes(receitaPorMes([os("2026-11-28 10:00:00.123456-03", 70)]))).toEqual([["2026-11", 70]]);
  });

  it("soma venda de consumíveis entregue no mês da entrega, junto com as OS", () => {
    const meses = receitaPorMes([os("2026-11-05", 300)], [venda("2026-11-20", 120), venda("2026-12-01", 40)]);
    expect(porMes(meses)).toEqual([["2026-11", 420], ["2026-12", 40]]);
  });

  it("ano só de consumíveis aparece sem nenhuma OS", () => {
    expect(porMes(receitaPorMes([], [venda("2025-03-10", 120)]))).toEqual([["2025-03", 120]]);
  });

  it("sem consumíveis entregues, o resultado é só o das OS (chamada antiga de duas partes)", () => {
    expect(porMes(receitaPorMes([os("2026-11-05", 300)]))).toEqual([["2026-11", 300]]);
  });

  it("venda com data inválida fica de fora e não derruba o mês", () => {
    expect(porMes(receitaPorMes([os("2026-11-05", 300)], [venda("", 999), venda("nao-e-data", 999)]))).toEqual([["2026-11", 300]]);
  });
});
