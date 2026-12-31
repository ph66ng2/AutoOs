import { beforeEach, describe, expect, it, vi } from "vitest";
import { toast } from "sonner";
import { act, render, waitFor } from "@testing-library/react";
import { SensitiveAccessProvider, useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { gravarCacheFinancas, lerCacheFinancas } from "@/lib/financas-cache";
import type { CargaFinancas, SensitiveAccessStatus } from "@/types";

const mockInvoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock("sonner", () => ({ toast: { success: vi.fn() } }));
vi.mock("next-themes", () => ({ useTheme: () => ({ setTheme: vi.fn() }) }));

const CARGA: CargaFinancas = { fixos: [], variaveis: [], meses: [] };
const chave = (perfil: number) => `${perfil}|1|VIEW_EXPENSES`;

describe("cache de Finanças e a sessão", () => {
  let atual: Partial<SensitiveAccessStatus>;
  let ctx: ReturnType<typeof useSensitiveAccess> | undefined;
  function Captura() { ctx = useSensitiveAccess(); return null; }

  beforeEach(() => {
    mockInvoke.mockReset();
    atual = { unlocked: true, active_profile_id: 1, active_empresa_id: 1, permissions: ["VIEW_EXPENSES"] };
    mockInvoke.mockImplementation((command: string) => {
      if (command === "get_sensitive_access_status") {
        return Promise.resolve({ pin_configured: true, can_manage_profiles: false, profiles: [], ...atual });
      }
      return Promise.resolve(null);
    });
  });

  async function montarComCache() {
    render(<SensitiveAccessProvider><Captura /></SensitiveAccessProvider>);
    await waitFor(() => expect(ctx?.status?.active_profile_id).toBe(1));
    gravarCacheFinancas(chave(1), 11, 2026, CARGA);
    expect(lerCacheFinancas(chave(1), 11, 2026)).toBe(CARGA);
  }

  it("troca de perfil apaga o cache", async () => {
    await montarComCache();
    atual = { ...atual, active_profile_id: 2 };
    await act(async () => { await ctx?.refreshStatus(); });
    expect(lerCacheFinancas(chave(1), 11, 2026)).toBeNull();
  });

  it("troca de empresa apaga o cache", async () => {
    await montarComCache();
    atual = { ...atual, active_empresa_id: 2 };
    await act(async () => { await ctx?.refreshStatus(); });
    expect(lerCacheFinancas(chave(1), 11, 2026)).toBeNull();
  });

  it("bloquear manualmente apaga o cache e confirma o bloqueio", async () => {
    await montarComCache();
    atual = { ...atual, unlocked: false };
    await act(async () => { await ctx?.lockSensitiveAccess(); });
    expect(mockInvoke).toHaveBeenCalledWith("lock_sensitive_access");
    expect(toast.success).toHaveBeenCalledWith("Sessão bloqueada manualmente");
    expect(lerCacheFinancas(chave(1), 11, 2026)).toBeNull();
  });

  it("perder a permissão de gastos apaga o cache", async () => {
    await montarComCache();
    atual = { ...atual, permissions: [] };
    await act(async () => { await ctx?.refreshStatus(); });
    expect(lerCacheFinancas(chave(1), 11, 2026)).toBeNull();
  });
});
