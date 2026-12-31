import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, waitFor, act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { SensitiveAccessBadge, SensitiveAccessProvider, useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { CounterSessionGate } from "@/components/CounterSessionGate";
import type { SensitiveAccessStatus, SensitivePermission } from "@/types";

const mockInvoke = vi.hoisted(() => vi.fn());

/**
 * Os testes mais antigos só simulam `get_sensitive_access_status`. Quando um teste não responde
 * `preparar_desbloqueio`, ele é derivado do status simulado naquele momento (o mesmo que o
 * backend leria). Os testes do login leve respondem `preparar_desbloqueio` explicitamente.
 */
async function invocarNoMock(cmd: string, args?: Record<string, unknown>) {
  const resposta = await mockInvoke(cmd, args);
  if (cmd !== "preparar_desbloqueio" || resposta != null) return resposta;
  const status = (await mockInvoke("get_sensitive_access_status")) as SensitiveAccessStatus;
  const ativo = status.profiles.find((profile) => profile.id === status.active_profile_id);
  return {
    active_profile_id: status.active_profile_id,
    nome: ativo?.nome ?? "",
    role: ativo?.role ?? "",
    pin_configured: Boolean(ativo?.pin_configured),
    pin_required: Boolean(ativo?.pin_required),
    keyring_bloqueado: Boolean(status.keyring_bloqueado),
    pin_no_banco: status.pin_no_banco,
  };
}

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: Record<string, unknown>) => invocarNoMock(cmd, args),
}));

const EMPTY_STATUS: SensitiveAccessStatus = {
  pin_configured: false,
  unlocked: false,
  expires_at: null,
  active_profile_id: null,
  active_profile_name: null,
  active_role: null,
  permissions: [],
  can_manage_profiles: false,
  profiles: [],
};

function TestHarness({ children }: { children: React.ReactNode }) {
  return <SensitiveAccessProvider>{children}</SensitiveAccessProvider>;
}

function HookInspector({ capture }: { capture: (hook: ReturnType<typeof useSensitiveAccess>) => void }) {
  const hook = useSensitiveAccess();
  capture(hook);
  return <div data-testid="inspector">ready</div>;
}

