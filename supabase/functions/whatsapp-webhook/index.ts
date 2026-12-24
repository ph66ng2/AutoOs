// Webhook do WhatsApp Cloud API para o número do envio central (`envio-whatsapp`).
//
// GET: verificação da assinatura do webhook no app da Meta (hub.challenge).
// POST: eventos do número. Cada evento vai para uma função SQL que deduplica e aplica o efeito
// na mesma transação (`whatsapp_webhook_registrar_status` / `_mensagem`, migration 0069):
//   * statuses[]: entrega da mensagem enviada (enviada → entregue → lida, ou falhou), sem regredir;
//   * messages[]: registra o instante da última entrada, liga a resposta do cliente à OS, grava no histórico da OS e avisa a equipe.
// Números da Portaria Digital (`portaria_config`, coexistência) seguem outro caminho: `_shared/portaria-webhook.ts`.
// Esta função nunca responde ao cliente, nunca registra aprovação/recusa e nunca mexe em senha.
//
// Segurança: o corpo bruto é conferido com `X-Hub-Signature-256` (HMAC-SHA256 com o app secret)
// antes de qualquer leitura. Sem o segredo configurado, nada é processado. Nenhum segredo,
// telefone ou texto de mensagem vai para log ou resposta.

import {
  criarResolvedorDePortaria,
  criarVerificadorContextoBmibot,
  processarAccountUpdate,
  processarEcosDaPortaria,
  processarMensagemDaPortaria,
  type PortariaValue,
} from "../_shared/portaria-webhook.ts";

const MAX_BODY_BYTES = 1_000_000;
const MIN_VERIFY_TOKEN_LENGTH = 16;
const ERROR_MAX_CHARS = 300;
const TEXT_MAX_CHARS = 4000;

type RpcResult = { ok: true; data: unknown } | { ok: false; code: string };
type Context = { url: string; key: string };

type StatusEvent = {
  id?: unknown;
  status?: unknown;
  timestamp?: unknown;
  errors?: Array<{ code?: unknown; title?: unknown; message?: unknown; error_data?: { details?: unknown } }>;
};

type MessageEvent = {
  id?: unknown;
  from?: unknown;
  timestamp?: unknown;
  type?: unknown;
  context?: { id?: unknown };
  text?: { body?: unknown };
  button?: { text?: unknown };
  interactive?: { button_reply?: { title?: unknown }; list_reply?: { title?: unknown } };
  reaction?: { message_id?: unknown; emoji?: unknown };
  image?: { caption?: unknown };
  video?: { caption?: unknown };
  document?: { caption?: unknown };
};

type ChangeValue = {
  metadata?: { phone_number_id?: unknown };
  contacts?: Array<{ wa_id?: unknown; profile?: { name?: unknown } }>;
  statuses?: StatusEvent[];
  messages?: MessageEvent[];
};

function textResponse(body: string, status: number) {
  return new Response(body, {
    status,
    headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store" },
  });
}

function jsonResponse(body: Record<string, unknown>, status: number) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json; charset=utf-8", "Cache-Control": "no-store" },
  });
}

function getServerKey(): string | null {
  const keysJson = Deno.env.get("SUPABASE_SECRET_KEYS");
  if (keysJson) {
    try {
      const keys = JSON.parse(keysJson) as Record<string, unknown>;
      if (typeof keys.default === "string" && keys.default.length > 0) return keys.default;
    } catch {
      console.error("whatsapp_webhook_secret_keys_invalid");
      return null;
    }
  }
  return Deno.env.get("SUPABASE_SERVICE_ROLE_KEY") || null;
}

function serviceHeaders(key: string): Headers {
  const headers = new Headers({ apikey: key, "Content-Type": "application/json" });
  if (key.startsWith("eyJ")) headers.set("Authorization", `Bearer ${key}`);
  return headers;
}

function bytesEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let index = 0; index < a.length; index += 1) diff |= a[index] ^ b[index];
  return diff === 0;
}

const encoder = new TextEncoder();

/** Compara em tempo constante, inclusive no tamanho: compara os SHA-256 dos dois valores. */
async function secretMatches(received: string | null, expected: string): Promise<boolean> {
  if (received === null) return false;
  const [a, b] = await Promise.all([
    crypto.subtle.digest("SHA-256", encoder.encode(received)),
    crypto.subtle.digest("SHA-256", encoder.encode(expected)),
  ]);
  return bytesEqual(new Uint8Array(a), new Uint8Array(b));
}

