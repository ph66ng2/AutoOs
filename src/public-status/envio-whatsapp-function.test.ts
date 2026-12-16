// @vitest-environment node

import { webcrypto } from "node:crypto";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const SUPABASE_URL = "https://sgaqvxubopgwysnyocjs.supabase.co";
const SECRET = "processor-secret-with-at-least-32-characters";
const PROVIDER_TOKEN = "provider-token-12345678";

type Handler = (request: Request) => Promise<Response> | Response;
let handler: Handler;

type Item = {
  tentativa_id: number;
  empresa_id: number;
  equipamento_id: number | null;
  tipo: string;
  mensagem_payload: Record<string, unknown> | null;
  valido: boolean;
};

let queue: Item[];
let config: Record<string, unknown> | null;
let providerReply: (url: string, init: RequestInit) => Response | Promise<Response>;
let calls: Array<{ name: string; args: Record<string, any> }>;
let providerCalls: Array<{ url: string; headers: Headers; body: any }>;
let concludeOk: boolean;
/** Respostas de `preparar_whatsapp_venda`, em ordem (a segunda é a de janela recusada). */
let preparos: Array<Record<string, unknown>>;

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

const item = (overrides: Partial<Item> = {}, payload: Record<string, unknown> = {}): Item => ({
  tentativa_id: 11,
  empresa_id: 3,
  equipamento_id: 28,
  tipo: "equipamento_pronto",
  valido: true,
  mensagem_payload: {
    template: "equipamento_pronto_v3",
    parametros: ["Maria", "Zebra ZT230", ""],
    usaLink: false,
    historico: "Seu equipamento está PRONTO",
    contato: "5571999998888",
    ...payload,
  },
  ...overrides,
});

beforeAll(async () => {
  const environment: Record<string, string> = {
    SUPABASE_URL,
    SUPABASE_SECRET_KEYS: JSON.stringify({ default: "sb_secret_test_only" }),
    ENVIO_WHATSAPP_PROCESSOR_SECRET: SECRET,
    WHATSAPP_TOKENS: JSON.stringify({ "3": PROVIDER_TOKEN }),
  };
  vi.stubGlobal("crypto", webcrypto);
  vi.stubGlobal("Deno", {
    env: { get: (name: string) => environment[name] },
    serve: (next: Handler) => { handler = next; },
  });
  await import("../../supabase/functions/envio-whatsapp/index.ts");
});

beforeEach(() => {
  queue = [];
  calls = [];
  providerCalls = [];
  concludeOk = true;
  preparos = [];
  // Mesmas colunas de obter_config_envio_whatsapp (a terceira, antiga, volta nula desde a 0071).
  config = { provedor: "CLOUD_API", evolution_api_url: null, cloud_phone_number_id: "1234567890", cloud_idioma: "pt_BR" };
  providerReply = () => json({ messages: [{ id: "wamid.1" }] });
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  vi.spyOn(console, "warn").mockImplementation(() => undefined);
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(input instanceof Request ? input.url : input.toString());
    const rpc = url.pathname.split("/rpc/")[1];
    if (!rpc) {
      providerCalls.push({ url: url.toString(), headers: new Headers(init?.headers), body: JSON.parse(String(init?.body)) });
      return providerReply(url.toString(), init ?? {});
    }
    const args = JSON.parse(String(init?.body));
    calls.push({ name: rpc, args });
    switch (rpc) {
      case "varrer_envios_whatsapp": return json([{ incertas: 1, expiradas: 2 }]);
      case "reservar_envios_whatsapp": return json(queue.length ? [queue.shift()] : []);
      case "obter_config_envio_whatsapp": return json(config ? [config] : []);
      case "concluir_envio_whatsapp": return json(concludeOk);
      case "concluir_whatsapp_venda": return json(concludeOk);
      case "preparar_whatsapp_venda": return json(preparos.shift() ?? { erro: "A reserva do envio não está mais ativa." });
      default: return json({ message: "unexpected" }, 500);
    }
  }));
});

async function run(secret: string | null = SECRET, method = "POST") {
  const headers: Record<string, string> = {};
  if (secret) headers["x-processador-secret"] = secret;
  const response = await handler(new Request(`${SUPABASE_URL}/functions/v1/envio-whatsapp`, { method, headers, body: method === "POST" ? "{}" : undefined }));
  return { response, body: await response.json() as Record<string, any> };
}

