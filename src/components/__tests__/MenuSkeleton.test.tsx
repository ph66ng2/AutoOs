import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { ALTURA_ITEM_MENU, MenuSkeleton, TITULO_GRUPO_MENU } from "@/components/Layout";

const classes = (texto: string) => texto.split(/\s+/).filter(Boolean);

describe("MenuSkeleton", () => {
  it("anuncia uma vez que o menu está carregando e ocupa as linhas do menu", () => {
    const { container } = render(<MenuSkeleton collapsed={false} />);
    expect(screen.getByRole("status", { name: "Carregando menu" })).toBeInTheDocument();
    const linhas = container.querySelectorAll("div.h-\\[42px\\]");
    expect(linhas.length).toBeGreaterThanOrEqual(8);
    linhas.forEach((linha) => expect(linha).toHaveAttribute("aria-hidden", "true"));
  });

  it("título e item usam as mesmas classes de tamanho do menu de verdade, nas duas alturas de janela", () => {
    const { container } = render(<MenuSkeleton collapsed={false} />);
    const titulos = container.querySelectorAll("[data-titulo-esqueleto]");
    expect(titulos.length).toBeGreaterThanOrEqual(3);
    titulos.forEach((titulo) => expect(titulo).toHaveClass(...classes(TITULO_GRUPO_MENU)));
    // Mesmo espaço do título de antes (mt-5 + mb-1.5; mt-3 + mb-1 em tela baixa), só com degraus da régua.
    expect(classes(TITULO_GRUPO_MENU)).toEqual(expect.arrayContaining([
      "text-[13px]", "mt-4", "pt-1", "mb-1", "pb-0.5",
      "[@media(max-height:899px)]:mt-2", "[@media(max-height:899px)]:pb-0",
    ]));
    container.querySelectorAll("div.h-\\[42px\\]").forEach((linha) => expect(linha).toHaveClass(...classes(ALTURA_ITEM_MENU)));
  });

  it("os blocos usam a cor do texto da barra lateral, não a do fundo dela", () => {
    const { container } = render(<MenuSkeleton collapsed={false} />);
    const blocos = container.querySelectorAll("[data-skeleton]");
    expect(blocos.length).toBeGreaterThan(0);
    blocos.forEach((bloco) => {
      expect(bloco).toHaveClass("bg-sidebar-foreground/15");
      expect(bloco).not.toHaveClass("bg-muted");
    });
  });

  it("recolhido mostra só os ícones, sem barras de texto nem títulos", () => {
    const { container } = render(<MenuSkeleton collapsed />);
    const linhas = container.querySelectorAll("div.h-\\[42px\\]");
    linhas.forEach((linha) => expect(linha.querySelectorAll("[data-skeleton]")).toHaveLength(1));
    expect(container.querySelector("[data-titulo-esqueleto]")).toBeNull();
  });
});
