import { useEffect, useRef, useState } from "react";
import { FileCode2, FileText, Info, Loader2, Upload } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Dialog, DialogBody, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { arquivoEmBase64, listarCampos, MAX_BYTES_NOTA, rotuloNota, tamanhoLegivel, tipoDoArquivo, type TipoArquivoNota } from "@/lib/notas-fiscais";
import { cn } from "@/lib/utils";
import type { ArquivoDaNotaInput, NotaFiscal, ResultadoArquivoNota } from "@/types";

export interface AlvoArquivoNota {
  nota: NotaFiscal;
  tipo: TipoArquivoNota;
  /** A nota já tem um arquivo deste tipo: o novo substitui. */
  substituir: boolean;
}

type Resposta = { sucesso: true; valor: ResultadoArquivoNota } | { sucesso: false; erro: string };

interface ArquivoDaNotaDialogProps {
  alvo: AlvoArquivoNota | null;
  onOpenChange: (open: boolean) => void;
  onEnviar: (input: ArquivoDaNotaInput) => Promise<Resposta>;
}

function explicacao({ tipo, substituir }: AlvoArquivoNota): string {
  if (tipo === "PDF") {
    return substituir ? "O PDF atual é substituído por este. Os dados da nota não mudam." : "O PDF passa a abrir na lista e na OS. Os dados da nota não mudam.";
  }
  return substituir
    ? "O XML atual é substituído. Os campos que vieram dele recebem os valores do novo; os digitados ou editados à mão ficam."
    : "O XML preenche os campos vazios da nota. O que já foi digitado fica, e você é avisado se o XML disser outra coisa.";
}

/** Acrescentar o arquivo que falta a uma nota salva, ou trocar o que ela já tem, sem apagá-la. */
export function ArquivoDaNotaDialog({ alvo, onOpenChange, onEnviar }: ArquivoDaNotaDialogProps) {
  const [arquivo, setArquivo] = useState<File | null>(null);
  const [erro, setErro] = useState<string | null>(null);
  const [enviando, setEnviando] = useState(false);
  const [avisos, setAvisos] = useState<string[] | null>(null);
  const seletorRef = useRef<HTMLInputElement>(null);
  const aberto = alvo !== null;

  useEffect(() => {
    if (!aberto) return;
    setArquivo(null);
    setErro(null);
    setEnviando(false);
    setAvisos(null);
  }, [aberto, alvo?.nota.id, alvo?.tipo]);

  if (!alvo) return null;
  const { nota, tipo, substituir } = alvo;
  const acao = `${substituir ? "Trocar" : "Acrescentar"} ${tipo}`;
  const Icone = tipo === "XML" ? FileCode2 : FileText;

  function escolher(lista: FileList | null) {
    const escolhido = lista?.[0];
    if (!escolhido) return;
    setErro(null);
    if (tipoDoArquivo(escolhido.name) !== tipo) {
      setArquivo(null);
      setErro(`${escolhido.name}: escolha um arquivo .${tipo.toLowerCase()}.`);
    } else if (escolhido.size === 0) {
      setArquivo(null);
      setErro(`${escolhido.name}: arquivo vazio.`);
    } else if (escolhido.size > MAX_BYTES_NOTA) {
      setArquivo(null);
      setErro(`${escolhido.name}: arquivo maior que 10 MB.`);
    } else {
      setArquivo(escolhido);
    }
  }

  async function enviar() {
    if (!arquivo) {
      setErro(`Escolha o ${tipo} da nota.`);
      return;
    }
    setEnviando(true);
    setErro(null);
    try {
      const resultado = await onEnviar({
        nota_id: nota.id,
        versao: nota.atualizado_em,
        substituir,
        arquivo: { nome: arquivo.name, conteudo_base64: await arquivoEmBase64(arquivo) },
      });
      if (!resultado.sucesso) {
        setErro(resultado.erro);
        return;
      }
      const atualizados = resultado.valor.campos_atualizados;
      const resumo = atualizados.length > 0 ? `Atualizados: ${listarCampos(atualizados)}.` : undefined;
      toast.success(`${tipo} ${substituir ? "trocado" : "acrescentado"} em ${rotuloNota(nota)}`, { description: resumo });
      if (resultado.valor.avisos.length > 0) setAvisos(resultado.valor.avisos);
      else onOpenChange(false);
    } catch (err) {
      setErro(err instanceof Error ? err.message : "Não foi possível enviar o arquivo.");
    } finally {
      setEnviando(false);
    }
  }

  return (
    <Dialog open={aberto} onOpenChange={(abrir) => !enviando && onOpenChange(abrir)}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{acao}</DialogTitle>
          <DialogDescription>{rotuloNota(nota)}{nota.emitente_nome ? ` · ${nota.emitente_nome}` : ""}</DialogDescription>
        </DialogHeader>
        <DialogBody className="space-y-grupo">
          {avisos ? (
            <div role="status" className="flex items-start gap-2 text-sm">
              <Info className="mt-1 h-4 w-4 shrink-0 text-status-wait" aria-hidden="true" />
              <div className="space-y-1">
                <p className="font-semibold">{tipo} salvo. Confira:</p>
                {avisos.map((aviso) => <p key={aviso} className="text-muted-foreground">{aviso}</p>)}
              </div>
            </div>
          ) : (
            <>
              <p className="text-sm text-muted-foreground">{explicacao(alvo)}</p>
              <input
                ref={seletorRef}
                type="file"
                accept={tipo === "PDF" ? ".pdf,application/pdf" : ".xml,application/xml,text/xml"}
                className="sr-only"
                aria-label={`Escolher o ${tipo} da nota`}
                onChange={(evento) => {
                  escolher(evento.target.files);
                  evento.target.value = "";
                }}
              />
              <button
                type="button"
                onClick={() => seletorRef.current?.click()}
                className={cn(
                  "flex w-full items-center gap-3 rounded-xl border border-dashed border-input px-4 py-3 text-left text-sm transition-colors duration-rapida",
                  "hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                )}
              >
                {arquivo ? (
                  <>
                    <Icone className="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                    <span className="min-w-0 flex-1 truncate font-semibold">{arquivo.name}</span>
                    <span className="shrink-0 text-xs tabular-nums text-muted-foreground">{tamanhoLegivel(arquivo.size)}</span>
                  </>
                ) : (
                  <>
                    <Upload className="h-4 w-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                    <span className="flex-1 font-semibold">Escolher o {tipo}</span>
                    <span className="shrink-0 text-xs text-muted-foreground">Até 10 MB</span>
                  </>
                )}
              </button>
              {erro && <p role="alert" className="text-sm font-medium text-status-bad">{erro}</p>}
            </>
          )}
        </DialogBody>
        <DialogFooter>
          {avisos ? (
            <Button type="button" onClick={() => onOpenChange(false)}>Fechar</Button>
          ) : (
            <>
              <Button type="button" variant="outline" disabled={enviando} onClick={() => onOpenChange(false)}>Cancelar</Button>
              <Button type="button" disabled={enviando} className="relative min-w-[140px]" onClick={() => void enviar()}>
                <span className={cn(enviando && "invisible")}>{acao}</span>
                {enviando && <Loader2 className="absolute h-4 w-4 animate-spin" aria-label="Enviando" />}
              </Button>
            </>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
