import { describe, expect, it } from "vitest";
import { AVATAR_COLORS, contrasteComBranco, corDeExibicaoDoAvatar } from "./profile-appearance";

function hsl(hex: string) {
  const r = parseInt(hex.slice(1, 3), 16) / 255;
  const g = parseInt(hex.slice(3, 5), 16) / 255;
  const b = parseInt(hex.slice(5, 7), 16) / 255;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  const s = max === min ? 0 : (max - min) / (l > 0.5 ? 2 - max - min : max + min);
  return { s: s * 100, l: l * 100 };
}

describe("corDeExibicaoDoAvatar", () => {
  it.each(AVATAR_COLORS.map((cor) => [cor.label, cor.hex]))("%s fica apagada e legível com branco", (_rotulo, hex) => {
    const exibida = corDeExibicaoDoAvatar(hex);
    const { s, l } = hsl(exibida);
    expect(s).toBeLessThanOrEqual(41);
    expect(l).toBeLessThanOrEqual(46.5);
    expect(contrasteComBranco(exibida)).toBeGreaterThanOrEqual(4.5);
  });

  it("mantém o matiz escolhido", () => {
    // Violeta continua com azul acima do verde e vermelho acima do verde.
    const violeta = corDeExibicaoDoAvatar("#7C3AED");
    const [r, g, b] = [1, 3, 5].map((i) => parseInt(violeta.slice(i, i + 2), 16));
    expect(b).toBeGreaterThan(r);
    expect(r).toBeGreaterThan(g);
  });

  it("devolve a entrada quando não é #RRGGBB", () => {
    expect(corDeExibicaoDoAvatar("azul")).toBe("azul");
  });
});
