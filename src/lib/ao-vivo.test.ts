import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn().mockResolvedValue(() => undefined) }));

import { assinarMudancas, calcularDestaques, distribuirMudancas, reaproveitarContagens, reaproveitarIguais, recarregarTodas, type MudancaAoVivo } from "./ao-vivo";

const mudanca = (tabela: string, id: number, referencia: number | null = null): MudancaAoVivo => ({ tabela, id, referencia, operacao: "U" });

describe("ao-vivo: distribuição", () => {
  const cancelar: Array<() => void> = [];
  afterEach(() => { cancelar.splice(0).forEach((c) => c()); });

  it("cada tela recebe só as tabelas que assinou; recarregar todas manda lista vazia", () => {
    const equipamentos = vi.fn();
    const clientes = vi.fn();
    cancelar.push(assinarMudancas(["equipamentos", "verificacoes"], equipamentos));
    cancelar.push(assinarMudancas(["clientes"], clientes));
    distribuirMudancas([mudanca("verificacoes", 3, 7), mudanca("produtos", 1)]);
    expect(equipamentos).toHaveBeenCalledWith([mudanca("verificacoes", 3, 7)]);
    expect(clientes).not.toHaveBeenCalled();
    recarregarTodas();
    expect(clientes).toHaveBeenCalledWith([]);
  });

  it("cancelar a assinatura para de receber; foco da janela recarrega (no máximo a cada 15 s)", () => {
    const tela = vi.fn();
    const sair = assinarMudancas(["clientes"], tela);
    window.dispatchEvent(new Event("focus"));
    window.dispatchEvent(new Event("focus"));
    expect(tela).toHaveBeenCalledTimes(1);
    sair();
    distribuirMudancas([mudanca("clientes", 1)]);
    expect(tela).toHaveBeenCalledTimes(1);
  });
});

describe("calcularDestaques", () => {
  it("marca novos e alterados; quem saiu não entra", () => {
    const antes = [{ id: 1, v: "a" }, { id: 2, v: "a" }, { id: 3, v: "a" }];
    const depois = [{ id: 4, v: "a" }, { id: 1, v: "a" }, { id: 2, v: "b" }];
    const destaques = calcularDestaques(antes, depois, (i) => i.id, (i) => i.v);
    expect([...destaques.entries()]).toEqual([[4, "novo"], [2, "alterado"]]);
  });
});

describe("reaproveitarIguais", () => {
  const chave = (i: { id: number | null }) => i.id;

  it("nada mudou: devolve a própria lista anterior (o setState não re-renderiza)", () => {
    const antes = [{ id: 1, v: "a" }, { id: 2, v: "a" }];
    const depois = [{ id: 1, v: "a" }, { id: 2, v: "a" }];
    expect(reaproveitarIguais(antes, depois, chave)).toBe(antes);
  });

  it("mantém o objeto de quem não mudou e troca só o que mudou, na ordem nova", () => {
    const antes = [{ id: 1, v: "a" }, { id: 2, v: "a" }, { id: 3, v: "a" }];
    const depois = [{ id: 4, v: "a" }, { id: 2, v: "b" }, { id: 1, v: "a" }];
    const saida = reaproveitarIguais(antes, depois, chave);
    expect(saida).not.toBe(antes);
    expect(saida[0]).toBe(depois[0]);
    expect(saida[1]).toBe(depois[1]);
    expect(saida[2]).toBe(antes[0]);
  });

  it("mudar só a ordem ou tirar um item gera lista nova; campo a mais ou a menos conta como mudança", () => {
    const antes = [{ id: 1, v: "a" }, { id: 2, v: "a" }];
    const trocada = reaproveitarIguais(antes, [{ id: 2, v: "a" }, { id: 1, v: "a" }], chave);
    expect(trocada).not.toBe(antes);
    expect(trocada[0]).toBe(antes[1]);
    expect(reaproveitarIguais(antes, [{ id: 1, v: "a" }], chave)).toEqual([antes[0]]);
    const comCampo = [{ id: 1, v: "a", x: 1 }, { id: 2, v: "a" }];
    expect(reaproveitarIguais(antes, comCampo, chave)[0]).toBe(comCampo[0]);
  });

  it("item sem chave nunca é reaproveitado", () => {
    const antes = [{ id: null, v: "a" }];
    const depois = [{ id: null, v: "a" }];
    expect(reaproveitarIguais(antes, depois, chave)[0]).toBe(depois[0]);
  });

  it("contagens iguais mantêm o objeto anterior", () => {
    const antes = { RECEBIDO: 2, PRONTO: 1 };
    expect(reaproveitarContagens(antes, { PRONTO: 1, RECEBIDO: 2 })).toBe(antes);
    const outra = { RECEBIDO: 3, PRONTO: 1 };
    expect(reaproveitarContagens(antes, outra)).toBe(outra);
    expect(reaproveitarContagens(antes, null)).toBeNull();
    expect(reaproveitarContagens(null, outra)).toBe(outra);
  });
});
