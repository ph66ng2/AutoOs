import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { PdfPreviewDialog } from "@/components/equipamentos/PdfPreviewDialog";
import type { PriorityAction } from "@/components/ui/action-priority-row";
import { useArquivosNota } from "@/hooks/useNotasFiscais";
import { useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { useNotification } from "@/hooks/useNotification";
import { bytesDeBase64, rotuloNota } from "@/lib/notas-fiscais";
import type { PdfArtifact } from "@/lib/pdf-service";
import { SENSITIVE_PERMISSIONS, type ArquivoNotaFiscal, type NotaFiscal } from "@/types";

interface Opcoes {
  podeGerenciar: boolean;
  excluir: (id: number) => Promise<{ sucesso: true } | { sucesso: false; erro: string }>;
}

/**
 * Ações de uma nota na lista e na aba da OS: "Abrir" é a ação da linha (PDF na prévia; sem PDF,
 * baixa o XML); baixar e apagar ficam no ⋯. Apagar pede PIN e confirmação, e só aparece para
 * quem pode (o backend confere de novo).
 */
export function useAcoesNotaFiscal({ podeGerenciar, excluir }: Opcoes) {
  const { abrir, baixar } = useArquivosNota();
  const { ensureSensitiveAccess, status } = useSensitiveAccess();
  const { error: mostrarErro } = useNotification();
  const [previa, setPrevia] = useState<{ artifact: PdfArtifact; arquivoId: number } | null>(null);
  const [apagando, setApagando] = useState<NotaFiscal | null>(null);
  const [ocupado, setOcupado] = useState(false);
  const sessao = status?.unlocked ? `${status.active_profile_id ?? ""}:${status.active_empresa_id ?? ""}` : "bloqueada";
  const sessaoRef = useRef(sessao);
  const pedido = useRef(0);
  useLayoutEffect(() => {
    if (sessaoRef.current === sessao) return;
    sessaoRef.current = sessao;
    pedido.current += 1;
    setPrevia(null);
    setApagando(null);
    setOcupado(false);
  }, [sessao]);

  async function baixarArquivo(arquivo: ArquivoNotaFiscal) {
    try {
      const caminho = await baixar(arquivo.id);
      toast.success(`${arquivo.tipo} salvo`, { description: caminho });
    } catch (err) {
      mostrarErro("Notas fiscais", `Baixar ${arquivo.tipo}`, err);
    }
  }

  async function abrirNota(nota: NotaFiscal) {
    const meuPedido = pedido.current;
    const pdf = nota.arquivos.find((arquivo) => arquivo.tipo === "PDF");
    if (!pdf) {
      const xml = nota.arquivos.find((arquivo) => arquivo.tipo === "XML");
      if (xml) await baixarArquivo(xml);
      return;
    }
    setOcupado(true);
    try {
      const conteudo = await abrir(pdf.id);
      if (meuPedido !== pedido.current) return;
      setPrevia({
        arquivoId: pdf.id,
        artifact: { filename: conteudo.nome, bytes: bytesDeBase64(conteudo.conteudo_base64), mimeType: "application/pdf" },
      });
    } catch (err) {
      if (meuPedido !== pedido.current) return;
      mostrarErro("Notas fiscais", "Abrir nota", err);
    } finally {
      if (meuPedido === pedido.current) setOcupado(false);
    }
  }

  async function pedirParaApagar(nota: NotaFiscal) {
    const liberado = await ensureSensitiveAccess({
      title: "Apagar nota fiscal",
      description: "Informe o PIN para apagar a nota e os arquivos dela.",
      permission: SENSITIVE_PERMISSIONS.FINANCIAL_ACTIONS,
    });
    if (liberado) setApagando(nota);
  }

  async function confirmarApagar() {
    const nota = apagando;
    if (!nota) return;
    setApagando(null);
    const resultado = await excluir(nota.id);
    if (resultado.sucesso) toast.success(`${rotuloNota(nota)} apagada`);
    else mostrarErro("Notas fiscais", "Apagar nota", resultado.erro);
  }

  function acoes(nota: NotaFiscal): { primary: PriorityAction; overflow: PriorityAction[] } {
    const pdf = nota.arquivos.find((arquivo) => arquivo.tipo === "PDF");
    const xml = nota.arquivos.find((arquivo) => arquivo.tipo === "XML");
    const overflow: PriorityAction[] = [];
    if (pdf) overflow.push({ id: `pdf-${nota.id}`, label: "Baixar PDF", group: "Arquivos", onClick: () => void baixarArquivo(pdf) });
    if (xml) overflow.push({ id: `xml-${nota.id}`, label: "Baixar XML", group: "Arquivos", onClick: () => void baixarArquivo(xml) });
    if (podeGerenciar) {
      overflow.push({ id: `apagar-${nota.id}`, label: "Apagar nota", group: "Nota", onClick: () => void pedirParaApagar(nota) });
    }
    return {
      primary: {
        id: `abrir-${nota.id}`,
        label: pdf ? "Abrir" : "Baixar XML",
        disabled: ocupado,
        onClick: () => void abrirNota(nota),
      },
      overflow,
    };
  }

  const dialogos: ReactNode = (
    <>
      <PdfPreviewDialog
        artifact={previa?.artifact ?? null}
        onOpenChange={(aberto) => { if (!aberto) setPrevia(null); }}
        onDownload={async () => {
          if (!previa) return;
          try {
            const caminho = await baixar(previa.arquivoId);
            toast.success("PDF salvo", { description: caminho });
          } catch (err) {
            mostrarErro("Notas fiscais", "Baixar PDF", err);
          }
        }}
      />
      <ConfirmDialog
        open={apagando !== null}
        onOpenChange={(aberto) => { if (!aberto) setApagando(null); }}
        title={apagando ? `Apagar ${rotuloNota(apagando)}?` : "Apagar nota?"}
        description="A nota e os arquivos dela saem do sistema. Não dá para desfazer."
        confirmLabel="Apagar nota"
        cancelLabel="Cancelar"
        variant="destructive"
        onConfirm={() => void confirmarApagar()}
      />
    </>
  );

  return { acoes, dialogos };
}
