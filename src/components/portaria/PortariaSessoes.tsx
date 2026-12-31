/** Aba Atendimentos: sessões da portaria com filtro por estado, busca e "Encerrar atendimento". */
import { useEffect, useState } from "react";
import { RefreshCw, Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { PilulaFiltro } from "@/components/equipamentos/FiltroDeStatus";
import { EstadoVazio } from "@/components/ui/estado-vazio";
import { Skeleton } from "@/components/ui/skeleton";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { EstadoSessao, ErroDaLista, Marcacoes } from "@/components/portaria/Etiquetas";
import { usePortariaSessoes } from "@/hooks/usePortaria";
import { useNotification } from "@/hooks/useNotification";
import { useEstadoLembrado } from "@/hooks/useEstadoLembrado";
import { FILTROS_ESTADO, formatarCnpj, formatarMomento, formatarTelefoneWa, sessaoAberta } from "@/lib/portaria";
import { cn } from "@/lib/utils";
import type { PortariaSessaoResumo } from "@/types";

const COLUNAS = 6;

export function PortariaSessoes() {
  const [estado, setEstado] = useEstadoLembrado("portaria:estado", "");
  const [busca, setBusca] = useEstadoLembrado("portaria:busca", "");
  const [buscaAplicada, setBuscaAplicada] = useState(busca);
  const [encerrando, setEncerrando] = useState<PortariaSessaoResumo | null>(null);
  const [ocupado, setOcupado] = useState<number | null>(null);
  const notificacao = useNotification();

  // Espera a pessoa parar de digitar para consultar o banco.
  useEffect(() => {
    const id = window.setTimeout(() => setBuscaAplicada(busca), 300);
    return () => window.clearTimeout(id);
  }, [busca]);

  const { sessoes, loading, error, temMais, carregandoMais, carregarMais, encerrar, recarregar } = usePortariaSessoes(estado || null, buscaAplicada);

  async function mostrarMais() {
    try {
      await carregarMais();
    } catch (cause) {
      notificacao.error("Triagem WhatsApp", "Carregar mais atendimentos", cause);
    }
  }

  async function confirmarEncerrar(sessao: PortariaSessaoResumo) {
    setEncerrando(null);
    setOcupado(sessao.id);
    try {
      await encerrar(sessao.id);
      notificacao.success("Triagem WhatsApp", `Atendimento ${sessao.protocolo} encerrado. O bot volta a atender esse número.`, "Encerrar atendimento");
    } catch (cause) {
      notificacao.error("Triagem WhatsApp", "Encerrar atendimento", cause);
    } finally {
      setOcupado(null);
    }
  }

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <div className="relative min-w-[240px] flex-1">
          <Search className="absolute left-4 top-1/2 h-4 w-4 -translate-y-1/2 text-muted-foreground" aria-hidden="true" />
          <Input
            aria-label="Buscar atendimento"
            placeholder="Protocolo, empresa, contato, CNPJ ou telefone"
            value={busca}
            onChange={(evento) => setBusca(evento.target.value)}
            className="h-11 bg-muted pl-10"
          />
        </div>
        <Button variant="outline" size="sm" className="h-11" onClick={() => void recarregar()} aria-label="Atualizar atendimentos">
          <RefreshCw className="h-4 w-4" aria-hidden="true" />
          Atualizar
        </Button>
      </div>

      <div className="flex flex-wrap gap-2" role="group" aria-label="Filtrar por estado">
        {/* Mesmo chip de Clientes e Vendas; sem número porque a portaria não conta por estado. */}
        {FILTROS_ESTADO.map((filtro) => (
          <PilulaFiltro
            key={filtro.rotulo}
            ligado={estado === (filtro.valor ?? "")}
            rotulo={filtro.rotulo}
            onClick={() => setEstado(filtro.valor ?? "")}
          />
        ))}
      </div>

      {error ? (
        <ErroDaLista titulo="Não foi possível carregar os atendimentos" erro={error} onTentar={() => void recarregar()} />
      ) : !loading && sessoes.length === 0 ? (
        <EstadoVazio
          className="py-10"
          titulo="Nenhum atendimento registrado ainda."
          filtrado={Boolean(buscaAplicada.trim() || estado)}
          tituloFiltrado="Nenhum atendimento com esse filtro."
          rotuloLimpar={busca.trim() && !estado ? "Limpar busca" : "Limpar filtros"}
          onLimpar={() => { setBusca(""); setBuscaAplicada(""); setEstado(""); }}
        />
      ) : (
        <div className="overflow-x-auto">
          <Table>
            <TableHeader>
              <TableRow className="hover:bg-transparent">
                <TableHead>Protocolo</TableHead>
                <TableHead>Empresa e contato</TableHead>
                <TableHead>Assunto</TableHead>
                <TableHead>Marcações</TableHead>
                <TableHead>Última atividade</TableHead>
                <TableHead className="text-right"><span className="sr-only">Ações</span></TableHead>
              </TableRow>
            </TableHeader>
            <TableBody aria-busy={loading || undefined}>
              {loading
                ? Array.from({ length: 4 }, (_, linha) => (
                    <TableRow key={`carregando-${linha}`} className="h-16 hover:bg-transparent">
                      {Array.from({ length: COLUNAS }, (__, coluna) => (
                        <TableCell key={coluna}><Skeleton className={cn("h-3 rounded-full", coluna === COLUNAS - 1 ? "ml-auto w-32" : "w-24")} /></TableCell>
                      ))}
                    </TableRow>
                  ))
                : sessoes.map((sessao) => (
                    <LinhaSessao
                      key={sessao.id}
                      sessao={sessao}
                      ocupado={ocupado === sessao.id}
                      onEncerrar={() => setEncerrando(sessao)}
                    />
                  ))}
            </TableBody>
          </Table>
          {!loading && temMais && (
            <div className="flex flex-wrap items-center justify-center gap-3 border-t border-border pt-4">
              <p className="text-sm text-muted-foreground" aria-live="polite">
                Mostrando os {sessoes.length} atendimentos mais recentes. Há mais{buscaAplicada.trim() || estado ? " com esse filtro" : ""}.
              </p>
              <Button variant="outline" size="sm" disabled={carregandoMais} aria-busy={carregandoMais || undefined} onClick={() => void mostrarMais()}>
                Carregar mais
              </Button>
            </div>
          )}
        </div>
      )}

      <ConfirmDialog
        open={encerrando !== null}
        onOpenChange={(aberto) => { if (!aberto) setEncerrando(null); }}
        title={`Encerrar o atendimento ${encerrando?.protocolo ?? ""}?`}
        description="O bot volta a atender esse número na próxima mensagem do cliente."
        confirmLabel="Encerrar atendimento"
        cancelLabel="Cancelar"
        onConfirm={() => { if (encerrando) void confirmarEncerrar(encerrando); }}
      />
    </div>
  );
}

