import { useEffect, useMemo, useRef, useState } from "react";
import { Download, Loader2, Printer } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogBody, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { PRAZO_EXECUCAO_PADRAO, type PdfArtifact } from "@/lib/pdf-service";

/** Prévia A4 no WebView; a persistência no backend permanece opcional e separada. */
interface PdfPreviewDialogProps {
  artifact: PdfArtifact | null;
  onOpenChange: (open: boolean) => void;
  /** Persiste o arquivo somente quando a pessoa solicitar o download. */
  onDownload?: (artifact: PdfArtifact) => Promise<void> | void;
  /**
   * Chamado antes de imprimir (ex.: publicar no portal). Se trocar `artifact.bytes`
   * pelos bytes canônicos, a prévia recarrega e imprime exatamente esse arquivo.
   */
  onBeforePrint?: (artifact: PdfArtifact) => Promise<void> | void;
  /** Só na prévia de orçamento: ajusta o prazo impresso neste PDF, sem gravar no cadastro. */
  prazoExecucao?: {
    minDiasUteis: number;
    maxDiasUteis: number;
    updating?: boolean;
    onChange: (minDiasUteis: number, maxDiasUteis: number) => PdfArtifact | void | Promise<PdfArtifact | void>;
  };
}

function normalizarPrazo(minimo: number, maximo: number) {
  const minOk = Number.isFinite(minimo) ? Math.min(90, Math.max(1, Math.round(minimo))) : PRAZO_EXECUCAO_PADRAO.minDiasUteis;
  const maxOk = Number.isFinite(maximo) ? Math.min(90, Math.max(minOk, Math.round(maximo))) : Math.max(minOk, PRAZO_EXECUCAO_PADRAO.maxDiasUteis);
  return { minDiasUteis: minOk, maxDiasUteis: maxOk };
}