function hexToBytes(hex: string): Uint8Array {
  const out = new Uint8Array(hex.length / 2);
  for (let index = 0; index < out.length; index += 1) out[index] = parseInt(hex.slice(index * 2, index * 2 + 2), 16);
  return out;
}

/** `X-Hub-Signature-256: sha256=<hex>` = HMAC-SHA256 do corpo bruto com o app secret. */
async function signatureMatches(body: Uint8Array, header: string | null, appSecret: string): Promise<boolean> {
  const match = /^sha256=([0-9a-fA-F]{64})$/.exec((header ?? "").trim());
  if (!match) return false;
  const key = await crypto.subtle.importKey("raw", encoder.encode(appSecret), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const expected = new Uint8Array(await crypto.subtle.sign("HMAC", key, body));
  return bytesEqual(hexToBytes(match[1].toLowerCase()), expected);
}

async function callRpc(context: Context, name: string, args: Record<string, unknown>): Promise<RpcResult> {
  let response: Response;
  try {
    response = await fetch(`${context.url}/rest/v1/rpc/${name}`, {
      method: "POST",
      headers: serviceHeaders(context.key),
      body: JSON.stringify(args),
    });
  } catch {
    return { ok: false, code: "REDE" };
  }
  let payload: unknown = null;
  try {
    payload = await response.json();
  } catch {
    // Corpo vazio.
  }
  if (response.ok) return { ok: true, data: payload };
  return { ok: false, code: `HTTP_${response.status}` };
}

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

/** Limpa o texto de erro da Meta: sem URLs nem sequências longas, até 300 caracteres. */
function scrubError(text: string): string {
  return text
    .replace(/https?:\/\/\S+/gi, "[url]")
    .replace(/[0-9a-f]{32,}/gi, "[REDACTED]")
    .replace(/\+?\d{8,}/g, "[numero]")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, ERROR_MAX_CHARS);
}

const MEDIA_LABEL: Record<string, string> = {
  image: "[Imagem]",
  video: "[Vídeo]",
  audio: "[Áudio]",
  document: "[Documento]",
  sticker: "[Figurinha]",
  location: "[Localização]",
  contacts: "[Contato compartilhado]",
};

/** Texto que a equipe vê e a mensagem citada. `null` = evento sem conteúdo para a equipe. */
function describeMessage(message: MessageEvent): { texto: string; contexto: string | null } | null {
  const type = typeof message.type === "string" ? message.type : "";
  let contexto = str(message.context?.id);
  let texto: string | null;
  switch (type) {
    case "text":
      texto = str(message.text?.body, TEXT_MAX_CHARS);
      break;
    case "button":
      texto = str(message.button?.text, TEXT_MAX_CHARS);
      break;
    case "interactive":
      texto = str(message.interactive?.button_reply?.title ?? message.interactive?.list_reply?.title, TEXT_MAX_CHARS);
      break;
    case "reaction": {
      const emoji = str(message.reaction?.emoji, 16);
      if (!emoji) return null; // Reação removida.
      contexto = str(message.reaction?.message_id) ?? contexto;
      texto = `Reagiu com ${emoji}`;
      break;
    }
    case "system":
      return null;
    default: {
      const label = MEDIA_LABEL[type] ?? "[Mensagem não suportada]";
      const media = (message as Record<string, { caption?: unknown } | undefined>)[type];
      const caption = str(media?.caption, TEXT_MAX_CHARS);
      texto = caption ? `${label} ${caption}` : label;
    }
  }
  return { texto: texto ?? "(mensagem sem texto)", contexto };
}

// Todos os eventos do pedido são processados, sem teto por quantidade: um teto que cortasse o
// pedido e respondesse 200 faria a Meta não reenviar, e o resto se perderia. A proteção contra
// pedido grande é o limite de tamanho do corpo (MAX_BODY_BYTES), que recusa o pedido inteiro com 413.
type NumeroDaPortaria = (phoneNumberId: string) => Promise<{ ok: true; portaria: boolean } | { ok: false }>;
type VerificadorContextoBmibot = (phoneNumberId: string, wamid: string) => Promise<{ ok: true; bmibot: boolean } | { ok: false }>;

