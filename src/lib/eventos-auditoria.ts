import { STATUS_LABELS, type StatusEquipamento } from "@/types";

/** Nome de cada evento de auditoria para quem lê (Perfil › Visão geral e Equipe e acessos). */
const EVENT_LABELS: Record<string, string> = {
  EQUIPMENT_STATUS_UPDATED: "Atualizou o status da OS",
  EQUIPMENT_STATUS_CORRECTED: "Corrigiu o status da OS",
  BUDGET_PUBLISHED_TO_PORTAL: "Publicou o orçamento no portal",
  BUDGET_VERSION_FROZEN: "Congelou uma versão do orçamento",
  BUDGET_EMAIL_SENT: "Enviou o orçamento por e-mail",
  BUDGET_APPROVED: "Aprovou o orçamento",
  BUDGET_REJECTED: "Reprovou o orçamento",
  PROFILE_SWITCH: "Entrou no perfil",
  UNLOCK_SUCCESS: "Desbloqueou a sessão",
  SESSION_UNLOCKED_NO_PIN: "Desbloqueou a sessão",
  LOCK: "Bloqueou a sessão",
  PIN_CHANGED: "Trocou o PIN",
  ACCESS_CODE_REDEEMED: "Ativou o perfil em um computador",
  PROFILE_RENAMED: "Mudou o nome do perfil",
  PROFILE_CREATED: "Criou um perfil",
  PROFILE_UPDATED: "Alterou um perfil",
  ACCESS_CODE_ISSUED: "Gerou um código de acesso",
  SENSITIVE_ACCESS_DENIED: "Acesso bloqueado: PIN necessário",
  PERMISSION_DENIED: "O perfil não tem permissão para esta ação",
  ADMIN_CONFIRMATION_FAILED: "Falhou ao confirmar o PIN de administrador",
  ACCESS_CODE_FAILED: "Falhou ao usar o código de acesso",
  INSUMOS_QUOTE_SENT: "Enviou o orçamento de venda",
  INSUMOS_QUOTE_CREATED: "Criou um orçamento de venda",
  INSUMOS_QUOTE_UPDATED: "Alterou um orçamento de venda",
  INSUMOS_QUOTE_APPROVED: "Aprovou o orçamento de venda",
  INSUMOS_QUOTE_REJECTED: "Reprovou o orçamento de venda",
  INSUMOS_QUOTE_CANCELLED: "Cancelou o orçamento de venda",
  INSUMOS_QUOTE_DELIVERED: "Registrou a entrega da venda",
  INSUMOS_QUOTE_DELETED: "Excluiu o orçamento de venda",
  INSUMOS_QUOTE_WHATSAPP_QUEUED: "Colocou o orçamento na fila do WhatsApp",
  PROFILE_DEACTIVATED: "Desativou um perfil",
  PROFILE_REACTIVATED: "Reativou um perfil",
  PROFILE_DELETED: "Excluiu um perfil",
  PROFILE_DELETE_FAILED: "Falhou ao excluir um perfil",
  PIN_CHANGE_FAILED: "Falhou ao trocar o PIN",
  PIN_DB_CONFLITO_LOCAL: "Já havia um PIN cadastrado para este perfil",
  PIN_RECOVERY_ATTEMPT: "Solicitou a recuperação do PIN",
  PIN_RECOVERY_FAILED: "Falhou ao recuperar o PIN",
  PIN_RECOVERY_SUCCESS: "Recuperou o PIN",
  INACTIVITY_LOCK_TOGGLED: "Alterou o bloqueio por inatividade",
  AUDIT_EXPORT: "Exportou a auditoria",
  BACKUP_GENERATED: "Gerou uma cópia de segurança",
  BACKUP_GENERATE_FAILED: "Falhou ao gerar a cópia de segurança",
  BACKUP_RESTORED: "Restaurou uma cópia de segurança",
  BACKUP_RESTORE_FAILED: "Falhou ao restaurar a cópia de segurança",
  BUDGET_ADJUSTED: "Ajustou o orçamento da OS",
  BUDGET_DEADLINE_EXTENDED: "Prorrogou o prazo do orçamento",
  BUDGET_DECISION_CORRECTED: "Corrigiu a decisão do orçamento",
  BUDGET_PENDING_STOCK_CONSUMED: "Registrou a saída de peças pendentes",
  BUDGET_PORTAL_BULK_PUBLISH: "Publicou orçamentos no portal em lote",
  CLIENT_CONTACT_CREATED: "Cadastrou um contato",
  CLIENT_CONTACT_UPDATED: "Alterou um contato",
  CLIENT_CONTACT_DEACTIVATED: "Desativou um contato",
  CLIENT_DELETED: "Excluiu um cliente",
  EMAIL_SEND_FAILED: "Falhou ao enviar e-mail",
  EQUIPMENT_DELETED: "Excluiu uma OS",
  EQUIPMENT_FINANCIAL_CREATED: "Criou uma OS com valores",
  EQUIPMENT_FINANCIAL_UPDATED: "Alterou os valores de uma OS",
  EQUIPMENT_RESPONSIBLE_LINKED: "Vinculou um responsável à OS",
  FIXED_EXPENSE_CREATED: "Cadastrou um gasto fixo",
  FIXED_EXPENSE_UPDATED: "Alterou um gasto fixo",
  VARIABLE_EXPENSE_CREATED: "Registrou um gasto variável",
  GARANTIA_SERVICOS_ALTERADA: "Alterou a configuração de garantia dos serviços",
  MODELO_MENSAGEM_EXCLUIDO: "Excluiu um modelo de mensagem",
  MODELO_MENSAGEM_SALVO: "Salvou um modelo de mensagem",
  NOTA_FISCAL_ANEXADA: "Anexou uma nota fiscal",
  NOTA_FISCAL_EDITADA: "Editou uma nota fiscal",
  NOTA_FISCAL_EXCLUIDA: "Excluiu uma nota fiscal",
  PHOTO_TUNNEL_CONFIG_CLEARED: "Removeu a configuração do acesso remoto às fotos",
  PHOTO_TUNNEL_CONFIG_SAVED: "Salvou a configuração do acesso remoto às fotos",
  PORTAL_ACCESS_PREPARED: "Preparou o acesso ao portal",
  PORTAL_CONFIG_CHANGED: "Alterou a configuração do portal",
  PORTAL_CONTACT_ACCESS_CHANGED: "Alterou o acesso de um contato ao portal",
  PORTAL_CONTACT_CARD_UPDATED: "Atualizou os dados de contato da empresa no portal",
  PORTAL_OFFICIAL_PDF_PUBLISHED: "Publicou o PDF oficial no portal",
  PORTAL_PASSWORD_REMOVED: "Removeu a senha do portal",
  PORTAL_PASSWORD_SET: "Definiu uma senha para o portal",
  PRODUCT_CREATED: "Cadastrou um insumo",
  PRODUCT_UPDATED: "Alterou um insumo",
  PRODUCT_DELETED: "Excluiu um insumo",
  PUBLIC_STATUS_LINK_CREATED: "Criou um link de acompanhamento",
  PUBLIC_STATUS_LINK_REVOKED: "Revogou um link de acompanhamento",
  SERVICE_CATALOG_CREATED: "Cadastrou um serviço no catálogo",
  SERVICE_CATALOG_UPDATED: "Alterou um serviço do catálogo",
  SERVICE_CATALOG_DELETED: "Desativou um serviço do catálogo",
  SERVICE_CATALOG_REACTIVATED: "Reativou um serviço do catálogo",
  SMTP_CONFIG_SAVED: "Salvou a configuração de envio de e-mail",
  SMTP_EMPRESA_CONFIG_PROMOVIDA: "Aplicou a configuração de e-mail à empresa",
  SMTP_EMPRESA_CONFIG_SALVA: "Salvou a configuração de e-mail da empresa",
  STOCK_MOVEMENT_RECORDED: "Registrou uma movimentação de estoque",
  STORAGE_CONFIG_UPDATED: "Alterou a configuração de armazenamento",
  SUPORTE_CHAMADO_ABERTO: "Abriu um chamado de suporte",
  SUPORTE_SLACK_CONFIGURADO: "Configurou a integração do suporte com o Slack",
  SUPORTE_SLACK_TOKEN_PROMOVIDO: "Aplicou a credencial do Slack à empresa",
  SUPPORT_BUNDLE_EXPORTED: "Exportou um pacote de suporte",
  VERIFICATION_FINANCIAL_SAVED: "Salvou os valores da verificação",
  WHATSAPP_SEND_FAILED: "Falhou ao enviar mensagem pelo WhatsApp",
  WHATSAPP_SENT: "Enviou mensagem pelo WhatsApp",
  ENROLLMENT_CODE_GENERATED: "Gerou um código de cadastro",
  ENROLLMENT_PROVISIONED: "Concluiu o cadastro de um perfil",
  UNLOCK_FAILED: "Falhou ao desbloquear a sessão",
};

