import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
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

const preparo = { active_profile_id: 1, nome: "Admin", role: "ADMIN", pin_configured: true, pin_required: true, keyring_bloqueado: false };

describe("tela de login inteira", () => {
  beforeEach(() => {
    mockInvoke.mockReset();
    localStorage.clear();
    localStorage.setItem("autoos_app_mode", "standard");
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "verificar_status_banco") return true;
      if (command === "get_sensitive_access_status") return bloqueado;
      return null;
    });
  });

  afterEach(() => {
    cleanup();
  });

  function telaDeLogin() {
    return screen.getByRole("dialog", { name: "Quem está usando?" });
  }

  async function expectAindaNaEntrada() {
    expect(telaDeLogin()).toBeInTheDocument();
    expect(telaDeLogin()).toHaveAttribute("data-login-tela-inteira");
    expect(screen.queryByRole("button", { name: "Cancelar" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Fechar" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Close" })).not.toBeInTheDocument();
    // O que está por trás (se já montou) fica inerte.
    const painel = screen.queryByText("Painel operacional");
    if (painel) expect(painel.closest("[inert]")).not.toBeNull();
  }

  it("abre como tela inteira, sem X, Fechar ou Cancelar, e não sai com Esc nem clique fora", async () => {
    const user = userEvent.setup();
    render(<SensitiveAccessProvider><App /></SensitiveAccessProvider>);
    await screen.findByRole("heading", { name: "Quem está usando?" }, { timeout: 8000 });
    await expectAindaNaEntrada();

    await user.keyboard("{Escape}");
    await expectAindaNaEntrada();
    fireEvent.pointerDown(document.body);
    fireEvent.focusIn(document.body);
    await expectAindaNaEntrada();
    // O Radix só fecharia depois da animação: a tela continua aberta.
    await act(async () => new Promise((resolve) => window.setTimeout(resolve, 600)));
    await expectAindaNaEntrada();
  }, 12000);

  it("mantém o último perfil lembrado na abertura", async () => {
    const operador = { ...perfil, id: 2, nome: "Operador", role: "ATENDENTE", is_default: false };
    const status = { ...bloqueado, profiles: [perfil, operador] };
    localStorage.setItem("autoos_last_profile_id", "2");
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "verificar_status_banco") return true;
      if (command === "get_sensitive_access_status") return status;
      return null;
    });
    render(<SensitiveAccessProvider><App /></SensitiveAccessProvider>);

    expect(await screen.findByRole("button", { name: /Operador/ }, { timeout: 8000 })).toHaveAttribute("aria-pressed", "true");
  }, 12000);

  it("o retry sensível do boot espera o mesmo login, sem trocar a tela nem o último perfil", async () => {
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

    let resultado: boolean | undefined;
    void withSensitiveAccessRetry(async () => {
      throw "Acesso sensível bloqueado. Informe o PIN para continuar.";
    }).then(() => { resultado = true; }, () => { resultado = false; });
    await act(async () => new Promise((resolve) => window.setTimeout(resolve, 50)));
    expect(screen.getByRole("heading", { name: "Quem está usando?" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Operador/ })).toHaveAttribute("aria-pressed", "true");
    await user.keyboard("{Escape}");
    await expectAindaNaEntrada();
    expect(resultado).toBeUndefined();
  }, 12000);

  it("entra com o PIN e, ao bloquear (Ctrl+L, cadeado ou inatividade), volta para a tela de login", async () => {
    let statusAtual: typeof bloqueado = { ...bloqueado };
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "verificar_status_banco") return true;
      if (command === "get_sensitive_access_status") return statusAtual;
      if (command === "preparar_desbloqueio") return preparo;
      if (command === "unlock_sensitive_access") {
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

    await user.type(screen.getByLabelText("PIN do perfil"), "2580");
    await user.click(screen.getByRole("button", { name: "Entrar" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Quem está usando?" })).not.toBeInTheDocument(), { timeout: 4000 });
    expect(statusAtual.unlocked).toBe(true);
    expect(await screen.findByText("Painel operacional", {}, { timeout: 8000 })).toBeInTheDocument();
    expect(screen.getByText("Painel operacional").closest("[inert]")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Simular bloqueio" }));
    expect(await screen.findByRole("dialog", { name: "Quem está usando?" })).toHaveAttribute("data-login-tela-inteira");
    // O app continua montado por baixo (nada digitado se perde), mas inerte: sem Tab, clique ou leitor de tela.
    expect(screen.getByText("Painel operacional").closest("[inert]")).not.toBeNull();
    expect(screen.getByRole("button", { name: /Admin/ })).toHaveAttribute("aria-pressed", "true");
    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog", { name: "Quem está usando?" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Fechar" })).not.toBeInTheDocument();
  }, 20000);
});
