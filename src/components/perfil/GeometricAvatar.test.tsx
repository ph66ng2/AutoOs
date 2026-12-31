import { readFileSync } from "node:fs";
import path from "node:path";
import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { GEOMETRIC_SHAPES } from "@/components/perfil/GeometricAvatar";
import { ProfileAvatar } from "@/components/perfil/ProfileAvatar";
import { AVATAR_SHAPES, corDeExibicaoDoAvatar, profileAppearance } from "@/lib/profile-appearance";

describe("avatares geométricos", () => {
  it("cada forma da lista tem desenho, e vice-versa", () => {
    expect(Object.keys(GEOMETRIC_SHAPES).sort()).toEqual(AVATAR_SHAPES.map((item) => item.id).sort());
  });

  it("o backend aceita as mesmas formas", () => {
    const auth = readFileSync(path.resolve(__dirname, "../../../src-tauri/src/commands/auth.rs"), "utf8");
    for (const { id } of AVATAR_SHAPES) expect(auth).toContain(`"${id}"`);
  });

  it("perfil com forma mantém a escolha", () => {
    expect(profileAppearance({ id: 3, avatar_icone: "shape-hex", avatar_cor: "#15803D", tema: "light" }).icon).toBe("shape-hex");
  });

  it("ícone antigo recebe a mesma forma estável da migration 0046", () => {
    expect(profileAppearance({ id: 1, avatar_icone: "headphones" }).icon).toBe("shape-square");
    expect(profileAppearance({ id: 2, avatar_icone: "wrench" }).icon).toBe("shape-peak");
    expect(profileAppearance({ id: 3, avatar_icone: "printer" }).icon).toBe("shape-pill");
  });

  it("desenha a forma inline com a cor do perfil", () => {
    const { container } = render(<ProfileAvatar icon="shape-orb" color="#2563EB" size="lg" />);
    const svg = container.querySelector("svg");
    expect(svg).not.toBeNull();
    // Na tela, o matiz escolhido com saturação e luminosidade do DS (corDeExibicaoDoAvatar).
    expect(svg).toHaveStyle({ color: corDeExibicaoDoAvatar("#2563EB") });
    expect(svg?.querySelector("circle")).not.toBeNull();
  });

  it("ícone antigo recebe uma forma", () => {
    const { container } = render(<ProfileAvatar icon="printer" color="#2563EB" />);
    expect(container.querySelector("svg.lucide")).toBeNull();
    expect(container.querySelector("svg")).not.toBeNull();
  });
});
