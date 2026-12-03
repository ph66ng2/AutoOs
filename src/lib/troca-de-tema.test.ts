import { afterEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ reduzido: false }));
vi.mock("@/lib/preferencias-computador", () => ({ movimentoReduzido: () => mocks.reduzido }));

import { origemDaTroca, raioAteOCantoMaisLonge, trocarTemaComRevelacao } from "@/lib/troca-de-tema";

type Doc = Document & { startViewTransition?: unknown };

afterEach(() => {
  delete (document as Doc).startViewTransition;
  mocks.reduzido = false;
  document.documentElement.className = "";
});

describe("troca de tema com revelação circular", () => {
  it("o raio cobre a janela a partir do canto mais longe", () => {
    expect(raioAteOCantoMaisLonge({ x: 1366, y: 0 }, 1366, 768)).toBe(Math.ceil(Math.hypot(1366, 768)));
    expect(raioAteOCantoMaisLonge({ x: 683, y: 384 }, 1366, 768)).toBe(Math.ceil(Math.hypot(683, 384)));
  });

  it("nasce no clique recente; sem clique, no canto superior direito", () => {
    expect(origemDaTroca(Date.now(), 1200)).toEqual({ x: 1200, y: 0 });
    window.dispatchEvent(new MouseEvent("pointerdown", { clientX: 40, clientY: 60 }));
    expect(origemDaTroca(Date.now(), 1200)).toEqual({ x: 40, y: 60 });
    expect(origemDaTroca(Date.now() + 5000, 1200)).toEqual({ x: 1200, y: 0 });
  });

  it("sem View Transitions troca na hora e aplica a classe", () => {
    const aplicar = vi.fn();
    trocarTemaComRevelacao("dark", aplicar);
    expect(aplicar).toHaveBeenCalledTimes(1);
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });

  it("com movimento reduzido não abre transição", () => {
    const iniciar = vi.fn();
    (document as Doc).startViewTransition = iniciar;
    mocks.reduzido = true;
    const aplicar = vi.fn();
    trocarTemaComRevelacao("dark", aplicar);
    expect(iniciar).not.toHaveBeenCalled();
    expect(aplicar).toHaveBeenCalledTimes(1);
  });

  it("com View Transitions aplica dentro da transição e anima o círculo em 300 ms", async () => {
    const animar = vi.fn();
    document.documentElement.animate = animar as unknown as typeof document.documentElement.animate;
    (document as Doc).startViewTransition = (atualizar: () => void) => {
      atualizar();
      return { ready: Promise.resolve() };
    };
    const aplicar = vi.fn();
    trocarTemaComRevelacao("dark", aplicar);
    expect(aplicar).toHaveBeenCalledTimes(1);
    await Promise.resolve();
    await Promise.resolve();
    expect(animar).toHaveBeenCalledTimes(1);
    const [quadros, opcoes] = animar.mock.calls[0];
    expect(quadros.clipPath[0]).toMatch(/^circle\(0px at /);
    expect(opcoes).toMatchObject({ duration: 300, pseudoElement: "::view-transition-new(root)" });
  });

  it("não anima quando o tema já é o pedido", () => {
    const iniciar = vi.fn();
    (document as Doc).startViewTransition = iniciar;
    document.documentElement.classList.add("dark");
    trocarTemaComRevelacao("dark", vi.fn());
    expect(iniciar).not.toHaveBeenCalled();
  });
});
