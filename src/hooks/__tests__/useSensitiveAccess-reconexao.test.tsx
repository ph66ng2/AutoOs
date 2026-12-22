import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, act, fireEvent } from "@testing-library/react";
import { SensitiveAccessProvider } from "@/hooks/useSensitiveAccess";
import type { SensitiveAccessStatus } from "@/types";

/**
 * Tela de perfis aberta com o banco caindo e voltando (incidente de 17/12/2026): a consulta
 * periódica do status não pode deixar o erro preso embaixo da tela depois que o banco volta.
 */

const mockInvoke = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: Record<string, unknown>) => {
    const resposta = await mockInvoke(cmd, args);
    if (cmd !== "preparar_desbloqueio" || resposta != null) return resposta;
    return {
      active_profile_id: 1, nome: "Admin", role: "ADMIN",
      pin_configured: true, pin_required: true, keyring_bloqueado: false, pin_no_banco: false,
    };
  },
}));

const BLOQUEADO: SensitiveAccessStatus = {
  pin_configured: true,
  unlocked: false,
  expires_at: null,
  active_profile_id: 1,
  active_profile_name: "Admin",
  active_role: null,
  permissions: [],
  can_manage_profiles: false,
  profiles: [
    { id: 1, nome: "Admin", role: "ADMIN", permissions: [], pin_configured: true, is_default: true, ativo: true },
  ],
} as SensitiveAccessStatus;

/** Como o backend responde quando a consulta cai por rede (`mapear_erro_sql`). */
const ERRO_DE_REDE = "AUTOOS:DB:REDE#K7Q2M9XA\nNão foi possível concluir esta ação. O detalhe técnico foi registrado no log do aplicativo.";
const ERRO_DE_POOL = "AUTOOS:DB:POOL_TIMEOUT#P3R8T2WZ\nNão foi possível concluir esta ação. O detalhe técnico foi registrado no log do aplicativo.";

let bancoNoAr = true;

function responder(extra?: (cmd: string) => unknown) {
  mockInvoke.mockImplementation((cmd: string) => {
    const especial = extra?.(cmd);
    if (especial !== undefined) return especial;
    if (cmd === "get_sensitive_access_status") {
      return bancoNoAr ? Promise.resolve(BLOQUEADO) : Promise.reject(ERRO_DE_REDE);
    }
    return Promise.resolve(null);
  });
}

async function avancar(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

async function abrirTelaDePerfis() {
  render(<SensitiveAccessProvider><div /></SensitiveAccessProvider>);
  await avancar(0);
  expect(await screen.findByRole("button", { name: /Admin/ })).toBeInTheDocument();
}

describe("tela de perfis com o banco caindo e voltando", () => {
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    mockInvoke.mockReset();
    bancoNoAr = true;
    localStorage.removeItem("autoos_last_profile_id");
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("falha da consulta periódica mostra 'Reconectando' e não erro; some quando o banco volta", async () => {
    responder();
    await abrirTelaDePerfis();

    bancoNoAr = false;
    await avancar(60_000);
    expect(screen.getByRole("status")).toHaveTextContent("Reconectando ao banco");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    bancoNoAr = true;
    await avancar(3_000);
    expect(screen.queryByText(/Reconectando ao banco/)).not.toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("se a nova tentativa também falha, mostra o erro sem código cru e tira quando o banco volta", async () => {
    responder();
    await abrirTelaDePerfis();

    bancoNoAr = false;
    await avancar(60_000);
    await avancar(3_000);
    const alerta = screen.getByRole("alert");
    expect(alerta).toHaveTextContent("Não foi possível falar com o banco agora");
    expect(alerta).not.toHaveTextContent("AUTOOS:");

    bancoNoAr = true;
    // Depois de uma falha a consulta periódica volta em 30 s (backoff de `nextPollDelay`).
    await avancar(30_000);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("desbloqueio que falha por conexão explica que o PIN não foi recusado e o aviso sai quando o banco responde", async () => {
    responder((cmd) => (cmd === "unlock_sensitive_access" ? Promise.reject(ERRO_DE_POOL) : undefined));
    await abrirTelaDePerfis();

    fireEvent.change(screen.getByLabelText("PIN do perfil"), { target: { value: "2580" } });
    fireEvent.submit(screen.getByLabelText("PIN do perfil").closest("form")!);
    await avancar(0);
    const alerta = await screen.findByRole("alert");
    expect(alerta).toHaveTextContent("Seu PIN não foi recusado");
    expect(alerta).not.toHaveTextContent("AUTOOS:");

    // Sem esperar os 60 s da consulta periódica: o status é conferido em 3 s.
    await avancar(3_000);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});
