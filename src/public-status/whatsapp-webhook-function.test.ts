// @vitest-environment node

import { createHmac, webcrypto } from "node:crypto";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const SUPABASE_URL = "https://projeto-teste.supabase.co";
const APP_SECRET = "app-secret-de-teste-1234567890";
const VERIFY_TOKEN = "verify-token-de-teste-123";
const PHONE_NUMBER_ID = "100200300400";
const CLIENTE = "5571999998888";
const TEXTO = "Pode fazer o serviço, obrigado";

type Handler = (request: Request) => Promise<Response> | Response;
let handler: Handler;
let environment: Record<string, string | undefined>;
let calls: Array<{ name: string; args: Record<string, any> }>;
let lookups: string[];
let numerosDaPortaria: Set<string>;
let wamidsBmibot: Set<string>;
let lookupFalha: boolean;
let contextoFalha: boolean;
let rpcReply: (name: string, args: Record<string, any>) => Response;

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

const sign = (raw: string, secret = APP_SECRET) => `sha256=${createHmac("sha256", secret).update(raw, "utf8").digest("hex")}`;

const envelope = (value: Record<string, unknown>, phoneNumberId = PHONE_NUMBER_ID) => ({
  object: "whatsapp_business_account",
  entry: [{ id: "WABA", changes: [{ field: "messages", value: { messaging_product: "whatsapp", metadata: { phone_number_id: phoneNumberId }, ...value } }] }],
});

const textMessage = (overrides: Record<string, unknown> = {}) => ({
  contacts: [{ wa_id: CLIENTE, profile: { name: "Maria" } }],
  messages: [{ id: "wamid.IN1", from: CLIENTE, timestamp: "1767000000", type: "text", text: { body: TEXTO }, ...overrides }],
});

async function post(payload: unknown, signature: string | null | ((raw: string) => string) = (raw) => sign(raw)) {
  const raw = typeof payload === "string" ? payload : JSON.stringify(payload);
  const headers: Record<string, string> = { "content-type": "application/json" };
  const value = typeof signature === "function" ? signature(raw) : signature;
  if (value) headers["x-hub-signature-256"] = value;
  const response = await handler(new Request(`${SUPABASE_URL}/functions/v1/whatsapp-webhook`, { method: "POST", headers, body: raw }));
  return { response, text: await response.text() };
}

async function verify(params: Record<string, string>) {
  const url = new URL(`${SUPABASE_URL}/functions/v1/whatsapp-webhook`);
  for (const [key, value] of Object.entries(params)) url.searchParams.set(key, value);
  const response = await handler(new Request(url, { method: "GET" }));
  return { response, text: await response.text() };
}

beforeAll(async () => {
  environment = {};
  vi.stubGlobal("crypto", webcrypto);
  vi.stubGlobal("Deno", {
    env: { get: (name: string) => environment[name] },
    serve: (next: Handler) => { handler = next; },
  });
  await import("../../supabase/functions/whatsapp-webhook/index.ts");
});

beforeEach(() => {
  environment = {
    SUPABASE_URL,
    SUPABASE_SECRET_KEYS: JSON.stringify({ default: "sb_secret_test_only" }),
    WHATSAPP_APP_SECRET: APP_SECRET,
    WHATSAPP_WEBHOOK_VERIFY_TOKEN: VERIFY_TOKEN,
  };
  calls = [];
  lookups = [];
  numerosDaPortaria = new Set();
  wamidsBmibot = new Set();
  lookupFalha = false;
  contextoFalha = false;
  rpcReply = (name) => json(name === "whatsapp_webhook_registrar_status" ? "ATUALIZADO" : [{ resultado: "LIGADA_CONTEXTO", equipamento_id: 28 }]);
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  vi.spyOn(console, "warn").mockImplementation(() => undefined);
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(input instanceof Request ? input.url : input.toString());
    const name = url.pathname.split("/rpc/")[1];
    if (!name) throw new Error(`chamada inesperada fora do banco: ${url.host}`);
    const args = JSON.parse(String(init?.body));
    if (name === "portaria_empresa_do_numero") {
      lookups.push(args.p_phone_number_id);
      if (lookupFalha) return json({ message: "erro" }, 500);
      return json(numerosDaPortaria.has(args.p_phone_number_id) ? 7 : null);
    }
    if (name === "portaria_wamid_do_envio_central") {
      if (contextoFalha) return json({ message: "erro" }, 500);
      return json(wamidsBmibot.has(args.p_wamid));
    }
    calls.push({ name, args });
    return rpcReply(name, args);
  }));
});

