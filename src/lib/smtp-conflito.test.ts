import { describe, expect, it, vi } from "vitest";
import { atualizarSmtpAposConflito } from "@/lib/smtp-conflito";

describe("atualizarSmtpAposConflito", () => {
  it("recarrega os dados e troca o erro persistente por um aviso de atualização", async () => {
    const configAtual = { host: "smtp-atual.test" };
    const aplicar = vi.fn();
    const mensagem = await atualizarSmtpAposConflito(
      async () => configAtual,
      aplicar,
      "Conflito de concorrência: configuração alterada em outro computador.",
    );
    expect(aplicar).toHaveBeenCalledWith(configAtual);
    expect(mensagem).toContain("Conflito de concorrência");
    expect(mensagem).toContain("A configuração foi atualizada");
  });

  it("mantém o erro quando a recarga falha", async () => {
    const mensagem = await atualizarSmtpAposConflito(
      async () => { throw new Error("falha"); },
      vi.fn(),
      "Conflito de concorrência.",
    );
    expect(mensagem).toBe("Conflito de concorrência.");
  });
});
