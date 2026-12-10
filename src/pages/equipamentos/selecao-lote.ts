import type { Equipamento } from "@/types";

export type ModoClique = "normal" | "alternar" | "intervalo";

/** Ctrl (ou Cmd) alterna; Shift seleciona o intervalo. Shift ganha quando vêm os dois. */
export function modoDoClique(event: { ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }): ModoClique {
  if (event.shiftKey) return "intervalo";
  if (event.ctrlKey || event.metaKey) return "alternar";
  return "normal";
}

/**
 * O clique veio de um controle próprio da linha (link, botão de ação, menu, campo)?
 * Esses continuam com o comportamento deles: Ctrl/Shift não viram seleção ali.
 * `raiz` é o elemento da linha; o botão que só abre os detalhes fica de fora (`data-abre-linha`).
 */
export function cliqueEmControle(alvo: EventTarget | null, raiz: Element): boolean {
  if (!(alvo instanceof Element)) return false;
  const controle = alvo.closest("a, button, input, select, textarea, label, [role='button'], [role='menuitem'], [role='checkbox'], [contenteditable='true']");
  return !!controle && controle !== raiz && raiz.contains(controle) && !controle.hasAttribute("data-abre-linha");
}

/**
 * Nova seleção depois de um clique com Ctrl (alterna a OS) ou Shift (marca da âncora até a OS,
 * na ordem em que a lista aparece). Sem âncora visível nesta página, Shift marca só a OS.
 * As marcadas de outras páginas continuam marcadas.
 */
export function selecionarComClique(
  atual: Map<number, Equipamento>,
  visiveis: Equipamento[],
  indice: number,
  modo: Exclude<ModoClique, "normal">,
  ancoraId: number | null,
): Map<number, Equipamento> {
  const alvo = visiveis[indice];
  if (!alvo || alvo.id == null) return atual;
  const proxima = new Map(atual);
  if (modo === "alternar") {
    if (proxima.has(alvo.id)) proxima.delete(alvo.id);
    else proxima.set(alvo.id, alvo);
    return proxima;
  }
  const inicio = ancoraId == null ? -1 : visiveis.findIndex((eq) => eq.id === ancoraId);
  const [de, ate] = inicio < 0 ? [indice, indice] : [Math.min(inicio, indice), Math.max(inicio, indice)];
  for (const eq of visiveis.slice(de, ate + 1)) {
    if (eq.id != null) proxima.set(eq.id, eq);
  }
  return proxima;
}

/** Captura os dados do clique antes de React executar o updater enfileirado. */
export function criarAtualizacaoSelecao(
  visiveis: Equipamento[],
  indice: number,
  modo: Exclude<ModoClique, "normal">,
  ancoraId: number | null,
): (atual: Map<number, Equipamento>) => Map<number, Equipamento> {
  return (atual) => selecionarComClique(atual, visiveis, indice, modo, ancoraId);
}
