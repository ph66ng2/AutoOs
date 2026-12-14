import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { createMemoryRouter, Link, RouterProvider } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";

const m = vi.hoisted(() => ({
  podeGerenciarPerfis: false,
  smtpBuscar: vi.fn(),
  smtpSalvar: vi.fn(),
  smtpSalvarDaEmpresa: vi.fn(),
  smtpPromover: vi.fn(),
  whatsappBuscar: vi.fn(),
  fotosBuscar: vi.fn(),
  obterConfigSuporte: vi.fn(),
  salvarConfigSuporte: vi.fn(),
  listarEventosAuditoria: vi.fn(async () => []),
}));

vi.mock("@/hooks/useSensitiveAccess", () => ({
  useSensitiveAccess: () => ({
    status: { unlocked: true, pin_configured: true, active_profile_id: 1, profiles: [] },
    refreshStatus: vi.fn(),
    hasPermission: (permissao: string) => permissao === "COMMUNICATION_SETTINGS" || (permissao === "MANAGE_PROFILES" && m.podeGerenciarPerfis),
    ensureSensitiveAccess: vi.fn(async () => true),
    connectionUnavailable: false,
  }),
}));
vi.mock("@/lib/smtp-config", () => ({
  SmtpConfigService: {
    buscar: m.smtpBuscar,
    salvar: m.smtpSalvar,
    salvarDaEmpresa: m.smtpSalvarDaEmpresa,
    promoverDesteComputador: m.smtpPromover,
  },
}));
vi.mock("@/lib/whatsapp-config", () => ({ WhatsappConfigService: { buscar: m.whatsappBuscar, salvar: vi.fn() } }));
vi.mock("@/lib/photo-tunnel-config", () => ({ PhotoTunnelConfigService: { buscar: m.fotosBuscar, salvar: vi.fn() } }));
vi.mock("@/lib/sensitive-access", () => ({ SensitiveAccessService: { listAuditEvents: m.listarEventosAuditoria, listProfiles: vi.fn(async () => []) } }));
vi.mock("@/lib/db", () => ({
  db: new Proxy({}, {
    get: (_alvo, nome) => (nome === "obterConfigSuporte" ? m.obterConfigSuporte : nome === "salvarConfigSuporte" ? m.salvarConfigSuporte : vi.fn(async () => null)),
  }),
}));
vi.mock("@/pages/configuracoes/ConfiguracoesTabGeral", async () => {
  const { TabsContent } = await import("@/components/ui/tabs");
  return { ConfiguracoesTabGeral: () => <TabsContent value="geral">Preferências deste computador</TabsContent> };
});
vi.mock("@/pages/configuracoes/ConfiguracoesTabPortal", async () => {
  const { TabsContent } = await import("@/components/ui/tabs");
  return { ConfiguracoesTabPortal: () => <TabsContent value="portal">Conteúdo do portal</TabsContent> };
});
vi.mock("@/pages/configuracoes/ConfiguracoesTabSeguranca", async () => {
  const { TabsContent } = await import("@/components/ui/tabs");
  return { ConfiguracoesTabSeguranca: () => <TabsContent value="seguranca">Segurança</TabsContent> };
});
vi.mock("@/components/configuracoes/MensagensProntasCard", () => ({ MensagensProntasCard: () => null }));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

import Configuracoes from "@/pages/Configuracoes";

function montar(rota = "/configuracoes") {
  const router = createMemoryRouter(
    [
      { path: "/configuracoes", element: <><Link to="/outra">Menu: outra tela</Link><Configuracoes /></> },
      { path: "/outra", element: <p>Outra tela</p> },
    ],
    { initialEntries: [rota] },
  );
  render(<RouterProvider router={router} />);
  return router;
}

const EMPRESA = { host: "smtp.empresa.com", port: 465, username: "envio@empresa.com", from_name: "Empresa", from_email: "os@empresa.com", use_tls: true, has_password: true };
const COMPUTADOR = { host: "smtp.local.com", port: 587, username: "local@empresa.com", from_name: "Balcão", from_email: "balcao@empresa.com", use_tls: true, has_password: true };
const DETALHES = {
  origem: "empresa",
  empresa_configurada: true,
  empresa_disponivel: true,
  empresa_indisponivel_motivo: null,
  empresa_atualizado_em: "2026-12-01T13:00:00.123456Z",
  empresa_atualizado_por: "Paulo",
  neste_computador: true,
  chave_disponivel: true,
};

function cartaoSmtp() {
  return screen.getByText("E-mail (SMTP)").closest(".rounded-xl, [class*='border']") as HTMLElement ?? document.body;
}