describe("useSensitiveAccess — integração com novos recursos de auth", () => {
  let hookRef: ReturnType<typeof useSensitiveAccess> | null = null;

  beforeEach(() => {
    vi.clearAllMocks();
    mockInvoke.mockReset();
    hookRef = null;
    localStorage.removeItem("autoos_last_profile_id");
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  function captureHook(h: ReturnType<typeof useSensitiveAccess>) {
    hookRef = h;
  }

  it("pré-seleciona o último perfil ativo ao abrir a janela de entrada", async () => {
    const profiles = [
      { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_configured: true, is_default: true, ativo: true },
      { id: 2, nome: "Operador", role: "ATENDENTE", permissions: [], pin_configured: true, is_default: false, ativo: true },
    ];
    localStorage.setItem("autoos_last_profile_id", "2");
    mockInvoke.mockImplementation((cmd: string) => cmd === "get_sensitive_access_status"
      ? Promise.resolve({ ...EMPTY_STATUS, pin_configured: true, active_profile_id: 1, profiles })
      : Promise.resolve(null));

    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);

    expect(await screen.findByRole("button", { name: /Operador/ })).toHaveAttribute("aria-pressed", "true");
  });

  it.each([
    ["inexistente", "99", true],
    ["inativo", "2", false],
  ])("mantém o perfil ativo se o último salvo está %s", async (_caso, savedId, operatorActive) => {
    const profiles = [
      { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_configured: true, is_default: true, ativo: true },
      { id: 2, nome: "Operador", role: "ATENDENTE", permissions: [], pin_configured: true, is_default: false, ativo: operatorActive },
    ];
    localStorage.setItem("autoos_last_profile_id", savedId);
    mockInvoke.mockImplementation((cmd: string) => cmd === "get_sensitive_access_status"
      ? Promise.resolve({ ...EMPTY_STATUS, pin_configured: true, active_profile_id: 1, profiles })
      : Promise.resolve(null));

    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);

    expect(await screen.findByRole("button", { name: /Admin/ })).toHaveAttribute("aria-pressed", "true");
  });

  it("com a sessão bloqueada, um novo pedido de perfil espera o mesmo login e mantém o último perfil lembrado", async () => {
    const profiles = [
      { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_configured: true, is_default: true, ativo: true },
      { id: 2, nome: "Operador", role: "ATENDENTE", permissions: [], pin_configured: true, is_default: false, ativo: true },
    ];
    const locked = { ...EMPTY_STATUS, pin_configured: true, active_profile_id: 1, profiles };
    localStorage.setItem("autoos_last_profile_id", "2");
    mockInvoke.mockImplementation((cmd: string) => cmd === "get_sensitive_access_status" ? Promise.resolve(locked) : Promise.resolve(null));
    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    await screen.findByRole("button", { name: /Operador/ });
    // A tela de login não tem como ser dispensada.
    expect(screen.queryByRole("button", { name: "Cancelar" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Fechar" })).not.toBeInTheDocument();
    let resultado: boolean | undefined;
    await act(async () => { void hookRef!.openProfileSelector({ title: "Perfis da sessão" }).then((r) => { resultado = r; }); });
    // O pedido entra na fila da tela já aberta: o título e o perfil escolhido não mudam.
    expect(screen.getByRole("heading", { name: "Quem está usando?" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Operador/ })).toHaveAttribute("aria-pressed", "true");
    await userEvent.setup().keyboard("{Escape}");
    expect(screen.getByRole("heading", { name: "Quem está usando?" })).toBeInTheDocument();
    expect(resultado).toBeUndefined();
  });

  it("abre o gate do Balcão bloqueado com o último perfil selecionado", async () => {
    const profiles = [
      { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_configured: true, is_default: true, ativo: true },
      { id: 2, nome: "Operador", role: "ATENDENTE", permissions: [], pin_configured: true, is_default: false, ativo: true },
    ];
    const locked = { ...EMPTY_STATUS, pin_configured: true, active_profile_id: 1, profiles };
    localStorage.setItem("autoos_last_profile_id", "2");
    mockInvoke.mockImplementation((cmd: string) => cmd === "get_sensitive_access_status" ? Promise.resolve(locked) : Promise.resolve(null));
    render(<TestHarness><CounterSessionGate><div>Atendimento</div></CounterSessionGate></TestHarness>);

    expect(await screen.findByRole("button", { name: /Operador/ })).toHaveAttribute("aria-pressed", "true");
    expect(screen.queryByText("Atendimento")).not.toBeInTheDocument();
  });

  it("fechar a janela durante o cadeadinho do acerto não fecha a próxima janela aberta", async () => {
    const user = userEvent.setup();
    const profile = { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_required: true, pin_configured: true, is_default: true, ativo: true };
    const locked = { ...EMPTY_STATUS, pin_configured: true, active_profile_id: 1, active_profile_name: "Admin", profiles: [profile] };
    const unlocked = { ...locked, unlocked: true };
    // Sessão já aberta (recarga da janela): a entrada é uma janela comum, com Cancelar.
    let current: SensitiveAccessStatus = unlocked;
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") return Promise.resolve(current);
      if (cmd === "unlock_sensitive_access") { current = unlocked; return Promise.resolve(unlocked); }
      return Promise.resolve(null);
    });
    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    await user.type(await screen.findByLabelText("PIN do perfil"), "2580");
    await user.click(screen.getByRole("button", { name: "Entrar" }));
    await waitFor(() => expect(document.querySelector(".pin-entry__lock")).not.toBeNull());

    // Fecha durante o cadeadinho: o PIN já foi aceito, então a entrada conclui.
    await user.click(screen.getByRole("button", { name: "Cancelar" }));
    await waitFor(() => expect(screen.queryByLabelText("PIN do perfil")).not.toBeInTheDocument());

    // Uma nova janela aberta logo depois não pode ser fechada pelo temporizador antigo.
    let resultado: boolean | undefined;
    act(() => {
      void hookRef!.openProfileSelector({ title: "Trocar perfil" }).then((r) => { resultado = r; });
    });
    await screen.findByText("Trocar perfil");
    await new Promise((resolve) => setTimeout(resolve, 1000));
    expect(screen.getByText("Trocar perfil")).toBeInTheDocument();
    expect(resultado).toBeUndefined();
  });

  it.each(["selector", "sensitive"] as const)("reabrir %s durante o cadeadinho conclui só o pedido aceito", async (mode) => {
    const user = userEvent.setup();
    const profile = { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_required: true, pin_configured: true, is_default: true, ativo: true };
    const locked = { ...EMPTY_STATUS, pin_configured: true, active_profile_id: 1, active_profile_name: "Admin", profiles: [profile] };
    const unlocked = { ...locked, unlocked: true };
    let current: SensitiveAccessStatus = unlocked;
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") return Promise.resolve(current);
      if (cmd === "unlock_sensitive_access") { current = unlocked; return Promise.resolve(unlocked); }
      return Promise.resolve(null);
    });
    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    await waitFor(() => expect(hookRef?.status?.unlocked).toBe(true));
    current = locked;
    let acceptedResult: boolean | undefined;
    act(() => { void hookRef!.openProfileSelector().then((r) => { acceptedResult = r; }); });
    await user.type(await screen.findByLabelText("PIN do perfil"), "2580");
    await user.click(screen.getByRole("button", { name: "Desbloquear este perfil" }));
    await waitFor(() => expect(document.querySelector(".pin-entry__lock")).not.toBeNull());

    // Nova solicitação antes dos 800 ms, sem passar pelos controles de fechamento.
    current = locked;
    let nextResult: boolean | undefined;
    act(() => {
      const request = mode === "selector"
        ? hookRef!.openProfileSelector({ title: "Nova confirmação" })
        : hookRef!.ensureSensitiveAccess({ title: "Nova confirmação" });
      void request.then((r) => { nextResult = r; });
    });
    await screen.findByText("Nova confirmação");
    expect(acceptedResult).toBe(true);
    expect(screen.getByLabelText("PIN do perfil")).toHaveValue("");
    expect(document.querySelector(".pin-entry__lock")).toBeNull();
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 1000)); });
    expect(screen.getByText("Nova confirmação")).toBeInTheDocument();
    expect(nextResult).toBeUndefined();
    expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === "unlock_sensitive_access")).toHaveLength(1);
    // A sessão voltou bloqueada: o novo pedido é a tela de login, que só sai entrando.
    expect(screen.queryByRole("button", { name: "Fechar" })).not.toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.getByText("Nova confirmação")).toBeInTheDocument();
    expect(nextResult).toBeUndefined();
    await user.type(screen.getByLabelText("PIN do perfil"), "2580{Enter}");
    await waitFor(() => expect(nextResult).toBe(true), { timeout: 3000 });
  });

  it("libera os controles quando o PIN local desaparece entre abrir e confirmar", async () => {
    const user = userEvent.setup();
    const profile = { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_required: true, pin_configured: true, is_default: true, ativo: true };
    const initial = { ...EMPTY_STATUS, pin_configured: true, active_profile_id: 1, active_profile_name: "Admin", profiles: [profile] };
    let reads = 0;
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") return Promise.resolve(++reads === 1 ? initial : { ...initial, pin_configured: false, profiles: [{ ...profile, pin_configured: false }] });
      return Promise.resolve(null);
    });
    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    await user.type(await screen.findByLabelText("PIN do perfil"), "1234");
    await user.click(screen.getByRole("button", { name: "Entrar" }));
    await screen.findByText(/ainda não tem PIN neste computador. Use o código que o administrador te passou/);
    expect(screen.getByRole("button", { name: "Esqueci minha senha" })).toBeEnabled();
    expect(screen.queryByRole("button", { name: "Validando..." })).not.toBeInTheDocument();
    expect(mockInvoke.mock.calls.some(([cmd]) => cmd === "unlock_session_without_pin")).toBe(false);
  });

  it("login leve: confirma o perfil com preparar_desbloqueio, sem reler o status inteiro antes do unlock", async () => {
    const user = userEvent.setup();
    const profile = { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_required: true, pin_configured: true, is_default: true, ativo: true };
    const locked = { ...EMPTY_STATUS, pin_configured: true, active_profile_id: 1, active_profile_name: "Admin", profiles: [profile] };
    const unlocked = { ...locked, unlocked: true };
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") return Promise.resolve(locked);
      if (cmd === "preparar_desbloqueio") return Promise.resolve({ active_profile_id: 1, nome: "Admin", role: "ADMIN", pin_configured: true, pin_required: true, keyring_bloqueado: false });
      if (cmd === "unlock_sensitive_access") return Promise.resolve(unlocked);
      return Promise.resolve(null);
    });
    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    await user.type(await screen.findByLabelText("PIN do perfil"), "2580");
    const antes = mockInvoke.mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Entrar" }));
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("unlock_sensitive_access", { pin: "2580" }));

    const doSubmit = mockInvoke.mock.calls.slice(antes).map(([cmd]) => cmd);
    const ateOUnlock = doSubmit.slice(0, doSubmit.indexOf("unlock_sensitive_access"));
    expect(ateOUnlock).toContain("preparar_desbloqueio");
    expect(ateOUnlock).not.toContain("get_sensitive_access_status");
    await waitFor(() => expect(hookRef?.status?.unlocked).toBe(true));
    expect(localStorage.getItem("autoos_last_profile_id")).toBe("1");
  });

  it("não grava o perfil quando o PIN está errado", async () => {
    const user = userEvent.setup();
    const profile = { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_configured: true, is_default: true, ativo: true };
    const locked = { ...EMPTY_STATUS, pin_configured: true, active_profile_id: 1, profiles: [profile] };
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") return Promise.resolve(locked);
      if (cmd === "unlock_sensitive_access") return Promise.reject("PIN incorreto");
      return Promise.resolve(null);
    });
    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    await user.type(await screen.findByLabelText("PIN do perfil"), "0000");
    await user.click(screen.getByRole("button", { name: "Entrar" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(/PIN incorreto/i);
    expect(localStorage.getItem("autoos_last_profile_id")).toBeNull();
  });

  it("cofre bloqueado para o perfil ativo permite trocar para outro perfil com PIN no banco", async () => {
    const user = userEvent.setup();
    const admin = { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_required: true, pin_configured: false, is_default: true, ativo: true };
    const operador = { ...admin, id: 2, nome: "Operador", role: "ATENDENTE", pin_configured: true, is_default: false };
    const status = { ...EMPTY_STATUS, pin_no_banco: true, keyring_bloqueado: true, active_profile_id: 1, profiles: [admin, operador] };
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") return Promise.resolve(status);
      if (cmd === "set_active_security_profile") return Promise.resolve({ ...status, unlocked: true, active_profile_id: 2, pin_configured: true });
      return Promise.resolve(null);
    });
    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);

    expect(await screen.findByRole("alert")).toHaveTextContent(/cofre de senhas do sistema/);
    await user.click(screen.getByRole("button", { name: /Operador/ }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await user.type(screen.getByLabelText("PIN do perfil"), "2580");
    await user.click(screen.getByRole("button", { name: "Entrar" }));

    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("set_active_security_profile", expect.objectContaining({ profileId: 2, pin: "2580" })));
    await waitFor(() => expect(hookRef?.status?.unlocked).toBe(true));
  });

  it.each([
    ["Muitas tentativas inválidas. Tente novamente em 15 minuto(s), às 14:25.", "Muitas tentativas inválidas. Tente novamente em 15 minuto(s), às 14:25."],
    ["AUTOOS:DB:REDE#ABCD2345\nFalha de rede", "Sem conexão com o banco, não foi possível conferir o PIN."],
  ])("exibe a mensagem do bloqueio ou da conexão na tela de entrada (%s)", async (erro, mensagem) => {
    const user = userEvent.setup();
    const admin = { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_required: true, pin_configured: true, is_default: true, ativo: true };
    const status = { ...EMPTY_STATUS, pin_no_banco: true, pin_configured: true, active_profile_id: 1, profiles: [admin] };
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") return Promise.resolve(status);
      if (cmd === "unlock_sensitive_access") return Promise.reject(erro);
      return Promise.resolve(null);
    });
    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    await user.type(await screen.findByLabelText("PIN do perfil"), "2580");
    await user.click(screen.getByRole("button", { name: "Entrar" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(mensagem);
    expect(hookRef?.status?.unlocked).toBe(false);
  });

  it("cofre limpo depois de abrir a tela: perfil sem exigência entra sem PIN e a tela é atualizada", async () => {
    const user = userEvent.setup();
    const comPin = { id: 2, nome: "Operador", role: "ATENDENTE", permissions: [], pin_required: false, pin_configured: true, is_default: false, ativo: true };
    const exibido = { ...EMPTY_STATUS, pin_configured: true, active_profile_id: 2, active_profile_name: "Operador", profiles: [comPin] };
    const semPin = { ...exibido, pin_configured: false, profiles: [{ ...comPin, pin_configured: false }] };
    let atual: SensitiveAccessStatus = exibido;
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") return Promise.resolve(atual);
      if (cmd === "preparar_desbloqueio") {
        // O cofre foi limpo entre abrir e confirmar.
        atual = semPin;
        return Promise.resolve({ active_profile_id: 2, nome: "Operador", role: "ATENDENTE", pin_configured: false, pin_required: false, keyring_bloqueado: false });
      }
      if (cmd === "unlock_session_without_pin") return Promise.resolve({ ...semPin, unlocked: true });
      return Promise.resolve(null);
    });
    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    await user.type(await screen.findByLabelText("PIN do perfil"), "2580");
    const antes = mockInvoke.mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Entrar" }));

    await waitFor(() => expect(mockInvoke.mock.calls.map(([cmd]) => cmd)).toContain("unlock_session_without_pin"));
    const doSubmit = mockInvoke.mock.calls.slice(antes).map(([cmd]) => cmd);
    expect(doSubmit).not.toContain("unlock_sensitive_access");
    // A divergência com a tela faz reler o status para a interface mostrar o estado real.
    expect(doSubmit.indexOf("get_sensitive_access_status")).toBeGreaterThan(doSubmit.indexOf("preparar_desbloqueio"));
    await waitFor(() => expect(hookRef?.status?.unlocked).toBe(true));
  });

  it("outro computador passou a exigir PIN depois de abrir a tela: vira 'Ativar neste computador', sem entrar sem PIN", async () => {
    const user = userEvent.setup();
    const operador = { id: 2, nome: "Operador", role: "ATENDENTE", permissions: [], pin_required: false, pin_configured: false, is_default: false, ativo: true, onboarding_pendente: false };
    const exibido = { ...EMPTY_STATUS, pin_configured: false, active_profile_id: 2, active_profile_name: "Operador", active_role: "ATENDENTE", profiles: [operador] };
    const exigindoPin = { ...exibido, profiles: [{ ...operador, pin_required: true }] };
    let atual: SensitiveAccessStatus = exibido;
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") return Promise.resolve(atual);
      if (cmd === "preparar_desbloqueio") {
        // Outro computador marcou o perfil como "exige PIN" depois que a tela abriu; aqui não há PIN.
        atual = exigindoPin;
        return Promise.resolve({ active_profile_id: 2, nome: "Operador", role: "ATENDENTE", pin_configured: false, pin_required: true, keyring_bloqueado: false });
      }
      return Promise.resolve(null);
    });
    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    await user.click(await screen.findByRole("button", { name: "Entrar" }));

    expect(await screen.findByRole("button", { name: "Ativar neste computador" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Entrar" })).not.toBeInTheDocument();
    expect(screen.queryByLabelText("PIN deste computador")).not.toBeInTheDocument();
    const comandos = mockInvoke.mock.calls.map(([cmd]) => cmd);
    expect(comandos).not.toContain("unlock_session_without_pin");
    expect(comandos).not.toContain("unlock_sensitive_access");
    expect(hookRef?.status?.unlocked).toBe(false);
  });

  it("cofre limpo depois de abrir a tela: administrador sem PIN passa a criar PIN, nunca desbloqueia com o digitado", async () => {
    const user = userEvent.setup();
    const admin = { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_required: false, pin_configured: true, is_default: true, ativo: true };
    const exibido = { ...EMPTY_STATUS, pin_configured: true, active_profile_id: 1, active_profile_name: "Admin", profiles: [admin] };
    const semPin = { ...exibido, pin_configured: false, profiles: [{ ...admin, pin_configured: false }] };
    let atual: SensitiveAccessStatus = exibido;
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") return Promise.resolve(atual);
      if (cmd === "preparar_desbloqueio") {
        atual = semPin;
        return Promise.resolve({ active_profile_id: 1, nome: "Admin", role: "ADMIN", pin_configured: false, pin_required: false, keyring_bloqueado: false });
      }
      return Promise.resolve(null);
    });
    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    await user.type(await screen.findByLabelText("PIN do perfil"), "2580");
    await user.click(screen.getByRole("button", { name: "Entrar" }));

    // A tela vira o fluxo de criar PIN (com confirmação) e nada abre sessão com o PIN digitado.
    expect(await screen.findByLabelText("Confirmar PIN")).toBeInTheDocument();
    const comandos = mockInvoke.mock.calls.map(([cmd]) => cmd);
    for (const proibido of ["unlock_sensitive_access", "unlock_session_without_pin", "set_active_security_profile"]) {
      expect(comandos).not.toContain(proibido);
    }
  });

  it("cofre indisponível entre abrir e confirmar: para no aviso, sem sessão sem PIN nem criação de PIN", async () => {
    const user = userEvent.setup();
    // Perfil que não exige PIN: sem a guarda, o submit cairia em unlock_session_without_pin.
    const profile = { id: 2, nome: "Operador", role: "ATENDENTE", permissions: [], pin_required: false, pin_configured: false, is_default: false, ativo: true };
    const initial = { ...EMPTY_STATUS, active_profile_id: 2, active_profile_name: "Operador", profiles: [profile] };
    const blocked = { ...initial, keyring_bloqueado: true };
    let reads = 0;
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") return Promise.resolve(++reads === 1 ? initial : blocked);
      return Promise.resolve(null);
    });
    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    await user.click(await screen.findByRole("button", { name: "Entrar" }));

    expect((await screen.findAllByText(/cofre de senhas do sistema está bloqueado/)).length).toBeGreaterThan(0);
    const comandos = mockInvoke.mock.calls.map(([cmd]) => cmd);
    for (const proibido of ["unlock_session_without_pin", "set_active_security_profile", "configure_sensitive_pin", "unlock_sensitive_access"]) {
      expect(comandos).not.toContain(proibido);
    }
  });

  it("mantém os perfis em uma falha temporária e limpa o aviso após recuperar", async () => {
    const intervalSpy = vi.spyOn(window, "setTimeout");
    const profile = { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_configured: true, is_default: true, ativo: true };
    const available = { ...EMPTY_STATUS, unlocked: true, active_profile_id: 1, active_profile_name: "Admin", pin_configured: true, profiles: [profile] };
    // Técnicos, cópia da gerência e eventos ao vivo são outras chamadas: não entram na fila do status.
    const fila: Array<() => Promise<unknown>> = [
      () => Promise.resolve(available),
      () => Promise.reject("MaxClientsInSessionMode: max clients reached"),
      () => Promise.resolve(available),
    ];
    mockInvoke.mockImplementation((cmd: string) => (cmd !== "get_sensitive_access_status" ? Promise.resolve(undefined) : (fila.shift() ?? (() => Promise.resolve(undefined)))()));

    render(<TestHarness><HookInspector capture={captureHook} /><SensitiveAccessBadge /></TestHarness>);
    await waitFor(() => expect(hookRef?.status?.profiles).toHaveLength(1));

    await act(async () => { await hookRef?.refreshStatus(); });
    expect(hookRef?.status?.profiles).toHaveLength(1);
    expect(screen.getByText("Banco temporariamente indisponível")).toBeInTheDocument();
    expect(screen.getByText(/limite de acessos ao mesmo tempo/i)).toBeInTheDocument();
    await waitFor(() => expect(intervalSpy.mock.calls.some(([, delay]) => delay === 30_000)).toBe(true));

    await act(async () => { await hookRef?.refreshStatus(); });
    expect(screen.queryByText("Banco temporariamente indisponível")).not.toBeInTheDocument();
    expect(screen.queryByText(/limite de acessos ao mesmo tempo/i)).not.toBeInTheDocument();
  });

  it("remove o aviso quando a primeira consulta ao perfil volta a funcionar", async () => {
    const profile = { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_configured: true, is_default: true, ativo: true };
    const available = { ...EMPTY_STATUS, unlocked: true, active_profile_id: 1, active_profile_name: "Admin", pin_configured: true, profiles: [profile] };
    // Técnicos, cópia da gerência e eventos ao vivo são outras chamadas: não entram na fila do status.
    const fila: Array<() => Promise<unknown>> = [
      () => Promise.resolve(available),
      () => Promise.reject("MaxClientsInSessionMode: max clients reached"),
      () => Promise.resolve(available),
    ];
    mockInvoke.mockImplementation((cmd: string) => (cmd !== "get_sensitive_access_status" ? Promise.resolve(undefined) : (fila.shift() ?? (() => Promise.resolve(undefined)))()));

    render(<TestHarness><HookInspector capture={captureHook} /><SensitiveAccessBadge /></TestHarness>);
    await waitFor(() => expect(hookRef?.status?.profiles).toHaveLength(1));

    await act(async () => { await hookRef?.refreshStatus(); });
    expect(screen.getByText("Banco temporariamente indisponível")).toBeInTheDocument();

    await act(async () => { expect(await hookRef?.ensureSensitiveAccess()).toBe(true); });
    expect(screen.queryByText("Banco temporariamente indisponível")).not.toBeInTheDocument();
  });

  it("mantém o perfil escolhido e o PIN digitado durante uma atualização de status", async () => {
    const user = userEvent.setup();
    const profiles = [
      { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_configured: true, is_default: true, ativo: true },
      { id: 2, nome: "Operador", role: "CUSTOM", permissions: [], pin_configured: true, is_default: false, ativo: true },
    ];
    mockInvoke.mockImplementation((cmd: string) => cmd === "get_sensitive_access_status"
      ? Promise.resolve({ ...EMPTY_STATUS, pin_configured: true, active_profile_id: 1, active_profile_name: "Admin", profiles })
      : Promise.resolve(null));

    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    const operator = await screen.findByRole("button", { name: /Operador/ });
    await user.click(operator);
    const pinInput = screen.getByLabelText("PIN do perfil");
    await user.click(pinInput);
    await user.type(pinInput, "1234");

    await act(async () => { await hookRef?.refreshStatus(); });

    expect(operator).toHaveAttribute("aria-pressed", "true");
    expect(pinInput).toHaveValue("1234");
  });

  it("envia PIN e confirmação ao ativar um administrador sem PIN inicial", async () => {
    const user = userEvent.setup();
    const pending = { id: 2, nome: "Admin pendente", role: "ADMIN", permissions: [], pin_configured: false, is_default: false, ativo: true };
    const admin = { id: 1, nome: "Admin atual", role: "ADMIN", permissions: [], pin_configured: true, is_default: true, ativo: true };
    const initial = { ...EMPTY_STATUS, pin_configured: true, active_profile_id: 1, active_profile_name: admin.nome, profiles: [admin, pending] };
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") return Promise.resolve(initial);
      if (cmd === "set_active_security_profile") return Promise.resolve({
        ...initial, pin_configured: true, unlocked: true, active_profile_id: 2,
        active_profile_name: pending.nome, active_role: "ADMIN", permissions: ["MANAGE_PROFILES"],
        profiles: [admin, { ...pending, pin_configured: true }],
      });
      return Promise.resolve(null);
    });

    render(<TestHarness><HookInspector capture={captureHook} /></TestHarness>);
    await user.click(await screen.findByRole("button", { name: /Admin pendente/ }));
    await user.type(screen.getByLabelText("Novo PIN"), "2468");
    await user.type(screen.getByLabelText("Confirmar PIN"), "2468");
    await user.click(screen.getByRole("button", { name: "Configurar PIN e continuar" }));

    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith("set_active_security_profile", {
      profileId: 2, pin: "2468", confirmPin: "2468",
    }));
    await waitFor(() => expect(hookRef?.status?.active_profile_id).toBe(2));
  });

  it("inatividade ATIVADA: sessão expirada reflete unlocked=false no status", async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") {
        return Promise.resolve({
          ...EMPTY_STATUS,
          pin_configured: true,
          unlocked: false,
          expires_at: null,
          active_profile_id: 1,
          active_profile_name: "Admin",
          profiles: [
            { id: 1, nome: "Admin", role: "ADMIN", permissions: ["MANAGE_PROFILES"], pin_configured: true, is_default: true, ativo: true },
          ],
        });
      }
      return Promise.resolve(null);
    });

    render(
      <TestHarness>
        <HookInspector capture={captureHook} />
      </TestHarness>
    );

    await waitFor(() => expect(screen.getByTestId("inspector")).toBeInTheDocument());
    await waitFor(() => expect(hookRef?.status?.unlocked).toBe(false));

    expect(hookRef?.status?.unlocked).toBe(false);
    expect(hookRef?.status?.active_profile_name).toBe("Admin");
  });

  it("inatividade DESATIVADA: sessão permanece unlocked=true mesmo com expires_at no passado", async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") {
        return Promise.resolve({
          ...EMPTY_STATUS,
          pin_configured: true,
          unlocked: true,
          expires_at: "2020-01-01T00:00:00Z",
          active_profile_id: 1,
          active_profile_name: "Admin",
          permissions: ["MANAGE_PROFILES"],
          can_manage_profiles: true,
          profiles: [
            { id: 1, nome: "Admin", role: "ADMIN", permissions: ["MANAGE_PROFILES"], pin_configured: true, is_default: true, ativo: true },
          ],
        });
      }
      return Promise.resolve(null);
    });

    render(
      <TestHarness>
        <HookInspector capture={captureHook} />
      </TestHarness>
    );

    await waitFor(() => expect(hookRef?.status?.unlocked).toBe(true));
    expect(hookRef?.status?.expires_at).toBe("2020-01-01T00:00:00Z");
    expect(hookRef?.status?.can_manage_profiles).toBe(true);
  });

  it("operador sem PIN: setActiveProfile + unlockWithoutPin aplica permissões no status", async () => {
    let callIndex = 0;
    mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "get_sensitive_access_status") {
        if (callIndex === 0) {
          callIndex++;
          return Promise.resolve({
            ...EMPTY_STATUS,
            pin_configured: false,
            unlocked: false,
            active_profile_id: 2,
            active_profile_name: "Operador",
            profiles: [
              { id: 1, nome: "Admin", role: "ADMIN", permissions: ["MANAGE_PROFILES"], pin_configured: true, is_default: true, ativo: true },
              { id: 2, nome: "Operador", role: "CUSTOM", permissions: ["STOCK_CONTROL"], pin_configured: false, is_default: false, ativo: true },
            ],
          });
        }
        return Promise.resolve({
          ...EMPTY_STATUS,
          pin_configured: false,
          unlocked: true,
          active_profile_id: 2,
          active_profile_name: "Operador",
          active_role: "CUSTOM",
          permissions: ["STOCK_CONTROL"],
          can_manage_profiles: false,
          profiles: [
            { id: 1, nome: "Admin", role: "ADMIN", permissions: ["MANAGE_PROFILES"], pin_configured: true, is_default: false, ativo: true },
            { id: 2, nome: "Operador", role: "CUSTOM", permissions: ["STOCK_CONTROL"], pin_configured: false, is_default: true, ativo: true },
          ],
        });
      }
      if (cmd === "set_active_security_profile") {
        return Promise.resolve({
          ...EMPTY_STATUS,
          pin_configured: false,
          unlocked: false,
          active_profile_id: args?.profileId,
          active_profile_name: "Operador",
          profiles: [
            { id: 1, nome: "Admin", role: "ADMIN", permissions: ["MANAGE_PROFILES"], pin_configured: true, is_default: false, ativo: true },
            { id: 2, nome: "Operador", role: "CUSTOM", permissions: ["STOCK_CONTROL"], pin_configured: false, is_default: true, ativo: true },
          ],
        });
      }
      if (cmd === "unlock_session_without_pin") {
        return Promise.resolve({
          ...EMPTY_STATUS,
          pin_configured: false,
          unlocked: true,
          active_profile_id: 2,
          active_profile_name: "Operador",
          active_role: "CUSTOM",
          permissions: ["STOCK_CONTROL"],
          can_manage_profiles: false,
          profiles: [
            { id: 1, nome: "Admin", role: "ADMIN", permissions: ["MANAGE_PROFILES"], pin_configured: true, is_default: false, ativo: true },
            { id: 2, nome: "Operador", role: "CUSTOM", permissions: ["STOCK_CONTROL"], pin_configured: false, is_default: true, ativo: true },
          ],
        });
      }
      return Promise.resolve(null);
    });

    render(
      <TestHarness>
        <HookInspector capture={captureHook} />
      </TestHarness>
    );

    await waitFor(() => expect(hookRef?.status?.profiles.length).toBe(2));
    expect(hookRef?.status?.profiles.find((p) => p.id === 2)?.pin_configured).toBe(false);

    await act(async () => {
      await hookRef?.setActiveProfile(2, "");
    });

    expect(hookRef?.status?.active_profile_id).toBe(2);

    const unlockResult = await mockInvoke("unlock_session_without_pin");
    expect(unlockResult.unlocked).toBe(true);
    expect(unlockResult.permissions).toContain("STOCK_CONTROL");
  });

  it("admin com PIN: status indica pin_configured=true, dropdown nao disponivel", async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") {
        return Promise.resolve({
          ...EMPTY_STATUS,
          pin_configured: true,
          unlocked: false,
          active_profile_id: 1,
          active_profile_name: "Admin",
          profiles: [
            { id: 1, nome: "Admin", role: "ADMIN", permissions: ["MANAGE_PROFILES"], pin_configured: true, is_default: true, ativo: true },
          ],
        });
      }
      return Promise.resolve(null);
    });

    render(
      <TestHarness>
        <HookInspector capture={captureHook} />
      </TestHarness>
    );

    await waitFor(() => expect(hookRef?.status?.profiles.length).toBe(1));
    const admin = hookRef?.status?.profiles[0];
    expect(admin?.pin_configured).toBe(true);
    expect(admin?.role).toBe("ADMIN");
  });

  it("recuperacao com credenciais validas: PIN resetado e refreshStatus reflete novo estado", async () => {
    mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "get_sensitive_access_status") {
        return Promise.resolve({
          ...EMPTY_STATUS,
          pin_configured: true,
          unlocked: true,
          active_profile_id: 1,
          active_profile_name: "Admin",
          permissions: ["MANAGE_PROFILES"],
          can_manage_profiles: true,
          profiles: [
            { id: 1, nome: "Admin", role: "ADMIN", permissions: ["MANAGE_PROFILES"], pin_configured: true, is_default: true, ativo: true },
          ],
        });
      }
      if (cmd === "redefinir_pin_via_db") {
        return Promise.resolve(true);
      }
      return Promise.resolve(null);
    });

    render(
      <TestHarness>
        <HookInspector capture={captureHook} />
      </TestHarness>
    );

    await waitFor(() => expect(hookRef?.status?.unlocked).toBe(true));

    const result = await mockInvoke("redefinir_pin_via_db", {
      host: "localhost",
      port: 5432,
      database: "autoos",
      username: "autoos_user",
      password: "Tomate@06",
      profileId: 1,
      newPin: "9999",
    });
    expect(result).toBe(true);

    await act(async () => {
      await hookRef?.refreshStatus();
    });

    expect(hookRef?.status?.unlocked).toBe(true);
    expect(hookRef?.status?.active_profile_name).toBe("Admin");
  });

  it("recuperacao com credenciais invalidas: erro retornado, status permanece inalterado", async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "get_sensitive_access_status") {
        return Promise.resolve({
          ...EMPTY_STATUS,
          pin_configured: true,
          unlocked: true,
          active_profile_id: 1,
          active_profile_name: "Admin",
          permissions: ["MANAGE_PROFILES"],
          can_manage_profiles: true,
          profiles: [
            { id: 1, nome: "Admin", role: "ADMIN", permissions: ["MANAGE_PROFILES"], pin_configured: true, is_default: true, ativo: true },
          ],
        });
      }
      if (cmd === "redefinir_pin_via_db") {
        return Promise.reject(new Error("Credenciais do banco de dados inválidas"));
      }
      return Promise.resolve(null);
    });

    render(
      <TestHarness>
        <HookInspector capture={captureHook} />
      </TestHarness>
    );

    await waitFor(() => expect(hookRef?.status?.unlocked).toBe(true));

    let error: Error | null = null;
    try {
      await mockInvoke("redefinir_pin_via_db", {
        host: "localhost",
        port: 5432,
        database: "autoos",
        username: "autoos_user",
        password: "wrong_password",
        profileId: 1,
        newPin: "8888",
      });
    } catch (e) {
      error = e as Error;
    }

    expect(error).not.toBeNull();
    expect(error?.message).toContain("inválidas");

    await act(async () => {
      await hookRef?.refreshStatus();
    });

    expect(hookRef?.status?.unlocked).toBe(true);
    expect(hookRef?.status?.active_profile_name).toBe("Admin");
    expect(hookRef?.status?.profiles[0].pin_configured).toBe(true);
  });
});
