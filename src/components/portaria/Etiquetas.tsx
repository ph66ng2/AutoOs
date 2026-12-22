import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { classeEstado, classeMarcacao, ordenarMarcacoes, rotuloEstado, rotuloMarcacao } from "@/lib/portaria";

function Etiqueta({ className, children, title }: { className: string; children: ReactNode; title?: string }) {
  return (
    <span title={title} className={cn("inline-flex items-center whitespace-nowrap rounded-md px-2 py-0.5 text-xs font-semibold", className)}>
      {children}
    </span>
  );
}

export function EstadoSessao({ estado }: { estado: string }) {
  return <Etiqueta className={classeEstado(estado)}>{rotuloEstado(estado)}</Etiqueta>;
}

/** Marcações internas: o cliente nunca vê nenhuma delas. */
export function Marcacoes({ marcacoes }: { marcacoes: string[] }) {
  if (marcacoes.length === 0) return null;
  return (
    <ul className="flex flex-wrap gap-1" aria-label="Marcações">
      {ordenarMarcacoes(marcacoes).map((marcacao) => (
        <li key={marcacao}>
          <Etiqueta className={classeMarcacao(marcacao)} title={marcacao}>{rotuloMarcacao(marcacao)}</Etiqueta>
        </li>
      ))}
    </ul>
  );
}

/** Mensagem de erro com "Tentar novamente", igual às outras listas do app. */
export function ErroDaLista({ titulo, erro, onTentar }: { titulo: string; erro: string; onTentar: () => void }) {
  return (
    <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-status-bad/30 bg-status-bad-bg px-4 py-3">
      <div className="text-sm">
        <p className="font-semibold text-status-bad">{titulo}</p>
        <p className="text-status-bad">{erro}</p>
      </div>
      <Button variant="outline" size="sm" className="h-9 bg-card" onClick={onTentar}>
        Tentar novamente
      </Button>
    </div>
  );
}
