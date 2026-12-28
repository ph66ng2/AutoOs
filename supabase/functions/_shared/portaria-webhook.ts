// Portaria Digital (no mesmo número do BMIBOT ou em número dedicado): eventos do webhook da Meta → RPCs `portaria_*`
// (migration 0074). No número compartilhado, status de entrega e respostas citando aviso de OS
// seguem para o BMIBOT; todo o resto vai para a Portaria Digital.
//
// LGPD: conteúdo só é repassado para a RPC que o guarda se a sessão aguarda a descrição do problema.
// Só vão ao banco ids, números, tipo normalizado e horário. A exceção é a resposta estruturada do
// Flow (`nfm_reply`), que o motor precisa para o cadastro e segue direto para a RPC, sem log.

export type RpcResult = { ok: true; data: unknown } | { ok: false; code: string };
export type CallRpc = (name: string, args: Record<string, unknown>) => Promise<RpcResult>;

type Json = Record<string, unknown>;

export type PortariaValue = {
  metadata?: { phone_number_id?: unknown };
  contacts?: Array<{ wa_id?: unknown; user_id?: unknown; profile?: { name?: unknown } }>;
  messages?: Json[];
  message_echoes?: Json[];
  // account_update
  event?: unknown;
  phone_number_id?: unknown;
  waba_info?: { waba_id?: unknown };
  ban_info?: { waba_ban_state?: unknown };
  disconnect_reason?: unknown;
};

function str(value: unknown, max = 200): string | null {
  if (typeof value !== "string") return null;
  const text = value.trim();
  return text.length > 0 ? text.slice(0, max) : null;
}

function isoFromUnix(value: unknown): string | null {
  const seconds = typeof value === "string" ? Number(value) : typeof value === "number" ? value : NaN;
  if (!Number.isFinite(seconds) || seconds <= 0) return null;
  const date = new Date(seconds * 1000);
  return Number.isNaN(date.getTime()) ? null : date.toISOString();
}

/** Só dígitos, ou null (nome de usuário sem telefone). */
function digits(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const only = value.replace(/\D/g, "");
  return only.length > 0 ? only.slice(0, 20) : null;
}

/** Tipo do evento para `chk_portaria_eventos_tipo` (`^[a-z_]{1,40}$`). */
export function normalizarTipo(value: unknown): string {
  if (typeof value !== "string") return "outro";
  const tipo = value.toLowerCase().replace(/[^a-z_]/g, "_").replace(/_+/g, "_").slice(0, 40);
  return /^[a-z_]{1,40}$/.test(tipo) && /[a-z]/.test(tipo) ? tipo : "outro";
}

/** Texto curto e seguro do motivo do offboarding: só termos da Meta, sem números nem URLs. */
function motivoOffboarding(value: PortariaValue): string {
  const partes = [str(value.event, 40), str(value.ban_info?.waba_ban_state, 40), str(value.disconnect_reason, 60)]
    .filter((parte): parte is string => parte !== null)
    .map((parte) => parte.replace(/[^A-Za-z0-9_ -]/g, "").trim())
    .filter((parte) => parte.length > 0);
  return (partes.join(" / ") || "ACCOUNT_OFFBOARDED").slice(0, 120);
}

/** Cache por requisição: o mesmo `phone_number_id` consulta o banco uma vez só. */
export function criarResolvedorDePortaria(callRpc: CallRpc) {
  const cache = new Map<string, Promise<{ ok: true; portaria: boolean } | { ok: false }>>();
  return (phoneNumberId: string) => {
    let pendente = cache.get(phoneNumberId);
    if (!pendente) {
      pendente = callRpc("portaria_empresa_do_numero", { p_phone_number_id: phoneNumberId }).then((result) => {
        if (!result.ok) return { ok: false as const };
        return { ok: true as const, portaria: result.data !== null && result.data !== undefined };
      });
      cache.set(phoneNumberId, pendente);
    }
    return pendente;
  };
}

/** Cache por requisição: verifica se um wamid citado pertence a um aviso de OS do BMIBOT. */
export function criarVerificadorContextoBmibot(callRpc: CallRpc) {
  const cache = new Map<string, Promise<{ ok: true; bmibot: boolean } | { ok: false }>>();
  return (phoneNumberId: string, wamid: string) => {
    const chave = `${phoneNumberId}:${wamid}`;
    let pendente = cache.get(chave);
    if (!pendente) {
      pendente = callRpc("portaria_wamid_do_envio_central", { p_phone_number_id: phoneNumberId, p_wamid: wamid }).then((result) => {
        if (!result.ok) return { ok: false as const };
        return { ok: true as const, bmibot: result.data === true };
      });
      cache.set(chave, pendente);
    }
    return pendente;
  };
}

function usuarioDoContato(contacts: PortariaValue["contacts"], from: string | null): string | null {
  if (!from) return null;
  const contato = contacts?.find((item) => typeof item?.wa_id === "string" && item.wa_id.replace(/\D/g, "") === from);
  return str(contato?.user_id, 100);
}

