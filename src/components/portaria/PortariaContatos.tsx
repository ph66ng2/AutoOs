/** Aba Contatos: quem já passou pela portaria, com exclusão a pedido do titular (LGPD). */
import { useEffect, useState } from "react";
import { Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { SkeletonLista } from "@/components/ui/skeleton";
import { ErroDaLista, Marcacoes } from "@/components/portaria/Etiquetas";
import { usePortariaContatos } from "@/hooks/usePortaria";
import { useNotification } from "@/hooks/useNotification";
import { formatarCnpj, formatarMomento, formatarTelefoneWa } from "@/lib/portaria";
import type { PortariaContato } from "@/types";

export function PortariaContatos({ podeExcluir, pedirLiberacao }: { podeExcluir: boolean; pedirLiberacao: () => Promise<boolean> }) {
  const [busca, setBusca] = useState("");
  const [buscaAplicada, setBuscaAplicada] = useState("");
  const [excluindo, setExcluindo] = useState<PortariaContato | null>(null);
  const notificacao = useNotification();

  useEffect(() => {
    const id = window.setTimeout(() => setBuscaAplicada(busca), 300);
    return () => window.clearTimeout(id);
  }, [busca]);

  const { contatos, loading, error, temMais, carregandoMais, carregarMais, excluir, recarregar } = usePortariaContatos(buscaAplicada);

  async function mostrarMais() {
    try {
      await carregarMais();
    } catch (cause) {
      notificacao.error("Triagem WhatsApp", "Carregar mais contatos", cause);
    }
  }

  async function pedirExclusao(contato: PortariaContato) {
    if (!(await pedirLiberacao())) return;
    setExcluindo(contato);
  }

  async function confirmarExclusao(contato: PortariaContato) {
    setExcluindo(null);
    try {
      await excluir(contato.id);
      notificacao.success("Triagem WhatsApp", "Contato excluído da triagem.", "Excluir contato (LGPD)");
    } catch (cause) {
      notificacao.error("Triagem WhatsApp", "Excluir contato (LGPD)", cause);
    }
  }

  return (
    <div className="space-y-4">
      <div className="relative">
        <Search className="absolute left-4 top-1/2 h-4 w-4 -translate-y-1/2 text-muted-foreground" aria-hidden="true" />
        <Input
          aria-label="Buscar contato"
          placeholder="CNPJ, empresa, contato ou WhatsApp"
          value={busca}
          onChange={(evento) => setBusca(evento.target.value)}
          className="h-11 border-transparent bg-muted pl-10"
        />
      </div>

      {error ? (
        <ErroDaLista titulo="Não foi possível carregar os contatos" erro={error} onTentar={() => void recarregar()} />
      ) : loading ? (
        <SkeletonLista itens={4} />
      ) : contatos.length === 0 ? (
        <p className="py-8 text-center text-sm text-muted-foreground">
          {buscaAplicada.trim() ? `Nenhum contato para "${buscaAplicada.trim()}".` : "Nenhum contato salvo pela triagem."}
        </p>
      ) : (
        <div className="space-y-3">
          <ul className="divide-y rounded-xl border" aria-label="Contatos da triagem">
            {contatos.map((contato) => {
              const empresa = contato.razaoSocial ?? contato.nomeFantasia ?? contato.nomeContato ?? "Sem identificação";
              return (
                <li key={contato.id} className="flex flex-wrap items-center gap-3 px-4 py-3">
                  <div className="min-w-0 flex-1 space-y-1">
                    <p className="truncate font-semibold">{empresa}</p>
                    <p className="truncate text-xs text-muted-foreground">
                      {[
                        contato.nomeContato && contato.nomeContato !== empresa ? contato.nomeContato : null,
                        contato.whatsappContato ? formatarTelefoneWa(contato.whatsappContato) : null,
                        contato.cnpj ? formatarCnpj(contato.cnpj) : null,
                        contato.situacaoCnpj,
                        `atualizado ${formatarMomento(contato.atualizadoEm)}`,
                      ].filter(Boolean).join(" · ")}
                    </p>
                    <Marcacoes marcacoes={contato.marcacoes} />
                  </div>
                  {podeExcluir && (
                    <Button variant="outline" size="sm" onClick={() => void pedirExclusao(contato)} aria-label={`Excluir contato ${empresa} (LGPD)`}>
                      Excluir contato (LGPD)
                    </Button>
                  )}
                </li>
              );
            })}
          </ul>
          {temMais && (
            <div className="flex flex-wrap items-center justify-between gap-3">
              <p className="text-sm text-muted-foreground">
                Mostrando os {contatos.length} contatos atualizados mais recentemente. Há mais{buscaAplicada.trim() ? " com essa busca" : ""}.
              </p>
              <Button variant="outline" size="sm" disabled={carregandoMais} aria-busy={carregandoMais || undefined} onClick={() => void mostrarMais()}>
                Carregar mais
              </Button>
            </div>
          )}
        </div>
      )}

      <ConfirmDialog
        open={excluindo !== null}
        onOpenChange={(aberto) => { if (!aberto) setExcluindo(null); }}
        title="Excluir este contato da triagem?"
        description={excluindo
          ? `${excluindo.razaoSocial ?? excluindo.nomeContato ?? "Contato"}${excluindo.cnpj ? ` · ${formatarCnpj(excluindo.cnpj)}` : ""}\nUse a pedido do titular (LGPD). O cadastro do contato (nome, WhatsApp, CNPJ e marcações) é apagado e não dá para desfazer; os atendimentos já registrados ficam só com o número até o prazo de retenção.`
          : undefined}
        confirmLabel="Excluir definitivamente"
        cancelLabel="Cancelar"
        variant="destructive"
        onConfirm={() => { if (excluindo) void confirmarExclusao(excluindo); }}
      />
    </div>
  );
}
