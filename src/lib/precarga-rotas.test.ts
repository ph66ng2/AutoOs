import { describe, expect, it, vi } from "vitest";
import { lazyComPrecarga, precarregarQuandoOcioso, precarregarRota, registrarPrecargas } from "./precarga-rotas";

const Tela = () => null;

describe("precarga das telas", () => {
  it("precarregar e o lazy usam a mesma busca; falha é esquecida e tenta de novo", async () => {
    const importar = vi.fn()
      .mockRejectedValueOnce(new Error("rede"))
      .mockResolvedValue({ default: Tela });
    const tela = lazyComPrecarga(importar);
    await expect(tela.precarregar()).resolves.toBeUndefined();
    await tela.precarregar();
    await tela.precarregar();
    expect(importar).toHaveBeenCalledTimes(2);
  });

  it("caminho do menu adianta a tela dele; caminho desconhecido não faz nada", async () => {
    const importar = vi.fn().mockResolvedValue({ default: Tela });
    registrarPrecargas({ "/teste-precarga": lazyComPrecarga(importar) });
    await precarregarRota("/nao-existe");
    expect(importar).not.toHaveBeenCalled();
    await precarregarRota("/teste-precarga");
    expect(importar).toHaveBeenCalledTimes(1);
  });

  it("no ocioso, uma tela por vez e em ordem; cancelar para o que falta", async () => {
    const ordem: string[] = [];
    const telas = ["/a-precarga", "/b-precarga", "/c-precarga"];
    registrarPrecargas(Object.fromEntries(telas.map((caminho) => [
      caminho,
      lazyComPrecarga(async () => { ordem.push(caminho); return { default: Tela }; }),
    ])));
    const fila: Array<() => void> = [];
    const agendar = (tarefa: () => void) => { fila.push(tarefa); return () => { fila.splice(fila.indexOf(tarefa), 1); }; };
    const cancelar = precarregarQuandoOcioso(telas, agendar);
    expect(ordem).toEqual([]);
    fila.shift()!();
    await vi.waitFor(() => expect(fila).toHaveLength(1));
    expect(ordem).toEqual(["/a-precarga"]);
    fila.shift()!();
    await vi.waitFor(() => expect(fila).toHaveLength(1));
    cancelar();
    expect(fila).toHaveLength(0);
    expect(ordem).toEqual(["/a-precarga", "/b-precarga"]);
  });
});
