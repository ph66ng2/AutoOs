import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { PublicStatusLinkDialog } from "@/components/equipamentos/PublicStatusLinkDialog";
import type { Equipamento } from "@/types";

const mocks = vi.hoisted(() => ({
  ensure: vi.fn(),
  obter: vi.fn(),
  criar: vi.fn(),
  qr: vi.fn(),
  enviarEmail: vi.fn(),
}));

vi.mock("@/hooks/useSensitiveAccess", () => ({
  useSensitiveAccess: () => ({ ensureSensitiveAccess: mocks.ensure }),
}));
vi.mock("@/lib/db", () => ({
  db: {
    obterLinkStatusPublico: mocks.obter,
    criarLinkStatusPublico: mocks.criar,
    gerarQrLinkStatusPublico: mocks.qr,
  },
}));
vi.mock("@/lib/email-service", () => ({
  EmailService: { enviarLinkStatusPublico: mocks.enviarEmail },
}));

const equipamento = {
  id: 7,
  marca: "HP",
  modelo: "M404",
  cliente_nome: "Cliente Teste",
  cliente_email: "cliente@test.local",
  cliente_telefone: "71999999999",
} as Equipamento;

describe("PublicStatusLinkDialog", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.obter.mockResolvedValue(null);
    mocks.criar.mockResolvedValue({ url: "https://status.test/link", expiresAt: null });
    mocks.qr.mockResolvedValue("<svg></svg>");
    mocks.enviarEmail.mockResolvedValue({ sucesso: true });
    mocks.ensure.mockImplementation(async ({ permission }: { permission?: string }) =>
      permission !== "COMMUNICATION_SETTINGS",
    );
  });

  it("envia o link por e-mail com PIN, sem permissão para configurar os canais", async () => {
    render(<PublicStatusLinkDialog equipamento={equipamento} open onOpenChange={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Criar link de acompanhamento" }));
    await waitFor(() => expect(mocks.criar).toHaveBeenCalledWith(7));

    fireEvent.click(await screen.findByRole("button", { name: "Enviar por e-mail" }));
    await waitFor(() => expect(mocks.enviarEmail).toHaveBeenCalledWith(equipamento, "https://status.test/link"));

    expect(mocks.ensure).toHaveBeenCalledWith(expect.objectContaining({ permission: "MANAGE_STATUS_LINKS" }));
    expect(mocks.ensure).toHaveBeenCalledWith(expect.objectContaining({ title: "Enviar acompanhamento por e-mail" }));
  });

  it("não oferece envio direto por WhatsApp: o link é copiado e enviado à mão", async () => {
    render(<PublicStatusLinkDialog equipamento={equipamento} open onOpenChange={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Criar link de acompanhamento" }));
    await waitFor(() => expect(mocks.criar).toHaveBeenCalledWith(7));

    expect(await screen.findByRole("button", { name: "Enviar por e-mail" })).toBeEnabled();
    expect(screen.queryByRole("button", { name: /WhatsApp/ })).not.toBeInTheDocument();
    expect(screen.getByText(/Para o WhatsApp, copie o link acima/)).toBeInTheDocument();
  });
});
