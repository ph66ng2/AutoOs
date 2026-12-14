import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ConfigSuporte, DetalhesOrigem } from "@/types";

const m = vi.hoisted(() => ({
  obterConfigSuporte: vi.fn(),
  salvarConfigSuporte: vi.fn(),
  salvarConfigSuporteEmpresa: vi.fn(),
  promoverTokenSuporteLocal: vi.fn(),
}));
vi.mock("@/lib/db", () => ({ db: m }));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

import { SuporteSlackCard } from "@/components/configuracoes/SuporteSlackCard";

const DETALHES: DetalhesOrigem = {
  origem: "computador",
  empresa_configurada: false,
  empresa_disponivel: false,
  empresa_indisponivel_motivo: null,
  empresa_atualizado_em: null,
  empresa_atualizado_por: null,
  neste_computador: true,
  chave_disponivel: true,
};

function config(detalhes: DetalhesOrigem | null = DETALHES): ConfigSuporte {
  return { canal: "C0CE5M6GTRV", token_neste_computador: true, empresa_elegivel: true, detalhes_origem: detalhes };
}

function montar() {
  render(<MemoryRouter><SuporteSlackCard /></MemoryRouter>);
}

describe("SuporteSlackCard: token por empresa", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    m.obterConfigSuporte.mockResolvedValue(config());
    m.salvarConfigSuporte.mockResolvedValue(config());
    m.salvarConfigSuporteEmpresa.mockResolvedValue(config({ ...DETALHES, origem: "empresa", empresa_configurada: true, empresa_disponivel: true }));
    m.promoverTokenSuporteLocal.mockResolvedValue(config({ ...DETALHES, origem: "empresa", empresa_configurada: true, empresa_disponivel: true }));
  });

  it("mostra a origem do token em uso", async () => {
    montar();
    expect(await screen.findByTestId("origem-em-uso")).toHaveTextContent("Este computador");
    expect(screen.getByText("Em uso: Este computador")).toBeInTheDocument();
  });

  it("com a chave, o token digitado vai para a empresa por padrão", async () => {
    const user = userEvent.setup();
    const atualizadoEm = "2026-12-04T12:34:56.123456Z";
    m.obterConfigSuporte.mockResolvedValue(config({ ...DETALHES, empresa_atualizado_em: atualizadoEm }));
    montar();
    await waitFor(() => expect(screen.getByLabelText("ID do canal")).toHaveValue("C0CE5M6GTRV"));
    expect(screen.getByRole("radio", { name: "Para toda a empresa" })).toBeChecked();
    await user.type(screen.getByLabelText(/Token do bot/), "xoxb-ficticio");
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(m.salvarConfigSuporteEmpresa).toHaveBeenCalledWith("C0CE5M6GTRV", "xoxb-ficticio", atualizadoEm));
    expect(m.salvarConfigSuporte).not.toHaveBeenCalled();
    expect(await screen.findByTestId("origem-em-uso")).toHaveTextContent("Configuração da empresa");
  });

  it("\"Só neste computador\" grava no cofre local, como antes", async () => {
    const user = userEvent.setup();
    montar();
    await waitFor(() => expect(screen.getByLabelText("ID do canal")).toHaveValue("C0CE5M6GTRV"));
    await user.click(screen.getByRole("radio", { name: "Só neste computador" }));
    await user.type(screen.getByLabelText(/Token do bot/), "xoxb-ficticio");
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(m.salvarConfigSuporte).toHaveBeenCalledWith("C0CE5M6GTRV", "xoxb-ficticio"));
    expect(m.salvarConfigSuporteEmpresa).not.toHaveBeenCalled();
  });

  it("promove o token deste computador para a empresa com confirmação", async () => {
    const user = userEvent.setup();
    const atualizadoEm = "2026-12-04T12:34:56.654321Z";
    m.obterConfigSuporte.mockResolvedValue(config({ ...DETALHES, empresa_atualizado_em: atualizadoEm }));
    montar();
    await user.click(await screen.findByRole("button", { name: "Usar a configuração deste computador para toda a empresa" }));
    await user.click(await screen.findByRole("button", { name: "Usar para toda a empresa" }));
    await waitFor(() => expect(m.promoverTokenSuporteLocal).toHaveBeenCalledWith(atualizadoEm));
    expect(await screen.findByTestId("origem-em-uso")).toHaveTextContent("Configuração da empresa");
  });

  it("não tem interruptor para preferir o token local ao da empresa", async () => {
    montar();
    await screen.findByTestId("origem-em-uso");
    expect(screen.queryByRole("switch")).not.toBeInTheDocument();
  });

  it("sem a chave: não oferece gravar para a empresa", async () => {
    m.obterConfigSuporte.mockResolvedValue(config({ ...DETALHES, chave_disponivel: false, empresa_indisponivel_motivo: "sem chave" }));
    montar();
    expect(await screen.findByRole("status")).toHaveTextContent("Não é possível salvar a configuração da empresa neste computador: sem chave.");
    expect(screen.queryByRole("radio")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /para toda a empresa/ })).not.toBeInTheDocument();
  });

  it("perfil sem detalhes (resposta antiga) mostra o cartão como antes", async () => {
    m.obterConfigSuporte.mockResolvedValue(config(null));
    montar();
    expect(await screen.findByText("Configurado")).toBeInTheDocument();
    expect(screen.queryByTestId("origem-em-uso")).not.toBeInTheDocument();
  });
});