function LinhaSessao({ sessao, ocupado, onEncerrar }: { sessao: PortariaSessaoResumo; ocupado: boolean; onEncerrar: () => void }) {
  const empresa = sessao.razaoSocial ?? sessao.nomePerfil ?? "Sem identificação";
  const contato = sessao.nomeContato && sessao.nomeContato !== empresa ? sessao.nomeContato : null;
  const telefone = formatarTelefoneWa(sessao.whatsappContato ?? sessao.telefoneWa);
  return (
    <TableRow className="h-16 align-top" data-protocolo={sessao.protocolo}>
      <TableCell className="py-3">
        <p className="whitespace-nowrap font-mono text-sm font-semibold">{sessao.protocolo}</p>
        <div className="mt-1"><EstadoSessao estado={sessao.estado} /></div>
      </TableCell>
      <TableCell className="max-w-[280px] py-3">
        <p className="truncate font-semibold">{empresa}</p>
        <p className="truncate text-xs text-muted-foreground">
          {[contato, telefone, sessao.cnpj ? formatarCnpj(sessao.cnpj) : null].filter(Boolean).join(" · ")}
        </p>
        {sessao.reconhecidoAutoos && <p className="text-xs text-muted-foreground">Cliente do AutoOS</p>}
      </TableCell>
      <TableCell className="py-3">
        {sessao.assuntoCodigo ? (
          <>
            <p className="text-sm font-semibold">{sessao.assuntoCodigo}</p>
            {sessao.responsaveis && sessao.responsaveis.length > 0 && (
              <p className="text-xs text-muted-foreground">→ {sessao.responsaveis.join(", ")}</p>
            )}
          </>
        ) : (
          <span className="text-sm text-muted-foreground">—</span>
        )}
        {sessao.problemaDescricao && <p className="mt-1 whitespace-pre-wrap text-xs text-muted-foreground">Problema: {sessao.problemaDescricao}</p>}
      </TableCell>
      <TableCell className="max-w-[260px] py-3"><Marcacoes marcacoes={sessao.marcacoes} /></TableCell>
      <TableCell className="whitespace-nowrap py-3 text-sm text-muted-foreground">
        <p>{formatarMomento(sessao.ultimaEntradaEm)}</p>
        {sessao.pendentes > 0 && <p className="text-xs">{sessao.pendentes} {sessao.pendentes === 1 ? "mensagem na fila" : "mensagens na fila"}</p>}
      </TableCell>
      <TableCell className="py-3 text-right">
        {sessaoAberta(sessao.estado) && (
          <Button variant="outline" size="sm" disabled={ocupado} onClick={onEncerrar} aria-label={`Encerrar atendimento ${sessao.protocolo}`}>
            Encerrar atendimento
          </Button>
        )}
      </TableCell>
    </TableRow>
  );
}
