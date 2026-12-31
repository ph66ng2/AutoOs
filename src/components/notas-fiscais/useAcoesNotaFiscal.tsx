import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { PdfPreviewDialog } from "@/components/equipamentos/PdfPreviewDialog";
import { AnexarNotaDialog } from "@/components/notas-fiscais/AnexarNotaDialog";
import { ArquivoDaNotaDialog, type AlvoArquivoNota } from "@/components/notas-fiscais/ArquivoDaNotaDialog";
import type { PriorityAction } from "@/components/ui/action-priority-row";
import { useArquivosNota } from "@/hooks/useNotasFiscais";
import { useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { useNotification } from "@/hooks/useNotification";
import { bytesDeBase64, rotuloNota, type TipoArquivoNota } from "@/lib/notas-fiscais";
import type { PdfArtifact } from "@/lib/pdf-service";
import {
  SENSITIVE_PERMISSIONS,
  type ArquivoDaNotaInput,
  type ArquivoNotaFiscal,
  type EdicaoNotaFiscalInput,
  type NotaFiscal,
  type ResultadoArquivoNota,
} from "@/types";

type Falha = { sucesso: false; erro: string };

interface Opcoes {
  podeGerenciar: boolean;
  excluir: (id: number) => Promise<{ sucesso: true } | Falha>;
  editar: (input: EdicaoNotaFiscalInput) => Promise<{ sucesso: true } | Falha>;
  acrescentarArquivo: (input: ArquivoDaNotaInput) => Promise<{ sucesso: true; valor: ResultadoArquivoNota } | Falha>;
}

/**
 * Ações de uma nota na lista e na aba da OS: "Abrir" é a ação da linha (PDF na prévia; sem PDF,
 * baixa o XML); baixar, acrescentar/trocar arquivo, editar e apagar ficam no ⋯. As que mudam a
 * nota pedem PIN e só aparecem para quem pode (o backend confere de novo); apagar também pede
 * confirmação.
 */
export function useAcoesNotaFiscal({ podeGerenciar, excluir, editar, acrescentarArquivo }: Opcoes) {
  const { abrir, baixar } = useArquivosNota();
  const { ensureSensitiveAccess, status } = useSensitiveAccess();
  const { error: mostrarErro } = useNotification();
  const [previa, setPrevia] = useState<{ artifact: PdfArtifact; arquivoId: number } | null>(null);
  const [apagando, setApagando] = useState<NotaFiscal | null>(null);
  const [editando, setEditando] = useState<NotaFiscal | null>(null);
  const [alvoArquivo, setAlvoArquivo] = useState<AlvoArquivoNota | null>(null);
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
    setEditando(null);
    setAlvoArquivo(null);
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

  async function pedirParaEditar(nota: NotaFiscal) {
    const liberado = await ensureSensitiveAccess({
      title: "Editar nota fiscal",
      description: "Informe o PIN para editar os dados da nota.",
      permission: SENSITIVE_PERMISSIONS.FINANCIAL_ACTIONS,
    });
    if (liberado) setEditando(nota);
  }

  async function pedirArquivo(nota: NotaFiscal, tipo: TipoArquivoNota) {
    const substituir = nota.arquivos.some((arquivo) => arquivo.tipo === tipo);
    const liberado = await ensureSensitiveAccess({
      title: `${substituir ? "Trocar" : "Acrescentar"} ${tipo}`,
      description: `Informe o PIN para ${substituir ? "trocar" : "acrescentar"} o ${tipo} da nota.`,
      permission: SENSITIVE_PERMISSIONS.FINANCIAL_ACTIONS,
    });
    if (liberado) setAlvoArquivo({ nota, tipo, substituir });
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
      for (const [tipo, existente] of [["PDF", pdf], ["XML", xml]] as const) {
        overflow.push({
          id: `${existente ? "trocar" : "acrescentar"}-${tipo.toLowerCase()}-${nota.id}`,
          label: `${existente ? "Trocar" : "Acrescentar"} ${tipo}`,
          group: "Arquivos",
          onClick: () => void pedirArquivo(nota, tipo),
        });
      }
      overflow.push({ id: `editar-${nota.id}`, label: "Editar nota", group: "Nota", onClick: () => void pedirParaEditar(nota) });
      overflow.push({ id: `apagar-${nota.id}`, label: "Apagar nota", group: "Nota", onClick: () => void pedirParaApagar(nota) });
    }
    return {
      primary: {
        id: `abrir-${nota.id}`,
        label: pdf ? "Abrir" : xml ? "Baixar XML" : podeGerenciar ? "Acrescentar arquivo" : "Sem arquivo disponível",
        disabled: ocupado || (!pdf && !xml && !podeGerenciar),
        onClick: () => {
          if (pdf || xml) void abrirNota(nota);
          else if (podeGerenciar) void pedirArquivo(nota, "PDF");
        },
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
      <AnexarNotaDialog
        open={editando !== null}
        onOpenChange={(aberto) => { if (!aberto) setEditando(null); }}
        nota={editando}
        onEditar={async (input) => {
          const resultado = await editar(input);
          if (resultado.sucesso && editando) toast.success(`${rotuloNota({ ...editando, ...input })} salva`);
          return resultado;
        }}
      />
      <ArquivoDaNotaDialog
        alvo={alvoArquivo}
        onOpenChange={(aberto) => { if (!aberto) setAlvoArquivo(null); }}
        onEnviar={acrescentarArquivo}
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
