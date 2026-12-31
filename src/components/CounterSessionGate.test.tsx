import { useEffect, useState } from "react";
import { describe, expect, it, vi, beforeEach } from "vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { CounterSessionGate } from "@/components/CounterSessionGate";
import { CounterLayout } from "@/components/CounterLayout";

const access = vi.hoisted(() => {
  const listeners = new Set<() => void>();
  const state = {
    loading: false,
    unlocked: true,
  };
  return {
    state,
    openProfileSelector: vi.fn(async () => true),
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    notify() {
      listeners.forEach((listener) => listener());
    },
    lock() {
      state.unlocked = false;
      this.notify();
    },
    unlock() {
      state.unlocked = true;
      this.notify();
    },
    reset() {
      state.loading = false;
      state.unlocked = true;
      listeners.clear();
      this.openProfileSelector.mockReset();
      this.openProfileSelector.mockResolvedValue(true);
    },
  };
});

vi.mock("@/hooks/useSensitiveAccess", () => ({
  useSensitiveAccess: () => {
    const [, setRevision] = useState(0);
    useEffect(() => access.subscribe(() => setRevision((n) => n + 1)), []);
    return {
      loading: access.state.loading,
      status: {
        active_profile_id: 1,
        active_profile_name: "Atendente",
        unlocked: access.state.unlocked,
        pin_configured: true,
      },
      openProfileSelector: access.openProfileSelector,
      lockSensitiveAccess: async () => access.lock(),
    };
  },
}));

function renderBalcao(onChangeMode = vi.fn()) {
  return render(
    <MemoryRouter initialEntries={["/balcao"]}>
      <Routes>
        <Route
          element={(
            <CounterSessionGate>
              <CounterLayout onChangeMode={onChangeMode} />
            </CounterSessionGate>
          )}
        >
          <Route path="/balcao" element={<div>Atendimento do balcão</div>} />
        </Route>
      </Routes>
    </MemoryRouter>,
  );
}

describe("cadeado do Modo Balcão", () => {
  beforeEach(() => {
    access.reset();
  });

  it("abre o seletor de PIN ao clicar no cadeado e não deixa o balcão visível", async () => {
    const user = userEvent.setup();
    renderBalcao();

    expect(screen.getByText("Atendimento do balcão")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Bloquear acesso" }));

    expect(await screen.findByText("Aguardando autenticação da sessão…")).toBeInTheDocument();
    expect(screen.queryByText("Atendimento do balcão")).not.toBeInTheDocument();
    await waitFor(() => expect(access.openProfileSelector).toHaveBeenCalled());
  });

  it("volta ao balcão depois de desbloquear a sessão", async () => {
    const user = userEvent.setup();
    renderBalcao();

    await user.click(screen.getByRole("button", { name: "Bloquear acesso" }));
    expect(await screen.findByText("Aguardando autenticação da sessão…")).toBeInTheDocument();

    await act(async () => {
      access.unlock();
    });

    expect(await screen.findByText("Atendimento do balcão")).toBeInTheDocument();
    expect(screen.queryByText("Aguardando autenticação da sessão…")).not.toBeInTheDocument();
  });

  it("depois de fechar o diálogo, Desbloquear reabre o PIN e o PIN certo volta ao balcão", async () => {
    const user = userEvent.setup();
    access.openProfileSelector.mockResolvedValue(false);
    renderBalcao();

    await user.click(screen.getByRole("button", { name: "Bloquear acesso" }));
    expect(await screen.findByText("Aguardando autenticação da sessão…")).toBeInTheDocument();
    await waitFor(() => expect(access.openProfileSelector).toHaveBeenCalledTimes(1));
    expect(screen.queryByText("Atendimento do balcão")).not.toBeInTheDocument();

    access.openProfileSelector.mockClear();
    await user.click(screen.getByRole("button", { name: "Desbloquear" }));
    await waitFor(() => expect(access.openProfileSelector).toHaveBeenCalledTimes(1));
    expect(screen.queryByText("Atendimento do balcão")).not.toBeInTheDocument();

    await act(async () => {
      access.unlock();
    });

    expect(await screen.findByText("Atendimento do balcão")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Desbloquear" })).not.toBeInTheDocument();
  });
});

describe("Modo completo a partir do Balcão", () => {
  beforeEach(() => {
    access.reset();
    localStorage.clear();
  });

  it("pergunta no diálogo do app (não no do navegador) e só troca ao confirmar", async () => {
    const user = userEvent.setup();
    const confirmNativo = vi.spyOn(window, "confirm");
    const onChangeMode = vi.fn();
    renderBalcao(onChangeMode);

    await user.click(screen.getByRole("button", { name: "Modo completo" }));
    expect(await screen.findByRole("alertdialog", { name: "Abrir o AutoOS completo?" })).toBeInTheDocument();
    expect(confirmNativo).not.toHaveBeenCalled();
    expect(onChangeMode).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Abrir modo completo" }));
    expect(onChangeMode).toHaveBeenCalledWith("standard");
    confirmNativo.mockRestore();
  });

  it("Continuar no Balcão mantém o modo balcão", async () => {
    const user = userEvent.setup();
    const onChangeMode = vi.fn();
    renderBalcao(onChangeMode);

    await user.click(screen.getByRole("button", { name: "Modo completo" }));
    await user.click(await screen.findByRole("button", { name: "Continuar no Balcão" }));
    expect(onChangeMode).toHaveBeenCalledWith("counter");
    expect(screen.getByText("Atendimento do balcão")).toBeInTheDocument();
  });
});