describe("whatsapp-webhook: verificação (GET)", () => {
  it("devolve o hub.challenge em texto puro quando o token confere", async () => {
    const { response, text } = await verify({ "hub.mode": "subscribe", "hub.verify_token": VERIFY_TOKEN, "hub.challenge": "1158201444" });
    expect(response.status).toBe(200);
    expect(response.headers.get("content-type")).toContain("text/plain");
    expect(text).toBe("1158201444");
  });

  it("recusa token errado, modo errado ou token não configurado", async () => {
    expect((await verify({ "hub.mode": "subscribe", "hub.verify_token": "outro-token-qualquer-123", "hub.challenge": "1" })).response.status).toBe(403);
    expect((await verify({ "hub.mode": "unsubscribe", "hub.verify_token": VERIFY_TOKEN, "hub.challenge": "1" })).response.status).toBe(403);
    expect((await verify({ "hub.mode": "subscribe", "hub.challenge": "1" })).response.status).toBe(403);
    environment.WHATSAPP_WEBHOOK_VERIFY_TOKEN = undefined;
    const semToken = await verify({ "hub.mode": "subscribe", "hub.verify_token": "", "hub.challenge": "1" });
    expect(semToken.response.status).toBe(403);
    expect(semToken.text).not.toContain("1");
  });
});

describe("whatsapp-webhook: assinatura (POST)", () => {
  it("aceita assinatura válida sobre o corpo bruto", async () => {
    // Corpo com espaços e acento: re-serializar o JSON mudaria a assinatura.
    const raw = `{ "object": "whatsapp_business_account",  "entry": [], "nota": "ação" }`;
    const { response } = await post(raw);
    expect(response.status).toBe(200);
  });

  it("recusa assinatura ausente, malformada ou de outro segredo, sem tocar no banco", async () => {
    const payload = envelope(textMessage());
    expect((await post(payload, null)).response.status).toBe(401);
    expect((await post(payload, "sha256=abc")).response.status).toBe(401);
    expect((await post(payload, (raw) => sign(raw, "outro-segredo"))).response.status).toBe(401);
    expect((await post(payload, (raw) => sign(`${raw} `))).response.status).toBe(401);
    expect(calls).toEqual([]);
  });

  it("aceita a assinatura do app da portaria sem trocar o segredo do BMIBOT", async () => {
    const segredoPortaria = "segredo-app-portaria-teste-123456";
    environment.WHATSAPP_PORTARIA_APP_SECRET = segredoPortaria;
    const { response } = await post(envelope(textMessage()), (raw) => sign(raw, segredoPortaria));
    expect(response.status).toBe(200);
    expect(environment.WHATSAPP_APP_SECRET).toBe(APP_SECRET);
  });

  it("falha fechado sem o app secret: 503 e nada processado", async () => {
    environment.WHATSAPP_APP_SECRET = undefined;
    const { response, text } = await post(envelope(textMessage()), (raw) => sign(raw));
    expect(response.status).toBe(503);
    expect(text).not.toMatch(/WHATSAPP_APP_SECRET/);
    expect(calls).toEqual([]);
  });

  it("corpo assinado mas inválido é 400; outro objeto é ignorado com 200", async () => {
    expect((await post("{não é json")).response.status).toBe(400);
    expect((await post({ object: "page", entry: [] })).response.status).toBe(200);
    expect(calls).toEqual([]);
  });

  it("recusa outros métodos", async () => {
    const response = await handler(new Request(`${SUPABASE_URL}/functions/v1/whatsapp-webhook`, { method: "PUT" }));
    expect(response.status).toBe(405);
  });
});

describe("whatsapp-webhook: statuses", () => {
  it("envia cada status ao banco com momento e erro sanitizado", async () => {
    const { response, text } = await post(envelope({
      statuses: [
        { id: "wamid.OUT1", status: "delivered", timestamp: "1767000000", recipient_id: CLIENTE },
        {
          id: "wamid.OUT2", status: "failed", timestamp: "1767000060", recipient_id: CLIENTE,
          errors: [{ code: 131026, title: "Message undeliverable", error_data: { details: `Número ${CLIENTE} sem WhatsApp, veja https://developers.facebook.com/x` } }],
        },
      ],
    }));
    expect(response.status).toBe(200);
    expect(JSON.parse(text)).toEqual({ ok: true });
    expect(calls.map((call) => call.name)).toEqual(["whatsapp_webhook_registrar_status", "whatsapp_webhook_registrar_status"]);
    expect(calls[0].args).toEqual({
      p_phone_number_id: PHONE_NUMBER_ID, p_wamid: "wamid.OUT1", p_status: "delivered",
      p_momento: new Date(1767000000 * 1000).toISOString(), p_erro_codigo: null, p_erro_resumo: null,
    });
    expect(calls[1].args).toMatchObject({ p_wamid: "wamid.OUT2", p_status: "failed", p_erro_codigo: "131026" });
    expect(calls[1].args.p_erro_resumo).not.toContain(CLIENTE);
    expect(calls[1].args.p_erro_resumo).not.toContain("facebook.com");
    expect(calls[1].args.p_erro_resumo.length).toBeLessThanOrEqual(300);
  });

  it("status fora de ordem ou repetido não regride: o banco decide e a Meta recebe 200", async () => {
    const respostas = ["ATUALIZADO", "SEM_MUDANCA", "DUPLICADO"];
    rpcReply = () => json(respostas.shift());
    const read = envelope({ statuses: [{ id: "wamid.OUT1", status: "read", timestamp: "1767000100" }] });
    const delivered = envelope({ statuses: [{ id: "wamid.OUT1", status: "delivered", timestamp: "1767000050" }] });
    expect((await post(read)).response.status).toBe(200);
    expect((await post(delivered)).response.status).toBe(200);
    expect((await post(delivered)).response.status).toBe(200);
    expect(calls.map((call) => call.args.p_status)).toEqual(["read", "delivered", "delivered"]);
  });
});

