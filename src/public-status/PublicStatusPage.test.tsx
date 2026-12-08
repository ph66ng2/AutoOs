import { act, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import PublicStatusPage, { latestAcceptedPublicStatus } from "./PublicStatusPage";
import { buscarStatusPublico } from "./api";
import { areaFromHash, parseRoute } from "./portal-session";

vi.mock("./api", () => ({
  buscarStatusPublico: vi.fn(),
  PublicStatusRequestError: class PublicStatusRequestError extends Error {
    constructor(public readonly kind: "rate-limit" | "service" | "unavailable") {
      super(kind);
    }
  },
}));

const tokenA = "a".repeat(64);
const tokenB = "b".repeat(64);

function response(titulo: string) {
  return {
    equipamento: "Zebra ZT230",
    titulo,
    orientacao: "Aguarde o próximo contato da equipe.",
    statusAlteradoEm: "2026-10-01T12:00:00.000Z",
  };
}

beforeEach(() => {
  vi.mocked(buscarStatusPublico).mockReset();
  latestAcceptedPublicStatus.title = null;
  window.location.hash = `#/c/${tokenA}`;
});

describe("PublicStatusPage", () => {
  it("consulta de novo quando o hash muda na mesma aba", async () => {
    vi.mocked(buscarStatusPublico).mockImplementation(async (token: string) =>
      response(token === tokenA ? "Estamos analisando seu equipamento" : "Equipamento entregue"),
    );

    render(<PublicStatusPage />);

    expect(await screen.findByRole("heading", { name: "Estamos analisando seu equipamento" })).toBeInTheDocument();
    expect(buscarStatusPublico).toHaveBeenCalledWith(tokenA);

    await act(async () => {
      window.location.hash = `#/c/${tokenB}`;
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });

    expect(await screen.findByRole("heading", { name: "Equipamento entregue" })).toBeInTheDocument();
    await waitFor(() => expect(buscarStatusPublico).toHaveBeenCalledWith(tokenB));
  });

  it("não renderiza a resposta antiga que chega depois da troca do hash", async () => {
    let resolveA: (value: ReturnType<typeof response>) => void = () => {};
    let resolveB: (value: ReturnType<typeof response>) => void = () => {};
    vi.mocked(buscarStatusPublico).mockImplementation((token: string) => {
      if (token === tokenA) {
        return new Promise((resolve) => {
          resolveA = resolve;
        });
      }
      return new Promise((resolve) => {
        resolveB = resolve;
      });
    });

    const staleTitle = "Estamos analisando seu equipamento";
    latestAcceptedPublicStatus.title = null;
    render(<PublicStatusPage />);
    expect(screen.getByText("Consultando o atendimento…")).toBeInTheDocument();

    await act(async () => {
      window.location.hash = `#/c/${tokenB}`;
      window.dispatchEvent(new HashChangeEvent("hashchange"));
      resolveA(response(staleTitle));
      await Promise.resolve();
    });

    expect(latestAcceptedPublicStatus.title).not.toBe(staleTitle);
    expect(screen.queryByRole("heading", { name: staleTitle })).not.toBeInTheDocument();
    expect(screen.getByText("Consultando o atendimento…")).toBeInTheDocument();

    await act(async () => {
      resolveB(response("Equipamento entregue"));
    });

    expect(await screen.findByRole("heading", { name: "Equipamento entregue" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: staleTitle })).not.toBeInTheDocument();
    expect(latestAcceptedPublicStatus.title).toBe("Equipamento entregue");
  });

  it("mostra o endereço para retirada quando a resposta traz retirada", async () => {
    vi.mocked(buscarStatusPublico).mockResolvedValue({
      ...response("Equipamento pronto para retirada"),
      retirada: { nome: "BMI Tag", endereco: "Rua A, 10", mapsUrl: null },
    });

    render(<PublicStatusPage />);

    const regiao = await screen.findByRole("region", { name: "Endereço para retirada" });
    expect(within(regiao).getByRole("link", { name: "Como chegar" })).toBeInTheDocument();
    expect(within(regiao).getByRole("button", { name: "Compartilhar endereço" })).toBeInTheDocument();
  });

  it("não mostra o endereço para retirada quando a resposta não traz retirada", async () => {
    vi.mocked(buscarStatusPublico).mockResolvedValue(response("Estamos analisando seu equipamento"));

    render(<PublicStatusPage />);

    await screen.findByRole("heading", { name: "Estamos analisando seu equipamento" });
    expect(screen.queryByRole("region", { name: "Endereço para retirada" })).not.toBeInTheDocument();
  });

  it("em AGUARDANDO_APROVACAO mostra o convite para o login do portal e o WhatsApp para quem não tem senha", async () => {
    vi.mocked(buscarStatusPublico).mockResolvedValue(response("O orçamento aguarda sua resposta"));

    render(<PublicStatusPage />);

    const bloco = await screen.findByRole("region", { name: "Responder ao orçamento" });
    const entrar = within(bloco).getByRole("link", { name: "Entre no portal para ver e responder" });
    expect(entrar).toHaveAttribute("href", "#/entrar");
    expect(entrar).not.toHaveAttribute("target");
    expect(areaFromHash(entrar.getAttribute("href")!)).toBe("portal");
    expect(parseRoute(entrar.getAttribute("href")!)).toEqual({ kind: "entrar" });

    const whatsapp = within(bloco).getByRole("link", { name: "Não tem senha? Fale com a equipe" });
    expect(whatsapp).toHaveAttribute("href", "https://wa.me/5571981650801");
    expect(whatsapp).toHaveAttribute("target", "_blank");
    expect(whatsapp).toHaveAttribute("rel", "noopener noreferrer");
    expect(within(bloco).queryByText(/disponível no Portal do Cliente/)).not.toBeInTheDocument();
  });

  it("o rodapé diz que o link não aprova orçamento e aponta o Portal do Cliente para responder", async () => {
    vi.mocked(buscarStatusPublico).mockResolvedValue(response("Recebemos seu equipamento"));

    render(<PublicStatusPage />);

    await screen.findByRole("heading", { level: 1, name: "Recebemos seu equipamento" });
    expect(screen.getByText(
      "Este link mostra somente a etapa atual do atendimento e não permite aprovar orçamento nem alterar informações. Para responder ao orçamento, entre no Portal do Cliente.",
    )).toBeInTheDocument();
  });

  it.each([
    "Recebemos seu equipamento",
    "Estamos analisando seu equipamento",
    "Análise concluída",
    "Orçamento aprovado",
    "Orçamento não aprovado",
    "Serviço em andamento",
    "Aguardando peça",
    "Pronto para retirada",
    "Equipamento entregue",
    "O prazo do orçamento terminou",
    "Atendimento encerrado",
    "Acompanhe o atendimento",
  ])("não mostra o convite para o portal em \"%s\"", async (titulo) => {
    vi.mocked(buscarStatusPublico).mockResolvedValue(
      titulo === "Pronto para retirada"
        ? { ...response(titulo), retirada: { nome: "BMI Tag", endereco: "Rua A, 10", mapsUrl: null } }
        : response(titulo),
    );

    render(<PublicStatusPage />);

    await screen.findByRole("heading", { level: 1, name: titulo });
    expect(screen.queryByRole("region", { name: "Responder ao orçamento" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Entre no portal para ver e responder" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Não tem senha? Fale com a equipe" })).not.toBeInTheDocument();
  });

  it("remove o listener de hashchange ao desmontar", async () => {
    vi.mocked(buscarStatusPublico).mockResolvedValue(response("Estamos analisando seu equipamento"));
    const addSpy = vi.spyOn(window, "addEventListener");
    const removeSpy = vi.spyOn(window, "removeEventListener");

    const view = render(<PublicStatusPage />);
    await screen.findByRole("heading", { name: "Estamos analisando seu equipamento" });

    const hashListener = addSpy.mock.calls.find((call) => call[0] === "hashchange")?.[1];
    expect(hashListener).toEqual(expect.any(Function));

    view.unmount();

    expect(removeSpy.mock.calls.some((call) => call[0] === "hashchange" && call[1] === hashListener)).toBe(true);
    addSpy.mockRestore();
    removeSpy.mockRestore();
  });
});
