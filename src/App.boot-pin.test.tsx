import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { SensitiveAccessProvider, useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { withSensitiveAccessRetry } from "@/lib/sensitive-action-retry";
import App from "@/App";

const mockInvoke = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
  // O aviso de atualização (Layout) só consulta dentro do Tauri.
  isTauri: () => false,
}));

vi.mock("@/pages/Dashboard", () => ({ default: () => "Painel operacional" }));
vi.mock("@/pages/Equipamentos", () => ({ default: () => null }));
vi.mock("@/pages/Clientes", () => ({ default: () => null }));
vi.mock("@/pages/Insumos", () => ({ default: () => null }));
vi.mock("@/pages/Servicos", () => ({ default: () => null }));
vi.mock("@/pages/Gastos", () => ({ default: () => null }));
vi.mock("@/pages/Configuracoes", () => ({ default: () => null }));
vi.mock("@/pages/Perfil", () => ({ default: () => null }));
vi.mock("@/pages/Balcao", () => ({ default: () => null }));
vi.mock("@/poc/PowerSyncPOC", () => ({ default: () => null }));

const perfil = {
  id: 1,
  nome: "Admin",
  role: "ADMIN",
  permissions: [],
  pin_configured: true,
  is_default: true,
  ativo: true,
};

const bloqueado = {
  pin_configured: true,
  unlocked: false,
  expires_at: null,
  active_profile_id: 1,
  active_profile_name: "Admin",
  active_role: "ADMIN",
  permissions: [],
  can_manage_profiles: false,
  profiles: [perfil],
};

function ControlesDeTeste() {
  const { setActiveProfile, lockSensitiveAccess } = useSensitiveAccess();
  return <>
    <button onClick={() => void setActiveProfile(1, "1234")}>Simular desbloqueio</button>
    <button onClick={() => void lockSensitiveAccess()}>Simular bloqueio</button>
  </>;
}

