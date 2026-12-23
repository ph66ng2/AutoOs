/** Aba Assuntos: o menu da portaria (lista interativa do WhatsApp) e quem recebe cada assunto. */
import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Pencil } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Skeleton } from "@/components/ui/skeleton";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { ErroDaLista } from "@/components/portaria/Etiquetas";
import { usePortariaAssuntos } from "@/hooks/usePortaria";
import { useNotification } from "@/hooks/useNotification";
import { useAvisoAoSair } from "@/hooks/useAvisoAoSair";
import {
  LIMITE_DESCRICAO_ASSUNTO,
  LIMITE_NOME_WHATSAPP_ENCAMINHAMENTO,
  LIMITE_ROTULO_ASSUNTO,
  formatarTelefoneWhatsapp,
  lerResponsaveis,
  normalizarTelefoneWhatsappEncaminhamento,
} from "@/lib/portaria";
import { cn } from "@/lib/utils";
import type { PortariaAssunto } from "@/types";

function ehConflito(mensagem: string): boolean {
  return mensagem.includes("Conflito de concorrência");
}

export function PortariaAssuntos({ podeEditar }: { podeEditar: boolean }) {
  const { assuntos, loading, error, salvar, recarregar } = usePortariaAssuntos();
  const [editando, setEditando] = useState<PortariaAssunto | null>(null);
  const [sincronizarEdicao, setSincronizarEdicao] = useState(false);

  // Conflito ao salvar: relê a lista e reabre o formulário com a versão atual do assunto.
  const recarregarEdicao = useCallback(async () => {
    await recarregar({ silencioso: true });
    setSincronizarEdicao(true);
  }, [recarregar]);

  useEffect(() => {
    if (!sincronizarEdicao) return;
    setSincronizarEdicao(false);
    setEditando((atual) => (atual ? assuntos.find((a) => a.codigo === atual.codigo) ?? null : null));
  }, [assuntos, sincronizarEdicao]);

  if (error) return <ErroDaLista titulo="Não foi possível carregar os assuntos" erro={error} onTentar={() => void recarregar()} />;

  return (
    <div className="space-y-4">
      <p className="text-sm text-muted-foreground">
        Cada assunto vira uma linha do menu no WhatsApp: o rótulo é o título (até {LIMITE_ROTULO_ASSUNTO} caracteres) e a descrição, a linha de baixo.
      </p>
      {!loading && assuntos.length === 0 ? (
        <p className="py-10 text-center text-sm text-muted-foreground">Os assuntos aparecem quando a triagem for configurada.</p>
      ) : (
        <div className="overflow-x-auto">
          <Table>
            <TableHeader>
              <TableRow className="hover:bg-transparent">
                <TableHead className="w-14">Ordem</TableHead>
                <TableHead>Assunto</TableHead>
                <TableHead>Responsáveis</TableHead>
                <TableHead>Encaminhamento WhatsApp</TableHead>
                <TableHead>Situação</TableHead>
                <TableHead className="text-right"><span className="sr-only">Ações</span></TableHead>
              </TableRow>
            </TableHeader>
            <TableBody aria-busy={loading || undefined}>
              {loading
                ? Array.from({ length: 4 }, (_, linha) => (
                    <TableRow key={`carregando-${linha}`} className="h-14 hover:bg-transparent">
                      {Array.from({ length: 6 }, (__, coluna) => (
                        <TableCell key={coluna}><Skeleton className={cn("h-3 rounded-full", coluna === 0 ? "w-6" : "w-24")} /></TableCell>
                      ))}
                    </TableRow>
                  ))
                : assuntos.map((assunto) => (
                    <TableRow key={assunto.id} className={cn("h-14", !assunto.ativo && "opacity-70")}>
                      <TableCell className="tabular-nums text-muted-foreground">{assunto.ordem}</TableCell>
                      <TableCell>
                        <p className="font-semibold">{assunto.rotulo}</p>
                        <p className="text-xs text-muted-foreground">
                          <span className="font-mono">{assunto.codigo}</span>{assunto.descricao ? ` · ${assunto.descricao}` : ""}
                        </p>
                      </TableCell>
                      <TableCell className="text-sm">{assunto.responsaveis.join(", ") || "—"}</TableCell>
                      <TableCell className="text-sm">
                        {assunto.whatsappEncaminhamentoTelefone ? (
                          <div>
                            <p className="font-medium">{assunto.whatsappEncaminhamentoNome || "Contato WhatsApp"}</p>
                            <p className="font-mono text-xs text-muted-foreground">{formatarTelefoneWhatsapp(assunto.whatsappEncaminhamentoTelefone)}</p>
                          </div>
                        ) : (
                          <span className="text-muted-foreground">{assunto.whatsappEncaminhamentoNome ? `${assunto.whatsappEncaminhamentoNome} (sem número)` : "—"}</span>
                        )}
                      </TableCell>
                      <TableCell className="text-sm text-muted-foreground">{assunto.ativo ? "No menu" : "Fora do menu"}</TableCell>
                      <TableCell className="text-right">
                        {podeEditar && (
                          <Button variant="ghost" size="sm" onClick={() => setEditando(assunto)} aria-label={`Editar assunto ${assunto.rotulo}`}>
                            <Pencil className="mr-2 h-4 w-4" aria-hidden="true" /> Editar
                          </Button>
                        )}
                      </TableCell>
                    </TableRow>
                  ))}
            </TableBody>
          </Table>
        </div>
      )}
      <EditarAssuntoDialog assunto={editando} onFechar={() => setEditando(null)} onSalvar={salvar} onRecarregar={recarregarEdicao} />
    </div>
  );
}

