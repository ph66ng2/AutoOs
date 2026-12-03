import { flushSync } from "react-dom";
import { movimentoReduzido } from "@/lib/preferencias-computador";

/**
 * Troca de tema com revelação circular (referência: "Animated Theme Switch", comunidade
 * do Figma): o tema novo aparece num círculo que nasce onde a pessoa clicou e cresce até
 * cobrir a janela. Usa a View Transitions API do WebView; sem ela, ou com movimento
 * reduzido, troca na hora.
 */
export const DURACAO_TROCA_TEMA_MS = 300; // --dur-lenta: nada no app passa de 300 ms
const CURVA = "cubic-bezier(0.2, 0, 0, 1)"; // --ease-saida

type Tema = "light" | "dark" | "system";
type Ponto = { x: number; y: number };

let ultimoToque: (Ponto & { t: number }) | null = null;
if (typeof window !== "undefined") {
  window.addEventListener(
    "pointerdown",
    (evento) => { ultimoToque = { x: evento.clientX, y: evento.clientY, t: Date.now() }; },
    { capture: true, passive: true },
  );
}

/** Onde o círculo nasce: o clique recente que pediu a troca; sem ele, o canto superior direito. */
export function origemDaTroca(agora = Date.now(), largura = window.innerWidth): Ponto {
  if (ultimoToque && agora - ultimoToque.t < 1500) return { x: ultimoToque.x, y: ultimoToque.y };
  return { x: largura, y: 0 };
}

/** Raio que cobre a janela inteira a partir do ponto. */
export function raioAteOCantoMaisLonge({ x, y }: Ponto, largura: number, altura: number): number {
  return Math.ceil(Math.hypot(Math.max(x, largura - x), Math.max(y, altura - y)));
}

export function temaResolvido(tema: Tema): "light" | "dark" {
  if (tema !== "system") return tema;
  return typeof window !== "undefined" && window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

/** Aplica a classe do tema já, sem esperar o efeito do next-themes (o retrato da transição precisa dela). */
export function aplicarClasseDoTema(tema: Tema) {
  const resolvido = temaResolvido(tema);
  const raiz = document.documentElement;
  raiz.classList.remove("light", "dark");
  raiz.classList.add(resolvido);
  raiz.style.colorScheme = resolvido;
}

type DocumentoComTransicao = Document & {
  startViewTransition?: (atualizar: () => void) => { ready: Promise<void> };
};

/** Troca o tema chamando `aplicar` (que deve mudar o estado do tema). */
export function trocarTemaComRevelacao(tema: Tema, aplicar: () => void) {
  const doc = document as DocumentoComTransicao;
  const jaEsta = document.documentElement.classList.contains(temaResolvido(tema));
  if (jaEsta || typeof doc.startViewTransition !== "function" || movimentoReduzido()) {
    aplicarClasseDoTema(tema);
    aplicar();
    return;
  }
  const origem = origemDaTroca();
  const raio = raioAteOCantoMaisLonge(origem, window.innerWidth, window.innerHeight);
  const transicao = doc.startViewTransition(() => {
    flushSync(() => {
      aplicarClasseDoTema(tema);
      aplicar();
    });
  });
  transicao.ready
    .then(() => {
      document.documentElement.animate(
        { clipPath: [`circle(0px at ${origem.x}px ${origem.y}px)`, `circle(${raio}px at ${origem.x}px ${origem.y}px)`] },
        { duration: DURACAO_TROCA_TEMA_MS, easing: CURVA, pseudoElement: "::view-transition-new(root)" },
      );
    })
    .catch(() => undefined);
}
