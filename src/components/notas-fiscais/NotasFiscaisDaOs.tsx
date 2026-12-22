import { useState } from "react";
import { FileText, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ActionPriorityRow } from "@/components/ui/action-priority-row";
import { CarregandoSkeleton, SkeletonLista } from "@/components/ui/skeleton";
import { AnexarNotaDialog } from "@/components/notas-fiscais/AnexarNotaDialog";
import { useAcoesNotaFiscal } from "@/components/notas-fiscais/useAcoesNotaFiscal";
import { useNotasFiscais } from "@/hooks/useNotasFiscais";
import { useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { formatDatePtBr } from "@/lib/date-utils";
import { podeGerenciarNotas, rotuloNota } from "@/lib/notas-fiscais";
import { formatCurrency } from "@/lib/utils";
import { SENSITIVE_PERMISSIONS } from "@/types";

/** Aba "Notas fiscais" do detalhe da OS: as notas vinculadas a esta OS e o anexo já vinculado. */
export function NotasFiscaisDaOs({ equipamentoId, resumo }: { equipamentoId: number; resumo: string }) {
  const { hasPermission, ensureSensitiveAccess } = useSensitiveAccess();
  const podeGerenciar = podeGerenciarNotas(hasPermission);
  const [anexando, setAnexando] = useState(false);
  // A OS tem poucas notas: uma página de 10 cobre o caso real; o resto fica na tela do menu.
  const { notas, total, loading, error, anexar, editar, acrescentarArquivo, excluir, recarregar } = useNotasFiscais({ equipamentoId });
  const { acoes, dialogos } = useAcoesNotaFiscal({ podeGerenciar, excluir, editar, acrescentarArquivo });

  async function abrirAnexar() {
    const liberado = await ensureSensitiveAccess({
      title: "Anexar nota fiscal",
      description: "Informe o PIN para anexar notas fiscais.",
      permission: SENSITIVE_PERMISSIONS.FINANCIAL_ACTIONS,
    });
    if (liberado) setAnexando(true);
  }

  return (
    <div className="space-y-4">
      {podeGerenciar && notas.length > 0 && (
        <div className="flex justify-end">
          <Button variant="outline" size="sm" onClick={() => void abrirAnexar()}>
            <Plus className="mr-2 h-4 w-4" aria-hidden="true" />
            Anexar nota
          </Button>
        </div>
      )}

      {loading ? (
        <CarregandoSkeleton rotulo="Carregando notas fiscais"><SkeletonLista itens={2} /></CarregandoSkeleton>
      ) : error ? (
        <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-status-bad/30 bg-status-bad-bg px-4 py-3 text-sm">
          <p className="text-status-bad">{error}</p>
          <Button variant="outline" size="sm" className="h-9 bg-card" onClick={() => void recarregar()}>Tentar novamente</Button>
        </div>
      ) : notas.length === 0 ? (
        <div className="flex flex-col items-center py-8 text-center">
          <FileText className="mb-3 h-8 w-8 text-muted-foreground/60" aria-hidden="true" />
          <p className="text-sm font-semibold">Nenhuma nota fiscal nesta OS</p>
          {podeGerenciar && (
            <Button className="mt-4" onClick={() => void abrirAnexar()}>
              <Plus className="mr-2 h-4 w-4" aria-hidden="true" />
              Anexar nota
            </Button>
          )}
        </div>
      ) : (
        <ul className="divide-y rounded-xl border" aria-label="Notas fiscais da OS">
          {notas.map((nota) => {
            const { primary, overflow } = acoes(nota);
            return (
              <li key={nota.id} className="flex flex-wrap items-center gap-3 px-4 py-3">
                <div className="min-w-0 flex-1">
                  <p className="font-semibold">{rotuloNota(nota)}</p>
                  <p className="truncate text-xs text-muted-foreground">
                    {[formatDatePtBr(nota.data_emissao, ""), nota.emitente_nome, nota.arquivos.map((a) => a.tipo).join(" · ")]
                      .filter(Boolean)
                      .join(" · ")}
                  </p>
                </div>
                <span className="font-semibold tabular-nums">{nota.valor_total != null ? formatCurrency(nota.valor_total) : "—"}</span>
                <ActionPriorityRow acaoDaLinha menuTitulo={rotuloNota(nota)} primary={primary} overflow={overflow} />
              </li>
            );
          })}
        </ul>
      )}
      {total > notas.length && (
        <p className="text-xs text-muted-foreground">Mostrando {notas.length} de {total}. As demais estão em Notas fiscais.</p>
      )}

      <AnexarNotaDialog open={anexando} onOpenChange={setAnexando} os={{ id: equipamentoId, resumo }} onAnexar={anexar} />
      {dialogos}
    </div>
  );
}
