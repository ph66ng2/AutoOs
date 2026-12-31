/** Aba Concorrentes: CNPJs que a portaria marca como CONCORRENTE. Só a equipe vê. */
import { useState, type FormEvent } from "react";
import { mascararCnpj, tipoDocumento } from "@/lib/documento";
import { EyeOff, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { SkeletonLista } from "@/components/ui/skeleton";
import { ErroDaLista } from "@/components/portaria/Etiquetas";
import { usePortariaConcorrentes } from "@/hooks/usePortaria";
import { useAvisoAoSair } from "@/hooks/useAvisoAoSair";
import { useNotification } from "@/hooks/useNotification";
import { formatarCnpj } from "@/lib/portaria";
import type { PortariaConcorrente } from "@/types";

export function PortariaConcorrentes({ podeEditar }: { podeEditar: boolean }) {
  const { concorrentes, loading, error, adicionar, remover, recarregar } = usePortariaConcorrentes();
  const [cnpj, setCnpj] = useState("");
  const [nome, setNome] = useState("");
  const [observacao, setObservacao] = useState("");
  const [salvando, setSalvando] = useState(false);
  const [erroForm, setErroForm] = useState<string | null>(null);
  const [removendo, setRemovendo] = useState<PortariaConcorrente | null>(null);
  const notificacao = useNotification();

  // Campos digitados e ainda não adicionados: dentro do escopo da página, só informa; trocar de
  // aba, menu e voltar perguntam antes de descartar.
  const sujo = podeEditar && (cnpj.trim() !== "" || nome.trim() !== "" || observacao.trim() !== "");
  useAvisoAoSair(sujo);

  async function enviar(evento: FormEvent) {
    evento.preventDefault();
    if (tipoDocumento(cnpj) !== "CNPJ") {
      setErroForm("Informe as 14 posições do CNPJ (pode ter letras).");
      return;
    }
    setSalvando(true);
    setErroForm(null);
    try {
      await adicionar(cnpj, nome.trim() || null, observacao.trim() || null);
      notificacao.success("Triagem WhatsApp", "Concorrente adicionado.", "Adicionar concorrente");
      setCnpj("");
      setNome("");
      setObservacao("");
    } catch (cause) {
      setErroForm(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setSalvando(false);
    }
  }

  async function confirmarRemover(item: PortariaConcorrente) {
    setRemovendo(null);
    try {
      await remover(item.id);
      notificacao.success("Triagem WhatsApp", `${item.nome ?? formatarCnpj(item.cnpj)} saiu da lista de concorrentes.`, "Remover concorrente");
    } catch (cause) {
      notificacao.error("Triagem WhatsApp", "Remover concorrente", cause);
    }
  }

  return (
    <div className="space-y-6">
      <p className="flex items-center gap-2 text-sm text-muted-foreground">
        <EyeOff className="h-4 w-4 shrink-0" aria-hidden="true" />
        Só a equipe vê esta lista e a marcação. O cliente nunca é avisado.
      </p>

      {podeEditar && (
        <form onSubmit={(evento) => void enviar(evento)} className="grid gap-3 rounded-xl border p-4 sm:grid-cols-[180px_1fr_1fr_auto] sm:items-end" aria-label="Adicionar concorrente">
          <div className="space-y-2">
            <Label htmlFor="concorrente-cnpj">CNPJ</Label>
            <Input id="concorrente-cnpj" autoCapitalize="characters" value={cnpj} onChange={(e) => setCnpj(mascararCnpj(e.target.value))} placeholder="00.000.000/0000-00" />
          </div>
          <div className="space-y-2">
            <Label htmlFor="concorrente-nome">Nome (opcional)</Label>
            <Input id="concorrente-nome" value={nome} onChange={(e) => setNome(e.target.value)} />
          </div>
          <div className="space-y-2">
            <Label htmlFor="concorrente-observacao">Observação (opcional)</Label>
            <Input id="concorrente-observacao" value={observacao} onChange={(e) => setObservacao(e.target.value)} />
          </div>
          <Button type="submit" disabled={salvando}>Adicionar</Button>
          {erroForm && <p role="alert" className="text-sm text-destructive sm:col-span-4">{erroForm}</p>}
        </form>
      )}

      {error ? (
        <ErroDaLista titulo="Não foi possível carregar os concorrentes" erro={error} onTentar={() => void recarregar()} />
      ) : loading ? (
        <SkeletonLista itens={3} />
      ) : concorrentes.length === 0 ? (
        <p className="py-8 text-center text-sm text-muted-foreground">Nenhum concorrente marcado.</p>
      ) : (
        <ul className="divide-y rounded-xl border" aria-label="Concorrentes">
          {concorrentes.map((item) => (
            <li key={item.id} className="flex items-center gap-3 px-4 py-3">
              <div className="min-w-0 flex-1">
                <p className="truncate font-semibold">{item.nome ?? "Sem nome"}</p>
                <p className="truncate text-xs text-muted-foreground">
                  <span className="font-mono">{formatarCnpj(item.cnpj)}</span>{item.observacao ? ` · ${item.observacao}` : ""}
                </p>
              </div>
              {podeEditar && (
                <Button variant="ghost" size="sm" onClick={() => setRemovendo(item)} aria-label={`Remover concorrente ${formatarCnpj(item.cnpj)}`}>
                  <Trash2 className="mr-2 h-4 w-4" aria-hidden="true" /> Remover
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}

      <ConfirmDialog
        open={removendo !== null}
        onOpenChange={(aberto) => { if (!aberto) setRemovendo(null); }}
        title="Remover da lista de concorrentes?"
        description={removendo ? `${removendo.nome ?? "Sem nome"} · ${formatarCnpj(removendo.cnpj)}\nAs próximas conversas desse CNPJ não levam mais a marcação.` : undefined}
        confirmLabel="Remover"
        cancelLabel="Cancelar"
        variant="destructive"
        onConfirm={() => { if (removendo) void confirmarRemover(removendo); }}
      />
    </div>
  );
}
