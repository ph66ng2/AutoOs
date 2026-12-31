import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

interface EstadoVazioProps {
  /** Ícone de 20px; fica num quadro de 44px em `acc-soft`. */
  icone?: ReactNode;
  /** Frase da lista vazia pela primeira vez ("Nenhum cliente cadastrado."). */
  titulo: string;
  /** Linha de apoio do vazio inicial (o que fazer para começar). */
  descricao?: string;
  /** Ação do vazio inicial ("Novo cliente"). Não aparece quando o vazio vem de busca ou filtro. */
  acao?: ReactNode;
  /**
   * Vazio por busca ou filtro: troca o título por `tituloFiltrado` e oferece limpar.
   * Sem isso, a pessoa acha que não há nada cadastrado.
   */
  filtrado?: boolean;
  tituloFiltrado?: string;
  /** Rótulo do botão de limpar: "Limpar busca" quando só há busca, "Limpar filtros" nos outros casos. */
  rotuloLimpar?: string;
  onLimpar?: () => void;
  className?: string;
}

/**
 * Estado vazio das listas (PLANO 9.6): separa a lista vazia pela primeira vez da lista vazia
 * por busca ou filtro, e no segundo caso mostra como voltar a ver tudo.
 */
export function EstadoVazio({
  icone,
  titulo,
  descricao,
  acao,
  filtrado = false,
  tituloFiltrado = "Nada encontrado com esses filtros.",
  rotuloLimpar = "Limpar filtros",
  onLimpar,
  className,
}: EstadoVazioProps) {
  return (
    <div className={cn("py-12 text-center", className)}>
      {icone && (
        <span
          aria-hidden="true"
          className="mx-auto mb-4 inline-flex h-11 w-11 items-center justify-center rounded-xl bg-acc-soft text-acc-soft-foreground [&>svg]:h-5 [&>svg]:w-5"
        >
          {icone}
        </span>
      )}
      <p className="font-semibold">{filtrado ? tituloFiltrado : titulo}</p>
      {!filtrado && descricao && <p className="mt-1 text-sm text-muted-foreground">{descricao}</p>}
      {filtrado && onLimpar && (
        <Button variant="outline" size="sm" className="mt-3" onClick={onLimpar}>
          {rotuloLimpar}
        </Button>
      )}
      {!filtrado && acao && <div className="mt-3 flex justify-center">{acao}</div>}
    </div>
  );
}
