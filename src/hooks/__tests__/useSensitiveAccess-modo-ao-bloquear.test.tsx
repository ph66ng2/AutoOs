import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { SensitiveAccessProvider, useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { getAppMode, setAppMode, type AppMode } from "@/lib/app-mode";

const mockInvoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));

const perfil = { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_configured: true, pin_required: true, is_default: true, ativo: true };
const bloqueado = {
  pin_configured: true, unlocked: false, expires_at: null, active_profile_id: 1, active_profile_name: "Admin",
  active_role: "ADMIN", permissions: [], can_manage_profiles: false, profiles: [perfil],
};
const preparo = { active_profile_id: 1, nome: "Admin", role: "ADMIN", pin_configured: true, pin_required: true, keyring_bloqueado: false };

function Bloquear() {
  const { lockSensitiveAccess } = useSensitiveAccess();
  return <button onClick={() => void lockSensitiveAccess()}>Simular Ctrl+L</button>;
}

const rotulo: Record<AppMode, RegExp> = { standard: /Modo completo/, counter: /Balcão/ };

describe("login reaberto pelo bloqueio usa o modo atual do computador", () => {
  let statusAtual: typeof bloqueado;
  beforeEach(() => {
    localStorage.clear();
    statusAtual = { ...bloqueado };
    mockInvoke.mockReset();
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_sensitive_access_status") return statusAtual;
      if (command === "preparar_desbloqueio") return preparo;
      if (command === "unlock_sensitive_access") { statusAtual = { ...bloqueado, unlocked: true }; return statusAtual; }
      if (command === "lock_sensitive_access") { statusAtual = { ...bloqueado }; return true; }
      return null;
    });
  });
  afterEach(() => cleanup());

  async function entrar(user: ReturnType<typeof userEvent.setup>) {
    await user.type(await screen.findByLabelText("PIN do perfil"), "2580");
    await user.click(screen.getByRole("button", { name: "Entrar" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Quem está usando?" })).not.toBeInTheDocument(), { timeout: 4000 });
  }

  it.each([
    ["standard", "counter"],
    ["counter", "standard"],
  ] as const)("entra em %s, troca para %s no app, bloqueia e desbloqueia sem voltar ao modo antigo", async (inicial, trocado) => {
    const user = userEvent.setup();
    render(<SensitiveAccessProvider><Bloquear /></SensitiveAccessProvider>);
    await screen.findByRole("dialog", { name: "Quem está usando?" });
    await user.click(screen.getByRole("radio", { name: rotulo[inicial] }));
    await entrar(user);
    expect(getAppMode()).toBe(inicial);

    // Troca de modo dentro do app (menu lateral / Balcão), com a sessão aberta.
    act(() => setAppMode(trocado));

    await user.click(screen.getByRole("button", { name: "Simular Ctrl+L" }));
    await screen.findByRole("dialog", { name: "Quem está usando?" });
    expect(screen.getByRole("radio", { name: rotulo[trocado] })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("radio", { name: rotulo[inicial] })).toHaveAttribute("aria-checked", "false");

    await entrar(user);
    expect(getAppMode()).toBe(trocado);
  }, 15000);

  it("a escolha feita na própria tela de login vale, mesmo com rerenders antes de entrar", async () => {
    setAppMode("standard");
    const user = userEvent.setup();
    render(<SensitiveAccessProvider><Bloquear /></SensitiveAccessProvider>);
    await screen.findByRole("dialog", { name: "Quem está usando?" });
    await user.click(screen.getByRole("radio", { name: /Balcão/ }));
    // Digitar o PIN rerenderiza a tela várias vezes: a escolha não pode voltar.
    await user.type(screen.getByLabelText("PIN do perfil"), "2580");
    expect(screen.getByRole("radio", { name: /Balcão/ })).toHaveAttribute("aria-checked", "true");
    await user.click(screen.getByRole("button", { name: "Entrar" }));
    await waitFor(() => expect(getAppMode()).toBe("counter"));
  }, 15000);
});
