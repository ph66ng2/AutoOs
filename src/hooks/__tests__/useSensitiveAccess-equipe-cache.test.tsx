import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, waitFor } from "@testing-library/react";
import { SensitiveAccessProvider, useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { cacheDaEquipe, chaveDaSessaoEquipe } from "@/lib/equipe-cache";
import { distribuirMudancas } from "@/lib/ao-vivo";
import type { SensitiveAccessStatus } from "@/types";

const mockInvoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock("next-themes", () => ({ useTheme: () => ({ setTheme: vi.fn() }) }));

describe("cache de Equipe e a sessão", () => {
  let atual: Partial<SensitiveAccessStatus>;
  let ctx: ReturnType<typeof useSensitiveAccess> | undefined;
  function Captura() { ctx = useSensitiveAccess(); return null; }

  beforeEach(() => {
    mockInvoke.mockReset();
    atual = { unlocked: true, active_profile_id: 1, active_empresa_id: 10, can_manage_profiles: true };
    mockInvoke.mockImplementation(async (command: string) => {
      if (command === "get_sensitive_access_status") {
        return { pin_configured: true, profiles: [], ...atual };
      }
      return null;
    });
  });

  async function montarComCache() {
    render(<SensitiveAccessProvider><Captura /></SensitiveAccessProvider>);
    await waitFor(() => expect(ctx?.status?.unlocked).toBe(true));
    const chave = chaveDaSessaoEquipe(ctx?.status ?? null);
    const cache = cacheDaEquipe(chave)!;
    cache.perfis = [];
    cache.auditoria = [];
    return { chave, cache };
  }

  it.each([
    ["troca de perfil", { active_profile_id: 2 }],
    ["troca de empresa", { active_empresa_id: 20 }],
    ["perda da permissão", { can_manage_profiles: false }],
    ["fim da sessão", { unlocked: false }],
  ] as const)("limpa os dados em caso de %s", async (_, mudanca) => {
    const { chave, cache } = await montarComCache();
    atual = { ...atual, ...mudanca };
    await act(async () => { await ctx?.refreshStatus(); });
    expect(cacheDaEquipe(chave)).toBeNull();
    expect(cache.perfis).toBeUndefined();
    expect(cache.auditoria).toBeUndefined();
  });

  it("limpa o cache antes de aguardar o bloqueio", async () => {
    const { chave } = await montarComCache();
    let concluir!: () => void;
    mockInvoke.mockImplementationOnce(() => new Promise<void>((resolve) => { concluir = resolve; }));
    atual = { ...atual, unlocked: false };
    await act(async () => {
      const bloqueio = ctx?.lockSensitiveAccess();
      expect(cacheDaEquipe(chave)).toBeNull();
      concluir();
      await bloqueio;
    });
  });

  it("invalida a lista guardada mesmo com a página fechada quando chega um aviso ao vivo", async () => {
    const { cache } = await montarComCache();
    act(() => distribuirMudancas([{ tabela: "security_profiles", id: 2, referencia: null, operacao: "U" }]));
    expect(cache.perfis).toBeUndefined();
    expect(cache.auditoria).toEqual([]);
    await waitFor(() => expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === "get_sensitive_access_status")).toHaveLength(2));
    expect(mockInvoke).not.toHaveBeenCalledWith("list_security_profiles", expect.anything());
  });
});
