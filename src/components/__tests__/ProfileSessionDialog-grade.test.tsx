import { describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import { ProfileSessionDialog, trazerCartaoParaAVista } from "../ProfileSessionDialog";
import type { SecurityProfile } from "@/types";

const perfil = (id: number, nome: string, extra: Partial<SecurityProfile> = {}): SecurityProfile => ({
  id, nome, role: "CUSTOM", permissions: [], pin_configured: true, pin_required: true, is_default: false, ativo: true, ...extra,
});

const base = (profiles: SecurityProfile[], selecionado: SecurityProfile): React.ComponentProps<typeof ProfileSessionDialog> => ({
  open: true, telaInteira: false, mode: "selector", title: "Trocar de perfil", description: "Escolha um perfil",
  profiles, activeProfileId: selecionado.id, unlocked: true,
  selectedProfileId: String(selecionado.id), selectedProfile: selecionado,
  pin: "", confirmPin: "", busy: false, error: null,
  onClose: vi.fn(), onSelectProfile: vi.fn(), onPinChange: vi.fn(), onConfirmPinChange: vi.fn(), onSubmit: vi.fn(),
});

/** Medidas falsas: jsdom não faz layout. */
function medir(el: HTMLElement, medidas: Record<string, number>) {
  for (const [chave, valor] of Object.entries(medidas)) Object.defineProperty(el, chave, { configurable: true, value: valor });
}

describe("grade de perfis", () => {
  it("nome e rótulo levam o texto inteiro no title e o nome quebra depois de _", () => {
    const orc = perfil(2, "Orçamentista (PREPARE_QUOTES)");
    render(<ProfileSessionDialog {...base([orc], orc)} />);
    const nome = screen.getByTitle("Orçamentista (PREPARE_QUOTES)");
    expect(nome).toHaveTextContent("Orçamentista (PREPARE_QUOTES)");
    expect(nome.querySelectorAll("wbr")).toHaveLength(1);
    expect(nome).toHaveClass("line-clamp-2");
    expect(screen.getByTitle("Personalizado")).toBeInTheDocument();
  });

  it("ao abrir, rola só a lista até o perfil atual, sem tirar o foco do PIN", async () => {
    const perfis = Array.from({ length: 9 }, (_, i) => perfil(i + 1, `Perfil ${i + 1}`));
    const atual = perfis[8];
    const original = HTMLElement.prototype.scrollIntoView;
    const scrollIntoView = vi.fn();
    HTMLElement.prototype.scrollIntoView = scrollIntoView;
    // Mede antes do quadro em que a rolagem acontece.
    // Mede no quadro em que a rolagem acontece (a lista já montada).
    const raf = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      setTimeout(() => {
        const cartao = document.querySelector<HTMLElement>('[aria-pressed="true"]');
        if (cartao) {
          medir(cartao.parentElement!, { clientHeight: 240 });
          medir(cartao, { offsetTop: 400, offsetHeight: 120 });
        }
        cb(0);
      }, 0);
      return 1;
    });
    try {
      render(<ProfileSessionDialog {...base(perfis, atual)} />);
      const cartao = screen.getByRole("button", { name: /Perfil 9/, pressed: true });
      const lista = cartao.parentElement!;
      expect(lista).toHaveClass("relative");
      const foco = document.activeElement;
      await waitFor(() => expect(lista.scrollTop).toBe(400 + 120 + 4 - 240));
      expect(document.activeElement).toBe(foco);
      expect(scrollIntoView).not.toHaveBeenCalled();
    } finally {
      raf.mockRestore();
      HTMLElement.prototype.scrollIntoView = original;
    }
  });
});

describe("trazerCartaoParaAVista", () => {
  const montar = (scrollTop: number, offsetTop: number) => {
    const lista = document.createElement("div");
    const cartao = document.createElement("button");
    lista.appendChild(cartao);
    medir(lista, { clientHeight: 200 });
    lista.scrollTop = scrollTop;
    medir(cartao, { offsetTop, offsetHeight: 100 });
    return { lista, cartao };
  };

  it("não mexe quando o cartão já está inteiro", () => {
    const { lista, cartao } = montar(50, 60);
    trazerCartaoParaAVista(lista, cartao);
    expect(lista.scrollTop).toBe(50);
  });

  it("desce até a base do cartão aparecer, com folga", () => {
    const { lista, cartao } = montar(0, 150);
    trazerCartaoParaAVista(lista, cartao);
    expect(lista.scrollTop).toBe(150 + 100 + 4 - 200);
  });

  it("sobe até o topo do cartão aparecer", () => {
    const { lista, cartao } = montar(300, 120);
    trazerCartaoParaAVista(lista, cartao);
    expect(lista.scrollTop).toBe(116);
  });
});