const concluded = () => calls.filter((call) => call.name === "concluir_envio_whatsapp").map((call) => call.args);
const concludedVenda = () => calls.filter((call) => call.name === "concluir_whatsapp_venda").map((call) => call.args);
const prepared = () => calls.filter((call) => call.name === "preparar_whatsapp_venda").map((call) => call.args);

const TEXTO_VENDA = "Olá, Maria!\nSegue o orçamento OI-12:\n\n- 2x Ribbon 110x74\n- 1x Cabeça de impressão\n\tTotal: R$ 150,00";
const venda = (): Item => ({ tentativa_id: 71, empresa_id: 3, equipamento_id: null, tipo: "orcamento_venda", valido: true, mensagem_payload: { contato: "5571988887777" } });
const preparo = (caminho: "LIVRE" | "MODELO", motivo: string | null = null, texto = TEXTO_VENDA) => ({
  caminho, motivo, telefone: "5571988887777", phone_number_id: "1234567890", texto, nome: "Maria", numero: "OI-12",
});

describe("envio-whatsapp processor", () => {
  it("recusa chamadas sem o segredo do Cron e métodos diferentes de POST", async () => {
    expect((await run(null)).response.status).toBe(401);
    expect((await run("x".repeat(SECRET.length))).response.status).toBe(401);
    expect((await run(SECRET, "GET")).response.status).toBe(405);
    expect(calls).toEqual([]);
  });

  it("varre, reserva uma tentativa por vez e envia pela Cloud API", async () => {
    queue = [item(), item({ tentativa_id: 12 })];
    const { response, body } = await run();

    expect(response.status).toBe(200);
    expect(body).toMatchObject({ reservadas: 2, enviadas: 2, varridasIncertas: 1, expiradas: 2 });
    expect(calls[0].name).toBe("varrer_envios_whatsapp");
    expect(calls.filter((call) => call.name === "reservar_envios_whatsapp").every((call) => call.args.p_limite === 1)).toBe(true);
    expect(providerCalls).toHaveLength(2);
    expect(providerCalls.every((call) => call.url === "https://graph.facebook.com/v21.0/1234567890/messages")).toBe(true);
    expect(providerCalls[0].headers.get("apikey")).toBeNull();
    expect(concluded()[0]).toMatchObject({ p_tentativa_id: 11, p_estado: "ENVIADA", p_provedor: "CLOUD_API", p_mensagem_externa_id: "wamid.1", p_erro: null });
    expect(new Set(concluded().map((args) => args.p_instancia)).size).toBe(1);
  });

  it("envia modelo pela Cloud API só com os parâmetros do corpo", async () => {
    providerReply = () => json({ messages: [{ id: "wamid.ABC" }] });
    queue = [item({ tipo: "orcamento_informativo" }, {
      template: "orcamento_pronto_v3",
      parametros: ["Maria", "Zebra ZT230", "R$ 250,00", "30/10/2026"],
      historico: "Orçamento pronto",
    })];
    const { body } = await run();

    expect(body.enviadas).toBe(1);
    const request = providerCalls[0];
    expect(request.url).toBe("https://graph.facebook.com/v21.0/1234567890/messages");
    expect(request.headers.get("authorization")).toBe(`Bearer ${PROVIDER_TOKEN}`);
    expect(request.body).toEqual({
      messaging_product: "whatsapp",
      to: "5571999998888",
      type: "template",
      template: {
        name: "orcamento_pronto_v3",
        language: { code: "pt_BR" },
        components: [
          { type: "body", parameters: ["Maria", "Zebra ZT230", "R$ 250,00", "30/10/2026"].map((text) => ({ type: "text", text })) },
        ],
      },
    });
    expect(concluded()[0]).toMatchObject({ p_estado: "ENVIADA", p_provedor: "CLOUD_API", p_mensagem_externa_id: "wamid.ABC" });
  });

  it("envia o aviso de OS aberta pelo modelo os_aberta_v3, sem componente de botão", async () => {
    providerReply = () => json({ messages: [{ id: "wamid.OS" }] });
    queue = [item({ tipo: "os_aberta" }, {
      template: "os_aberta_v3",
      parametros: ["Maria", "", "#28"],
      historico: "Recebemos o seu equipamento",
      tipoComunicacao: "OS_ABERTA",
    })];
    const { body } = await run();

    expect(body.enviadas).toBe(1);
    expect(providerCalls[0].body).toEqual({
      messaging_product: "whatsapp",
      to: "5571999998888",
      type: "template",
      template: {
        name: "os_aberta_v3",
        language: { code: "pt_BR" },
        components: [
          { type: "body", parameters: ["Maria", "-", "#28"].map((text) => ({ type: "text", text })) },
        ],
      },
    });
    expect(concluded()[0]).toMatchObject({ p_estado: "ENVIADA", p_provedor: "CLOUD_API", p_mensagem_externa_id: "wamid.OS" });
  });

  it("pedido antigo do link de decisão (descontinuado) falha sem chamar o provedor", async () => {
    queue = [item({ tipo: "orcamento_decisao" }, { usaLink: true, historico: "Link: https://status.bmitag.com.br/#/o/{{TOKEN}}" })];
    await run();

    expect(providerCalls).toEqual([]);
    expect(calls.some((call) => call.name === "emitir_link_decisao_envio")).toBe(false);
    expect(concluded()[0]).toMatchObject({ p_estado: "FALHOU" });
    expect(concluded()[0].p_erro).toMatch(/Portal do Cliente/);
  });

  it("preenche parâmetros vazios do modelo, que a Cloud API recusa", async () => {
    queue = [item()];
    await run();
    expect(providerCalls[0].body.template.components[0].parameters.at(-1)).toEqual({ type: "text", text: "-" });
  });

  it("classifica HTTP 5xx como incerta e HTTP 4xx como falha, sem vazar segredos", async () => {
    queue = [item({ tentativa_id: 21 }), item({ tentativa_id: 22 })];
    let count = 0;
    providerReply = () => (count++ === 0
      ? new Response(`bad gateway for ${PROVIDER_TOKEN} at https://graph.facebook.com/v21.0/1234567890/messages`, { status: 502 })
      : new Response("invalid number", { status: 400 }));
    const { body } = await run();

    expect(body).toMatchObject({ incertas: 1, falhas: 1, enviadas: 0 });
    const [first, second] = concluded();
    expect(first).toMatchObject({ p_tentativa_id: 21, p_estado: "INCERTA" });
    expect(first.p_erro).toContain("502");
    expect(first.p_erro).not.toContain(PROVIDER_TOKEN);
    expect(first.p_erro).not.toContain("graph.facebook.com");
    expect(second).toMatchObject({ p_tentativa_id: 22, p_estado: "FALHOU" });
  });

  it("tempo esgotado é incerto; falha de conexão é definitiva", async () => {
    queue = [item({ tentativa_id: 31 }), item({ tentativa_id: 32 })];
    let count = 0;
    providerReply = () => {
      if (count++ === 0) throw new DOMException("timed out", "TimeoutError");
      throw new TypeError("error sending request: client error (Connect): tcp connect error");
    };
    await run();

    expect(concluded().map((args) => args.p_estado)).toEqual(["INCERTA", "FALHOU"]);
  });

  it("não envia quando o evento mudou, a empresa não tem Cloud API ou falta o token", async () => {
    queue = [item({ tentativa_id: 41, valido: false }), item({ tentativa_id: 42 }), item({ tentativa_id: 43, empresa_id: 9 })];
    config = null;
    await run();
    expect(providerCalls).toEqual([]);
    expect(concluded().map((args) => args.p_estado)).toEqual(["FALHOU", "FALHOU", "FALHOU"]);

    // Banco ainda sem a 0071 devolvendo o provedor removido: falha sem chamar ninguém.
    config = { provedor: "EVOLUTION", evolution_api_url: "https://provedor-antigo.example/send", cloud_phone_number_id: null, cloud_idioma: null };
    calls = [];
    queue = [item({ tentativa_id: 44 })];
    await run();
    expect(concluded()[0]).toMatchObject({ p_estado: "FALHOU", p_provedor: "CENTRAL" });
    expect(concluded()[0].p_erro).toMatch(/API oficial do WhatsApp/);
    expect(providerCalls).toEqual([]);

    config = { provedor: "CLOUD_API", evolution_api_url: null, cloud_phone_number_id: "1234567890", cloud_idioma: "pt_BR" };
    calls = [];
    queue = [item({ tentativa_id: 45, empresa_id: 9 })];
    await run();
    expect(concluded()[0].p_erro).toMatch(/Token do provedor/);
    expect(providerCalls).toEqual([]);
  });

  it("tenta concluir de novo e, se não conseguir, não repete o envio", async () => {
    queue = [item()];
    let concludeCalls = 0;
    const original = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      if (String(input).includes("/rpc/concluir_envio_whatsapp")) {
        concludeCalls += 1;
        throw new TypeError("network down");
      }
      return original(input, init);
    }));
    const { body } = await run();

    expect(concludeCalls).toBe(3);
    expect(providerCalls).toHaveLength(1);
    expect(body.incertas).toBe(1);
  });

  it("nunca registra token do provedor nem telefone em log", async () => {
    const logs: string[] = [];
    for (const method of ["log", "warn", "error", "info"] as const) {
      vi.spyOn(console, method).mockImplementation((...args: unknown[]) => { logs.push(args.join(" ")); });
    }
    concludeOk = false;
    providerReply = () => new Response(`erro ${PROVIDER_TOKEN} 5571999998888`, { status: 500 });
    queue = [item()];
    await run();

    const everything = logs.join("\n");
    expect(everything).not.toContain(PROVIDER_TOKEN);
    expect(everything).not.toContain("5571999998888");
  });
  describe("orçamento de venda (orcamento_venda)", () => {
    it("janela aberta: envia o texto personalizado exatamente como escrito, mensagem livre", async () => {
      preparos = [preparo("LIVRE")];
      providerReply = () => json({ messages: [{ id: "wamid.V1" }] });
      queue = [venda()];
      const { body } = await run();

      expect(body.enviadas).toBe(1);
      expect(prepared()).toEqual([{ p_tentativa: 71, p_instancia: expect.any(String), p_janela_recusada: false }]);
      expect(calls.some((call) => call.name === "obter_config_envio_whatsapp")).toBe(false);
      expect(providerCalls).toHaveLength(1);
      expect(providerCalls[0].url).toBe("https://graph.facebook.com/v21.0/1234567890/messages");
      expect(providerCalls[0].body).toEqual({
        messaging_product: "whatsapp", to: "5571988887777", type: "text",
        text: { body: TEXTO_VENDA, preview_url: false },
      });
      expect(concluded()).toEqual([]);
      expect(concludedVenda()[0]).toMatchObject({
        p_tentativa_id: 71, p_estado: "ENVIADA", p_provedor: "CLOUD_API", p_mensagem_externa_id: "wamid.V1", p_resumido: null,
      });
    });

    it("janela fechada: modelo mensagem_orcamento_v3 com o texto normalizado e sem botão", async () => {
      preparos = [preparo("MODELO", "JANELA_FECHADA")];
      queue = [venda()];
      const { body } = await run();

      expect(body.enviadas).toBe(1);
      expect(providerCalls[0].body).toEqual({
        messaging_product: "whatsapp",
        to: "5571988887777",
        type: "template",
        template: {
          name: "mensagem_orcamento_v3",
          language: { code: "pt_BR" },
          components: [{
            type: "body",
            parameters: [
              "Maria",
              "OI-12",
              "Olá, Maria! Segue o orçamento OI-12: 2x Ribbon 110x74; 1x Cabeça de impressão; Total: R$ 150,00",
            ].map((text) => ({ type: "text", text })),
          }],
        },
      });
      const parametro = providerCalls[0].body.template.components[0].parameters[2].text as string;
      expect(parametro).not.toMatch(/[\n\r\t]| {5,}/);
      expect(concludedVenda()[0]).toMatchObject({ p_estado: "ENVIADA", p_resumido: false });
    });

    it("sem opt-in, sem telefone ou sem Cloud API: falha com o motivo, sem chamar a Meta", async () => {
      preparos = [{ erro: "O cliente não autorizou receber WhatsApp." }];
      queue = [venda()];
      await run();

      expect(providerCalls).toEqual([]);
      expect(concludedVenda()[0]).toMatchObject({ p_estado: "FALHOU", p_provedor: "CENTRAL", p_erro: "O cliente não autorizou receber WhatsApp." });
    });

    it("erro 131047 na mensagem livre: prepara de novo e cai para o modelo uma única vez", async () => {
      preparos = [preparo("LIVRE"), preparo("MODELO", "META_131047")];
      let count = 0;
      providerReply = () => (count++ === 0
        ? json({ error: { code: 131047, message: `Re-engagement message ${TEXTO_VENDA}` } }, 400)
        : json({ messages: [{ id: "wamid.M1" }] }));
      queue = [venda()];
      const { body } = await run();

      expect(body.enviadas).toBe(1);
      expect(prepared().map((args) => args.p_janela_recusada)).toEqual([false, true]);
      expect(providerCalls.map((call) => call.body.type)).toEqual(["text", "template"]);
      expect(concludedVenda()).toHaveLength(1);
      expect(concludedVenda()[0]).toMatchObject({ p_estado: "ENVIADA", p_mensagem_externa_id: "wamid.M1" });
    });

    it("o modelo recusado de novo vira falha; o texto do cliente nunca vai para o erro", async () => {
      preparos = [preparo("LIVRE"), preparo("MODELO", "META_131047")];
      let count = 0;
      providerReply = () => (count++ === 0
        ? json({ error: { code: 131047 } }, 400)
        : json({ error: { code: 132001, message: `template does not exist ${TEXTO_VENDA}` } }, 404));
      queue = [venda()];
      await run();

      expect(providerCalls).toHaveLength(2);
      const [conclusao] = concludedVenda();
      expect(conclusao).toMatchObject({ p_estado: "FALHOU" });
      expect(conclusao.p_erro).toMatch(/modelo de orçamento não está aprovado/);
      expect(conclusao.p_erro).not.toContain("Ribbon");
    });

    it("outras recusas da mensagem livre não caem para o modelo; 5xx é incerta", async () => {
      preparos = [preparo("LIVRE"), preparo("LIVRE")];
      let count = 0;
      providerReply = () => (count++ === 0 ? json({ error: { code: 131026 } }, 400) : new Response("upstream", { status: 503 }));
      queue = [venda(), { ...venda(), tentativa_id: 72 }];
      await run();

      expect(prepared().map((args) => args.p_janela_recusada)).toEqual([false, false]);
      expect(concludedVenda().map((args) => args.p_estado)).toEqual(["FALHOU", "INCERTA"]);
      expect(concludedVenda()[0].p_erro).toContain("131026");
    });

    it("resposta 200 sem identificador da Meta fica incerta, nunca enviada", async () => {
      preparos = [preparo("MODELO", "JANELA_FECHADA")];
      providerReply = () => json({ ok: true });
      queue = [venda()];
      await run();
      expect(concludedVenda()[0]).toMatchObject({ p_estado: "INCERTA" });
    });

    it("texto longo: o parâmetro é cortado com reticências e o corpo fica abaixo de 1024", async () => {
      const longo = Array.from({ length: 120 }, (_, i) => `- ${i + 1}x Etiqueta térmica 100x150 rolo`).join("\n");
      preparos = [preparo("MODELO", "JANELA_FECHADA", longo)];
      queue = [venda()];
      await run();

      const parametro = providerCalls[0].body.template.components[0].parameters[2].text as string;
      expect(parametro.endsWith("…")).toBe(true);
      const corpo = `Olá, Maria. A BMI TAG enviou uma mensagem sobre o seu orçamento OI-12: ${parametro} Em caso de dúvidas, fale com a nossa equipe pelo botão abaixo.`;
      expect(corpo.length).toBeLessThan(1024);
      expect(concludedVenda()[0]).toMatchObject({ p_estado: "ENVIADA", p_resumido: true });
    });

    it("mensagem livre com emoji: 4090 ASCII + 4 emojis (4094 caracteres, 4098 UTF-16) passa como texto livre", async () => {
      const texto = `${"a".repeat(4090)}${"😀".repeat(4)}`;
      preparos = [preparo("LIVRE", null, texto)];
      providerReply = () => json({ messages: [{ id: "wamid.E1" }] });
      queue = [venda()];
      const { body } = await run();

      expect(body.enviadas).toBe(1);
      expect(providerCalls).toHaveLength(1);
      expect(providerCalls[0].body).toMatchObject({ type: "text", text: { body: texto } });
      expect(concludedVenda()[0]).toMatchObject({ p_estado: "ENVIADA", p_mensagem_externa_id: "wamid.E1" });
    });

    it("mensagem livre acima de 4096 caracteres Unicode é recusada sem chamar a Meta", async () => {
      const texto = `${"a".repeat(4093)}${"😀".repeat(4)}`;
      preparos = [preparo("LIVRE", null, texto)];
      queue = [venda()];
      await run();

      expect(providerCalls).toHaveLength(0);
      expect(concludedVenda()[0]).toMatchObject({ p_estado: "FALHOU" });
    });

    it("modelo com emojis perto de 1024: o corte não parte emoji e o corpo conta caracteres Unicode", async () => {
      const texto = "😀".repeat(1200);
      preparos = [preparo("MODELO", "JANELA_FECHADA", texto)];
      queue = [venda()];
      await run();

      const parametro = providerCalls[0].body.template.components[0].parameters[2].text as string;
      expect(parametro.endsWith("…")).toBe(true);
      const emojis = parametro.slice(0, -1);
      expect(Array.from(emojis).every((caractere) => caractere === "😀")).toBe(true);
      const corpo = `Olá, Maria. A BMI TAG enviou uma mensagem sobre o seu orçamento OI-12: ${parametro} Em caso de dúvidas, fale com a nossa equipe pelo botão abaixo.`;
      expect(Array.from(corpo).length).toBeLessThan(1024);
      expect(concludedVenda()[0]).toMatchObject({ p_estado: "ENVIADA", p_resumido: true });
    });

    it("a prévia e o envio usam o mesmo texto do modelo documentado em MODELOS_WHATSAPP_META.md", async () => {
      const { readFileSync } = await import("node:fs");
      const { modeloOrcamentoVenda } = await import("../../supabase/functions/_shared/whatsapp-orcamento-venda.ts");
      const doc = readFileSync(new URL("../../docs/MODELOS_WHATSAPP_META.md", import.meta.url), "utf8");
      const bloco = doc.split("<!-- modelo:mensagem_orcamento_v3 -->")[1]?.split("```")[1]?.trim();
      const modelo = modeloOrcamentoVenda("Maria", "OI-12", TEXTO_VENDA);
      expect(bloco?.replace(/\{\{(\d)\}\}/g, (_, n: string) => modelo.parametros[Number(n) - 1])).toBe(modelo.corpo);
    });

    it("texto só com espaços nunca vai como parâmetro vazio", async () => {
      preparos = [preparo("MODELO", "JANELA_FECHADA", " \n\t ")];
      queue = [venda()];
      await run();
      expect(providerCalls).toEqual([]);
      expect(concludedVenda()[0]).toMatchObject({ p_estado: "FALHOU" });
    });

    it("sem o token da empresa, nada é enviado", async () => {
      preparos = [preparo("LIVRE")];
      queue = [{ ...venda(), empresa_id: 9 }];
      await run();
      expect(providerCalls).toEqual([]);
      expect(concludedVenda()[0].p_erro).toMatch(/credencial/);
    });

    it("log da venda só leva tentativa, caminho e motivo: sem telefone nem texto", async () => {
      const logs: string[] = [];
      for (const method of ["log", "warn", "error", "info"] as const) {
        vi.spyOn(console, method).mockImplementation((...args: unknown[]) => { logs.push(args.join(" ")); });
      }
      preparos = [preparo("LIVRE"), preparo("MODELO", "META_131047")];
      let count = 0;
      providerReply = () => (count++ === 0 ? json({ error: { code: 131047 } }, 400) : json({ messages: [{ id: "wamid.L" }] }));
      queue = [venda()];
      await run();

      const everything = logs.join("\n");
      expect(everything).toContain("envio_whatsapp_venda_caminho 71 MODELO META_131047");
      expect(everything).not.toContain("5571988887777");
      expect(everything).not.toContain("Ribbon");
    });
  });
});
