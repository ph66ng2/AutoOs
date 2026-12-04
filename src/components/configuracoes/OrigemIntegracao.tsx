import { useState } from "react";
import { Button } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { Switch } from "@/components/ui/switch";
import type { DetalhesOrigem, OrigemConfig } from "@/types";

export const ROTULO_ORIGEM: Record<OrigemConfig, string> = {
  empresa: "Configuração da empresa",
  computador: "Este computador",
  instalador: "Instalador",
};

function quandoFormatado(iso: string | null): string | null {
  if (!iso) return null;
  const data = new Date(iso);
  if (Number.isNaN(data.getTime())) return null;
  return data.toLocaleString("pt-BR", { dateStyle: "short", timeStyle: "short" });
}

/** "Atualizada por Fulano em 01/12/2026 10:00", só com o que existir. */
export function textoAtualizacao(detalhes: DetalhesOrigem): string | null {
  const quando = quandoFormatado(detalhes.empresa_atualizado_em);
  const quem = detalhes.empresa_atualizado_por?.trim();
  if (!quando && !quem) return null;
  return ["Atualizada", quem ? `por ${quem}` : null, quando ? `em ${quando}` : null].filter(Boolean).join(" ");
}

type Props = {
  /** Nome da integração para os textos ("SMTP", "token do Slack"). */
  nome: string;
  detalhes: DetalhesOrigem;
  ocupado?: boolean;
  onPromover: () => void | Promise<void>;
  onUsarNesteComputador: (usar: boolean) => void | Promise<void>;
};

/**
 * Origem da configuração em uso (empresa, este computador ou instalador), quem atualizou a da
 * empresa e as ações: levar a deste computador para a empresa e preferir a deste computador
 * só nesta máquina. Nunca mostra segredo.
 */
export function OrigemIntegracao({ nome, detalhes, ocupado = false, onPromover, onUsarNesteComputador }: Props) {
  const [confirmando, setConfirmando] = useState(false);
  const atualizacao = detalhes.empresa_configurada ? textoAtualizacao(detalhes) : null;
  const indisponivel = detalhes.empresa_indisponivel_motivo
    && (detalhes.empresa_configurada || !detalhes.chave_disponivel);
  return (
    <div className="space-y-3 border-t py-3 first:border-t-0">
      <div className="flex items-start justify-between gap-4">
        <div>
          <p className="text-sm font-semibold">Origem</p>
          {atualizacao && <p className="text-xs text-muted-foreground">{atualizacao}</p>}
        </div>
        <p className="text-right text-sm" data-testid="origem-em-uso">
          {detalhes.origem ? ROTULO_ORIGEM[detalhes.origem] : "Nenhuma"}
        </p>
      </div>

      {indisponivel && (
        <p role="status" className="rounded-lg border border-status-wait/30 bg-status-wait-bg p-3 text-xs text-status-wait">
          {detalhes.empresa_configurada
            ? `A configuração da empresa está indisponível neste computador: ${detalhes.empresa_indisponivel_motivo}.`
            : `Não é possível salvar a configuração da empresa neste computador: ${detalhes.empresa_indisponivel_motivo}.`}
        </p>
      )}

      {detalhes.neste_computador && (
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <Switch
              id={`uso-local-${nome}`}
              label="Usar a configuração deste computador nesta máquina"
              checked={detalhes.usar_neste_computador}
              disabled={ocupado}
              onCheckedChange={(usar) => void onUsarNesteComputador(usar)}
            />
            <label htmlFor={`uso-local-${nome}`} className="text-sm">Usar a configuração deste computador nesta máquina</label>
          </div>
          {detalhes.chave_disponivel && (
            <Button type="button" variant="outline" size="sm" disabled={ocupado} onClick={() => setConfirmando(true)}>
              Usar a configuração deste computador para toda a empresa
            </Button>
          )}
        </div>
      )}

      <ConfirmDialog
        open={confirmando}
        onOpenChange={setConfirmando}
        title={`Levar o ${nome} deste computador para a empresa?`}
        description={
          detalhes.empresa_configurada
            ? `A configuração da empresa será substituída pela deste computador. Todos os computadores da empresa passam a usá-la.`
            : `Todos os computadores da empresa passam a usar a configuração deste computador.`
        }
        confirmLabel="Usar para toda a empresa"
        cancelLabel="Cancelar"
        onConfirm={() => {
          setConfirmando(false);
          void onPromover();
        }}
      />
    </div>
  );
}