/** Uma mensagem do cliente direcionada à Portaria Digital. Devolve false se a gravação falhou. */
export async function processarMensagemDaPortaria(
  message: Json,
  contacts: PortariaValue["contacts"],
  phoneNumberId: string,
  callRpc: CallRpc,
): Promise<boolean> {
  const wamid = str(message?.id);
  if (!wamid) return true;
  if (message.type === "system") return true; // Aviso da Meta (ex.: troca de número), não é mensagem do cliente.
  const de = digits(message.from);
  const waUserId = str(message.from_user_id, 100) ?? usuarioDoContato(contacts, de);
  if (!de && !waUserId) return true;
  const momento = isoFromUnix(message.timestamp);
  const base = { p_phone_number_id: phoneNumberId, p_wamid: wamid, p_de: de, p_wa_user_id: waUserId };
  const interactive = message.interactive as
    | { type?: unknown; nfm_reply?: { response_json?: unknown; flow_token?: unknown }; button_reply?: { id?: unknown }; list_reply?: { id?: unknown } }
    | undefined;

  let name: string;
  let args: Record<string, unknown>;
  if (message.type === "interactive" && interactive?.type === "nfm_reply") {
    let resposta: Json = {};
    try {
      const parsed: unknown = typeof interactive.nfm_reply?.response_json === "string" ? JSON.parse(interactive.nfm_reply.response_json) : interactive.nfm_reply?.response_json;
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) resposta = parsed as Json;
    } catch {
      // JSON inválido: segue com objeto vazio (o banco responde TOKEN_INVALIDO).
    }
    name = "portaria_registrar_resposta_flow";
    args = {
      ...base,
      p_flow_token: str(resposta.flow_token, 200) ?? str(interactive.nfm_reply?.flow_token, 200),
      p_resposta: resposta,
      p_momento: momento,
    };
  } else if (message.type === "interactive" && (str(interactive?.button_reply?.id) || str(interactive?.list_reply?.id))) {
    name = "portaria_registrar_botao_v2";
    args = { ...base, p_id_botao: str(interactive?.button_reply?.id) ?? str(interactive?.list_reply?.id), p_momento: momento };
  } else {
    const contato = contacts?.find((item) => typeof item?.wa_id === "string" && item.wa_id.replace(/\D/g, "") === de);
    name = "portaria_registrar_entrada_texto";
    args = { ...base, p_nome_perfil: str(contato?.profile?.name, 80), p_tipo: normalizarTipo(message.type),
      p_texto: message.type === "text" ? str((message.text as Json | undefined)?.body, 1000) : null, p_momento: momento };
  }
  const result = await callRpc(name, args);
  if (!result.ok) {
    console.error("portaria_webhook_falhou", name, result.code);
    return false;
  }
  return true;
}

/** Mensagens do cliente (field `messages` de um número da portaria). Devolve false se a gravação falhou. */
export async function processarMensagensDaPortaria(value: PortariaValue, phoneNumberId: string, callRpc: CallRpc): Promise<boolean> {
  for (const message of value.messages ?? []) {
    if (!(await processarMensagemDaPortaria(message, value.contacts, phoneNumberId, callRpc))) return false;
  }
  return true;
}

/** Ecos do app de WhatsApp Business (`smb_message_echoes`): mensagem da equipe, inclusive edit e revoke. */
export async function processarEcosDaPortaria(value: PortariaValue, phoneNumberId: string, callRpc: CallRpc): Promise<boolean> {
  const ecos = [...(value.message_echoes ?? []), ...(value.messages ?? [])];
  for (const echo of ecos) {
    const wamid = str(echo?.id);
    if (!wamid) continue;
    const para = digits(echo.to) ?? digits(echo.recipient_id);
    const waUserId = str(echo.to_user_id, 100) ?? str(echo.recipient_user_id, 100);
    if (!para && !waUserId) continue;
    const result = await callRpc("portaria_registrar_eco", {
      p_phone_number_id: phoneNumberId,
      p_wamid: wamid,
      p_para: para,
      p_para_user_id: waUserId,
      p_tipo: normalizarTipo(echo.type),
      p_momento: isoFromUnix(echo.timestamp),
    });
    if (!result.ok) {
      console.error("portaria_webhook_eco_falhou", result.code);
      return false;
    }
  }
  return true;
}

/** `account_update`: só ACCOUNT_OFFBOARDED age; os outros eventos são ignorados. */
export async function processarAccountUpdate(value: PortariaValue, entryId: unknown, callRpc: CallRpc): Promise<boolean> {
  const evento = str(value?.event, 60)?.toUpperCase();
  if (evento !== "ACCOUNT_OFFBOARDED" && evento !== "OFFBOARDED") return true;
  const identificador = str(value.phone_number_id, 60) ?? str(value.waba_info?.waba_id, 60) ?? str(entryId, 60);
  if (!identificador) return true;
  const result = await callRpc("portaria_marcar_offboarded", { p_identificador: identificador, p_motivo: motivoOffboarding(value) });
  if (!result.ok) {
    console.error("portaria_webhook_offboarded_falhou", result.code);
    return false;
  }
  return true;
}