describe("cancelar o primeiro PIN", () => {
  beforeEach(() => {
    mockInvoke.mockReset();
    localStorage.clear();
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "verificar_status_banco") return true;
      if (command === "get_sensitive_access_status") return bloqueado;
      return null;
    });
  });

  afterEach(() => {
    cleanup();
  });

  async function abrirPromptSensivelDoBoot() {
    const user = userEvent.setup();
    render(
      <SensitiveAccessProvider>
        <App />
      </SensitiveAccessProvider>,
    );
    await screen.findByRole("heading", { name: "Quem está usando?" }, { timeout: 8000 });
    const consulta = withSensitiveAccessRetry(async () => {
      throw "Acesso sensível bloqueado. Informe o PIN para continuar.";
    }).catch(() => false);
    await screen.findByRole("heading", { name: "Quem está usando?" });
    expect(screen.getByText("Escolha seu perfil e informe o PIN para entrar.")).toBeInTheDocument();
    return { user, consulta };
  }

  async function expectGateSemAtendimento() {
    expect(await screen.findByRole("heading", { name: "Informe o PIN para entrar" }, { timeout: 8000 })).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.queryByRole("status", { name: /carregando aplicativo/i })).not.toBeInTheDocument();
    }, { timeout: 8000 });
    expect(screen.getByText(/continua bloqueado/i)).toBeInTheDocument();
    expect(screen.queryByText("Painel operacional")).not.toBeInTheDocument();
  }

  it("sai do splash para a tela de PIN e não abre o atendimento", async () => {
    const user = userEvent.setup();
    render(
      <SensitiveAccessProvider>
        <App />
      </SensitiveAccessProvider>,
    );

    const cancelar = await screen.findByRole("button", { name: "Cancelar" });
    await user.click(cancelar);

    expect(await screen.findByRole("heading", { name: "Informe o PIN para entrar" }, { timeout: 8000 })).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.queryByRole("status", { name: /carregando aplicativo/i })).not.toBeInTheDocument();
    }, { timeout: 8000 });
    expect(screen.getByText(/continua bloqueado/i)).toBeInTheDocument();
    expect(screen.queryByText("Painel operacional")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Entrar com PIN" }));
    expect(await screen.findByRole("heading", { name: "Quem está usando?" })).toBeInTheDocument();
    expect(screen.queryByText("Painel operacional")).not.toBeInTheDocument();
  });

  it("mantém aberto o seletor recém-aberto por Entrar com PIN após a animação do Radix", async () => {
    const user = userEvent.setup();
    render(<SensitiveAccessProvider><App /></SensitiveAccessProvider>);

    await user.click(await screen.findByRole("button", { name: "Cancelar" }));
    const entrar = await screen.findByRole("button", { name: "Entrar com PIN" });
    await user.click(entrar);
    expect(await screen.findByRole("heading", { name: "Quem está usando?" })).toBeInTheDocument();
    await act(async () => new Promise((resolve) => window.setTimeout(resolve, 3000)));
    expect(screen.getByRole("heading", { name: "Quem está usando?" })).toBeInTheDocument();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  }, 12000);

  it("mantém o último perfil ao cancelar no boot e reabrir por Entrar com PIN", async () => {
    const user = userEvent.setup();
    const operador = { ...perfil, id: 2, nome: "Operador", role: "ATENDENTE", is_default: false };
    const status = { ...bloqueado, profiles: [perfil, operador] };
    localStorage.setItem("autoos_last_profile_id", "2");
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "verificar_status_banco") return true;
      if (command === "get_sensitive_access_status") return status;
      return null;
    });
    render(<SensitiveAccessProvider><App /></SensitiveAccessProvider>);

    expect(await screen.findByRole("button", { name: /Operador/ })).toHaveAttribute("aria-pressed", "true");
    await user.click(screen.getByRole("button", { name: "Cancelar" }));
    await user.click(await screen.findByRole("button", { name: "Entrar com PIN" }));

    expect(await screen.findByRole("button", { name: /Operador/ })).toHaveAttribute("aria-pressed", "true");
  }, 12000);

  it("o retry sensível do boot mantém o último perfil em vez do perfil ativo padrão", async () => {
    const operador = { ...perfil, id: 2, nome: "Operador", role: "ATENDENTE", is_default: false };
    const status = { ...bloqueado, profiles: [perfil, operador] };
    localStorage.setItem("autoos_last_profile_id", "2");
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "verificar_status_banco") return true;
      if (command === "get_sensitive_access_status") return status;
      return null;
    });
    const user = userEvent.setup();
    render(<SensitiveAccessProvider><App /></SensitiveAccessProvider>);
    await screen.findByRole("heading", { name: "Quem está usando?" }, { timeout: 8000 });

    const consulta = withSensitiveAccessRetry(async () => {
      throw "Acesso sensível bloqueado. Informe o PIN para continuar.";
    }).catch(() => false);
    await screen.findByRole("heading", { name: "Quem está usando?" });
    expect(await screen.findByRole("button", { name: /Operador/ })).toHaveAttribute("aria-pressed", "true");
    await user.click(screen.getByRole("button", { name: "Fechar" }));
    await expect(consulta).resolves.toBe(false);
  }, 12000);

  it("mantém o título de entrada no boot e usa título de sessão após desbloquear e bloquear", async () => {
    let statusAtual: typeof bloqueado = { ...bloqueado };
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "verificar_status_banco") return true;
      if (command === "get_sensitive_access_status") return statusAtual;
      if (command === "set_active_security_profile") {
        statusAtual = { ...bloqueado, unlocked: true };
        return statusAtual;
      }
      if (command === "lock_sensitive_access") {
        statusAtual = { ...bloqueado };
        return true;
      }
      return null;
    });
    const user = userEvent.setup();
    render(<SensitiveAccessProvider><App /><ControlesDeTeste /></SensitiveAccessProvider>);
    await screen.findByRole("heading", { name: "Quem está usando?" }, { timeout: 8000 });
    const consultaBoot = withSensitiveAccessRetry(async () => {
      throw "Acesso sensível bloqueado. Informe o PIN para continuar.";
    }).catch(() => false);
    await screen.findByRole("heading", { name: "Quem está usando?" });
    await user.click(screen.getByRole("button", { name: "Fechar" }));
    await expect(consultaBoot).resolves.toBe(false);

    await user.click(screen.getByRole("button", { name: "Simular desbloqueio" }));
    await waitFor(() => expect(statusAtual.unlocked).toBe(true));
    await user.click(screen.getByRole("button", { name: "Simular bloqueio" }));
    await waitFor(() => expect(statusAtual.unlocked).toBe(false));

    const consultaExpirada = withSensitiveAccessRetry(async () => {
      throw "Acesso sensível bloqueado. Informe o PIN para continuar.";
    }).catch(() => false);
    expect(await screen.findByRole("heading", { name: "PIN necessário para continuar" })).toBeInTheDocument();
    expect(screen.getByText(/Sua sessão de segurança expirou/i)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Fechar" }));
    await expect(consultaExpirada).resolves.toBe(false);
  }, 15000);

  it("Fechar o prompt sensível do boot abre a entrada sem liberar a sessão", async () => {
    const { user, consulta } = await abrirPromptSensivelDoBoot();
    await user.click(screen.getByRole("button", { name: "Fechar" }));
    await expectGateSemAtendimento();
    await expect(consulta).resolves.toBe(false);
  }, 12000);

  it("Esc no prompt sensível do boot abre a entrada sem liberar a sessão", async () => {
    const { user, consulta } = await abrirPromptSensivelDoBoot();
    await user.keyboard("{Escape}");
    await expectGateSemAtendimento();
    await expect(consulta).resolves.toBe(false);
  }, 12000);

  it("o X no prompt sensível do boot abre a entrada sem liberar a sessão", async () => {
    const { user, consulta } = await abrirPromptSensivelDoBoot();
    await user.click(screen.getByRole("button", { name: "Close" }));
    await expectGateSemAtendimento();
    await expect(consulta).resolves.toBe(false);
  }, 12000);
});