function EditarAssuntoDialog({
  assunto,
  onFechar,
  onSalvar,
  onRecarregar,
}: {
  assunto: PortariaAssunto | null;
  onFechar: () => void;
  onSalvar: ReturnType<typeof usePortariaAssuntos>["salvar"];
  onRecarregar: () => Promise<void>;
}) {
  const [rotulo, setRotulo] = useState("");
  const [descricao, setDescricao] = useState("");
  const [responsaveis, setResponsaveis] = useState("");
  const [whatsappNome, setWhatsappNome] = useState("");
  const [whatsappTelefone, setWhatsappTelefone] = useState("");
  const [ordem, setOrdem] = useState("1");
  const [ativo, setAtivo] = useState(true);
  const [salvando, setSalvando] = useState(false);
  const [erro, setErro] = useState<string | null>(null);
  const notificacao = useNotification();

  useEffect(() => {
    if (!assunto) return;
    setRotulo(assunto.rotulo);
    setDescricao(assunto.descricao ?? "");
    setResponsaveis(assunto.responsaveis.join(", "));
    setWhatsappNome(assunto.whatsappEncaminhamentoNome ?? "");
    setWhatsappTelefone(assunto.whatsappEncaminhamentoTelefone ?? "");
    setOrdem(String(assunto.ordem));
    setAtivo(assunto.ativo);
    setErro(null);
  }, [assunto]);

  const sujo = Boolean(assunto) && (
    rotulo !== assunto!.rotulo ||
    descricao !== (assunto!.descricao ?? "") ||
    responsaveis !== assunto!.responsaveis.join(", ") ||
    whatsappNome !== (assunto!.whatsappEncaminhamentoNome ?? "") ||
    whatsappTelefone !== (assunto!.whatsappEncaminhamentoTelefone ?? "") ||
    ordem !== String(assunto!.ordem) ||
    ativo !== assunto!.ativo
  );
  useAvisoAoSair(sujo);

  const rotuloLimpo = rotulo.trim();
  const whatsappNomeLimpo = whatsappNome.trim();
  const telefoneNormalizado = normalizarTelefoneWhatsappEncaminhamento(whatsappTelefone);
  const ordemNumero = Number(ordem);
  const invalido = !rotuloLimpo
    ? "Informe o rótulo."
    : rotuloLimpo.length > LIMITE_ROTULO_ASSUNTO
      ? `O rótulo tem no máximo ${LIMITE_ROTULO_ASSUNTO} caracteres.`
      : descricao.trim().length > LIMITE_DESCRICAO_ASSUNTO
        ? `A descrição tem no máximo ${LIMITE_DESCRICAO_ASSUNTO} caracteres.`
        : whatsappNomeLimpo.length > LIMITE_NOME_WHATSAPP_ENCAMINHAMENTO
          ? `O nome do contato WhatsApp tem no máximo ${LIMITE_NOME_WHATSAPP_ENCAMINHAMENTO} caracteres.`
          : telefoneNormalizado.erro
            ? telefoneNormalizado.erro
            : !Number.isInteger(ordemNumero) || ordemNumero < 0
              ? "A ordem é um número inteiro."
              : null;

  async function enviar(evento: FormEvent) {
    evento.preventDefault();
    if (!assunto || invalido) {
      setErro(invalido);
      return;
    }
    setSalvando(true);
    setErro(null);
    try {
      await onSalvar({
        codigo: assunto.codigo,
        rotulo: rotuloLimpo,
        descricao: descricao.trim() || null,
        responsaveis: lerResponsaveis(responsaveis),
        whatsappEncaminhamentoNome: whatsappNomeLimpo || null,
        whatsappEncaminhamentoTelefone: telefoneNormalizado.valor,
        ordem: ordemNumero,
        ativo,
        esperadoAtualizadoEm: assunto.atualizadoEm ?? null,
      });
      notificacao.success("Triagem WhatsApp", `Assunto "${rotuloLimpo}" salvo.`, "Salvar assunto");
      onFechar();
    } catch (cause) {
      setErro(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setSalvando(false);
    }
  }

  return (
    <Dialog open={assunto !== null} onOpenChange={(aberto) => { if (!aberto) onFechar(); }}>
      <DialogContent tamanho="p">
        <form onSubmit={(evento) => void enviar(evento)} className="space-y-4">
          <DialogHeader>
            <DialogTitle>Editar assunto</DialogTitle>
            <DialogDescription className="font-mono">{assunto?.codigo}</DialogDescription>
          </DialogHeader>
          <Contador id="assunto-rotulo" rotulo="Rótulo" valor={rotulo} limite={LIMITE_ROTULO_ASSUNTO} onChange={setRotulo} />
          <Contador id="assunto-descricao" rotulo="Descrição (opcional)" valor={descricao} limite={LIMITE_DESCRICAO_ASSUNTO} onChange={setDescricao} />
          <div className="space-y-2">
            <Label htmlFor="assunto-responsaveis">Responsáveis</Label>
            <Input id="assunto-responsaveis" value={responsaveis} onChange={(e) => setResponsaveis(e.target.value)} placeholder="Separe os nomes por vírgula" />
          </div>
          <div className="grid gap-3 sm:grid-cols-2">
            <div className="space-y-2">
              <Label htmlFor="assunto-whatsapp-nome">Nome do contato WhatsApp (opcional)</Label>
              <Input
                id="assunto-whatsapp-nome"
                value={whatsappNome}
                maxLength={LIMITE_NOME_WHATSAPP_ENCAMINHAMENTO + 10}
                onChange={(e) => setWhatsappNome(e.target.value)}
                placeholder="Ex.: Aline BMI, Suporte BMI"
              />
            </div>
            <div className="space-y-2">
              <Label htmlFor="assunto-whatsapp-telefone">WhatsApp de encaminhamento (opcional)</Label>
              <Input
                id="assunto-whatsapp-telefone"
                value={whatsappTelefone}
                onChange={(e) => setWhatsappTelefone(e.target.value)}
                placeholder="Ex.: 5571984214556"
                className="font-mono"
                aria-invalid={Boolean(telefoneNormalizado.erro) || undefined}
              />
            </div>
          </div>
          <p className="text-xs text-muted-foreground">
            Quando preenchido, o BMIBOT envia o cartão de contato nativo e o link wa.me com o protocolo para esse WhatsApp.
          </p>
          <div className="flex items-end gap-4">
            <div className="w-24 space-y-2">
              <Label htmlFor="assunto-ordem">Ordem</Label>
              <Input id="assunto-ordem" type="number" min={0} value={ordem} onChange={(e) => setOrdem(e.target.value)} />
            </div>
            <div className="flex h-10 items-center gap-2">
              <Switch id="assunto-ativo" label="Mostrar no menu" checked={ativo} onCheckedChange={setAtivo} />
              <Label htmlFor="assunto-ativo">Mostrar no menu</Label>
            </div>
          </div>
          {erro && (
            <div role="alert" className="flex flex-wrap items-center gap-3 text-sm text-destructive">
              <span>{erro}</span>
              {ehConflito(erro) && (
                <Button type="button" variant="outline" size="sm" onClick={() => { setErro(null); void onRecarregar(); }}>
                  Recarregar assunto
                </Button>
              )}
            </div>
          )}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onFechar}>Cancelar</Button>
            <Button type="submit" disabled={salvando || Boolean(invalido)}>Salvar</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function Contador({ id, rotulo, valor, limite, onChange }: { id: string; rotulo: string; valor: string; limite: number; onChange: (v: string) => void }) {
  const excedeu = valor.trim().length > limite;
  return (
    <div className="space-y-2">
      <div className="flex items-baseline justify-between">
        <Label htmlFor={id}>{rotulo}</Label>
        <span className={cn("text-xs tabular-nums", excedeu ? "text-destructive" : "text-muted-foreground")} aria-live="polite">
          {valor.trim().length}/{limite}
        </span>
      </div>
      <Input id={id} value={valor} maxLength={limite + 10} aria-invalid={excedeu || undefined} onChange={(e) => onChange(e.target.value)} />
    </div>
  );
}
