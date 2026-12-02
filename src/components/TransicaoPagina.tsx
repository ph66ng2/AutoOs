import { useLayoutEffect, useRef, type ReactNode } from "react";
import { useLocation, useNavigationType } from "react-router-dom";
import { useMovimentoReduzido } from "@/hooks/useMovimentoReduzido";

export function TransicaoPagina({ children }: { children: ReactNode }) {
  const { pathname, state } = useLocation();
  const navegacao = useNavigationType();
  const reduzirMovimento = useMovimentoReduzido();
  const conteudo = useRef<HTMLDivElement>(null);
  const rotaAnterior = useRef<string | null>(null);
  const veioDeAtalho = navegacao === "PUSH" && state?.viaAtalho === true;

  useLayoutEffect(() => {
    const mudouDePagina = rotaAnterior.current !== null && rotaAnterior.current !== pathname;
    rotaAnterior.current = pathname;
    if (!mudouDePagina || reduzirMovimento) return;

    const animacao = conteudo.current?.animate?.(
      veioDeAtalho
        ? [{ opacity: 0.82, transform: "translateY(8px)" }, { opacity: 1, transform: "none" }]
        : [{ opacity: 0.92 }, { opacity: 1 }],
      { duration: veioDeAtalho ? 190 : 120, easing: "ease-out" },
    );
    return () => animacao?.cancel();
  }, [pathname, reduzirMovimento, veioDeAtalho]);

  return <div ref={conteudo}>{children}</div>;
}