/** Atualiza apenas a janela de entrada de 24h (whatsapp_ultima_entrada) sem encaminhar texto para OS. */
async function registrarJanelaEntradaBmibot(
  message: MessageEvent,
  phoneNumberId: string,
  context: Context,
): Promise<boolean> {
  const wamid = str(message?.id);
  const from = typeof message?.from === "string" ? message.from.replace(/\D/g, "") : "";
  if (!wamid || from.length < 8) return true;
  const result = await callRpc(context, "whatsapp_webhook_registrar_mensagem", {
    p_phone_number_id: phoneNumberId,
    p_wamid: wamid,
    p_de: from,
    p_nome_perfil: null,
    p_contexto_wamid: null,
    p_texto: null,
    p_momento: isoFromUnix(message.timestamp),
  });
  if (!result.ok) {
    console.error("whatsapp_webhook_janela_falhou", result.code);
    return false;
  }
  return true;
}

async function registrarMensagemBmibot(
  message: MessageEvent,
  value: ChangeValue,
  phoneNumberId: string,
  context: Context,
): Promise<boolean> {
  const wamid = str(message?.id);
  const from = typeof message?.from === "string" ? message.from.replace(/\D/g, "") : "";
  if (!wamid || from.length < 8) return true;
  const described = describeMessage(message);
  if (message.type === "system") return true; // Aviso da Meta, sem ação do cliente.
  const name = described ? str(value.contacts?.find((contact) => contact?.wa_id === message.from)?.profile?.name, 80) : null;
  const result = await callRpc(context, "whatsapp_webhook_registrar_mensagem", {
    p_phone_number_id: phoneNumberId,
    p_wamid: wamid,
    p_de: from,
    p_nome_perfil: name,
    p_contexto_wamid: described?.contexto ?? null,
    p_texto: described?.texto ?? null,
    p_momento: isoFromUnix(message.timestamp),
  });
  if (!result.ok) {
    console.error("whatsapp_webhook_mensagem_falhou", result.code);
    return false;
  }
  return true;
}

// Número compartilhado (BMIBOT + Portaria): status sempre seguem para o BMIBOT;
// mensagens citando um aviso de OS do BMIBOT vão para o BMIBOT, e o resto vai para a Portaria.
async function processChange(
  value: ChangeValue,
  context: Context,
  ehPortaria: NumeroDaPortaria,
  ehContextoBmibot: VerificadorContextoBmibot,
  portaria: { processada: boolean },
): Promise<boolean> {
  const phoneNumberId = str(value.metadata?.phone_number_id, 40);
  if (!phoneNumberId || !/^\d+$/.test(phoneNumberId)) return true;

  const numero = await ehPortaria(phoneNumberId);
  if (!numero.ok) {
    console.error("whatsapp_webhook_portaria_consulta_falhou");
    return false;
  }

  for (const status of value.statuses ?? []) {
    const wamid = str(status?.id);
    const estado = str(status?.status, 20);
    if (!wamid || !estado) continue;
    const erro = status.errors?.[0];
    const code = typeof erro?.code === "number" || typeof erro?.code === "string" ? String(erro.code) : null;
    const detail = str(erro?.error_data?.details, 600) ?? str(erro?.message, 600) ?? str(erro?.title, 600);
    const result = await callRpc(context, "whatsapp_webhook_registrar_status", {
      p_phone_number_id: phoneNumberId,
      p_wamid: wamid,
      p_status: estado,
      p_momento: isoFromUnix(status.timestamp),
      p_erro_codigo: code && /^\d{1,10}$/.test(code) ? code : null,
      p_erro_resumo: detail ? scrubError(detail) : null,
    });
    if (!result.ok) {
      console.error("whatsapp_webhook_status_falhou", result.code);
      return false;
    }
  }

  const rpc = (name: string, args: Record<string, unknown>) => callRpc(context, name, args);
  for (const message of value.messages ?? []) {
    if (!numero.portaria) {
      if (!(await registrarMensagemBmibot(message, value, phoneNumberId, context))) return false;
      continue;
    }
    if (message.type === "system") continue;
    const interactive = (message as Record<string, unknown>).interactive as { type?: unknown } | undefined;
    const ehFlow = message.type === "interactive" && interactive?.type === "nfm_reply";
    const contexto = ehFlow
      ? null
      : (str(message.context?.id) ?? (message.type === "reaction" ? str(message.reaction?.message_id) : null));
    if (contexto) {
      const check = await ehContextoBmibot(phoneNumberId, contexto);
      if (!check.ok) {
        console.error("whatsapp_webhook_portaria_contexto_falhou");
        return false;
      }
      if (check.bmibot) {
        if (!(await registrarMensagemBmibot(message, value, phoneNumberId, context))) return false;
        continue;
      }
    }
    if (!(await registrarJanelaEntradaBmibot(message, phoneNumberId, context))) {
      return false;
    }
    if (!(await processarMensagemDaPortaria(message as Record<string, unknown>, (value as PortariaValue).contacts, phoneNumberId, rpc))) {
      return false;
    }
    portaria.processada = true;
  }
  return true;
}

