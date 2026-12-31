import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { ProfileSessionDialog } from "../ProfileSessionDialog";
import type { SecurityProfile } from "@/types";

const marina: SecurityProfile = {
  id: 2, nome: "Marina Souza", role: "ATENDENTE", permissions: [],
  pin_configured: true, pin_required: true, is_default: false, ativo: true,
};

const base: React.ComponentProps<typeof ProfileSessionDialog> = {
  open: true, telaInteira: true, mode: "startup", title: "Quem está usando?", description: "Escolha seu perfil",
  profiles: [marina], activeProfileId: 2, unlocked: false,
  selectedProfileId: "2", selectedProfile: marina,
  pin: "", confirmPin: "", busy: false, error: null,
  onClose: vi.fn(), onSelectProfile: vi.fn(), onPinChange: vi.fn(), onConfirmPinChange: vi.fn(), onSubmit: vi.fn(),
  onForgotPassword: vi.fn(), onFirstAccess: vi.fn(),
};

describe("ProfileSessionDialog: tela de login inteira × janela", () => {
  beforeEach(() => vi.clearAllMocks());

  it.each(["startup", "selector", "sensitive"] as const)("login (%s) é tela inteira, sem X, Fechar ou Cancelar", (mode) => {
    render(<ProfileSessionDialog {...base} mode={mode} />);
    const tela = screen.getByRole("dialog", { name: "Quem está usando?" });
    expect(tela).toHaveAttribute("data-login-tela-inteira");
    expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Fechar" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Cancelar" })).toBeNull();
    // Recuperações continuam na tela de login, mesmo quando o pedido veio do seletor.
    expect(screen.getByRole("button", { name: "Esqueci minha senha" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Esqueci meu PIN/ })).toBeInTheDocument();
  });

  it("Esc e clique fora não dispensam a tela de login", () => {
    const onClose = vi.fn();
    render(<ProfileSessionDialog {...base} onClose={onClose} />);
    fireEvent.keyDown(screen.getByLabelText("PIN do perfil"), { key: "Escape" });
    fireEvent.pointerDown(document.body);
    fireEvent.focusIn(document.body);
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole("dialog", { name: "Quem está usando?" })).toBeInTheDocument();
  });

  it("Esc durante o voo do avatar do primeiro acesso volta para os perfis", () => {
    const onClose = vi.fn();
    render(<ProfileSessionDialog {...base} onClose={onClose} ignoreOutsideInteraction />);
    fireEvent.keyDown(screen.getByLabelText("PIN do perfil"), { key: "Escape" });
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("entrar continua funcionando na tela de login", () => {
    const onSubmit = vi.fn();
    render(<ProfileSessionDialog {...base} pin="2580" onSubmit={onSubmit} />);
    fireEvent.click(screen.getByRole("button", { name: "Entrar" }));
    expect(onSubmit).toHaveBeenCalledOnce();
  });

  it("troca voluntária de perfil (sessão aberta) continua janela que fecha com Esc e Fechar", () => {
    const onClose = vi.fn();
    render(<ProfileSessionDialog {...base} telaInteira={false} mode="selector" unlocked title="Perfis da sessão" onClose={onClose} />);
    const janela = screen.getByRole("dialog", { name: "Perfis da sessão" });
    expect(janela).not.toHaveAttribute("data-login-tela-inteira");
    fireEvent.click(screen.getByRole("button", { name: "Fechar" }));
    fireEvent.keyDown(janela, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
    expect(screen.getByRole("button", { name: "Close" })).toBeInTheDocument();
  });

  it("confirmação sensível com a sessão aberta continua janela com Fechar", () => {
    const onClose = vi.fn();
    render(<ProfileSessionDialog {...base} telaInteira={false} mode="sensitive" unlocked title="Novo orçamento" onClose={onClose} />);
    fireEvent.click(screen.getByRole("button", { name: "Fechar" }));
    expect(onClose).toHaveBeenCalledOnce();
  });
});
