import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { DialogFooter } from "@/components/ui/dialog";
import { SkeletonTexto } from "@/components/ui/skeleton";
import { Textarea } from "@/components/ui/textarea";
import { useWhatsappVenda } from "@/hooks/useWhatsappVenda";
import { textoDoErro } from "@/hooks/useAcoesOrcamentoInsumos";
import { montarMensagemWhatsappOrcamentoInsumos } from "@/lib/orcamento-insumos";
import { contarCaracteres, LIMITE_MENSAGEM_LIVRE, modeloOrcamentoVenda } from "../../../supabase/functions/_shared/whatsapp-orcamento-venda";
import type { OrcamentoInsumosDetalhe } from "@/types";

type Props = {
  venda: OrcamentoInsumosDetalhe;
  visivel: boolean;
  ocupado: boolean;
  setOcupado: (valor: boolean) => void;
  liberar: (titulo: string, descricao: string) => Promise<boolean>;
  abrirManual: (texto: string, telefone: string | null, versao: string) => Promise<boolean>;
  fechar: () => void;
  verPdf: () => void;
  /** Rascunho da mensagem guardado pelo diálogo pai: sobrevive à ida e volta ao PDF. */
  textoEditado: string | null;
  setTextoEditado: (texto: string) => void;
};

export function EnvioWhatsappVenda({ venda, visivel, ocupado, setOcupado, liberar, abrirManual, fechar, verPdf, textoEditado, setTextoEditado }: Props) {
  const { status, erro, recarregar, solicitar } = useWhatsappVenda(venda.id);
  const [confirmada, setConfirmada] = useState<number | null>(null);
  const [erroAcao, setErroAcao] = useState<string | null>(null);
  if (!visivel) return null;

  const tentativa = status?.tentativa;
  const pendente = tentativa?.estado === "PENDENTE" || tentativa?.estado === "PREPARANDO";
  const incerta = tentativa?.estado === "INCERTA";
  const falhou = tentativa?.estado === "FALHOU" || tentativa?.entrega === "FALHOU";
  const mudou = status != null && status.versao !== venda.atualizado_em;
  const texto = textoEditado ?? tentativa?.texto ?? montarMensagemWhatsappOrcamentoInsumos(venda);
  const tamanhoTexto = contarCaracteres(texto);
  const textoExcedeLimite = tamanhoTexto > LIMITE_MENSAGEM_LIVRE;
  const textoPertoDoLimite = tamanhoTexto >= Math.ceil(LIMITE_MENSAGEM_LIVRE * 0.9);
  const previa = status ? modeloOrcamentoVenda(status.nome, status.numero, texto) : null;
  const direto = !!status?.janela_ate && Date.parse(status.janela_ate) > Date.now();
  const automatico = status != null && !status.motivo;
  const podeAbrirManual = status != null && (!automatico || falhou || incerta);
  // A própria conclusão altera a versão. Só uma nova abertura carrega a venda para outro envio.
  const bloqueado = !status || ocupado || pendente || mudou || !previa?.parametros[2] || (incerta && confirmada !== tentativa.id);
  const podeEnfileirar = automatico && !textoExcedeLimite;
  const rotuloEnviar = tentativa ? "Reenviar pelo WhatsApp" : "Enviar pelo WhatsApp";

  async function enfileirar() {
    if (!status || bloqueado || !podeEnfileirar || textoExcedeLimite) return;
    setOcupado(true);
    setErroAcao(null);
    try {
      if (!(await liberar("Enviar orçamento", "Informe o PIN para solicitar o envio pelo WhatsApp."))) return;
      await solicitar(status.versao, texto, tentativa?.id ?? null, incerta && confirmada === tentativa.id);
    } catch (causa) {
      setErroAcao(textoDoErro(causa));
    } finally {
      setOcupado(false);
    }
  }

  return (
    <>
      {!status && !erro && <SkeletonTexto linhas={2} />}
      {erro && (
        <div role="alert" className="text-sm text-status-bad">
          {erro} <Button type="button" size="sm" variant="link" onClick={() => void recarregar()}>Recarregar</Button>
        </div>
      )}
      {status?.motivo && !(venda.cliente_receber_whatsapp === false && status.motivo.includes("não autorizou")) && (
        <p className="rounded-xl bg-status-wait-bg px-4 py-3 text-sm text-status-wait">
          Envio automático indisponível: {status.motivo} Se preferir, use “Abrir no WhatsApp” e envie a mensagem você mesmo.
        </p>
      )}
      {podeAbrirManual && !status?.telefone && (
        <p className="text-sm text-muted-foreground">Escolha o destinatário no WhatsApp. O orçamento será marcado como enviado ao abrir o aplicativo.</p>
      )}
      {tentativa && (
        <div role="status" className="space-y-1 text-sm">
          <p className="font-semibold">
            {pendente ? "Envio na fila do WhatsApp"
              : incerta ? "Confirmação de envio indisponível"
              : falhou ? "O envio pelo WhatsApp falhou"
              : tentativa.entrega === "LIDA" ? "Mensagem lida pelo cliente"
              : tentativa.entrega === "ENTREGUE" ? "Mensagem entregue ao cliente"
              : "Envio aceito pela Meta"}
          </p>
          {pendente && <p>O orçamento será marcado como enviado quando a Meta aceitar o envio desta versão.</p>}
          {incerta && <p>Não foi possível confirmar se a mensagem saiu. Confira no WhatsApp do cliente antes de tentar de novo.</p>}
          {tentativa.caminho && (
            <p className="text-muted-foreground">
              {tentativa.caminho === "LIVRE" ? "Mensagem direta (o cliente falou com a gente nas últimas 24 horas)" : "Modelo aprovado da Meta"}
              {tentativa.motivo_modelo === "JANELA_FECHADA" && " · janela de atendimento fechada"}
              {tentativa.motivo_modelo === "META_131047" && " · a Meta recusou a mensagem direta por janela fechada"}
            </p>
          )}
          {tentativa.resumido && <p>O texto personalizado foi resumido no modelo.</p>}
          {tentativa.entrega === "FALHOU" && <p>A Meta informou falha na entrega{tentativa.erro_entrega ? ` (código ${tentativa.erro_entrega})` : ""}.</p>}
          {tentativa.erro && <p>{tentativa.erro}</p>}
          {falhou && <p className="text-muted-foreground">O orçamento não foi marcado como enviado. Tente de novo ou use “Abrir no WhatsApp”.</p>}
          {incerta && (
            <label className="flex items-center gap-2">
              <Checkbox checked={confirmada === tentativa.id} onCheckedChange={(marcada) => setConfirmada(marcada === true ? tentativa.id : null)} />
              Confirmo outra tentativa. A primeira mensagem pode ter sido enviada.
            </label>
          )}
        </div>
      )}
      {mudou && !pendente && <p className="text-sm text-muted-foreground">Para enviar novamente, reabra o orçamento e confira a versão atual.</p>}
      {!pendente && !mudou && (
        <div className="space-y-2">
          <label htmlFor="mensagem-whatsapp-venda" className="text-sm font-medium">Mensagem personalizada</label>
          <Textarea id="mensagem-whatsapp-venda" rows={5} value={texto} aria-describedby="contagem-mensagem-whatsapp-venda" disabled={ocupado} onChange={(e) => setTextoEditado(e.target.value)} />
          <p
            id="contagem-mensagem-whatsapp-venda"
            className={`text-sm ${textoExcedeLimite ? "text-status-bad" : textoPertoDoLimite ? "text-status-wait" : "text-muted-foreground"}`}
          >
            {tamanhoTexto} / {LIMITE_MENSAGEM_LIVRE} caracteres
          </p>
          {textoExcedeLimite && (
            <p className="text-sm text-status-bad">
              A mensagem passa de {LIMITE_MENSAGEM_LIVRE} caracteres. Reduza o texto para enviar pelo WhatsApp.
            </p>
          )}
          {automatico && previa && (
            <>
              <p className="text-sm text-muted-foreground">
                {direto
                  ? "Vai como mensagem direta: o cliente falou com a gente nas últimas 24 horas. Se a janela fechar antes do envio, vai pelo modelo da Meta."
                  : "Vai pelo modelo aprovado da Meta: o cliente não falou com a gente nas últimas 24 horas."}
              </p>
              <details className="space-y-2 rounded-lg border px-3 py-2 text-sm" open={!direto}>
                <summary className="cursor-pointer font-medium">Prévia do modelo da Meta</summary>
                <p className="break-words">{previa.corpo}</p>
                {previa.resumido && <p className="text-status-wait">A mensagem passa do limite do modelo e será resumida, como na prévia.</p>}
              </details>
            </>
          )}
        </div>
      )}
      {erroAcao && <p role="alert" className="text-sm text-status-bad">{erroAcao}</p>}
      <DialogFooter className="sm:flex-wrap">
        <Button type="button" variant="link" disabled={ocupado} onClick={verPdf}>Ver PDF</Button>
        <Button type="button" variant="outline" onClick={fechar} disabled={ocupado}>Fechar</Button>
        {!pendente && !mudou && automatico && (
          <Button type="button" variant={podeAbrirManual ? "outline" : "default"} disabled={bloqueado || !podeEnfileirar} onClick={() => void enfileirar()}>
            {ocupado ? "Solicitando..." : rotuloEnviar}
          </Button>
        )}
        {!mudou && podeAbrirManual && (
          <Button type="button" disabled={bloqueado} onClick={() => {
            if (!status || bloqueado) return;
            void abrirManual(texto, status.telefone, status.versao).then((abriu) => { if (abriu) fechar(); });
          }}>
            Abrir no WhatsApp
          </Button>
        )}
      </DialogFooter>
    </>
  );
}