describe("Configurações › SMTP da empresa", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    m.smtpBuscar.mockResolvedValue({ ...EMPRESA, detalhes_origem: DETALHES, empresa: EMPRESA, computador: COMPUTADOR });
    m.smtpSalvarDaEmpresa.mockResolvedValue({ ...EMPRESA, detalhes_origem: DETALHES, empresa: EMPRESA, computador: COMPUTADOR });
    m.smtpPromover.mockResolvedValue({ ...COMPUTADOR, detalhes_origem: DETALHES, empresa: COMPUTADOR, computador: COMPUTADOR });
    m.whatsappBuscar.mockResolvedValue({ provider: "EVOLUTION", api_url: "", has_token: false });
    m.fotosBuscar.mockResolvedValue({ has_token: false, env_override: false, public_host: "fotos.empresa.com" });
    m.obterConfigSuporte.mockResolvedValue({ canal: "C123", token_neste_computador: true });
  });

  async function abrir() {
    const user = userEvent.setup();
    montar();
    await user.click(await screen.findByRole("tab", { name: "Integrações" }));
    await screen.findByText("E-mail (SMTP)");
    return user;
  }

  it("mostra a origem em uso, quem atualizou e o servidor em uso, sem senha", async () => {
    await abrir();
    const cartao = cartaoSmtp();
    expect(within(cartao).getByTestId("origem-em-uso")).toHaveTextContent("Configuração da empresa");
    expect(within(cartao).getByText(/Atualizada por Paulo/)).toBeInTheDocument();
    expect(within(cartao).getByText("smtp.empresa.com")).toBeInTheDocument();
  });

  it("Editar abre a configuração da empresa; senha em branco mantém a atual", async () => {
    const user = await abrir();
    await user.click(screen.getAllByRole("button", { name: "Editar" })[0]!);
    expect(await screen.findByTestId("destino-smtp")).toHaveTextContent("Configuração da empresa");
    expect(screen.getByLabelText("Host")).toHaveValue("smtp.empresa.com");
    expect(screen.getByLabelText("Senha / App Password")).toHaveAttribute("placeholder", "Senha já configurada");
    await user.clear(screen.getByLabelText("Nome do Remetente"));
    await user.type(screen.getByLabelText("Nome do Remetente"), "Empresa Nova");
    await user.click(screen.getByRole("button", { name: "Salvar configuração" }));
    await waitFor(() => expect(m.smtpSalvarDaEmpresa).toHaveBeenCalledWith(expect.objectContaining({ host: "smtp.empresa.com", from_name: "Empresa Nova", password: undefined, empresa_atualizado_em: "2026-12-01T13:00:00.123456Z" })));
    expect(m.smtpSalvar).not.toHaveBeenCalled();
  });

  it("Editar só deste computador grava no cofre local com os valores locais", async () => {
    const user = await abrir();
    await user.click(screen.getByRole("button", { name: "Editar só deste computador" }));
    expect(await screen.findByTestId("destino-smtp")).toHaveTextContent("só deste computador");
    expect(screen.getByLabelText("Host")).toHaveValue("smtp.local.com");
    await user.click(screen.getByRole("button", { name: "Salvar configuração" }));
    await waitFor(() => expect(m.smtpSalvar).toHaveBeenCalledWith(expect.objectContaining({ host: "smtp.local.com", port: 587 })));
    expect(m.smtpSalvarDaEmpresa).not.toHaveBeenCalled();
  });

  it("promover leva a configuração deste computador para a empresa", async () => {
    const user = await abrir();
    await user.click(screen.getByRole("button", { name: "Usar a configuração deste computador para toda a empresa" }));
    await user.click(await screen.findByRole("button", { name: "Usar para toda a empresa" }));
    await waitFor(() => expect(m.smtpPromover).toHaveBeenCalledTimes(1));
    expect(await screen.findByText("smtp.local.com")).toBeInTheDocument();
  });

  it("conflito ao promover recarrega a configuração e mostra aviso atualizado", async () => {
    const user = await abrir();
    m.smtpPromover.mockRejectedValueOnce("Conflito de concorrência: configuração desatualizada.");
    await user.click(screen.getByRole("button", { name: "Usar a configuração deste computador para toda a empresa" }));
    await user.click(await screen.findByRole("button", { name: "Usar para toda a empresa" }));
    await waitFor(() => expect(m.smtpBuscar).toHaveBeenCalledTimes(2));
    expect(await screen.findByText(/A configuração foi atualizada/)).toBeInTheDocument();
  });

  it("limpa o status SMTP ao trocar de aba", async () => {
    const user = await abrir();
    m.smtpPromover.mockRejectedValueOnce("falha de teste");
    await user.click(screen.getByRole("button", { name: "Usar a configuração deste computador para toda a empresa" }));
    await user.click(await screen.findByRole("button", { name: "Usar para toda a empresa" }));
    expect(await screen.findByText("falha de teste")).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Geral" }));
    await user.click(screen.getByRole("tab", { name: "Integrações" }));
    expect(screen.queryByText("falha de teste")).not.toBeInTheDocument();
  });

  it("sem interruptor de override local: a empresa sempre vale primeiro", async () => {
    await abrir();
    expect(within(cartaoSmtp()).queryByRole("switch", { name: /nesta máquina/ })).not.toBeInTheDocument();
  });

  it("sem a chave: Editar grava só neste computador e avisa", async () => {
    m.smtpBuscar.mockResolvedValue({
      ...COMPUTADOR,
      detalhes_origem: { ...DETALHES, origem: "computador", empresa_disponivel: false, chave_disponivel: false, empresa_indisponivel_motivo: "sem chave" },
      empresa: EMPRESA,
      computador: COMPUTADOR,
    });
    const user = await abrir();
    expect(within(cartaoSmtp()).getByText(/indisponível neste computador: sem chave/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Editar só deste computador" })).not.toBeInTheDocument();
    await user.click(screen.getAllByRole("button", { name: "Editar" })[0]!);
    expect(await screen.findByTestId("destino-smtp")).toHaveTextContent("só deste computador");
  });
});
