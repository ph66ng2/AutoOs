// @vitest-environment node
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { handlePortariaRequest } from "../../supabase/functions/portaria-whatsapp/index.ts";
import { buildPortariaMessage } from "../../supabase/functions/_shared/portaria-textos.ts";
import { processarMensagemDaPortaria } from "../../supabase/functions/_shared/portaria-webhook.ts";

const SECRET = "portaria-secret-test-123456789";
const envData: Record<string, string> = { PORTARIA_CRON_SECRET: SECRET, SUPABASE_SERVICE_ROLE_KEY: "service-role-test", SUPABASE_URL: "https://db.example", WHATSAPP_PORTARIA_ACCESS_TOKEN: "wa-secret-token" };
let actions: any[];
let rpcCalls: Array<{ name: string; args: any }>;
let outbound: any[];
let failRegister = false;
let concluirFailsRemaining = 0;
let reply: (url: string) => Response | Promise<Response>;
let backgroundTasks: Promise<unknown>[];
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const action = (tipo: string, payload: any = {}) => ({ acao_id: 5, sessao_id: 9, tipo, destino: "5571999990000", phone_number_id: "12345", flow_id: "67890", flow_token: "pt-token-secret", protocolo: "PT-261222-001", payload });

beforeAll(() => vi.stubGlobal("crypto", globalThis.crypto));
beforeEach(() => {
  actions = []; rpcCalls = []; outbound = []; backgroundTasks = []; failRegister = false; concluirFailsRemaining = 0;
  vi.stubGlobal("EdgeRuntime", { waitUntil: (promise: Promise<unknown>) => backgroundTasks.push(promise) });
  Object.assign(envData, { PORTARIA_CRON_SECRET: SECRET, SUPABASE_SERVICE_ROLE_KEY: "service-role-test", WHATSAPP_ACCESS_TOKEN: "", WHATSAPP_PORTARIA_ACCESS_TOKEN: "wa-secret-token" });
  reply = (url) => url.includes("graph.facebook.com") ? json({ messages: [{ id: "wamid.test" }] }) : json({});
});
function fetchMock(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  const url = input instanceof Request ? input.url : input.toString();
  if (url.includes("/rest/v1/rpc/")) {
    const name = url.split("/rpc/")[1], args = JSON.parse(String(init?.body ?? "{}")); rpcCalls.push({ name, args });
    if (name === "portaria_expirar_sessoes") return Promise.resolve(json([{ expiradas: 2, abandonos: 1 }]));
    if (name === "portaria_limpar_retencao") return Promise.resolve(json([{ sessoes: 1 }]));
    if (name === "portaria_reservar_acoes") return Promise.resolve(json(actions.splice(0, args.p_limite)));
    if (name === "portaria_cnpj_cache_obter") return Promise.resolve(json([]));
    if (name === "portaria_registrar_consulta_cnpj" && failRegister) return Promise.resolve(json({}, 500));
    if (name === "portaria_concluir_acao" && concluirFailsRemaining > 0) { concluirFailsRemaining--; return Promise.resolve(json({}, 500)); }
    return Promise.resolve(json("CONCLUIDA"));
  }
  outbound.push({ url, body: init?.body ? JSON.parse(String(init.body)) : null, headers: new Headers(init?.headers) });
  return Promise.resolve(reply(url));
}
async function run(options: { token?: string | null; processor?: string; fetcher?: typeof fetch; body?: any } = {}) {
  const headers = new Headers({ "content-type": "application/json" }); if (options.token !== null) headers.set("authorization", `Bearer ${options.token ?? SECRET}`);
  if (options.processor !== undefined) headers.set("x-processador-secret", options.processor);
  const req = new Request("https://edge.example/portaria-whatsapp", { method: "POST", headers, body: JSON.stringify(options.body ?? {}) });
  const response = await handlePortariaRequest(req, (name) => envData[name], options.fetcher ?? (fetchMock as typeof fetch)); return { response, body: await response.json() };
}
const concluded = () => rpcCalls.filter((x) => x.name === "portaria_concluir_acao").map((x) => x.args);

