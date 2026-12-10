import { useEffect, useId, useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { ArrowLeft, ChevronDown, Plus, Printer, RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { ErrorAlert } from "@/components/ui/error-alert";
import { PageHeader } from "@/components/PageHeader";
import { StatusBadge } from "@/pages/equipamentos/EquipamentosStatusBadge";
import { useHistoricoEquipamentosCliente, usePassagensHistoricoCliente } from "@/hooks/useHistoricoEquipamentosCliente";
import type { AparelhoHistorico } from "@/types";
import { formatDatePtBr } from "@/lib/date-utils";
import { cn } from "@/lib/utils";
import { CarregandoSkeleton, SkeletonLista } from "@/components/ui/skeleton";
import { Input } from "@/components/ui/input";
import { PaginationControls } from "@/components/ui/pagination-controls";
import { useEstadoLembrado } from "@/hooks/useEstadoLembrado";
import { SensitiveRoute, useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { totalPages } from "@/lib/pagination";

const formatoMovimentacao = new Intl.DateTimeFormat("pt-BR", { timeZone: "America/Bahia" });

const COLUNAS = "md:grid md:grid-cols-[minmax(0,1fr)_6.5rem_7.5rem_9.5rem_11rem_1.25rem] md:items-center md:gap-4";

/** atualizado_em vem do PostgreSQL como texto ("2026-11-16 15:30:00.12+00"); data só, no fuso de Salvador. */
function dataDaMovimentacao(valor: string): string {
  if (valor.length <= 10) return formatDatePtBr(valor, "—");
  const instante = new Date(valor.replace(" ", "T").replace(/([+-]\d{2})$/, "$1:00"));
  return Number.isNaN(instante.getTime())
    ? formatDatePtBr(valor.slice(0, 10), "—")
    : formatoMovimentacao.format(instante);
}

function plural(n: number, um: string, varios: string) {
  return `${n} ${n === 1 ? um : varios}`;
}

/** Todos os aparelhos que o cliente já trouxe, com quantas vezes cada um passou pela assistência. */
export default function ClienteEquipamentos() {
  const { id } = useParams();
  const numero = id && /^\d+$/.test(id) ? Number(id) : 0;
  const clienteId = numero > 0 && numero <= 2147483647 ? numero : null;
  const { status } = useSensitiveAccess();
  const sessao = `${status?.active_empresa_id}:${status?.active_profile_id}`;

  return (
    <SensitiveRoute title="Equipamentos do cliente" description="Desbloqueie a sessão para consultar o histórico.">
      <HistoricoCliente key={`${sessao}:${clienteId}`} clienteId={clienteId} sessao={sessao} />
    </SensitiveRoute>
  );
}

function HistoricoCliente({ clienteId, sessao }: { clienteId: number | null; sessao: string }) {
  const navigate = useNavigate();
  const [pagina, setPagina] = useEstadoLembrado(`historico:${sessao}:${clienteId}:pagina`, 1);
  const [busca, setBusca] = useEstadoLembrado(`historico:${sessao}:${clienteId}:busca`, "");
  const [buscaAplicada, setBuscaAplicada] = useState(busca.trim());
  const { dados, loading, error, recarregar } = useHistoricoEquipamentosCliente(clienteId, pagina, buscaAplicada);
  const [abertos, setAbertos] = useState<Set<string>>(new Set());

  useEffect(() => {
    if (busca.trim() === buscaAplicada) return;
    const timer = window.setTimeout(() => {
      setPagina(1);
      setBuscaAplicada(busca.trim());
    }, 250);
    return () => window.clearTimeout(timer);
  }, [busca, buscaAplicada, setPagina]);

  function alternar(chave: string) {
    setAbertos((atual) => {
      const proximo = new Set(atual);
      if (proximo.has(chave)) proximo.delete(chave);
      else proximo.add(chave);
      return proximo;
    });
  }

  return (
    <div className="space-y-secao">
      <Button variant="ghost" size="sm" className="-ml-2 h-8 gap-1.5 px-2 text-muted-foreground" onClick={() => navigate("/clientes")}>
        <ArrowLeft className="h-4 w-4" aria-hidden="true" />
        Clientes
      </Button>

      <PageHeader
        titulo={dados ? `Equipamentos de ${dados.nome}` : "Equipamentos do cliente"}
        descricao={dados ? `${plural(dados.total_aparelhos, "equipamento", "equipamentos")} · ${plural(dados.total_os, "passagem", "passagens")} pela assistência · ${plural(dados.total_servicos, "serviço feito", "serviços feitos")}` : undefined}
      >
        <div className="flex items-center gap-2">
          <Button variant="outline" size="icon" className="h-10 w-10" aria-label="Atualizar" onClick={() => void recarregar()}>
            <RefreshCw className="h-4 w-4" />
          </Button>
          {clienteId != null && (
            <Button onClick={() => navigate("/equipamentos/nova", { state: { origem: `/clientes/${clienteId}/equipamentos`, clienteId } })}>
              <Plus className="mr-2 h-4 w-4" aria-hidden="true" />
              Nova entrada
            </Button>
          )}
        </div>
      </PageHeader>

      {clienteId != null && (
        <Input
          type="search"
          aria-label="Buscar no histórico"
          placeholder="Buscar por marca, modelo, série ou OS"
          className="max-w-sm"
          value={busca}
          onChange={(event) => setBusca(event.target.value)}
        />
      )}

      {error && <ErrorAlert variant="error" context="Equipamentos do cliente" message={error} action="Carregar" />}

      <Card>
        <CardContent className="p-0">
          {loading ? (
            <CarregandoSkeleton rotulo="Carregando equipamentos" className="p-4"><SkeletonLista itens={4} /></CarregandoSkeleton>
          ) : !dados || clienteId == null || dados.aparelhos.length === 0 ? (
            !error && (
              <div className="py-12 text-center text-muted-foreground">
                <Printer className="mx-auto mb-4 h-14 w-14 opacity-20" aria-hidden="true" />
                <p className="font-medium">{dados?.total_aparelhos ? "Nenhum equipamento encontrado" : "Este cliente ainda não trouxe equipamentos"}</p>
              </div>
            )
          ) : (
            <>
              <div className={cn("hidden border-b px-5 py-3 text-xs font-semibold text-muted-foreground", COLUNAS)}>
                <span>Equipamento</span>
                <span className="text-right" title="Quantas OS o aparelho já teve">Passagens</span>
                <span className="text-right" title="OS que chegaram a Pronto: manutenção concluída">Serviços feitos</span>
                <span title="Última alteração em qualquer OS do aparelho">Última movimentação</span>
                <span>Situação</span>
                <span />
              </div>
              <ul className="divide-y">
                {dados.aparelhos.map((aparelho) => (
                  <LinhaAparelho
                    key={aparelho.chave}
                    aparelho={aparelho}
                    clienteId={clienteId}
                    aberto={abertos.has(aparelho.chave)}
                    onAlternar={() => alternar(aparelho.chave)}
                    onAbrirOs={(osId) => navigate(`/equipamentos/${osId}`)}
                  />
                ))}
              </ul>
              <PaginationControls
                className="border-t px-5 pt-3"
                label="Páginas de equipamentos"
                page={dados.pagina}
                totalPages={totalPages(dados.total_filtrado, dados.por_pagina)}
                totalItems={dados.total_filtrado}
                pageSize={dados.por_pagina}
                onPageChange={setPagina}
              />
            </>
          )}
        </CardContent>
      </Card>
    </div>
  );
}

function LinhaAparelho({
  aparelho,
  clienteId,
  aberto,
  onAlternar,
  onAbrirOs,
}: {
  aparelho: AparelhoHistorico;
  clienteId: number;
  aberto: boolean;
  onAlternar: () => void;
  onAbrirOs: (osId: number) => void;
}) {
  const [pagina, setPagina] = useState(1);
  const painelId = useId();
  return (
    <li>
      <button
        type="button"
        aria-expanded={aberto}
        aria-controls={painelId}
        onClick={onAlternar}
        className={cn("flex w-full flex-wrap items-center gap-x-4 gap-y-2 px-5 py-3.5 text-left transition-colors duration-rapida hover:bg-muted/60", COLUNAS)}
      >
        <span className="min-w-0 basis-full md:basis-auto">
          <span className="block truncate text-sm font-semibold">{aparelho.marca} {aparelho.modelo}</span>
          <span className="block truncate font-mono text-xs text-muted-foreground">{aparelho.serial || "sem número de série"}</span>
        </span>
        <span className="text-sm tabular-nums md:text-right">
          <span className="font-semibold">{aparelho.passagens}</span>
          <span className="text-muted-foreground md:hidden"> {aparelho.passagens === 1 ? "passagem" : "passagens"}</span>
        </span>
        <span className="text-sm tabular-nums md:text-right">
          <span className="font-semibold">{aparelho.servicos_feitos}</span>
          <span className="text-muted-foreground md:hidden"> {aparelho.servicos_feitos === 1 ? "serviço feito" : "serviços feitos"}</span>
        </span>
        <span className="text-sm tabular-nums text-muted-foreground">{dataDaMovimentacao(aparelho.ultima_movimentacao)}</span>
        <span><StatusBadge status={aparelho.status_atual} /></span>
        <ChevronDown
          aria-hidden="true"
          className={cn("ml-auto h-4 w-4 shrink-0 text-muted-foreground transition-transform duration-padrao ease-saida md:ml-0", aberto && "rotate-180")}
        />
      </button>
      {aberto && (
        <div id={painelId} className="bg-muted/40 px-5 py-3">
          <PassagensAparelho
            clienteId={clienteId}
            chave={aparelho.chave}
            pagina={pagina}
            onTrocarPagina={setPagina}
            onAbrirOs={onAbrirOs}
          />
        </div>
      )}
    </li>
  );
}

function PassagensAparelho({ clienteId, chave, pagina, onTrocarPagina, onAbrirOs }: {
  clienteId: number;
  chave: string;
  pagina: number;
  onTrocarPagina: (pagina: number) => void;
  onAbrirOs: (osId: number) => void;
}) {
  const { dados, loading, error, recarregar } = usePassagensHistoricoCliente(clienteId, chave, pagina);
  if (loading) return <CarregandoSkeleton rotulo="Carregando passagens"><SkeletonLista itens={2} /></CarregandoSkeleton>;
  if (error) return (
    <>
      <ErrorAlert variant="error" context="Passagens" message={error} action="Carregar" />
      <Button variant="outline" size="sm" onClick={() => void recarregar()}>Tentar novamente</Button>
    </>
  );
  if (!dados?.total) return <p className="text-sm text-muted-foreground">Nenhuma passagem encontrada</p>;

  return (
    <>
      <ol className="space-y-1.5">
        {dados.passagens.map((os) => (
          <li key={os.id}>
            <button
              type="button"
              onClick={() => onAbrirOs(os.id)}
              className="flex w-full flex-wrap items-center gap-x-4 gap-y-1 rounded-lg bg-card px-3 py-2.5 text-left text-sm transition-colors duration-rapida hover:bg-background"
            >
              <span className="w-16 font-semibold tabular-nums">OS {os.id}</span>
              <span className="w-56 whitespace-nowrap tabular-nums text-muted-foreground">
                {formatDatePtBr(os.data_entrada, "—")}
                {os.data_saida ? ` → ${formatDatePtBr(os.data_saida, "")}` : ""}
              </span>
              <StatusBadge status={os.status} />
              {os.defeito_relatado && <span className="min-w-0 flex-1 truncate text-muted-foreground">{os.defeito_relatado}</span>}
            </button>
          </li>
        ))}
      </ol>
      <PaginationControls
        className="pt-3"
        label="Páginas de passagens"
        page={dados.pagina}
        totalPages={totalPages(dados.total, dados.por_pagina)}
        totalItems={dados.total}
        pageSize={dados.por_pagina}
        onPageChange={onTrocarPagina}
      />
    </>
  );
}
