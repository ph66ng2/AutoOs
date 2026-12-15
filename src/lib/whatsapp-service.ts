/**
 * ╔══════════════════════════════════════════════════════════════╗
 * ║  lib/whatsapp-service.ts — Pedidos de envio de WhatsApp      ║
 * ╠══════════════════════════════════════════════════════════════╣
 * ║  Orçamento, decisão e "pronto" pedem o envio ao backend por  ║
 * ║  `solicitar_envio_whatsapp` (fila central com tentativas e   ║
 * ║  histórico); o texto é montado lá e quem envia é o           ║
 * ║  processador central, pela API oficial da Meta.              ║
 * ║                                                              ║
 * ║  DEPENDE DE:                                                 ║
 * ║  - lib/db.ts (solicitarEnvioWhatsapp)                        ║
 * ║  - types/index.ts (Equipamento, Verificacao)                 ║
 * ║                                                              ║
 * ║  USADO POR:                                                  ║
 * ║  - hooks/useStatusEquipamento.ts (automação pós-verificação)║
 * ║  - pages/Equipamentos.tsx (botões manuais de WhatsApp)      ║
 * ╚══════════════════════════════════════════════════════════════╝
 */

import { db } from "@/lib/db";
import type {
  Equipamento,
  EstadoEnvioWhatsapp,
  ResultadoEnvioWhatsapp,
  TipoEnvioWhatsapp,
  Verificacao,
} from "@/types";

export const WhatsAppService = {
  /**
   * Pede ao backend o envio de um evento. A tela não monta nem transmite o texto: o backend
   * busca os dados atualizados, congela o orçamento, escolhe a mensagem, evita duplicidade e
   * registra cada tentativa. Conecta-se a: db.solicitarEnvioWhatsapp → solicitar_envio_whatsapp.
   */
  async solicitarEnvio(
    equipamentoId: number,
    tipo: TipoEnvioWhatsapp,
    opcoes: OpcoesEnvioWhatsapp = {},
  ): Promise<ResultadoSolicitacaoWhatsapp> {
    try {
      const resultado = await db.solicitarEnvioWhatsapp({
        equipamento_id: equipamentoId,
        tipo,
        reenvio_manual: opcoes.reenvioManual ?? false,
        confirmar_incerto: opcoes.confirmarIncerto ?? false,
        ...(opcoes.senhaPortal ? { senha_portal: opcoes.senhaPortal } : {}),
      });
      return traduzirResultado(resultado);
    } catch (error: any) {
      const erro = typeof error === "string" ? error : (error?.message || "Falha ao solicitar o envio de WhatsApp");
      return { sucesso: false, estado: "FALHOU", erro };
    }
  },

  /** Orçamento concluído: texto informativo a partir da versão congelada do orçamento. */
  async enviarOrcamento(equipamento: Equipamento, _verificacao?: Verificacao, opcoes?: OpcoesEnvioWhatsapp) {
    return WhatsAppService.solicitarEnvio(equipamento.id!, "orcamento_informativo", opcoes);
  },

  /** Equipamento PRONTO: aviso de retirada. */
  async enviarEquipamentoPronto(equipamento: Equipamento, opcoes?: OpcoesEnvioWhatsapp) {
    return WhatsAppService.solicitarEnvio(equipamento.id!, "equipamento_pronto", opcoes);
  },
};

export interface OpcoesEnvioWhatsapp {
  reenvioManual?: boolean;
  confirmarIncerto?: boolean;
  /** Senha do portal gerada nesta sessão; vai ao backend como `senha_portal`. */
  senhaPortal?: string;
}

export interface ResultadoSolicitacaoWhatsapp {
  /** `true` quando o provedor aceitou o envio ou o evento já havia sido solicitado. */
  sucesso: boolean;
  estado: EstadoEnvioWhatsapp;
  erro?: string;
  /** A mensagem entrou na fila central e será enviada pelo processador em instantes. */
  enfileirada?: boolean;
  /** O pedido já existia e não foi enviado de novo (gatilho automático repetido). */
  jaSolicitado?: boolean;
  /** O envio anterior tem resultado incerto; repetir exige confirmação do operador. */
  requerConfirmacao?: boolean;
  mensagem?: string;
  /** O backend não usou a senha informada (ex.: pedido já existia); ela segue só no canal manual. */
  senhaRetida?: boolean;
}

function traduzirResultado(resultado: ResultadoEnvioWhatsapp): ResultadoSolicitacaoWhatsapp {
  const mensagem = resultado.mensagem ?? undefined;
  const senha = resultado.senhaRetida === undefined ? {} : { senhaRetida: resultado.senhaRetida };
  switch (resultado.estado) {
    case "ENVIADA":
      return { sucesso: true, estado: resultado.estado, ...senha };
    case "ENFILEIRADA":
      return { sucesso: true, estado: resultado.estado, enfileirada: true, mensagem, ...senha };
    case "JA_SOLICITADO":
      return { sucesso: true, estado: resultado.estado, jaSolicitado: true, mensagem, ...senha };
    case "REQUER_CONFIRMACAO":
      return { sucesso: false, estado: resultado.estado, requerConfirmacao: true, erro: mensagem, mensagem, ...senha };
    default:
      return { sucesso: false, estado: resultado.estado, erro: mensagem ?? "Falha ao enviar WhatsApp", mensagem, ...senha };
  }
}