describe("whatsapp-webhook: mensagens do cliente", () => {
  it("leva a mensagem citada (context.id), o nome do perfil e o texto ao banco", async () => {
    const { response } = await post(envelope(textMessage({ context: { from: PHONE_NUMBER_ID, id: "wamid.ORCAMENTO" } })));
    expect(response.status).toBe(200);
    expect(calls).toEqual([{
      name: "whatsapp_webhook_registrar_mensagem",
      args: {
        p_phone_number_id: PHONE_NUMBER_ID, p_wamid: "wamid.IN1", p_de: CLIENTE, p_nome_perfil: "Maria",
        p_contexto_wamid: "wamid.ORCAMENTO", p_texto: TEXTO, p_momento: new Date(1767000000 * 1000).toISOString(),
      },
    }]);
  });

  it("sem mensagem citada o banco liga pelo telefone; ambíguo não liga a nenhuma OS", async () => {
    rpcReply = () => json([{ resultado: "AMBIGUA", equipamento_id: null }]);
    const { response, text } = await post(envelope(textMessage()));
    expect(response.status).toBe(200);
    expect(calls[0].args.p_contexto_wamid).toBeNull();
    // A resposta à Meta não revela OS, resultado nem dados.
    expect(JSON.parse(text)).toEqual({ ok: true });
  });

  it("reentrega da mesma mensagem é repassada com o mesmo wamid (o banco deduplica)", async () => {
    const respostas = [[{ resultado: "LIGADA_TELEFONE", equipamento_id: 28 }], [{ resultado: "DUPLICADO", equipamento_id: null }]];
    rpcReply = () => json(respostas.shift());
    const payload = envelope(textMessage());
    expect((await post(payload)).response.status).toBe(200);
    expect((await post(payload)).response.status).toBe(200);
    expect(calls.map((call) => call.args.p_wamid)).toEqual(["wamid.IN1", "wamid.IN1"]);
  });

  it("botão, reação e mídia viram texto legível; reação removida só registra a janela; sistema é ignorado", async () => {
    await post(envelope({
      messages: [
        { id: "w1", from: CLIENTE, type: "button", button: { text: "Aprovar" }, context: { id: "wamid.ORC" } },
        { id: "w2", from: CLIENTE, type: "reaction", reaction: { message_id: "wamid.ORC", emoji: "👍" } },
        { id: "w3", from: CLIENTE, type: "image", image: { caption: "foto da peça", id: "media-1" } },
        { id: "w4", from: CLIENTE, type: "reaction", reaction: { message_id: "wamid.ORC", emoji: "" } },
        { id: "w5", from: CLIENTE, type: "system", system: { body: "mudou de número" } },
      ],
    }));
    expect(calls.map((call) => [call.args.p_wamid, call.args.p_texto, call.args.p_contexto_wamid])).toEqual([
      ["w1", "Aprovar", "wamid.ORC"],
      ["w2", "Reagiu com 👍", "wamid.ORC"],
      ["w3", "[Imagem] foto da peça", null],
      ["w4", null, null],
    ]);
  });

  it("toda mensagem recebida leva o instante assinado ao banco (janela de 24h), sem nome quando não há texto", async () => {
    await post(envelope({
      contacts: [{ wa_id: CLIENTE, profile: { name: "Maria" } }],
      messages: [
        { id: "j1", from: CLIENTE, timestamp: "1767000000", type: "text", text: { body: TEXTO } },
        { id: "j2", from: CLIENTE, timestamp: "1767000060", type: "reaction", reaction: { message_id: "wamid.X", emoji: "" } },
        { id: "j3", from: CLIENTE, timestamp: "não-é-número", type: "text", text: { body: TEXTO } },
      ],
    }));
    expect(calls.map((call) => [call.args.p_wamid, call.args.p_momento, call.args.p_nome_perfil])).toEqual([
      ["j1", new Date(1767000000 * 1000).toISOString(), "Maria"],
      ["j2", new Date(1767000060 * 1000).toISOString(), null],
      ["j3", null, "Maria"],
    ]);
  });

  it("número desconhecido: 200 para a Meta, nada acontece além da consulta", async () => {
    rpcReply = () => json([{ resultado: "NUMERO_DESCONHECIDO", equipamento_id: null }]);
    const { response } = await post(envelope(textMessage(), "999"));
    expect(response.status).toBe(200);
    expect(calls.map((call) => call.name)).toEqual(["whatsapp_webhook_registrar_mensagem"]);
    expect(calls[0].args.p_phone_number_id).toBe("999");
  });

  it("phone_number_id ausente ou inválido é ignorado sem chamar o banco", async () => {
    expect((await post(envelope(textMessage(), "abc"))).response.status).toBe(200);
    expect(calls).toEqual([]);
  });

  it("processa todos os eventos de um pedido com mais de 200 eventos, de vários changes", async () => {
    const statuses = Array.from({ length: 150 }, (_, i) => ({ id: `wamid.OUT${i}`, status: "delivered", timestamp: "1767000000" }));
    const messages = Array.from({ length: 151 }, (_, i) => ({ id: `wamid.IN${i}`, from: CLIENTE, timestamp: "1767000000", type: "text", text: { body: TEXTO } }));
    const value = (extra: Record<string, unknown>) => ({ messaging_product: "whatsapp", metadata: { phone_number_id: PHONE_NUMBER_ID }, ...extra });
    const { response } = await post({
      object: "whatsapp_business_account",
      entry: [
        { id: "WABA", changes: [{ field: "messages", value: value({ statuses }) }] },
        { id: "WABA", changes: [{ field: "messages", value: value({ messages }) }] },
      ],
    });
    expect(response.status).toBe(200);
    expect(calls.filter((call) => call.name === "whatsapp_webhook_registrar_status")).toHaveLength(150);
    expect(calls.filter((call) => call.name === "whatsapp_webhook_registrar_mensagem")).toHaveLength(151);
    const wamids = new Set(calls.map((call) => call.args.p_wamid));
    expect(wamids.size).toBe(301);
    expect(wamids.has("wamid.IN150")).toBe(true);
  });

  it("falha ao gravar devolve 503 para a Meta reenviar, sem detalhes", async () => {
    rpcReply = () => json({ message: "relation does not exist" }, 500);
    const { response, text } = await post(envelope(textMessage()));
    expect(response.status).toBe(503);
    expect(text).not.toContain("relation");
  });
});

