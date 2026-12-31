import { describe, expect, it } from "vitest";
import { formatDateLongPtBr, formatDatePtBr, formatRelativeTimePtBr } from "./date-utils";
import { rotuloEventoAuditoria } from "./eventos-auditoria";
import { mensagemDoSino } from "./notificacao-textos";
import { securityPermissionLabel } from "./security-profile-labels";
import { formatCurrency } from "./utils";

describe("Textos e formatos do AutoOS", () => {
  it.each([[1250, "R$ 1.250,00"], [0, "R$ 0,00"], [1460, "R$ 1.460,00"]])(
    "formata %s como moeda brasileira com centavos", (valor, esperado) => {
      expect(formatCurrency(valor).replace(/\s/g, " ")).toBe(esperado);
    },
  );

  it("distingue datas de calendário e instantes no horário da Bahia", () => {
    expect(formatDatePtBr("2026-12-31")).toBe("31/12/2026");
    expect(formatDatePtBr("2026-12-31 02:40:00+00")).toBe("30/12/2026");
    expect(formatDateLongPtBr("11/11/2026")).toBe("11 de novembro de 2026");
    expect(formatDateLongPtBr("2026-11-11 11:40:00.123456+00")).toBe("11 de novembro de 2026 às 08:40");
    expect(formatDatePtBr("inválida")).toBe("—");
    expect(formatDateLongPtBr(null)).toBe("—");
  });

  it("mostra o tempo decorrido no sino", () => {
    const agora = Date.parse("2026-12-31T12:00:00Z");
    expect(formatRelativeTimePtBr("2026-12-31T11:59:55Z", agora)).toBe("agora");
    expect(formatRelativeTimePtBr("2026-12-31 11:57:00+00", agora)).toBe("há 3 min");
    expect(formatRelativeTimePtBr("2026-12-31T10:00:00Z", agora)).toBe("há 2 h");
    expect(formatRelativeTimePtBr("2026-12-30T12:00:00Z", agora)).toBe("há 1 d");
    expect(formatRelativeTimePtBr("inválida", agora)).toBe("—");
  });

  it("traduz códigos conhecidos e dá rótulos neutros a códigos de auditoria e permissões novos", () => {
    expect(mensagemDoSino("RETIRADA")).toBe("Retirada de equipamento");
    expect(mensagemDoSino("AUTH_005")).toBe("Não foi possível autorizar o acesso.");
    expect(mensagemDoSino("[AUTH_005] PIN incorreto.")).toBe("PIN incorreto.");
    expect(securityPermissionLabel("PREPARE_QUOTES")).toBe("Orçamentos");
    expect(securityPermissionLabel("toString")).toBe("Permissão adicional");
    expect(rotuloEventoAuditoria("INSUMOS_QUOTE_SENT")).toBe("Enviou o orçamento de venda");
    expect(rotuloEventoAuditoria("SENSITIVE_ACCESS_DENIED")).toBe("Acesso bloqueado: PIN necessário");
    expect(rotuloEventoAuditoria("EVENTO_NOVO")).toBe("Evento de auditoria");
  });
});
