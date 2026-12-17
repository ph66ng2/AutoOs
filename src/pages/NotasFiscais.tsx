/**
 * Notas fiscais (/notas-fiscais): o financeiro anexa o PDF e/ou o XML das notas e acha depois
 * por número, chave, emitente, cliente ou OS. Os arquivos ficam no armazenamento da empresa;
 * ver docs/NOTAS_FISCAIS.md.
 */
import { useEffect, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { FileText, Lock, Plus, Search } from "lucide-react";
import { PageHeader } from "@/components/PageHeader";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { DateIsoInput } from "@/components/ui/date-iso-input";
import { PaginationControls } from "@/components/ui/pagination-controls";
import { ActionPriorityRow } from "@/components/ui/action-priority-row";
import { Skeleton } from "@/components/ui/skeleton";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { AnexarNotaDialog } from "@/components/notas-fiscais/AnexarNotaDialog";
import { useAcoesNotaFiscal } from "@/components/notas-fiscais/useAcoesNotaFiscal";
import { useNotasFiscais } from "@/hooks/useNotasFiscais";
import { useEstadoLembrado, usePrimeiraPaginaAoFiltrar } from "@/hooks/useEstadoLembrado";
import { useDeslizeDaLista } from "@/hooks/useDeslizeDaLista";
import { useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { classeDestaque } from "@/lib/ao-vivo";
import { formatDatePtBr } from "@/lib/date-utils";
import { podeGerenciarNotas, rotuloTipoDocumento } from "@/lib/notas-fiscais";
import { totalPages } from "@/lib/pagination";
import { formatarDocumento } from "@/lib/validations";
import { formatCurrency } from "@/lib/utils";
import { SENSITIVE_PERMISSIONS } from "@/types";

const COLUNAS = 6;

export default function NotasFiscais() {
  const [busca, setBusca] = useEstadoLembrado("notas-fiscais:busca", "");
  const [de, setDe] = useEstadoLembrado("notas-fiscais:de", "");
  const [ate, setAte] = useEstadoLembrado("notas-fiscais:ate", "");
  const [pagina, setPagina] = useEstadoLembrado("notas-fiscais:pagina", 1);
  const [anexando, setAnexando] = useState(false);
  const { hasPermission, ensureSensitiveAccess } = useSensitiveAccess();
  const podeGerenciar = podeGerenciarNotas(hasPermission);

  const { notas, total, loading, error, destaques, anexar, editar, acrescentarArquivo, excluir, recarregar } = useNotasFiscais({ busca, de, ate, pagina });
  const { acoes, dialogos } = useAcoesNotaFiscal({ podeGerenciar, excluir, editar, acrescentarArquivo });
  const tabelaRef = useRef<HTMLTableSectionElement>(null);
  useDeslizeDaLista(tabelaRef, destaques);

  const paginas = totalPages(total);
  const filtrando = Boolean(busca.trim() || de || ate);
  usePrimeiraPaginaAoFiltrar([busca, de, ate], () => setPagina(1));
  useEffect(() => {
    if (loading) return;
    setPagina((atual) => Math.min(atual, paginas));
  }, [paginas, loading, setPagina]);

  async function abrirAnexar() {
    const liberado = await ensureSensitiveAccess({
      title: "Anexar nota fiscal",
      description: "Informe o PIN para anexar notas fiscais.",
      permission: SENSITIVE_PERMISSIONS.FINANCIAL_ACTIONS,
    });
    if (liberado) setAnexando(true);
  }

  const botaoAnexar = podeGerenciar ? (
    <Button onClick={() => void abrirAnexar()}>
      <Plus className="mr-2 h-4 w-4" aria-hidden="true" />
      Anexar nota
    </Button>
  ) : null;

  const listaVazia = !error && !loading && !filtrando && total === 0;

  return (
    <div className="space-y-secao">
      <PageHeader
        titulo="Notas fiscais"
        descricao={total > 0 ? `${total} ${total === 1 ? "nota" : "notas"}` : undefined}
      >
        {!listaVazia && botaoAnexar}
      </PageHeader>

      {listaVazia ? (
        <Card className="rounded-2xl">
          <CardContent className="flex flex-col items-center px-6 py-16 text-center">
            <span aria-hidden="true" className="mb-4 inline-flex h-11 w-11 items-center justify-center rounded-xl bg-acc-soft text-acc-soft-foreground">
              <FileText className="h-5 w-5" />
            </span>
            <p className="text-lg font-bold">Nenhuma nota fiscal ainda</p>
            <p className="mt-2 max-w-md text-sm text-muted-foreground">Anexe o PDF ou o XML de cada nota para encontrá-la aqui, pela OS ou pelo cliente.</p>
            {botaoAnexar && <div className="mt-6">{botaoAnexar}</div>}
          </CardContent>
        </Card>
      ) : (
        <Card className="rounded-2xl">
          <CardContent className="space-y-4 p-borda">
            {!podeGerenciar && (
              <p className="flex items-center gap-2 rounded-xl bg-muted px-4 py-3 text-sm">
                <Lock className="h-4 w-4 shrink-0" aria-hidden="true" />
                <span>Você pode ver e baixar as notas. Para anexar ou apagar, troque para um perfil com <strong>Ações financeiras</strong>.</span>
              </p>
            )}

            <div className="relative">
              <Search className="absolute left-4 top-1/2 h-4 w-4 -translate-y-1/2 text-muted-foreground" aria-hidden="true" />
              <Input
                aria-label="Buscar nota fiscal"
                placeholder="Número, chave, emitente, cliente ou OS"
                value={busca}
                onChange={(evento) => setBusca(evento.target.value)}
                className="h-11 border-transparent bg-muted pl-10"
              />
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <span className="text-sm text-muted-foreground">Emitidas</span>
              <DateIsoInput aria-label="Emitidas a partir de" value={de} max={ate || undefined} onValueChange={setDe} className="h-10" />
              <span className="text-sm text-muted-foreground" aria-hidden="true">até</span>
              <DateIsoInput aria-label="Emitidas até" value={ate} min={de || undefined} onValueChange={setAte} className="h-10" />
              {(de || ate) && (
                <Button variant="ghost" size="sm" className="text-primary" onClick={() => { setDe(""); setAte(""); }}>
                  Limpar período
                </Button>
              )}
            </div>

            {error ? (
              <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-status-bad/30 bg-status-bad-bg px-4 py-3">
                <div className="text-sm">
                  <p className="font-semibold text-status-bad">Não foi possível carregar as notas fiscais</p>
                  <p className="text-status-bad">{error}</p>
                </div>
                <Button variant="outline" size="sm" className="h-9 bg-card" onClick={() => void recarregar()}>
                  Tentar novamente
                </Button>
              </div>
            ) : !loading && notas.length === 0 ? (
              <div className="py-10 text-center">
                <p className="text-sm font-semibold">{busca.trim() ? `Nenhuma nota para "${busca.trim()}"` : "Nenhuma nota neste período"}</p>
                <Button variant="ghost" size="sm" className="mt-3 text-primary" onClick={() => { setBusca(""); setDe(""); setAte(""); }}>
                  Ver todas
                </Button>
              </div>
            ) : (
              <>
                <div className="overflow-x-auto">
                  <Table>
                    <TableHeader>
                      <TableRow className="hover:bg-transparent">
                        <TableHead>Nota</TableHead>
                        <TableHead>Emitente</TableHead>
                        <TableHead>OS e cliente</TableHead>
                        <TableHead>Arquivos</TableHead>
                        <TableHead className="text-right">Valor</TableHead>
                        <TableHead className="text-right"><span className="sr-only">Ações</span></TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody ref={tabelaRef} aria-busy={loading || undefined}>
                      {loading
                        ? Array.from({ length: 4 }, (_, linha) => (
                            <TableRow key={`carregando-${linha}`} className="h-14 hover:bg-transparent">
                              {Array.from({ length: COLUNAS }, (__, coluna) => (
                                <TableCell key={coluna}>
                                  <Skeleton className={`h-3 rounded-full ${coluna === COLUNAS - 1 ? "ml-auto w-44" : coluna === 4 ? "ml-auto w-16" : "w-24"}`} />
                                </TableCell>
                              ))}
                            </TableRow>
                          ))
                        : notas.map((nota) => {
                            const { primary, overflow } = acoes(nota);
                            return (
                              <TableRow key={nota.id} data-chave-ao-vivo={nota.id} className={`h-14 transition-colors duration-lenta ${classeDestaque(destaques.get(nota.id))}`}>
                                <TableCell>
                                  <p className="whitespace-nowrap font-semibold">
                                    {rotuloTipoDocumento(nota.tipo_documento)} <span className="font-mono">{nota.numero ?? "—"}{nota.serie ? `-${nota.serie}` : ""}</span>
                                  </p>
                                  <p className="text-xs text-muted-foreground">{formatDatePtBr(nota.data_emissao)}</p>
                                </TableCell>
                                <TableCell className="max-w-[260px]">
                                  <p className="truncate font-semibold">{nota.emitente_nome ?? "—"}</p>
                                  {nota.emitente_documento && <p className="font-mono text-xs text-muted-foreground">{formatarDocumento(nota.emitente_documento)}</p>}
                                </TableCell>
                                <TableCell className="max-w-[260px]">
                                  {nota.equipamento_id ? (
                                    <Link to={`/equipamentos/${nota.equipamento_id}`} className="block truncate text-sm font-semibold text-primary hover:underline">
                                      {nota.equipamento_resumo ?? `OS #${nota.equipamento_id}`}
                                    </Link>
                                  ) : null}
                                  <p className="truncate text-sm text-muted-foreground">{nota.cliente_nome ?? (nota.equipamento_id ? "" : "—")}</p>
                                </TableCell>
                                <TableCell className="whitespace-nowrap text-sm text-muted-foreground">
                                  {nota.arquivos.map((arquivo) => arquivo.tipo).join(" · ")}
                                </TableCell>
                                <TableCell className="whitespace-nowrap text-right font-semibold tabular-nums">
                                  {nota.valor_total != null ? formatCurrency(nota.valor_total) : "—"}
                                </TableCell>
                                <TableCell className="text-right">
                                  <ActionPriorityRow acaoDaLinha menuTitulo={`${rotuloTipoDocumento(nota.tipo_documento)} ${nota.numero ?? ""}`} primary={primary} overflow={overflow} />
                                </TableCell>
                              </TableRow>
                            );
                          })}
                    </TableBody>
                  </Table>
                </div>
                <PaginationControls
                  page={Math.min(pagina, paginas)}
                  totalPages={paginas}
                  onPageChange={setPagina}
                  label="Páginas das notas fiscais"
                  totalItems={total}
                />
              </>
            )}
          </CardContent>
        </Card>
      )}

      <AnexarNotaDialog open={anexando} onOpenChange={setAnexando} onAnexar={anexar} />
      {dialogos}
    </div>
  );
}
