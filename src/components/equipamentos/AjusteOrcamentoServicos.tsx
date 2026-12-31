import { Fragment, useState } from "react";
import { Plus, Trash2, Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ValorDecimalInput } from "@/components/ui/valor-decimal-input";
import { formatCurrency, formatCurrencyOrMissing } from "@/lib/utils";
import type { ServicoCatalogo, ServicoNecessario } from "@/types";
import { PecasDoServico } from "@/components/equipamentos/PecasDoServico";
import { LinhaServicoCelular } from "@/components/equipamentos/LinhaServicoCelular";
import { useLarguraMinima } from "@/hooks/useLarguraMinima";

interface AjusteOrcamentoServicosProps {
  servicos: ServicoNecessario[];
  catalogo: ServicoCatalogo[];
  carregandoCatalogo?: boolean;
  onChange: (servicos: ServicoNecessario[]) => void;
  onRemoverTodos?: () => void;
}

export function AjusteOrcamentoServicos({
  servicos,
  catalogo,
  carregandoCatalogo = false,
  onChange,
  onRemoverTodos,
}: AjusteOrcamentoServicosProps) {
  const [linhaSugestaoAberta, setLinhaSugestaoAberta] = useState<string | null>(null);
  const telaLarga = useLarguraMinima(768);
  /** No celular, só o serviço tocado (ou o recém-adicionado) fica aberto para edição. */
  const [servicoAberto, setServicoAberto] = useState<string | null>(null);

  function adicionarServico() {
    const novo: ServicoNecessario = {
      id: crypto.randomUUID(),
      descricao: "",
      valor: 0,
    };
    onChange([...servicos, novo]);
    setServicoAberto(novo.id);
  }

  function removerServico(id: string) {
    if (servicos.length === 1 && onRemoverTodos) {
      onRemoverTodos();
      return;
    }
    onChange(servicos.filter((s) => s.id !== id));
  }

  function atualizarServico(id: string, patch: Partial<ServicoNecessario>) {
    onChange(servicos.map((s) => (s.id === id ? { ...s, ...patch } : s)));
  }

  function selecionarServicoCatalogo(servicoId: string, item: ServicoCatalogo) {
    atualizarServico(servicoId, {
      descricao: item.nome,
      catalogo_id: item.id,
      valor: Number(item.preco_padrao) || 0,
      pecas: item.pecas_sugeridas ?? [],
    });
  }

  const total = servicos.reduce((sum, s) => sum + (Number(s.valor) || 0), 0);

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <p className="text-xs font-semibold text-muted-foreground">Serviços</p>
        <Button type="button" variant="outline" size="sm" onClick={adicionarServico}>
          <Plus className="mr-1 h-3.5 w-3.5" />
          Adicionar Serviço
        </Button>
      </div>
      <div className="space-y-2">
        {servicos.map((s) => {
          // No celular o serviço fechado vira linha; a edição continua montada (escondida) para não perder valor nem erro.
          const recolhido = !telaLarga && servicoAberto !== s.id;
          return (
          <Fragment key={s.id}>
          {recolhido && <LinhaServicoCelular servico={s} onAbrir={() => setServicoAberto(s.id)} />}
          <div hidden={recolhido} className="rounded-md border p-2">
          <div className="flex flex-wrap items-start gap-2 md:flex-nowrap">
            <div className="relative min-w-full flex-1 md:min-w-0">
              <Search className="pointer-events-none absolute left-2 top-2.5 h-4 w-4 text-muted-foreground" />
              <Input
                placeholder="Nome do serviço"
                value={s.descricao}
                onFocus={() => setLinhaSugestaoAberta(s.id)}
                onBlur={() => window.setTimeout(() => setLinhaSugestaoAberta(null), 120)}
                onChange={(e) => {
                  atualizarServico(s.id, { descricao: e.target.value, catalogo_id: undefined });
                  setLinhaSugestaoAberta(s.id);
                }}
                className="pl-8 text-sm"
              />
              {linhaSugestaoAberta === s.id && (
                <div className="absolute z-20 mt-1 max-h-44 w-full overflow-auto overscroll-contain rounded-md border bg-popover py-1 shadow">
                  {catalogo
                    .filter((item) =>
                      item.nome.toLowerCase().includes((s.descricao || "").toLowerCase()),
                    )
                    .slice(0, 8)
                    .map((item) => (
                      <button
                        key={item.id}
                        type="button"
                        className="w-full px-3 py-2 text-left text-sm hover:bg-accent"
                        onMouseDown={(e) => e.preventDefault()}
                        onClick={() => selecionarServicoCatalogo(s.id, item)}
                      >
                        <span className="font-medium">{item.nome}</span>
                        <span className="text-muted-foreground">
                          {" "}
                          — {formatCurrencyOrMissing(Number(item.preco_padrao))}
                        </span>
                      </button>
                    ))}
                  {!carregandoCatalogo &&
                    catalogo.filter((item) =>
                      item.nome.toLowerCase().includes((s.descricao || "").toLowerCase()),
                    ).length === 0 && (
                      <div className="px-3 py-2 text-xs text-muted-foreground">
                        Nenhum serviço pré-cadastrado encontrado.
                      </div>
                    )}
                </div>
              )}
            </div>
            <ValorDecimalInput
              min={0}
              placeholder="Valor"
              aria-label="Valor do serviço"
              value={Number(s.valor) || 0}
              onValueChange={(valor) => atualizarServico(s.id, { valor })}
              className="w-28 text-sm"
            />
            <Button
              variant="ghost"
              size="icon"
              className="h-9 w-9 shrink-0"
              onClick={() => removerServico(s.id)}
              aria-label="Remover serviço"
            >
              <Trash2 className="h-4 w-4 text-destructive" />
            </Button>
          </div>
          <PecasDoServico pecas={s.pecas ?? []} onChange={(pecas) => atualizarServico(s.id, { pecas })} />
          </div>
          </Fragment>
          );
        })}
        {servicos.length === 0 && (
          <p className="text-sm text-muted-foreground text-center py-3">
            Nenhum serviço adicionado.
          </p>
        )}
      </div>
      {servicos.length > 0 && (
        <div className="flex justify-between text-sm font-medium pt-1 border-t">
          <span>Total serviços</span>
          <span>{formatCurrency(total)}</span>
        </div>
      )}
    </div>
  );
}