describe("portaria-whatsapp", () => {
  it("rejeita token ausente ou incorreto e informa segredo ausente", async () => {
    expect((await run({ token: null })).response.status).toBe(401);
    expect((await run({ token: "x" })).response.status).toBe(401);
    delete envData.PORTARIA_CRON_SECRET; delete envData.SUPABASE_SERVICE_ROLE_KEY;
    expect((await run()).response.status).toBe(503);
  });
  it("aceita x-processador-secret igual ao ENVIO_WHATSAPP_PROCESSOR_SECRET com 32+ caracteres", async () => {
    const PROC = "processador-secret-de-teste-0123456789";
    envData.ENVIO_WHATSAPP_PROCESSOR_SECRET = PROC;
    expect((await run({ token: null, processor: PROC })).response.status).toBe(200);
    expect((await run({ token: null, processor: "errado" })).response.status).toBe(401);
    expect((await run({ token: null })).response.status).toBe(401);
    expect((await run({ token: SECRET })).response.status).toBe(200);
    envData.ENVIO_WHATSAPP_PROCESSOR_SECRET = "curto-demais";
    expect((await run({ token: null, processor: "curto-demais" })).response.status).toBe(401);
    delete envData.PORTARIA_CRON_SECRET; delete envData.SUPABASE_SERVICE_ROLE_KEY; delete envData.ENVIO_WHATSAPP_PROCESSOR_SECRET;
    expect((await run({ token: null, processor: PROC })).response.status).toBe(503);
    delete envData.ENVIO_WHATSAPP_PROCESSOR_SECRET;
  });
  it("expira no início, limita reserva e só limpa retenção quando solicitado", async () => {
    await run({ body: { limite: 90 } });
    expect(rpcCalls.map((x) => x.name)).toEqual(["portaria_expirar_sessoes", "portaria_encaminhar_problemas_expirados", "portaria_reservar_acoes"]);
    expect(rpcCalls[2].args.p_limite).toBe(1);
    rpcCalls = []; await run({ body: { limpar_retencao: true, limite: 3 } });
    expect(rpcCalls.map((x) => x.name)).toEqual(["portaria_expirar_sessoes", "portaria_encaminhar_problemas_expirados", "portaria_limpar_retencao", "portaria_reservar_acoes"]);
  });
  it("faz a pergunta curta de problema como texto", () => {
    const msg = buildPortariaMessage(action("PERGUNTA_PROBLEMA")) as any;
    expect(msg.type).toBe("text");
    expect(msg.text.body).toBe("Para agilizar o seu atendimento, poderia descrever, em poucas palavras, qual é o problema?");
  });
  it("repassa apenas texto e texto.body para a RPC compatível", async () => {
    const callRpc = vi.fn(async () => ({ ok: true as const, data: {} }));
    await processarMensagemDaPortaria({ id: "wamid.problem", from: "5571999990000", type: "text", text: { body: "  Impressora sem conexão  " } }, [], "12345", callRpc);
    expect(callRpc).toHaveBeenCalledWith("portaria_registrar_entrada_texto", expect.objectContaining({ p_tipo: "text", p_texto: "Impressora sem conexão" }));
  });
  it.each(["SAUDACAO_FLOW", "REENVIAR_FLOW"]) ("envia Flow %s", async (tipo) => {
    actions = [action(tipo)]; await run();
    expect(outbound[0].body.interactive.action).toMatchObject({ name: "flow", parameters: { flow_id: "67890", flow_token: "pt-token-secret", flow_cta: "Preencher identificação", flow_action: "navigate" } });
    expect(concluded()[0]).toMatchObject({ p_estado: "ENVIADA", p_wamid: "wamid.test" });
  });
  it("repete a gravação de conclusão sem reenviar à Meta", async () => {
    actions = [action("LEMBRETE")]; concluirFailsRemaining = 1;
    await run();
    expect(outbound).toHaveLength(1);
    expect(concluded()).toHaveLength(2);
    expect(concluded().every((args) => args.p_wamid === "wamid.test" && args.p_estado === "ENVIADA")).toBe(true);
  });
  it("contabiliza falha quando todas as tentativas de conclusão falham", async () => {
    actions = [action("LEMBRETE")]; concluirFailsRemaining = 3;
    const { body } = await run();
    expect(outbound).toHaveLength(1);
    expect(concluded()).toHaveLength(3);
    expect(body).toMatchObject({ enviadas: 0, falhas: 1 });
  });
  it("envia lembrete com Flow interativo quando há ID e token", async () => {
    actions = [action("LEMBRETE")]; await run();
    expect(outbound[0].body).toMatchObject({ type: "interactive", interactive: { type: "flow", action: { name: "flow", parameters: { flow_id: "67890", flow_token: "pt-token-secret", flow_cta: "Preencher identificação", flow_action: "navigate", flow_action_payload: { screen: "EMPRESA" } } } } });
    expect(outbound[0].body.interactive.body.text).toContain("Para agilizar o seu atendimento");
    expect(outbound[0].body.interactive.body.text).not.toMatch(/\p{Extended_Pictographic}/u);
  });
  it("lembrete sem ID ou token remete ao botão da mensagem anterior", async () => {
    actions = [{ ...action("LEMBRETE"), flow_token: null }]; await run();
    expect(outbound[0].body.type).toBe("text");
    expect(outbound[0].body.text.body).toContain("botão da mensagem anterior");
    expect(outbound[0].body.text.body).not.toContain("botão abaixo");
  });
  it.each(["CONFIRMAR_EMPRESA", "REPETIR_CONFIRMACAO"]) ("envia confirmação %s", async (tipo) => {
    actions = [action(tipo, { razao_social: "BMI Exemplo", cnpj: "12345678000199", situacao: "ATIVA", nome_contato: "Ana", whatsapp_contato: "5571999990000" })]; await run();
    expect(outbound[0].body.interactive.action.buttons.map((b: any) => b.reply.id)).toEqual(["confirmo", "corrigir"]);
    expect(outbound[0].body.interactive.body.text).toContain("BMI Exemplo");
  });
  it.each(["CONFIRMAR_EMPRESA", "REPETIR_CONFIRMACAO"]) ("confirmação %s com CPF não fala em empresa", async (tipo) => {
    actions = [action(tipo, { cnpj: "123.456.789-09", nome_contato: "Ana", whatsapp_contato: "5571999990000" })]; await run();
    const texto = outbound[0].body.interactive.body.text as string;
    expect(texto).toContain("CPF: 123.456.789-09");
    expect(texto).toContain("Recebemos os seus dados, Ana");
    expect(texto).not.toContain("CNPJ informado");
    expect(texto).not.toContain("Situação cadastral");
  });
  it.each(["MENU_ASSUNTO", "REPETIR_MENU"]) ("envia lista %s", async (tipo) => {
    actions = [action(tipo, { assuntos: [{ id: "assunto:tecnico", titulo: "Suporte técnico", descricao: "Atendimento" }] })]; await run();
    expect(outbound[0].body.interactive.action.sections[0].rows[0]).toEqual({ id: "assunto:tecnico", title: "Suporte técnico", description: "Atendimento" });
  });
  it.each(["DENTRO", "ALMOCO", "FORA"]) ("PASSAGEM no horário %s", async (situacao) => {
    actions = [action("PASSAGEM", {
      nome_contato: "Ana",
      responsaveis: "Aline",
      situacao_horario: situacao,
      horario_config: { seg_sex: [["08:00", "12:00"], ["13:00", "17:00"]] },
      proxima_abertura_hoje: situacao === "ALMOCO" ? "13:00" : null,
    })]; await run();
    expect(outbound[0].body.text.body).toContain("Você será atendido por Aline");
    expect(outbound[0].body.text.body.includes("Nosso *atendimento humano*")).toBe(situacao !== "DENTRO");
  });
  it("reserva uma ação por vez, logo antes de cada envio", async () => {
    actions = [action("LEMBRETE"), action("LEMBRETE"), action("LEMBRETE")]; await run({ body: { limite: 2 } });
    const seq = rpcCalls.map((x) => x.name).filter((n) => n === "portaria_reservar_acoes" || n === "portaria_concluir_acao");
    expect(seq).toEqual(["portaria_reservar_acoes", "portaria_concluir_acao", "portaria_reservar_acoes", "portaria_concluir_acao"]);
    expect(actions).toHaveLength(1);
  });
  it("não conclui a consulta de CNPJ como enviada se o resultado não foi gravado", async () => {
    actions = [action("CONSULTAR_CNPJ", { cnpj: "12345678000199" })]; failRegister = true;
    const { body } = await run(); expect(concluded()[0].p_estado).toBe("FALHOU"); expect(body).toMatchObject({ enviadas: 0, falhas: 1 });
  });
  it("entrega a contato identificado só por wa_user_id", async () => {
    actions = [{ ...action("LEMBRETE"), destino: null, wa_user_id: "BR.ABC123" }]; await run();
    expect(outbound[0].body).toMatchObject({ recipient: "BR.ABC123" }); expect(outbound[0].body.to).toBeUndefined();
    expect(concluded()[0].p_estado).toBe("ENVIADA");
  });
  it("saudação apresenta o BMIBOT com boas-vindas à BMI, sem usar o nome interno da empresa", async () => {
    actions = [action("SAUDACAO_FLOW", { empresa_nome: "AutoOS" })]; await run();
    expect(outbound[0].body.interactive.body.text).toBe("Olá! Bem-vindo(a) à BMI. Eu sou o BMIBOT, nosso assistente de atendimento. Para direcionar a sua solicitação, pedimos que preencha uma breve identificação pelo botão abaixo.");
    expect(outbound[0].body.interactive.body.text).not.toContain("AutoOS");
    expect(outbound[0].body.interactive.body.text).not.toMatch(/\p{Extended_Pictographic}/u);
  });
  it("menu de assuntos traz a introdução do BMIBOT, com o primeiro nome quando o cliente é reconhecido", async () => {
    const assuntos = [{ id: "assunto:tecnico", titulo: "Suporte técnico" }];
    actions = [action("MENU_ASSUNTO", { assuntos, reconhecido: true, nome: "Maria Souza" })]; await run();
    expect(outbound[0].body.interactive.body.text).toBe("Olá, Maria! Bem-vindo(a) à BMI. Eu sou o BMIBOT, nosso assistente de atendimento.\n\nEscolha um dos assuntos abaixo para seguirmos com o seu atendimento:");
    outbound = []; actions = [action("MENU_ASSUNTO", { assuntos, reconhecido: false })]; await run();
    expect(outbound[0].body.interactive.body.text).toBe("Olá! Bem-vindo(a) à BMI. Eu sou o BMIBOT, nosso assistente de atendimento.\n\nEscolha um dos assuntos abaixo para seguirmos com o seu atendimento:");
    for (const o of outbound) expect(o.body.interactive.body.text.length).toBeLessThanOrEqual(1024);
  });
  it("repetição do menu pede a escolha sem repetir a apresentação", async () => {
    actions = [action("REPETIR_MENU", { assuntos: [{ id: "assunto:tecnico", titulo: "Suporte técnico" }] })]; await run();
    expect(outbound[0].body.interactive.body.text).toBe("Não consegui identificar o assunto.\n\nEscolha um dos assuntos abaixo na lista para seguirmos com o seu atendimento:");
    expect(outbound[0].body.interactive.type).toBe("list");
  });
  it("confirmação mostra o WhatsApp salvo no formulário", async () => {
    actions = [action("CONFIRMAR_EMPRESA", { nome_contato: "Ana", whatsapp_contato: "5571988887777" })]; await run();
    expect(outbound[0].body.interactive.body.text).toContain("5571988887777");
    expect(outbound[0].body.interactive.body.text).not.toContain("5571999990000");
  });
  it("antes da abertura promete retorno no mesmo dia; depois do expediente, no próximo", async () => {
    actions = [action("AVISO_FORA_HORARIO", { situacao_horario: "FORA", abertura_hoje: "08:00" })]; await run();
    expect(outbound[0].body.text.body).toContain("hoje, a partir das 8h");
    outbound = []; actions = [action("PASSAGEM", { nome_contato: "Ana", responsaveis: "Aline", situacao_horario: "FORA" })]; await run();
    expect(outbound[0].body.text.body).toContain("próximo expediente"); expect(outbound[0].body.text.body).not.toContain("hoje");
  });
  it("envia aviso fora do horário usando a agenda configurada e retorno real", async () => {
    actions = [action("AVISO_FORA_HORARIO", {
      situacao_horario: "ALMOCO",
      horario_config: { seg_sex: [["09:00", "13:00"], ["14:00", "18:00"]] },
      proxima_abertura_hoje: "14:00",
      fuso: "America/Bahia",
    })]; await run();
    expect(outbound[0].body.text.body).toContain("Nosso *atendimento humano* funciona de segunda a sexta, das 9h às 13h e das 14h às 18h, no horário da Bahia");
    expect(outbound[0].body.text.body).toContain("14h");
    expect(outbound[0].body.text.body).not.toContain("13h.");
    // Sem agenda configurada no payload, usa texto neutro sem horário chumbado.
    outbound = [];
    actions = [action("AVISO_FORA_HORARIO", { situacao_horario: "ALMOCO" })]; await run();
    expect(outbound[0].body.text.body).toContain("fora do horário de *atendimento humano*");
    expect(outbound[0].body.text.body).not.toContain("13h");
  });
  it("consulta CNPJ com cache", async () => {
    actions = [action("CONSULTAR_CNPJ", { cnpj: "12345678000199" })];
    const f: typeof fetch = async (input, init) => { const url = input instanceof Request ? input.url : input.toString(); if (url.includes("cnpj_cache_obter")) { rpcCalls.push({ name: "portaria_cnpj_cache_obter", args: JSON.parse(String(init?.body)) }); return json([{ razao_social: "Empresa cache", situacao: "ATIVA", fonte: "BRASILAPI" }]); } return fetchMock(input, init); };
    await run({ fetcher: f });
    expect(outbound).toHaveLength(0);
    expect(rpcCalls.some((x) => x.name === "portaria_cnpj_cache_gravar")).toBe(false);
    expect(rpcCalls.find((x) => x.name === "portaria_registrar_consulta_cnpj")?.args.p_fonte).toBeNull();
    expect(concluded()[0].p_estado).toBe("ENVIADA");
  });
  it("consulta rápida fora do cache registra o nome da empresa", async () => {
    actions = [action("CONSULTAR_CNPJ", { cnpj: "12345678000199" })];
    const f: typeof fetch = async (input, init) => { const u = input instanceof Request ? input.url : input.toString(); if (u.includes("brasilapi")) return json({ razao_social: "Empresa rápida Ltda", situacao_cadastral: "ATIVA" }); return fetchMock(input, init); };
    await run({ fetcher: f });
    expect(rpcCalls.find((x) => x.name === "portaria_registrar_consulta_cnpj")?.args).toMatchObject({ p_resultado: "ENCONTRADO", p_razao_social: "Empresa rápida Ltda" });
    expect(rpcCalls.filter((x) => x.name === "portaria_registrar_consulta_cnpj")).toHaveLength(1);
  });
  it("após 3 s registra indisponível uma vez e guarda resultado tardio somente no cache", async () => {
    actions = [action("CONSULTAR_CNPJ", { cnpj: "12345678000199" })];
    let resolveBrasil!: (response: Response) => void;
    const brasil = new Promise<Response>((resolve) => { resolveBrasil = resolve; });
    const f: typeof fetch = async (input, init) => { const u = input instanceof Request ? input.url : input.toString(); if (u.includes("brasilapi")) return brasil; if (u.includes("receitaws")) throw new Error("fallback não deve iniciar antes da BrasilAPI concluir"); return fetchMock(input, init); };
    const started = Date.now();
    await run({ fetcher: f });
    expect(Date.now() - started).toBeGreaterThanOrEqual(2_900);
    expect(Date.now() - started).toBeLessThan(3_600);
    expect(rpcCalls.filter((x) => x.name === "portaria_registrar_consulta_cnpj")).toHaveLength(1);
    expect(rpcCalls.find((x) => x.name === "portaria_registrar_consulta_cnpj")?.args.p_resultado).toBe("INDISPONIVEL");
    expect(backgroundTasks).toHaveLength(1);
    resolveBrasil(json({ razao_social: "Empresa tardia Ltda", situacao_cadastral: "ATIVA" }));
    await Promise.all(backgroundTasks);
    expect(rpcCalls.filter((x) => x.name === "portaria_registrar_consulta_cnpj")).toHaveLength(1);
    expect(rpcCalls.find((x) => x.name === "portaria_cnpj_cache_gravar")?.args).toMatchObject({ p_cnpj: "12345678000199", p_razao_social: "Empresa tardia Ltda" });
  });
  it("usa BrasilAPI, cai para ReceitaWS e registra CNPJ encontrado", async () => {
    actions = [action("CONSULTAR_CNPJ", { cnpj: "12345678000199" })];
    const f: typeof fetch = async (input, init) => { const u = input instanceof Request ? input.url : input.toString(); if (u.includes("/api/cnpj/v1/")) return json({ razao_social: "BMI", situacao_cadastral: "ATIVA", municipio: "Salvador", uf: "BA" }, 503); if (u.includes("receitaws")) return json({ nome: "BMI", situacao: "ATIVA" }); return fetchMock(input, init); };
    await run({ fetcher: f }); expect(rpcCalls.some((x) => x.name === "portaria_cnpj_cache_gravar")).toBe(true); expect(rpcCalls.find((x) => x.name === "portaria_registrar_consulta_cnpj")?.args.p_fonte).toBe("RECEITAWS");
  });
  it("usa BrasilAPI quando retorna cadastro válido", async () => {
    actions = [action("CONSULTAR_CNPJ", { cnpj: "12345678000199" })];
    const f: typeof fetch = async (input, init) => { const u = input instanceof Request ? input.url : input.toString(); if (u.includes("brasilapi")) return json({ razao_social: "BMI Tag", nome_fantasia: "BMI", descricao_situacao_cadastral: "ATIVA", municipio: "Salvador", uf: "BA" }); if (u.includes("receitaws")) throw new Error("fallback não esperado"); return fetchMock(input, init); };
    await run({ fetcher: f });
    expect(rpcCalls.find((x) => x.name === "portaria_registrar_consulta_cnpj")?.args).toMatchObject({ p_resultado: "ENCONTRADO", p_fonte: "BRASILAPI", p_razao_social: "BMI Tag" });
  });
  it("trata BrasilAPI 404 como não encontrado e falhas das fontes como indisponível", async () => {
    actions = [action("CONSULTAR_CNPJ", { cnpj: "12345678000199" })];
    const notFound: typeof fetch = async (input, init) => { const u = input instanceof Request ? input.url : input.toString(); return u.includes("brasilapi") ? new Response(null, { status: 404 }) : fetchMock(input, init); };
    await run({ fetcher: notFound }); expect(rpcCalls.find((x) => x.name === "portaria_registrar_consulta_cnpj")?.args.p_resultado).toBe("NAO_ENCONTRADO");
    rpcCalls = []; actions = [action("CONSULTAR_CNPJ", { cnpj: "12345678000199" })]; const unavailable: typeof fetch = async (input, init) => { const u = input instanceof Request ? input.url : input.toString(); return u.includes("brasilapi") || u.includes("receitaws") ? new Response(null, { status: 503 }) : fetchMock(input, init); };
    await run({ fetcher: unavailable }); expect(rpcCalls.find((x) => x.name === "portaria_registrar_consulta_cnpj")?.args.p_resultado).toBe("INDISPONIVEL");
  });
  it("CNPJ com letras vai inteiro para as fontes e 404 não vira 'não encontrado'", async () => {
    actions = [action("CONSULTAR_CNPJ", { cnpj: "00000000E08G12" })];
    const urls: string[] = [];
    const f: typeof fetch = async (input, init) => {
      const u = input instanceof Request ? input.url : input.toString();
      if (!u.includes("brasilapi") && !u.includes("receitaws")) return fetchMock(input, init);
      urls.push(u);
      return new Response(null, { status: 404 });
    };
    await run({ fetcher: f });
    expect(urls).toHaveLength(2);
    expect(urls.every((u) => u.endsWith("/00000000E08G12"))).toBe(true);
    expect(rpcCalls.find((x) => x.name === "portaria_registrar_consulta_cnpj")?.args).toMatchObject({ p_cnpj_consultado: "00000000E08G12", p_resultado: "INDISPONIVEL" });
  });
  it("confirmação com CNPJ de 11 números e 3 letras não o chama de CPF", async () => {
    actions = [action("CONFIRMAR_EMPRESA", { cnpj: "1A.2B3.C45/6789-01", nome_contato: "Ana" })]; await run();
    expect(outbound[0].body.interactive.body.text).not.toContain("CPF");
  });
  it("classifica falha HTTP como FALHOU e timeout de envio como INCERTA", async () => {
    actions = [action("LEMBRETE"), action("LEMBRETE")]; let sent = 0;
    const f: typeof fetch = async (input, init) => { const u = input instanceof Request ? input.url : input.toString(); if (u.includes("/rpc/")) return fetchMock(input, init); if (sent++ === 0) return new Response("bad", { status: 400 }); throw new DOMException("timeout", "TimeoutError"); };
    const { body } = await run({ fetcher: f }); expect(body).toMatchObject({ falhas: 1, incertas: 1 }); expect(concluded().map((x) => x.p_estado)).toEqual(["FALHOU", "INCERTA"]);
  });
  it("PASSAGEM com WhatsApp de encaminhamento envia só o texto com protocolo + link wa.me; sem cartão de contato", async () => {
    actions = [action("PASSAGEM", {
      protocolo: "PT-261222-042",
      nome_contato: "Maria",
      empresa_nome: "BMI TAG Atendimento",
      cliente_empresa_nome: "Empresa Exemplo LTDA",
      responsaveis: ["Aline"],
      whatsapp_encaminhamento_nome: "Aline BMI",
      whatsapp_encaminhamento_telefone: "5571984214556",
      horario: "DENTRO",
    })];
    const { response, body } = await run();
    expect(response.status).toBe(200);
    expect(body).toMatchObject({ processadas: 1, enviadas: 1, falhas: 0 });
    expect(outbound).toHaveLength(1);
    expect(outbound[0].body.type).toBe("text");
    expect(outbound[0].body.text.body).toContain("PT-261222-042");
    expect(outbound[0].body.text.body).toContain("https://wa.me/5571984214556?text=");
    expect(outbound[0].body.text.body).toContain("toque no link abaixo:");
    expect(outbound[0].body.text.body).not.toContain("cartão");
    const decoded = decodeURIComponent(outbound[0].body.text.body.split("?text=")[1]);
    expect(decoded).toContain("Aline BMI");
    expect(decoded).toContain("PT-261222-042");
    expect(decoded).toContain("Empresa Exemplo LTDA");
    expect(concluded()[0]).toMatchObject({ p_estado: "ENVIADA", p_wamid: "wamid.test" });
    expect(concluded()[0].p_wamids_extras).toBeUndefined();
  });

  it("CARTAO_CONTATO reservado não envia o cartão de contato e encerra a ação sem chamar o provedor", async () => {
    actions = [{ ...action("CARTAO_CONTATO", {
      responsaveis: ["Aline"],
      whatsapp_encaminhamento_nome: "Aline BMI",
      whatsapp_encaminhamento_telefone: "5571984214556",
    }), acao_id: 6 }];
    const { body } = await run();
    expect(body).toMatchObject({ processadas: 1, enviadas: 0, falhas: 0, incertas: 0 });
    expect(outbound).toHaveLength(0);
    expect(concluded()).toEqual([{ p_acao: 6, p_estado: "FALHOU", p_wamid: null, p_erro: "Cartão de contato desativado: o encaminhamento usa apenas o link wa.me." }]);
  });

  it("CARTAO_CONTATO é encerrado sem envio mesmo sem token de WhatsApp configurado", async () => {
    Object.assign(envData, { WHATSAPP_PORTARIA_ACCESS_TOKEN: "", WHATSAPP_ACCESS_TOKEN: "" });
    actions = [{ ...action("CARTAO_CONTATO", { whatsapp_encaminhamento_telefone: "5571984214556" }), acao_id: 7 }];
    const { body } = await run();
    expect(body).toMatchObject({ processadas: 1, falhas: 0 });
    expect(outbound).toHaveLength(0);
    expect(concluded()[0]).toMatchObject({ p_acao: 7, p_estado: "FALHOU" });
  });

  it("equipe assume durante o envio da PASSAGEM: o cartão não é reservado e não sai", async () => {
    // O banco cancela o CARTAO_CONTATO na reserva quando há eco humano depois da PASSAGEM,
    // então a reserva seguinte volta vazia e o motor não envia o cartão.
    actions = [action("PASSAGEM", {
      protocolo: "PT-261222-046", nome_contato: "Maria", responsaveis: ["Aline"],
      whatsapp_encaminhamento_nome: "Aline BMI", whatsapp_encaminhamento_telefone: "5571984214556", horario: "DENTRO",
    })];
    await run();
    expect(outbound.map((o) => o.body.type)).toEqual(["text"]);
    const seq = rpcCalls.map((x) => x.name).filter((n) => n === "portaria_reservar_acoes" || n === "portaria_concluir_acao");
    expect(seq).toEqual(["portaria_reservar_acoes", "portaria_concluir_acao", "portaria_reservar_acoes"]);
  });

  it("link wa.me da PASSAGEM usa a empresa do cliente, não a empresa que atende", async () => {
    actions = [action("PASSAGEM", {
      protocolo: "PT-261222-044", nome_contato: "Maria", empresa_nome: "BMI TAG Atendimento",
      cliente_empresa_nome: "Cliente Exemplo LTDA", responsaveis: ["Aline"],
      whatsapp_encaminhamento_nome: "Aline BMI", whatsapp_encaminhamento_telefone: "5571984214556", horario: "DENTRO",
    })];
    await run();
    const decoded = decodeURIComponent(outbound[0].body.text.body.split("?text=")[1]);
    expect(decoded).toContain("empresa Cliente Exemplo LTDA");
    expect(decoded).not.toContain("BMI TAG Atendimento");
    // Sem empresa do cliente: cai no nome do contato, nunca na empresa que atende.
    outbound = [];
    actions = [action("PASSAGEM", {
      protocolo: "PT-261222-045", nome_contato: "Maria", empresa_nome: "BMI TAG Atendimento",
      cliente_empresa_nome: null, responsaveis: ["Aline"],
      whatsapp_encaminhamento_nome: "Aline BMI", whatsapp_encaminhamento_telefone: "5571984214556", horario: "DENTRO",
    })];
    await run();
    const decoded2 = decodeURIComponent(outbound[0].body.text.body.split("?text=")[1]);
    expect(decoded2).toContain("Maria");
    expect(decoded2).not.toContain("BMI TAG Atendimento");
  });

  it("horário descrito respeita overrides de dia da semana, inclusive dia fechado", async () => {
    actions = [action("AVISO_FORA_HORARIO", { situacao_horario: "FORA", horario_config: { seg_sex: [["08:00", "17:00"]], sex: [] } })];
    await run();
    expect(outbound[0].body.text.body).toContain("de segunda a sexta, das 8h às 17h; exceto sexta");
    outbound = [];
    actions = [action("AVISO_FORA_HORARIO", { situacao_horario: "FORA", horario_config: { seg_sex: [["08:00", "17:00"]], sex: [["08:00", "12:00"]], sab: [["09:00", "12:00"]] } })];
    await run();
    const body = outbound[0].body.text.body as string;
    expect(body).toContain("segunda, das 8h às 17h");
    expect(body).toContain("sexta, das 8h às 12h");
    expect(body).toContain("sábado, das 9h às 12h");
    expect(body).not.toContain("de segunda a sexta");
  });

  it("PASSAGEM sem WhatsApp de encaminhamento envia apenas a mensagem de protocolo, sem cartão nem erro", async () => {
    actions = [action("PASSAGEM", {
      protocolo: "PT-261222-043",
      nome_contato: "Carlos",
      responsaveis: ["Equipe"],
      whatsapp_encaminhamento_nome: null,
      whatsapp_encaminhamento_telefone: null,
      horario: "DENTRO",
    })];
    const { response, body } = await run();
    expect(response.status).toBe(200);
    expect(body).toMatchObject({ processadas: 1, enviadas: 1, falhas: 0 });
    expect(outbound).toHaveLength(1);
    expect(outbound[0].body.type).toBe("text");
    expect(outbound[0].body.text.body).toContain("PT-261222-043");
    expect(outbound[0].body.text.body).not.toContain("https://wa.me/");
  });

  it("não inclui número, token ou payload sensível no resumo", async () => {
    actions = [action("LEMBRETE")]; const { body } = await run(); const text = JSON.stringify(body); expect(text).not.toContain("5571999990000"); expect(text).not.toContain("wa-secret-token"); expect(text).not.toContain("pt-token-secret");
  });

  it("sem token dedicado, envia com o token da empresa em WHATSAPP_TOKENS (mesmo formato do envio-whatsapp)", async () => {
    Object.assign(envData, { WHATSAPP_PORTARIA_ACCESS_TOKEN: "", WHATSAPP_ACCESS_TOKEN: "", WHATSAPP_TOKENS: JSON.stringify({ "1": "tok-empresa-1", "2": "tok-empresa-2" }) });
    actions = [{ ...action("MENU_ASSUNTO"), empresa_id: 1 }, { ...action("PASSAGEM", { protocolo: "PT-261222-047", nome_contato: "Maria", responsaveis: ["Aline"], whatsapp_encaminhamento_nome: "Aline BMI", whatsapp_encaminhamento_telefone: "5571984214556", horario: "DENTRO" }), empresa_id: 1 }];
    const { body } = await run();
    expect(body.enviadas).toBe(2);
    expect(outbound.map((o) => o.headers.get("authorization"))).toEqual(["Bearer tok-empresa-1", "Bearer tok-empresa-1"]);
    delete envData.WHATSAPP_TOKENS;
  });
  it("token dedicado continua tendo prioridade sobre WHATSAPP_TOKENS", async () => {
    envData.WHATSAPP_TOKENS = JSON.stringify({ "1": "tok-empresa-1" });
    actions = [{ ...action("MENU_ASSUNTO"), empresa_id: 1 }];
    await run();
    expect(outbound[0].headers.get("authorization")).toBe("Bearer wa-secret-token");
    delete envData.WHATSAPP_TOKENS;
  });
  it("sem token para a empresa da ação, ou com WHATSAPP_TOKENS inválido, falha com configuração indisponível", async () => {
    Object.assign(envData, { WHATSAPP_PORTARIA_ACCESS_TOKEN: "", WHATSAPP_ACCESS_TOKEN: "" });
    for (const tokens of [JSON.stringify({ "2": "tok-empresa-2" }), "nao-e-json", "[]"]) {
      envData.WHATSAPP_TOKENS = tokens;
      actions = [{ ...action("MENU_ASSUNTO"), empresa_id: 1 }];
      const { body } = await run();
      expect(body.falhas).toBe(1);
    }
    expect(outbound).toHaveLength(0);
    expect(concluded().every((c) => c.p_erro === "Configuração de envio indisponível.")).toBe(true);
    delete envData.WHATSAPP_TOKENS;
  });
});