export function rotuloEventoAuditoria(tipo: string): string {
  return Object.prototype.hasOwnProperty.call(EVENT_LABELS, tipo) ? EVENT_LABELS[tipo] : "Evento de auditoria";
}


/** Resume os detalhes de mudanças de status no formato legado do log. */
export function resumirStatusAuditado(detalhes: string | null | undefined): string | null {
  const id = detalhes?.match(/(?:^|; )equipamento_id=(\d+)(?:;|$)/)?.[1];
  const anterior = detalhes?.match(/(?:^|; )status_anterior=([A-Z_]+)(?:;|$)/)?.[1];
  const atual = detalhes?.match(/(?:^|; )status=([A-Z_]+)(?:;|$)/)?.[1];
  if (!id || !anterior || !atual) return null;
  const de = STATUS_LABELS[anterior as StatusEquipamento];
  const para = STATUS_LABELS[atual as StatusEquipamento];
  return de && para ? `OS #${id} · ${de} → ${para}` : null;
}

const CANAIS_DE_ENVIO: Record<string, string> = {
  EMAIL: "por e-mail",
  WHATSAPP: "pelo WhatsApp",
  PDF: "em PDF",
};

export function resumirDetalhesAuditoria(tipo: string, detalhes?: string | null): string | null {
  if (tipo !== "INSUMOS_QUOTE_SENT") return resumirStatusAuditado(detalhes);
  const id = detalhes?.match(/(?:^|;\s*)orcamento_id=(\d+)(?:;|$)/)?.[1];
  const canal = detalhes?.match(/(?:^|;\s*)canal=([A-Z]+)(?:;|$)/)?.[1];
  if (!id) return null;
  const envio = canal ? CANAIS_DE_ENVIO[canal] : undefined;
  return envio ? `Orçamento #${id} enviado ${envio}.` : `Orçamento #${id}.`;
}
