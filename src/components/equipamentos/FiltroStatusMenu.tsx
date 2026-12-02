import { useState } from "react";
import { ChevronDown } from "lucide-react";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { cn } from "@/lib/utils";

export interface GrupoFiltroStatus {
  titulo: string;
  opcoes: Array<{ value: string; label: string }>;
}

const TODOS = "TODOS";

/** "RECEBIDO,PRONTO" → ["RECEBIDO", "PRONTO"]; "TODOS" e vazio → []. */
export function statusSelecionados(valor: string): string[] {
  return valor.split(",").map((item) => item.trim()).filter((item) => item && item !== TODOS);
}

/**
 * Todos os status num menu só, agrupados pela etapa do atendimento, cada um com o seu número.
 * Marcar e desmarcar soma ou tira status (o valor continua a lista separada por vírgula que o
 * backend já aceita, então a escolha lembrada da versão em pílulas segue valendo). "Todos" limpa.
 */
export function FiltroStatusMenu({
  grupos,
  valor,
  contagens,
  onChange,
  rotulo,
}: {
  grupos: GrupoFiltroStatus[];
  valor: string;
  contagens?: Record<string, number> | null;
  onChange: (valor: string) => void;
  rotulo: string;
}) {
  const [aberto, setAberto] = useState(false);
  const selecionados = statusSelecionados(valor);
  const todasOpcoes = grupos.flatMap((grupo) => grupo.opcoes);
  const numero = (status: string) => (contagens ? contagens[status] ?? 0 : undefined);
  const totalGeral = contagens ? Object.values(contagens).reduce((soma, n) => soma + n, 0) : undefined;
  const totalEscolhido = contagens && selecionados.length ? selecionados.reduce((soma, s) => soma + (contagens[s] ?? 0), 0) : totalGeral;

  const alternar = (status: string) => {
    const proximo = selecionados.includes(status) ? selecionados.filter((item) => item !== status) : [...selecionados, status];
    // Mesma ordem do menu, para o valor lembrado não depender da ordem dos cliques.
    const ordenado = todasOpcoes.map((opcao) => opcao.value).filter((item) => proximo.includes(item));
    onChange(ordenado.length ? ordenado.join(",") : TODOS);
  };

  const resumo = selecionados.length === 0
    ? "Todos"
    : selecionados.length === 1
      ? todasOpcoes.find((opcao) => opcao.value === selecionados[0])?.label ?? selecionados[0]
      : `${selecionados.length} status`;

  return (
    <Popover open={aberto} onOpenChange={setAberto}>
      <PopoverTrigger asChild>
        <button
          type="button"
          aria-label={`${rotulo}: ${resumo}`}
          title={selecionados.length > 1 ? selecionados.map((s) => todasOpcoes.find((o) => o.value === s)?.label ?? s).join(", ") : undefined}
          className={cn(
            "inline-flex h-11 shrink-0 items-center gap-2 whitespace-nowrap rounded-full pl-3 pr-2 text-[13px] font-semibold transition-colors duration-rapida focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring md:h-10",
            selecionados.length ? "bg-foreground text-background" : "bg-card text-foreground shadow-[inset_0_0_0_1px_hsl(var(--ctl))] hover:bg-muted",
          )}
        >
          <span>Status: {resumo}</span>
          {totalEscolhido != null && (
            <span className={cn("rounded-full px-2 text-xs font-semibold tabular-nums", selecionados.length ? "bg-background/20" : "bg-secondary text-muted-foreground")}>{totalEscolhido}</span>
          )}
          <ChevronDown className="h-3.5 w-3.5 opacity-70" aria-hidden="true" />
        </button>
      </PopoverTrigger>
      <PopoverContent aria-label={rotulo} className="w-72 p-2">
        <button
          type="button"
          onClick={() => onChange(TODOS)}
          aria-pressed={selecionados.length === 0}
          className={cn(
            "flex w-full items-center justify-between rounded-lg px-2 py-1.5 text-left text-sm font-semibold hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
            selecionados.length === 0 && "bg-muted",
          )}
        >
          Todos os status
          {totalGeral != null && <span className="tabular-nums text-muted-foreground">{totalGeral}</span>}
        </button>
        <div className="mt-1 max-h-[60vh] space-y-2 overflow-y-auto">
          {grupos.map((grupo) => (
            <fieldset key={grupo.titulo} className="space-y-0.5">
              <legend className="px-2 pt-1 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">{grupo.titulo}</legend>
              {grupo.opcoes.map((opcao) => {
                const marcado = selecionados.includes(opcao.value);
                return (
                  <label key={opcao.value} className="flex cursor-pointer items-center gap-2 rounded-lg px-2 py-1.5 text-sm hover:bg-muted has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-ring">
                    <input type="checkbox" checked={marcado} onChange={() => alternar(opcao.value)} className="h-4 w-4 accent-primary focus-visible:outline-none" />
                    <span className={cn("flex-1", marcado && "font-semibold")}>{opcao.label}</span>
                    {numero(opcao.value) != null && <span className="tabular-nums text-muted-foreground">{numero(opcao.value)}</span>}
                  </label>
                );
              })}
            </fieldset>
          ))}
        </div>
      </PopoverContent>
    </Popover>
  );
}
