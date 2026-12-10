import { renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ setTheme: vi.fn() }));
vi.mock("next-themes", () => ({ useTheme: () => ({ setTheme: mocks.setTheme }) }));

import { useTemaDoPerfil } from "@/hooks/useTemaDoPerfil";

describe("useTemaDoPerfil", () => {
  beforeEach(() => {
    mocks.setTheme = vi.fn();
  });

  it("aplica o tema do perfil ao abrir a sessão", () => {
    renderHook(() => useTemaDoPerfil("dark", 1));
    expect(mocks.setTheme).toHaveBeenCalledWith("dark");
  });

  it("não reaplica o tema salvo quando só a identidade do setTheme muda (troca de tema em andamento)", () => {
    const { rerender } = renderHook(() => useTemaDoPerfil("light", 1));
    const primeiro = mocks.setTheme;
    expect(primeiro).toHaveBeenCalledTimes(1);
    // O next-themes recria o setTheme depois de setTheme("dark"); o perfil ainda diz "light".
    mocks.setTheme = vi.fn();
    rerender();
    expect(mocks.setTheme).not.toHaveBeenCalled();
    expect(primeiro).toHaveBeenCalledTimes(1);
  });

  it("aplica de novo quando o tema salvo muda ou quando entra outro perfil", () => {
    let tema: "light" | "dark" = "light";
    let perfil = 1;
    const { rerender } = renderHook(() => useTemaDoPerfil(tema, perfil));
    tema = "dark";
    rerender();
    expect(mocks.setTheme).toHaveBeenLastCalledWith("dark");
    perfil = 2;
    rerender();
    expect(mocks.setTheme).toHaveBeenCalledTimes(3);
  });

  it("não faz nada sem perfil ativo", () => {
    renderHook(() => useTemaDoPerfil(null, undefined));
    expect(mocks.setTheme).not.toHaveBeenCalled();
  });
});