describe("whatsapp-webhook: escopo e privacidade", () => {
  it("só chama as duas entradas do webhook: nada de aprovação, senha ou resposta ao cliente", async () => {
    await post(envelope({
      ...textMessage({ type: "button", button: { text: "APROVADO" }, text: undefined }),
      statuses: [{ id: "wamid.OUT1", status: "read", timestamp: "1767000000" }],
    }));
    const nomes = new Set(calls.map((call) => call.name));
    expect([...nomes].sort()).toEqual(["whatsapp_webhook_registrar_mensagem", "whatsapp_webhook_registrar_status"]);
    for (const nome of nomes) expect(nome).not.toMatch(/aprov|senha|resposta|decis|enviar/i);
    // fetch só foi ao banco (o mock lança erro para qualquer outro host, como graph.facebook.com).
  });

  it("nunca registra segredo, telefone ou texto do cliente em log", async () => {
    const logs: string[] = [];
    for (const method of ["log", "warn", "error", "info", "debug"] as const) {
      vi.spyOn(console, method).mockImplementation((...args: unknown[]) => { logs.push(args.map(String).join(" ")); });
    }
    rpcReply = () => json({ message: `erro ${CLIENTE} ${TEXTO}` }, 500);
    await post(envelope(textMessage()));
    await post(envelope(textMessage()), (raw) => sign(raw, "segredo-errado"));
    environment.WHATSAPP_APP_SECRET = undefined;
    await post(envelope(textMessage()));
    await verify({ "hub.mode": "subscribe", "hub.verify_token": "token-errado-xxxxxxxx", "hub.challenge": "1" });

    const everything = logs.join("\n");
    for (const proibido of [CLIENTE, TEXTO, APP_SECRET, VERIFY_TOKEN, "sb_secret_test_only", "Maria"]) {
      expect(everything).not.toContain(proibido);
    }
  });
});

const PORTARIA_ID = "555666777888";
const CLIENTE_USER = "BR.1a2b3c";

