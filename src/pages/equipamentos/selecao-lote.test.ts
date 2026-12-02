import { describe, expect, it } from "vitest";
import { cliqueEmControle, criarAtualizacaoSelecao, modoDoClique, selecionarComClique } from "./selecao-lote";
import type { Equipamento } from "@/types";

const eq = (id: number) => ({ id, status: "RECEBIDO" }) as Equipamento;
const lista = [eq(5), eq(3), eq(9), eq(1), eq(7)];
const ids = (m: Map<number, Equipamento>) => [...m.keys()].sort((a, b) => a - b);

describe("seleção da lista", () => {
  it("modo do clique", () => {
    expect(modoDoClique({ ctrlKey: false, metaKey: false, shiftKey: false })).toBe("normal");
    expect(modoDoClique({ ctrlKey: true, metaKey: false, shiftKey: false })).toBe("alternar");
    expect(modoDoClique({ ctrlKey: false, metaKey: true, shiftKey: false })).toBe("alternar");
    expect(modoDoClique({ ctrlKey: true, metaKey: false, shiftKey: true })).toBe("intervalo");
  });

  it("Ctrl alterna só a OS clicada", () => {
    const um = selecionarComClique(new Map(), lista, 2, "alternar", null);
    expect(ids(um)).toEqual([9]);
    expect(ids(selecionarComClique(um, lista, 2, "alternar", 9))).toEqual([]);
  });

  it("Shift marca o intervalo na ordem visível, nos dois sentidos, sem tirar o que já estava", () => {
    const antes = new Map([[42, eq(42)]]);
    expect(ids(selecionarComClique(antes, lista, 3, "intervalo", 3))).toEqual([1, 3, 9, 42]);
    expect(ids(selecionarComClique(new Map(), lista, 0, "intervalo", 1))).toEqual([1, 3, 5, 9]);
  });

  it("mantém a âncora do clique quando React executa o updater depois", () => {
    let ancora: number | null = 1;
    let enfileirada: ((atual: Map<number, Equipamento>) => Map<number, Equipamento>) | undefined;
    const agendar = (updater: (atual: Map<number, Equipamento>) => Map<number, Equipamento>) => {
      enfileirada = updater;
    };

    const ancoraAnterior = ancora;
    const visiveisNaHoraDoClique = [eq(1), eq(2), eq(3)];
    agendar(criarAtualizacaoSelecao(visiveisNaHoraDoClique, 2, "intervalo", ancoraAnterior));
    ancora = 3;

    const resultado = enfileirada!(new Map());
    expect(ids(resultado)).toEqual([1, 2, 3]);
  });

  it("Shift sem âncora nesta página marca só a OS", () => {
    expect(ids(selecionarComClique(new Map(), lista, 4, "intervalo", 999))).toEqual([7]);
    expect(ids(selecionarComClique(new Map(), lista, 4, "intervalo", null))).toEqual([7]);
  });

  it("links, botões e campos da linha não viram seleção; o botão que abre a linha vira", () => {
    const linha = document.createElement("tr");
    linha.innerHTML = `<td><a href="#">link</a><button id="acao">Ação</button><button id="abre" data-abre-linha>Nome</button><span id="texto">x</span></td>`;
    expect(cliqueEmControle(linha.querySelector("a"), linha)).toBe(true);
    expect(cliqueEmControle(linha.querySelector("#acao"), linha)).toBe(true);
    expect(cliqueEmControle(linha.querySelector("#abre"), linha)).toBe(false);
    expect(cliqueEmControle(linha.querySelector("#texto"), linha)).toBe(false);
  });
});
