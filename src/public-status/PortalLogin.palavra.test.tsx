import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import PortalLogin from "./PortalLogin";

describe("palavra destacada do login", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  function prepararMovimentoReduzido() {
    vi.stubGlobal("matchMedia", vi.fn(() => ({ matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() })));
    const estado = { largura: 120 };
    vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(() => estado.largura);
    return estado;
  }

  it("atualiza a largura medida com movimento reduzido quando o texto muda de tamanho", () => {
    const estado = prepararMovimentoReduzido();
    let observerCallback: ResizeObserverCallback | undefined;
    const observe = vi.fn();
    class ResizeObserverMock {
      constructor(callback: ResizeObserverCallback) { observerCallback = callback; }
      observe = observe;
      unobserve = vi.fn();
      disconnect = vi.fn();
    }
    vi.stubGlobal("ResizeObserver", ResizeObserverMock);

    render(<PortalLogin aviso={null} onEntrou={vi.fn()} />);
    const word = screen.getByText("impressoras");
    const highlight = word.parentElement;
    expect(highlight).toHaveClass("portal-girando");
    expect(highlight).toHaveStyle({ width: "120px" });
    expect(observe).toHaveBeenCalledWith(word);

    estado.largura = 180;
    act(() => observerCallback?.([], {} as ResizeObserver));
    expect(highlight).toHaveStyle({ width: "180px" });
  });

  it("recalcula a largura com movimento reduzido ao redimensionar ou girar a tela", () => {
    const estado = prepararMovimentoReduzido();
    // Sem ResizeObserver, a remedição depende dos eventos de resize e orientationchange.
    vi.stubGlobal("ResizeObserver", undefined);

    render(<PortalLogin aviso={null} onEntrou={vi.fn()} />);
    const highlight = screen.getByText("impressoras").parentElement;
    expect(highlight).toHaveStyle({ width: "120px" });

    // Página aberta estreita e depois ampliada.
    estado.largura = 180;
    act(() => { window.dispatchEvent(new Event("resize")); });
    expect(highlight).toHaveStyle({ width: "180px" });

    // Celular girado de volta para retrato.
    estado.largura = 140;
    act(() => { window.dispatchEvent(new Event("orientationchange")); });
    expect(highlight).toHaveStyle({ width: "140px" });
  });
});