const envelopePortaria = (field: string, value: Record<string, unknown>, phoneNumberId = PORTARIA_ID) => ({
  object: "whatsapp_business_account",
  entry: [{ id: "WABA9", changes: [{ field, value: { messaging_product: "whatsapp", metadata: { phone_number_id: phoneNumberId }, ...value } }] }],
});

describe("whatsapp-webhook: Portaria Digital", () => {
  beforeEach(() => {
    numerosDaPortaria = new Set([PORTARIA_ID]);
    rpcReply = () => json([{ resultado: "REGISTRADA", sessao_id: 1, acao: null }]);
  });

  it("no mesmo número do BMIBOT: status vai para o BMIBOT e mensagem comum vai para a Portaria", async () => {
    const { response } = await post(envelopePortaria("messages", {
      ...textMessage(),
      statuses: [{ id: "wamid.OUT1", status: "read", timestamp: "1767000000" }],
    }));
    expect(response.status).toBe(200);
    expect(calls.map((c) => [c.name, c.args.p_texto ?? null])).toEqual([
      ["whatsapp_webhook_registrar_status", null],
      ["whatsapp_webhook_registrar_mensagem", null],
      ["portaria_registrar_entrada_texto", "Pode fazer o serviço, obrigado"],
    ]);
  });

  it("coexistência lógica no mesmo número: resposta citando aviso de OS vai para o BMIBOT; resposta a outra mensagem ou Flow vai para a Portaria", async () => {
    wamidsBmibot = new Set(["wamid.OS_BMIBOT_1"]);
    const { response } = await post(envelopePortaria("messages", {
      contacts: [{ wa_id: CLIENTE, profile: { name: "Maria" } }],
      messages: [
        { id: "wamid.R1", from: CLIENTE, timestamp: "1767000000", type: "text", context: { id: "wamid.OS_BMIBOT_1" }, text: { body: TEXTO } },
        { id: "wamid.R2", from: CLIENTE, timestamp: "1767000001", type: "text", context: { id: "wamid.PORTARIA_MSG" }, text: { body: "Oi" } },
        {
          id: "wamid.R3", from: CLIENTE, timestamp: "1767000002", type: "interactive",
          context: { id: "wamid.OS_BMIBOT_1" },
          interactive: { type: "nfm_reply", nfm_reply: { name: "flow", response_json: JSON.stringify({ flow_token: "tok1", cnpj: "00000000000191" }) } },
        },
      ],
    }));
    expect(response.status).toBe(200);
    expect(calls.map((c) => [c.name, c.args.p_wamid, c.args.p_texto ?? null])).toEqual([
      ["whatsapp_webhook_registrar_mensagem", "wamid.R1", TEXTO],
      ["whatsapp_webhook_registrar_mensagem", "wamid.R2", null],
      ["portaria_registrar_entrada_texto", "wamid.R2", "Oi"],
      ["whatsapp_webhook_registrar_mensagem", "wamid.R3", null],
      ["portaria_registrar_resposta_flow", "wamid.R3", null],
    ]);
    expect(calls[0].args.p_contexto_wamid).toBe("wamid.OS_BMIBOT_1");
  });

  it("falha ao consultar contexto do BMIBOT devolve 503 para a Meta reenviar", async () => {
    contextoFalha = true;
    const { response } = await post(envelopePortaria("messages", {
      messages: [{ id: "wamid.R9", from: CLIENTE, timestamp: "1767000000", type: "text", context: { id: "wamid.CTX" }, text: { body: "Ok" } }],
    }));
    expect(response.status).toBe(503);
    expect(calls).toEqual([]);
  });

  it("notificação type system não vira entrada do cliente", async () => {
    const { response } = await post(envelopePortaria("messages", {
      messages: [{ id: "wamid.SYS1", from: CLIENTE, timestamp: "1767000000", type: "system", system: { body: "mudou de número" } }],
    }));
    expect(response.status).toBe(200);
    expect(calls).toEqual([]);
  });

  it("consulta o número uma vez por pedido (cache) e o BMIBOT segue intacto em outro número", async () => {
    await post({
      object: "whatsapp_business_account",
      entry: [{ id: "W", changes: [
        { field: "messages", value: { metadata: { phone_number_id: PORTARIA_ID }, ...textMessage({ id: "wamid.A" }) } },
        { field: "messages", value: { metadata: { phone_number_id: PORTARIA_ID }, ...textMessage({ id: "wamid.B" }) } },
        { field: "messages", value: { metadata: { phone_number_id: PHONE_NUMBER_ID }, ...textMessage({ id: "wamid.C" }) } },
      ] }],
    });
    expect(lookups).toEqual([PORTARIA_ID, PHONE_NUMBER_ID]);
    expect(calls.map((c) => c.name)).toEqual([
      "whatsapp_webhook_registrar_mensagem", "portaria_registrar_entrada_texto",
      "whatsapp_webhook_registrar_mensagem", "portaria_registrar_entrada_texto",
      "whatsapp_webhook_registrar_mensagem",
    ]);
    // Nos eventos da Portaria, whatsapp_webhook_registrar_mensagem vai com p_texto=null (só janela 24h).
    expect(calls[0].args.p_texto).toBeNull();
    expect(calls[2].args.p_texto).toBeNull();
    expect(calls[4].args.p_texto).toBeTruthy();
  });

  it("mensagem comum: entrada com tipo normalizado, nome, user id e momento; sem texto", async () => {
    await post(envelopePortaria("messages", {
      contacts: [{ wa_id: CLIENTE, user_id: CLIENTE_USER, profile: { name: "Maria" } }],
      messages: [{ id: "wamid.IN9", from: CLIENTE, timestamp: "1767000000", type: "Image", image: { caption: TEXTO } }],
    }));
    expect(calls).toEqual([
      {
        name: "whatsapp_webhook_registrar_mensagem",
        args: {
          p_phone_number_id: PORTARIA_ID, p_wamid: "wamid.IN9", p_de: CLIENTE,
          p_nome_perfil: null, p_contexto_wamid: null, p_texto: null, p_momento: "2025-12-29T09:20:00.000Z",
        },
      },
      {
        name: "portaria_registrar_entrada_texto",
        args: {
          p_phone_number_id: PORTARIA_ID, p_wamid: "wamid.IN9", p_de: CLIENTE, p_wa_user_id: CLIENTE_USER,
          p_nome_perfil: "Maria", p_tipo: "image", p_texto: null, p_momento: "2025-12-29T09:20:00.000Z",
        },
      },
    ]);
    expect(JSON.stringify(calls)).not.toContain(TEXTO);
  });

  it("tipo estranho ou ausente vira 'outro'; momento inválido vira null; from_user_id tem prioridade", async () => {
    await post(envelopePortaria("messages", {
      messages: [
        { id: "wamid.1", from: CLIENTE, timestamp: "abc", type: "123" },
        { id: "wamid.2", from: CLIENTE, from_user_id: "BR.zzz" },
      ],
    }));
    const portariaCalls = calls.filter((c) => c.name === "portaria_registrar_entrada_texto");
    expect(portariaCalls.map((c) => [c.args.p_tipo, c.args.p_momento, c.args.p_wa_user_id])).toEqual([["outro", null, null], ["outro", null, "BR.zzz"]]);
  });

  it("nfm_reply: registra a resposta do Flow com o flow_token", async () => {
    await post(envelopePortaria("messages", {
      messages: [{
        id: "wamid.F1", from: CLIENTE, timestamp: "1767000000", type: "interactive",
        interactive: { type: "nfm_reply", nfm_reply: { name: "flow", response_json: JSON.stringify({ flow_token: "tok123", cnpj: "00000000000191" }) } },
      }],
    }));
    const flowCalls = calls.filter((c) => c.name === "portaria_registrar_resposta_flow");
    expect(flowCalls).toHaveLength(1);
    expect(calls.some((c) => c.name === "whatsapp_webhook_registrar_mensagem" && c.args.p_texto === null)).toBe(true);
    expect(flowCalls[0].args).toMatchObject({
      p_phone_number_id: PORTARIA_ID, p_wamid: "wamid.F1", p_de: CLIENTE, p_flow_token: "tok123",
      p_resposta: { flow_token: "tok123", cnpj: "00000000000191" },
    });
  });

  it("nfm_reply com JSON inválido não quebra: objeto vazio e token do nfm_reply", async () => {
    const { response } = await post(envelopePortaria("messages", {
      messages: [{ id: "wamid.F2", from: CLIENTE, type: "interactive", interactive: { type: "nfm_reply", nfm_reply: { response_json: "{quebrado", flow_token: "tok9" } } }],
    }));
    expect(response.status).toBe(200);
    const flowCall = calls.find((c) => c.name === "portaria_registrar_resposta_flow");
    expect(flowCall?.args).toMatchObject({ p_resposta: {}, p_flow_token: "tok9" });
  });

  it("botão e lista: registra o id escolhido; interativo sem id vira entrada", async () => {
    await post(envelopePortaria("messages", {
      messages: [
        { id: "wamid.B1", from: CLIENTE, type: "interactive", interactive: { type: "button_reply", button_reply: { id: "confirmo", title: "Confirmo" } } },
        { id: "wamid.B2", from: CLIENTE, type: "interactive", interactive: { type: "list_reply", list_reply: { id: "assunto:SUPORTE", title: "Suporte" } } },
        { id: "wamid.B3", from: CLIENTE, type: "interactive", interactive: { type: "outro" } },
      ],
    }));
    const portariaCalls = calls.filter((c) => c.name.startsWith("portaria_"));
    expect(portariaCalls.map((c) => [c.name, c.args.p_id_botao ?? c.args.p_tipo])).toEqual([
      ["portaria_registrar_botao_v2", "confirmo"],
      ["portaria_registrar_botao_v2", "assunto:SUPORTE"],
      ["portaria_registrar_entrada_texto", "interactive"],
    ]);
    expect(JSON.stringify(calls)).not.toContain("Confirmo");
  });

  it("eco da equipe (smb_message_echoes): registra para o cliente, inclusive edit e revoke", async () => {
    await post(envelopePortaria("smb_message_echoes", {
      message_echoes: [
        { id: "wamid.E1", from: "5571911112222", to: CLIENTE, timestamp: "1767000000", type: "text", text: { body: TEXTO } },
        { id: "wamid.E2", to: CLIENTE, to_user_id: CLIENTE_USER, type: "revoke" },
        { id: "wamid.E3", to: CLIENTE, type: "edit" },
      ],
    }));
    expect(calls.map((c) => [c.name, c.args.p_wamid, c.args.p_para, c.args.p_para_user_id, c.args.p_tipo])).toEqual([
      ["portaria_registrar_eco", "wamid.E1", CLIENTE, null, "text"],
      ["portaria_registrar_eco", "wamid.E2", CLIENTE, CLIENTE_USER, "revoke"],
      ["portaria_registrar_eco", "wamid.E3", CLIENTE, null, "edit"],
    ]);
    expect(calls[0].args.p_momento).toBe("2025-12-29T09:20:00.000Z");
    expect(JSON.stringify(calls)).not.toContain(TEXTO);
  });

  it("eco no formato messages[] e eco de número que não é da portaria", async () => {
    await post(envelopePortaria("smb_message_echoes", { messages: [{ id: "wamid.E4", to: CLIENTE, type: "text" }] }));
    expect(calls.map((c) => c.args.p_wamid)).toEqual(["wamid.E4"]);
    calls.length = 0;
    const { response } = await post(envelopePortaria("smb_message_echoes", { message_echoes: [{ id: "wamid.E5", to: CLIENTE, type: "text" }] }, PHONE_NUMBER_ID));
    expect(response.status).toBe(200);
    expect(calls).toEqual([]);
  });

  it("account_update ACCOUNT_OFFBOARDED marca a portaria; outros eventos são ignorados", async () => {
    await post(envelopePortaria("account_update", { event: "ACCOUNT_OFFBOARDED", waba_info: { waba_id: "WABA77" } }, PORTARIA_ID));
    expect(calls).toEqual([{ name: "portaria_marcar_offboarded", args: { p_identificador: "WABA77", p_motivo: "ACCOUNT_OFFBOARDED" } }]);
    calls.length = 0;
    await post({ object: "whatsapp_business_account", entry: [{ id: "WABAENTRY", changes: [{ field: "account_update", value: { event: "ACCOUNT_OFFBOARDED" } }] }] });
    expect(calls[0].args.p_identificador).toBe("WABAENTRY");
    calls.length = 0;
    const { response } = await post(envelopePortaria("account_update", { event: "ACCOUNT_UPDATE_OTHER" }));
    expect(response.status).toBe(200);
    expect(calls).toEqual([]);
  });

  it("history e smb_app_state_sync são descartados sem escrita no banco", async () => {
    for (const field of ["history", "smb_app_state_sync"]) {
      const { response } = await post(envelopePortaria(field, { history: [{ threads: [] }], state_sync: [{ contact: { phone_number: CLIENTE } }] }));
      expect(response.status).toBe(200);
    }
    expect(calls).toEqual([]);
    expect(lookups).toEqual([]);
  });

  it("falha ao gravar ou ao consultar o número devolve 503 para a Meta reenviar", async () => {
    rpcReply = () => json({ message: "x" }, 500);
    expect((await post(envelopePortaria("messages", textMessage()))).response.status).toBe(503);
    lookupFalha = true;
    expect((await post(envelopePortaria("messages", textMessage()))).response.status).toBe(503);
    expect((await post(envelopePortaria("smb_message_echoes", { message_echoes: [{ id: "w", to: CLIENTE }] }))).response.status).toBe(503);
  });

  it("não registra telefone, texto ou token em log", async () => {
    const logs: string[] = [];
    for (const method of ["log", "warn", "error", "info", "debug"] as const) {
      vi.spyOn(console, method).mockImplementation((...args: unknown[]) => { logs.push(args.map(String).join(" ")); });
    }
    rpcReply = () => json({ message: `erro ${CLIENTE} ${TEXTO}` }, 500);
    await post(envelopePortaria("messages", textMessage()));
    await post(envelopePortaria("smb_message_echoes", { message_echoes: [{ id: "w", to: CLIENTE, text: { body: TEXTO } }] }));
    const everything = logs.join("\n");
    for (const proibido of [CLIENTE, TEXTO, APP_SECRET, "sb_secret_test_only", "Maria"]) expect(everything).not.toContain(proibido);
  });

  it("assinatura continua obrigatória no fluxo da portaria", async () => {
    expect((await post(envelopePortaria("messages", textMessage()), null)).response.status).toBe(401);
    expect(calls).toEqual([]);
    expect(lookups).toEqual([]);
  });
});

