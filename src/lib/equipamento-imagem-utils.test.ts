import { describe, expect, it } from "vitest";
import {
  fonteDaImagem,
  imagemPersistidaParaDraft,
  imagensPersistidasIguais,
  type EquipamentoImagemDraft,
} from "@/lib/equipamento-imagem-utils";
import type { EquipamentoImagem } from "@/types";

function foto(overrides: Partial<EquipamentoImagemDraft> = {}): EquipamentoImagemDraft {
  return {
    local_id: "draft-1",
    id: 10,
    categoria: "ENTRADA",
    filename: "frente.jpg",
    mime_type: "image/jpeg",
    tamanho_bytes: 123,
    largura: 800,
    altura: 600,
    ordem: 0,
    observacao: "frente",
    storage_path: "data:image/jpeg;base64,conteudo",
    preview_url: "blob:preview-1",
    ...overrides,
  };
}

describe("imagensPersistidasIguais", () => {
  it("ignora IDs locais e URLs de preview", () => {
    expect(imagensPersistidasIguais(
      [foto({ local_id: "novo", id: undefined, preview_url: "blob:novo" })],
      [foto()],
    )).toBe(true);
  });

  it("detecta campos persistidos diferentes, inclusão, remoção e ordem", () => {
    const original = [foto(), foto({ local_id: "draft-2", id: 11, filename: "verso.jpg", ordem: 1 })];
    expect(imagensPersistidasIguais([original[0]], original)).toBe(false);
    expect(imagensPersistidasIguais([...original, foto({ local_id: "draft-3", filename: "extra.jpg" })], original)).toBe(false);
    expect(imagensPersistidasIguais([
      original[1],
      original[0],
    ], original)).toBe(false);
    expect(imagensPersistidasIguais([foto({ observacao: "outra legenda" })], [foto()])).toBe(false);
  });

  it("trata ordem entre categorias como independente", () => {
    const entrada = foto();
    const saida = foto({ local_id: "draft-saida", categoria: "SAIDA", filename: "saida.jpg" });
    expect(imagensPersistidasIguais([entrada, saida], [saida, entrada])).toBe(true);
  });
});

describe("fotos no Storage e fotos antigas", () => {
  const persistida = (overrides: Partial<EquipamentoImagem> = {}): EquipamentoImagem => ({
    id: 7,
    equipamento_id: 28,
    categoria: "ENTRADA",
    filename: "frente.jpg",
    mime_type: "image/jpeg",
    tamanho_bytes: 1000,
    ordem: 0,
    storage_path: "data:image/jpeg;base64,antiga",
    ...overrides,
  });

  it("foto antiga em data URI continua sendo a própria prévia", async () => {
    const antiga = persistida();
    expect(fonteDaImagem(antiga)).toBe("data:image/jpeg;base64,antiga");
    const draft = await imagemPersistidaParaDraft(antiga);
    expect(draft.preview_url).toBe("data:image/jpeg;base64,antiga");
    expect(draft.storage_path).toBe("data:image/jpeg;base64,antiga");
  });

  it("foto no Storage mostra a data URI baixada e devolve só o caminho ao salvar", async () => {
    const nova = persistida({
      storage_path: "equipamento-imagens/1/28/abc.jpg",
      url_exibicao: "data:image/jpeg;base64,baixada",
    });
    const draft = await imagemPersistidaParaDraft(nova);
    expect(draft.preview_url).toBe("data:image/jpeg;base64,baixada");
    // O que volta ao backend é o caminho: a foto não é reenviada a cada salvamento.
    expect(draft.storage_path).toBe("equipamento-imagens/1/28/abc.jpg");
    expect(imagensPersistidasIguais([draft], [{ ...draft, preview_url: "outra" }])).toBe(true);
  });
});
