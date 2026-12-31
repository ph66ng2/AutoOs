import { useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";

/**
 * Pilha dos fundos escuros de modal abertos (Dialog e AlertDialog). Serve para duas coisas:
 * - modal aberto por cima de outro não escurece o fundo de novo (um fundo só, o de baixo);
 * - dica (tooltip) aberta antes de um modal some quando o modal abre por cima dela.
 */
let pilha: number[] = [];
let proximoId = 1;
const ouvintes = new Set<() => void>();

function avisar() {
  for (const ouvinte of ouvintes) ouvinte();
}

function assinar(ouvinte: () => void) {
  ouvintes.add(ouvinte);
  return () => {
    ouvintes.delete(ouvinte);
  };
}

function quantos() {
  return pilha.length;
}

/** Registra um fundo de modal aberto; devolve a função que o tira da pilha. */
export function registrarFundoDeModal(): { id: number; remover: () => void } {
  const id = proximoId++;
  pilha = [...pilha, id];
  avisar();
  return {
    id,
    remover: () => {
      pilha = pilha.filter((item) => item !== id);
      avisar();
    },
  };
}

/** Quantos fundos de modal estão abertos agora (para testes e diagnósticos). */
export function fundosDeModalAbertos(): number {
  return pilha.length;
}

/** Só para testes: esvazia a pilha. */
export function limparFundosDeModal() {
  pilha = [];
  avisar();
}

/**
 * Para o fundo escuro de um modal: `true` quando outro fundo já está aberto embaixo dele.
 * Quando o de baixo fecha, este passa a ser o de baixo e volta a escurecer.
 */
export function useFundoEmpilhado(): boolean {
  const [id, setId] = useState<number | null>(null);
  // Antes da pintura, para o segundo fundo não piscar escuro.
  useLayoutEffect(() => {
    const registro = registrarFundoDeModal();
    setId(registro.id);
    return registro.remover;
  }, []);
  const primeiro = useSyncExternalStore(assinar, () => pilha[0] ?? null, () => null);
  return id !== null && primeiro !== null && primeiro !== id;
}

/**
 * Para dicas (tooltips): `true` quando um modal abriu depois que a dica apareceu, ou seja, a
 * dica é da tela de trás e não deve vazar por cima do modal.
 */
export function useModalAbriuPorCima(): boolean {
  const total = useSyncExternalStore(assinar, quantos, () => 0);
  const naMontagem = useRef(total);
  return total > naMontagem.current;
}
