import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { MenuSkeleton } from "@/components/Layout";

describe("MenuSkeleton", () => {
  it("anuncia uma vez que o menu está carregando e ocupa as linhas do menu", () => {
    const { container } = render(<MenuSkeleton collapsed={false} />);
    expect(screen.getByRole("status", { name: "Carregando menu" })).toBeInTheDocument();
    const linhas = container.querySelectorAll("div.h-\\[42px\\]");
    expect(linhas.length).toBeGreaterThanOrEqual(8);
    linhas.forEach((linha) => expect(linha).toHaveAttribute("aria-hidden", "true"));
  });

  it("recolhido mostra só os ícones, sem barras de texto nem títulos", () => {
    const { container } = render(<MenuSkeleton collapsed />);
    const linhas = container.querySelectorAll("div.h-\\[42px\\]");
    linhas.forEach((linha) => expect(linha.querySelectorAll("[data-skeleton]")).toHaveLength(1));
    expect(container.querySelector(".mx-3.h-3")).toBeNull();
  });
});
