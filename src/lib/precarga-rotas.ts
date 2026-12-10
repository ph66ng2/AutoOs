/**
 * Telas carregadas sob demanda (`React.lazy`) que podem ser baixadas antes do primeiro clique.
 * Abrir Equipamentos pela primeira vez custava ~1 s só para buscar e avaliar o pedaço da tela;
 * depois do splash, com o app ocioso, os pedaços das telas principais já ficam prontos. Passar
 * o mouse ou o foco num item do menu também adianta o daquela tela.
 */
import { lazy, type ComponentType, type LazyExoticComponent } from "react";

type Importar<T extends ComponentType<any>> = () => Promise<{ default: T }>;

export type TelaComPrecarga<T extends ComponentType<any>> = LazyExoticComponent<T> & {
  /** Busca o pedaço da tela sem renderizar. Nunca rejeita (falha fica para o render tentar de novo). */
  precarregar: () => Promise<void>;
};

/**
 * `React.lazy` com `precarregar()`. As duas usam a mesma promessa: a tela pré-carregada abre
 * sem buscar de novo. Se a busca falhar, a promessa é esquecida e o próximo uso tenta outra vez.
 */
export function lazyComPrecarga<T extends ComponentType<any>>(importar: Importar<T>): TelaComPrecarga<T> {
  let promessa: Promise<{ default: T }> | null = null;
  const carregar = () => {
    if (!promessa) {
      promessa = importar().catch((erro) => {
        promessa = null;
        throw erro;
      });
    }
    return promessa;
  };
  return Object.assign(lazy(carregar), {
    precarregar: () => carregar().then(() => undefined, () => undefined),
  });
}

const porCaminho = new Map<string, () => Promise<void>>();

/** Liga cada caminho do menu (ex.: "/equipamentos") à tela dele. */
export function registrarPrecargas(telas: Record<string, { precarregar: () => Promise<void> }>) {
  for (const [caminho, tela] of Object.entries(telas)) porCaminho.set(caminho, tela.precarregar);
}

/** Adianta a tela de um caminho (hover/foco no menu). Caminho desconhecido não faz nada. */
export function precarregarRota(caminho: string): Promise<void> {
  return porCaminho.get(caminho)?.() ?? Promise.resolve();
}

type Agendar = (tarefa: () => void) => () => void;

/** Próximo momento ocioso do navegador (com prazo), ou um setTimeout onde não há requestIdleCallback. */
const quandoOcioso: Agendar = (tarefa) => {
  if (typeof window.requestIdleCallback === "function") {
    const id = window.requestIdleCallback(() => tarefa(), { timeout: 3_000 });
    return () => window.cancelIdleCallback(id);
  }
  const id = window.setTimeout(tarefa, 300);
  return () => window.clearTimeout(id);
};

/**
 * Pré-carrega os caminhos em ordem, um por vez, cada um num momento ocioso (avaliar um pedaço
 * grande trava a tela por alguns ms; um de cada vez, entre os eventos do usuário). Devolve a
 * função que cancela o que ainda não começou.
 */
export function precarregarQuandoOcioso(caminhos: string[], agendar: Agendar = quandoOcioso): () => void {
  let cancelado = false;
  let cancelarAtual: () => void = () => undefined;
  const proximo = (indice: number) => {
    if (cancelado || indice >= caminhos.length) return;
    cancelarAtual = agendar(() => {
      if (cancelado) return;
      void precarregarRota(caminhos[indice]).then(() => proximo(indice + 1));
    });
  };
  proximo(0);
  return () => {
    cancelado = true;
    cancelarAtual();
  };
}