describe("whatsapp-webhook: disparo imediato do motor da Portaria", () => {
  const PROCESSOR = "segredo-processador-de-teste-0123456789abcdef";
  let motor: Array<{ url: string; headers: Headers; body: string }>;
  let motorResposta: () => Promise<Response>;
  let fetchBanco: typeof fetch;

  beforeEach(() => {
    numerosDaPortaria = new Set([PORTARIA_ID]);
    rpcReply = () => json([{ resultado: "REGISTRADA", sessao_id: 1, acao: "MENU_ASSUNTO" }]);
    environment.ENVIO_WHATSAPP_PROCESSOR_SECRET = PROCESSOR;
    motor = [];
    motorResposta = async () => json({ enviadas: 1 });
    fetchBanco = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(input instanceof Request ? input.url : input.toString());
      if (url.pathname === "/functions/v1/portaria-whatsapp") {
        motor.push({ url: url.href, headers: new Headers(init?.headers), body: String(init?.body) });
        return motorResposta();
      }
      return fetchBanco(input, init);
    }));
  });

  const esperarMotor = async () => { for (let i = 0; i < 20 && motor.length === 0; i++) await new Promise((r) => setTimeout(r, 5)); };

  it("depois de gravar mensagem da portaria, chama portaria-whatsapp com o segredo do processador", async () => {
    const { response } = await post(envelopePortaria("messages", textMessage()));
    expect(response.status).toBe(200);
    await esperarMotor();
    expect(motor).toHaveLength(1);
    expect(motor[0].url).toBe(`${SUPABASE_URL}/functions/v1/portaria-whatsapp`);
    expect(motor[0].headers.get("x-processador-secret")).toBe(PROCESSOR);
    expect(motor[0].body).toBe("{}");
  });

  it("sem segredo do processador, usa a chave de serviço no Authorization", async () => {
    environment.ENVIO_WHATSAPP_PROCESSOR_SECRET = undefined;
    environment.SUPABASE_SERVICE_ROLE_KEY = "chave-servico-de-teste";
    await post(envelopePortaria("messages", textMessage()));
    await esperarMotor();
    expect(motor).toHaveLength(1);
    expect(motor[0].headers.get("authorization")).toBe("Bearer chave-servico-de-teste");
  });

  it("não dispara o motor para número que não é da portaria nem só com status", async () => {
    await post(envelope(textMessage()));
    numerosDaPortaria = new Set([PORTARIA_ID]);
    await post(envelopePortaria("messages", { statuses: [{ id: "wamid.OUT1", status: "read", timestamp: "1767000000" }] }));
    await new Promise((r) => setTimeout(r, 20));
    expect(motor).toHaveLength(0);
  });

  it("falha ou demora do motor não muda o 200 para a Meta", async () => {
    motorResposta = async () => { throw new Error("motor fora"); };
    expect((await post(envelopePortaria("messages", textMessage()))).response.status).toBe(200);
    await esperarMotor();
    motor = [];
    motorResposta = () => new Promise(() => undefined);
    const inicio = Date.now();
    expect((await post(envelopePortaria("messages", textMessage({ id: "wamid.IN2" })))).response.status).toBe(200);
    expect(Date.now() - inicio).toBeLessThan(2_500);
  });

  it("com EdgeRuntime.waitUntil, responde sem esperar o motor", async () => {
    const pendentes: Promise<unknown>[] = [];
    (globalThis as { EdgeRuntime?: unknown }).EdgeRuntime = { waitUntil: (p: Promise<unknown>) => { pendentes.push(p); } };
    try {
      motorResposta = () => new Promise(() => undefined);
      expect((await post(envelopePortaria("messages", textMessage()))).response.status).toBe(200);
      expect(pendentes).toHaveLength(1);
      await esperarMotor();
      expect(motor).toHaveLength(1);
    } finally {
      delete (globalThis as { EdgeRuntime?: unknown }).EdgeRuntime;
    }
  });
});
