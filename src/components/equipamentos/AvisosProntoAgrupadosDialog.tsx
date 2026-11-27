import { useMemo } from "react";
import { ExternalLink } from "lucide-react";
import { Button } from "@/components/ui/button";
import { BotaoCopiar } from "@/components/ui/botao-copiar";
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { agruparAvisosPronto } from "@/lib/avisos-pronto-agrupados";
import { db } from "@/lib/db";
import type { Equipamento } from "@/types";

const plural = (n: number, um: string, varios: string) => `${n} ${n === 1 ? um : varios}`;

/**
 * Um aviso de "pronto" por cliente e destinatário, só com os equipamentos daquele vínculo.
 * O AutoOS não envia nada por aqui: abre o WhatsApp com o texto (ou copia) e a pessoa confere
 * e aperta enviar. O aviso por OS pela API continua no botão "Avisar pronto".
 */
export function AvisosProntoAgrupadosDialog({
  aberto,
  onAbertoChange,
  selecionados,
  onErro,
}: {
  aberto: boolean;
  onAbertoChange: (aberto: boolean) => void;
  selecionados: Equipamento[];
  onErro: (erro: unknown) => void;
}) {
  const { avisos, semTelefone, foraDePronto } = useMemo(() => agruparAvisosPronto(selecionados), [selecionados]);

  return (
    <Dialog open={aberto} onOpenChange={onAbertoChange}>
      <DialogContent tamanho="g">
        <DialogHeader>
          <DialogTitle>Avisos por cliente</DialogTitle>
          <DialogDescription>
            {avisos.length === 0
              ? "Nenhuma OS selecionada em Pronto tem telefone para aviso."
              : `${plural(avisos.length, "mensagem", "mensagens")}, uma por cliente e destinatário. O WhatsApp abre com o texto; confira e envie por lá.`}
          </DialogDescription>
        </DialogHeader>
        <DialogBody className="space-y-3 py-4">
          <ul aria-label="Avisos agrupados" className="space-y-3">
            {avisos.map((aviso) => (
              <li key={aviso.chave} className="space-y-2 rounded-xl border p-3">
                <div className="flex flex-wrap items-baseline justify-between gap-2">
                  <div className="min-w-0">
                    <p className="truncate font-semibold">{aviso.clienteNome}</p>
                    <p className="text-sm text-muted-foreground">Para {aviso.destinatarioNome} · <span className="tabular-nums">{aviso.telefone}</span></p>
                  </div>
                  <span className="text-xs font-semibold text-muted-foreground">{plural(aviso.equipamentos.length, "equipamento", "equipamentos")}</span>
                </div>
                <pre className="max-h-40 overflow-y-auto whitespace-pre-wrap rounded-lg bg-muted p-2 font-sans text-sm">{aviso.texto}</pre>
                <div className="flex flex-wrap justify-end gap-2">
                  <BotaoCopiar valor={aviso.texto} rotulo={`texto para ${aviso.clienteNome}`} />
                  <Button type="button" size="sm" variant="outline" disabled={!aviso.link} onClick={() => void db.abrirUrl(aviso.link).catch(onErro)}>
                    <ExternalLink className="mr-1.5 h-4 w-4" aria-hidden="true" /> Abrir no WhatsApp
                  </Button>
                </div>
              </li>
            ))}
          </ul>
          {semTelefone.length > 0 && (
            <section aria-label="Sem telefone" className="rounded-xl border border-status-wait bg-status-wait-bg p-3 text-sm">
              <p className="font-semibold text-status-wait">{plural(semTelefone.length, "OS sem telefone discável", "OS sem telefone discável")}: ficam de fora.</p>
              <ul className="mt-1 space-y-0.5">
                {semTelefone.map((eq) => <li key={eq.id} className="tabular-nums">OS #{eq.id} · {eq.cliente_nome || "Cliente"}</li>)}
              </ul>
            </section>
          )}
          {foraDePronto > 0 && (
            <p className="text-xs text-muted-foreground">{plural(foraDePronto, "OS selecionada não está", "OS selecionadas não estão")} em Pronto e não entra{foraDePronto === 1 ? "" : "m"} nos avisos.</p>
          )}
        </DialogBody>
        <DialogFooter>
          <Button type="button" variant="outline" onClick={() => onAbertoChange(false)}>Fechar</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
