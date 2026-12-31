import { describe, expect, it } from "vitest";
import { paginateItems, totalPages, visiblePaginationItems } from "./pagination";

describe("visiblePaginationItems", () => {
  it("mostra todas as páginas quando são até 7", () => {
    expect(visiblePaginationItems(7, 4)).toEqual([1, 2, 3, 4, 5, 6, 7]);
  });

  it("põe reticências no salto de 5 para 13", () => {
    expect(visiblePaginationItems(13, 2)).toEqual([1, 2, 3, 4, 5, "ellipsis-end", 13]);
  });

  it("põe reticências dos dois lados no meio da lista", () => {
    expect(visiblePaginationItems(13, 7)).toEqual([1, "ellipsis-start", 6, 7, 8, "ellipsis-end", 13]);
  });

  it("põe reticências só no início perto do fim", () => {
    expect(visiblePaginationItems(13, 12)).toEqual([1, "ellipsis-start", 9, 10, 11, 12, 13]);
  });

  it("toda reticência esconde ao menos duas páginas", () => {
    for (let total = 8; total <= 30; total += 1) {
      for (let atual = 1; atual <= total; atual += 1) {
        const itens = visiblePaginationItems(total, atual);
        itens.forEach((item, indice) => {
          if (typeof item === "number") return;
          const antes = itens[indice - 1] as number;
          const depois = itens[indice + 1] as number;
          expect(depois - antes).toBeGreaterThan(2);
        });
      }
    }
  });

  it("limita a página atual ao intervalo válido", () => {
    expect(visiblePaginationItems(13, 99)).toEqual([1, "ellipsis-start", 9, 10, 11, 12, 13]);
    expect(visiblePaginationItems(0, 1)).toEqual([1]);
  });
});

describe("paginateItems", () => {
  it("corta a página pedida e respeita o total", () => {
    const itens = Array.from({ length: 25 }, (_, i) => i + 1);
    expect(totalPages(25)).toBe(3);
    expect(paginateItems(itens, 3)).toEqual([21, 22, 23, 24, 25]);
    expect(paginateItems(itens, 9)).toEqual([21, 22, 23, 24, 25]);
  });
});