export function PdfPreviewDialog({ artifact, onOpenChange, onDownload, onBeforePrint, prazoExecucao }: PdfPreviewDialogProps) {
  const frameRef = useRef<HTMLIFrameElement>(null);
  const printAfterLoadRef = useRef(false);
  const [downloading, setDownloading] = useState(false);
  const [preparingPrint, setPreparingPrint] = useState(false);
  const [bytesRevision, setBytesRevision] = useState(0);
  const [previewReady, setPreviewReady] = useState(false);
  const [prazoMin, setPrazoMin] = useState(String(prazoExecucao?.minDiasUteis ?? PRAZO_EXECUCAO_PADRAO.minDiasUteis));
  const [prazoMax, setPrazoMax] = useState(String(prazoExecucao?.maxDiasUteis ?? PRAZO_EXECUCAO_PADRAO.maxDiasUteis));
  // Os bytes podem ser trocados no próprio artefato (PDF canônico do portal); a revisão força nova URL.
  const { url, urlBytes } = useMemo(
    () => artifact
      ? {
        url: URL.createObjectURL(new Blob([new Uint8Array(artifact.bytes).buffer], { type: artifact.mimeType })),
        urlBytes: artifact.bytes,
      }
      : { url: null, urlBytes: null },
    [artifact, bytesRevision],
  );

  useEffect(() => () => { if (url) URL.revokeObjectURL(url); }, [url]);
  useEffect(() => { setPreviewReady(false); }, [url]);
  useEffect(() => {
    if (!prazoExecucao) return;
    setPrazoMin(String(prazoExecucao.minDiasUteis));
    setPrazoMax(String(prazoExecucao.maxDiasUteis));
  }, [prazoExecucao?.minDiasUteis, prazoExecucao?.maxDiasUteis]);

  useEffect(() => {
    if (!previewReady || !printAfterLoadRef.current) return;
    printAfterLoadRef.current = false;
    const frameWindow = frameRef.current?.contentWindow;
    if (!frameWindow) return;
    frameWindow.focus();
    window.setTimeout(() => frameWindow.print(), 0);
  }, [previewReady]);

  async function aplicarPrazo(): Promise<PdfArtifact | null> {
    if (!prazoExecucao) return artifact;
    const normalizado = normalizarPrazo(Number(prazoMin), Number(prazoMax));
    setPrazoMin(String(normalizado.minDiasUteis));
    setPrazoMax(String(normalizado.maxDiasUteis));
    if (
      normalizado.minDiasUteis === prazoExecucao.minDiasUteis
      && normalizado.maxDiasUteis === prazoExecucao.maxDiasUteis
    ) {
      return artifact;
    }
    const atualizado = await prazoExecucao.onChange(normalizado.minDiasUteis, normalizado.maxDiasUteis);
    return atualizado || artifact;
  }

  function imprimirIframe() {
    const frameWindow = frameRef.current?.contentWindow;
    if (!frameWindow) return;
    frameWindow.focus();
    window.setTimeout(() => frameWindow.print(), 0);
  }

  /**
   * Aplica o prazo (se mudou), executa `onBeforePrint` no artefato final e imprime.
   * Se o artefato ou seus bytes mudaram (novo prazo ou PDF canônico do portal),
   * recarrega a prévia e imprime ao terminar de carregar, para imprimir exatamente esse arquivo.
   */
  async function print() {
    printAfterLoadRef.current = false;
    setPreparingPrint(true);
    let atual: PdfArtifact | null;
    try {
      atual = await aplicarPrazo();
      if (atual && onBeforePrint) await onBeforePrint(atual);
    } finally {
      setPreparingPrint(false);
    }
    if (!atual) return;
    if (atual !== artifact || atual.bytes !== urlBytes) {
      printAfterLoadRef.current = true;
      setPreviewReady(false);
      setBytesRevision((rev) => rev + 1);
      return;
    }
    imprimirIframe();
  }

  async function download() {
    if (!onDownload) return;
    setDownloading(true);
    try {
      const atual = await aplicarPrazo();
      if (atual) await onDownload(atual);
    } finally {
      setDownloading(false);
    }
  }

  const ocupado = downloading || preparingPrint || Boolean(prazoExecucao?.updating);

  return (
    <Dialog open={Boolean(artifact)} onOpenChange={onOpenChange}>
      <DialogContent tamanho="visualizador" className="h-[calc(100dvh-2rem)]">
        {/* Visualizador do DS: título, prazo e ações no cabeçalho; o PDF ocupa o corpo. O PDF em si não muda. */}
        <DialogHeader className="flex-row flex-wrap items-center gap-3 space-y-0">
          <DialogTitle className="mr-auto min-w-0 truncate text-base">Prévia A4 — {artifact?.filename}</DialogTitle>
          {prazoExecucao && (
            <div className="flex items-center gap-2 text-sm">
              <span className="whitespace-nowrap text-muted-foreground">Prazo</span>
              <Input
                type="number"
                min={1}
                max={90}
                inputMode="numeric"
                aria-label="Prazo mínimo em dias úteis"
                className="h-9 w-14 tabular-nums text-center"
                value={prazoMin}
                disabled={ocupado}
                onChange={(event) => setPrazoMin(event.target.value)}
                onBlur={() => { void aplicarPrazo(); }}
              />
              <span className="text-muted-foreground">a</span>
              <Input
                type="number"
                min={1}
                max={90}
                inputMode="numeric"
                aria-label="Prazo máximo em dias úteis"
                className="h-9 w-14 tabular-nums text-center"
                value={prazoMax}
                disabled={ocupado}
                onChange={(event) => setPrazoMax(event.target.value)}
                onBlur={() => { void aplicarPrazo(); }}
              />
              <span className="whitespace-nowrap text-muted-foreground">dias úteis</span>
            </div>
          )}
          {onDownload && (
            <Button variant="outline" className="h-9 gap-2" disabled={ocupado} onClick={() => void download()}>
              {downloading ? <Loader2 className="animate-spin" /> : <Download />} Baixar
            </Button>
          )}
          <Button variant="outline" className="h-9 gap-2 text-foreground" disabled={!previewReady || ocupado} onClick={() => void print()}>
            {prazoExecucao?.updating || preparingPrint ? <Loader2 className="animate-spin" /> : <Printer />} Imprimir
          </Button>
        </DialogHeader>
        <DialogBody className="-mb-borda bg-muted p-4">
          <iframe
            ref={frameRef}
            title="Prévia do PDF"
            src={url || undefined}
            className="h-full min-h-[70vh] w-full rounded-lg bg-white shadow-sm"
            onLoad={() => setPreviewReady(true)}
          />
        </DialogBody>
      </DialogContent>
    </Dialog>
  );
}