const MOTOR_TIMEOUT_MS = 15_000;
const MOTOR_ESPERA_FALLBACK_MS = 1_500;

/**
 * Dispara o motor da Portaria (portaria-whatsapp) logo depois que o webhook grava uma mensagem da portaria,
 * sem esperar o próximo minuto do pg_cron (que continua como rede de segurança).
 * Usa o segredo do processador central (x-processador-secret), o mesmo aceito pelo motor; sem ele,
 * usa a chave de serviço no Authorization. Qualquer falha aqui é só registrada: nunca muda a resposta à Meta.
 */
async function dispararMotorDaPortaria(supabaseUrl: string, serverKey: string): Promise<void> {
  const processor = Deno.env.get("ENVIO_WHATSAPP_PROCESSOR_SECRET");
  const headers = new Headers({ "Content-Type": "application/json" });
  if (processor && processor.length >= 32) {
    headers.set("x-processador-secret", processor);
  } else {
    const service = Deno.env.get("SUPABASE_SERVICE_ROLE_KEY") || serverKey;
    headers.set("Authorization", "Bearer " + service);
    headers.set("apikey", service);
  }
  try {
    const response = await fetch(supabaseUrl.replace(/\/+$/, "") + "/functions/v1/portaria-whatsapp", {
      method: "POST",
      headers,
      body: "{}",
      signal: AbortSignal.timeout(MOTOR_TIMEOUT_MS),
    });
    if (!response.ok) console.error("whatsapp_webhook_portaria_motor_status", response.status);
    await response.body?.cancel().catch(() => undefined);
  } catch {
    console.error("whatsapp_webhook_portaria_motor_falhou");
  }
}

/** Não segura a resposta à Meta: com EdgeRuntime.waitUntil o disparo segue após o 200; sem ele, espera no máximo 1,5 s. */
async function agendarMotorDaPortaria(supabaseUrl: string, serverKey: string): Promise<void> {
  const tarefa = dispararMotorDaPortaria(supabaseUrl, serverKey);
  const runtime = (globalThis as { EdgeRuntime?: { waitUntil?: (promise: Promise<unknown>) => void } }).EdgeRuntime;
  if (typeof runtime?.waitUntil === "function") {
    try {
      runtime.waitUntil(tarefa);
      return;
    } catch {
      // Sem suporte: cai na espera curta abaixo.
    }
  }
  await Promise.race([tarefa, new Promise<void>((resolve) => setTimeout(resolve, MOTOR_ESPERA_FALLBACK_MS))]);
}

async function handleVerification(request: Request): Promise<Response> {
  const params = new URL(request.url).searchParams;
  const expected = Deno.env.get("WHATSAPP_WEBHOOK_VERIFY_TOKEN");
  if (!expected || expected.length < MIN_VERIFY_TOKEN_LENGTH) {
    console.error("whatsapp_webhook_verify_token_missing");
    return textResponse("Forbidden", 403);
  }
  const challenge = params.get("hub.challenge") ?? "";
  const tokenOk = await secretMatches(params.get("hub.verify_token"), expected);
  if (params.get("hub.mode") !== "subscribe" || !tokenOk || !/^[A-Za-z0-9_-]{1,200}$/.test(challenge)) {
    return textResponse("Forbidden", 403);
  }
  return textResponse(challenge, 200);
}

async function handleEvent(request: Request): Promise<Response> {
  // O webhook é compartilhado pelos dois apps; a Meta assina cada evento com
  // o segredo do app remetente. Validamos ambos antes de rotear o conteúdo.
  const appSecrets = [Deno.env.get("WHATSAPP_APP_SECRET"), Deno.env.get("WHATSAPP_PORTARIA_APP_SECRET")]
    .filter((secret): secret is string => Boolean(secret));
  const supabaseUrl = Deno.env.get("SUPABASE_URL");
  const serverKey = getServerKey();
  if (appSecrets.length === 0 || !supabaseUrl || !serverKey) {
    console.error("whatsapp_webhook_server_configuration_missing");
    return jsonResponse({ erro: "Serviço temporariamente indisponível." }, 503);
  }

  const declaredLength = Number(request.headers.get("content-length") ?? "0");
  if (Number.isFinite(declaredLength) && declaredLength > MAX_BODY_BYTES) {
    return jsonResponse({ erro: "Corpo grande demais." }, 413);
  }
  // Corpo bruto: a assinatura é sobre os bytes exatamente como chegaram.
  const body = new Uint8Array(await request.arrayBuffer());
  if (body.length > MAX_BODY_BYTES) return jsonResponse({ erro: "Corpo grande demais." }, 413);

  const assinaturaValida = await Promise.all(appSecrets.map((secret) => signatureMatches(body, request.headers.get("x-hub-signature-256"), secret)));
  if (!assinaturaValida.some(Boolean)) {
    return jsonResponse({ erro: "Não autorizado." }, 401);
  }

  let payload: { object?: unknown; entry?: Array<{ changes?: Array<{ field?: unknown; value?: ChangeValue }> }> };
  try {
    payload = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(body));
  } catch {
    return jsonResponse({ erro: "Corpo inválido." }, 400);
  }
  if (payload?.object !== "whatsapp_business_account" || !Array.isArray(payload.entry)) {
    return jsonResponse({ ok: true }, 200);
  }

  const context = { url: supabaseUrl, key: serverKey };
  const rpc = (name: string, args: Record<string, unknown>) => callRpc(context, name, args);
  const ehPortaria = criarResolvedorDePortaria(rpc);
  const ehContextoBmibot = criarVerificadorContextoBmibot(rpc);
  const portaria = { processada: false };
  for (const entry of payload.entry) {
    for (const change of entry?.changes ?? []) {
      if (!change?.value) continue;
      let gravou = true;
      switch (change.field) {
        case "messages":
          gravou = await processChange(change.value, context, ehPortaria, ehContextoBmibot, portaria);
          break;
        case "smb_message_echoes": {
          // Só número da portaria; qualquer outro é ignorado sem erro.
          const phoneNumberId = str(change.value.metadata?.phone_number_id, 40);
          if (!phoneNumberId || !/^\d+$/.test(phoneNumberId)) break;
          const numero = await ehPortaria(phoneNumberId);
          if (!numero.ok) gravou = false;
          else if (numero.portaria) gravou = await processarEcosDaPortaria(change.value as PortariaValue, phoneNumberId, rpc);
          break;
        }
        case "account_update":
          gravou = await processarAccountUpdate(change.value as PortariaValue, (entry as { id?: unknown }).id, rpc);
          break;
        default:
          // `history`, `smb_app_state_sync` e o resto: descartados sem escrita nem log (LGPD).
          break;
      }
      // Falha ao gravar: 503 para a Meta reenviar; o que já foi gravado é deduplicado.
      if (!gravou) {
        // O que já foi gravado pode ter enfileirado resposta: dispara o motor antes de pedir o reenvio.
        if (portaria.processada) await agendarMotorDaPortaria(supabaseUrl, serverKey);
        return jsonResponse({ erro: "Serviço temporariamente indisponível." }, 503);
      }
    }
  }
  if (portaria.processada) await agendarMotorDaPortaria(supabaseUrl, serverKey);
  return jsonResponse({ ok: true }, 200);
}

Deno.serve(async (request: Request) => {
  if (request.method === "GET") return handleVerification(request);
  if (request.method === "POST") return handleEvent(request);
  return jsonResponse({ erro: "Método não permitido." }, 405);
});

export {};
