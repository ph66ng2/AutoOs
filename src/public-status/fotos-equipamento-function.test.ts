// @vitest-environment node

import { createHash, webcrypto } from "node:crypto";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const SUPABASE_URL = "https://projeto-teste.supabase.co";
const FUNCTION_URL = `${SUPABASE_URL}/functions/v1/fotos-equipamento`;
const TIQUETE = "ab".repeat(32);
const SERVICE_KEY = "sb_secret_test_only";
const JPEG = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 1, 2, 3]);
const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 1]);

type Handler = (request: Request) => Promise<Response> | Response;
type Chamada = { metodo: string; caminho: string; headers: Headers; corpo: unknown };

let handler: Handler;
let chamadas: Chamada[];
let caminhosDoTiquete: string[] | null;
let storageFalha: boolean;

function mockResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

beforeAll(async () => {
  const environment: Record<string, string> = {
    SUPABASE_URL,
    SUPABASE_SECRET_KEYS: JSON.stringify({ default: SERVICE_KEY }),
  };
  vi.stubGlobal("crypto", webcrypto);
  vi.stubGlobal("Deno", {
    env: { get: (name: string) => environment[name] },
    serve: (next: Handler) => { handler = next; },
  });
  await import("../../supabase/functions/fotos-equipamento/index.ts");
});

beforeEach(() => {
  chamadas = [];
  caminhosDoTiquete = ["equipamento-imagens/1/28/abc.jpg"];
  storageFalha = false;
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(input instanceof Request ? input.url : input.toString());
    const headers = new Headers(init?.headers);
    const corpo = typeof init?.body === "string" ? JSON.parse(init.body) : init?.body;
    chamadas.push({ metodo: init?.method ?? "GET", caminho: url.pathname, headers, corpo });
    if (url.pathname === "/rest/v1/rpc/autoos_fotos_usar_tiquete") {
      if (caminhosDoTiquete === null) return mockResponse({ message: "erro" }, 500);
      return mockResponse(caminhosDoTiquete.map((caminho) => ({ empresa_id: 1, equipamento_id: 28, caminho })));
    }
    if (storageFalha) return mockResponse({ message: "falhou" }, 500);
    if (url.pathname === "/storage/v1/object/sign/equipamento-imagens") {
      const paths = (corpo as { paths: string[] }).paths;
      return mockResponse(paths.map((path) => ({ path, signedURL: `/object/sign/equipamento-imagens/${path}?token=t`, error: null })));
    }
    if (url.pathname.startsWith("/storage/v1/object/equipamento-imagens")) return mockResponse({ Key: "ok" });
    return mockResponse({ message: "inesperado" }, 500);
  }));
});

async function chamar(acao: string, opcoes: { tiquete?: string; tipo?: string; corpo?: BodyInit; metodo?: string } = {}) {
  const headers = new Headers();
  if (opcoes.tiquete !== "") headers.set("x-autoos-tiquete", opcoes.tiquete ?? TIQUETE);
  headers.set("content-type", opcoes.tipo ?? "application/json");
  const response = await handler(new Request(`${FUNCTION_URL}?acao=${acao}`, {
    method: opcoes.metodo ?? "POST",
    headers,
    body: (opcoes.metodo ?? "POST") === "POST" ? opcoes.corpo ?? "{}" : undefined,
  }));
  return { response, body: await response.json() as Record<string, unknown> };
}

const rpc = () => chamadas.filter((c) => c.caminho.startsWith("/rest/v1/rpc/"));
const storage = () => chamadas.filter((c) => c.caminho.startsWith("/storage/"));

describe("fotos-equipamento", () => {
  it("grava no único caminho do tíquete, com a chave de serviço e sem o tíquete em claro", async () => {
    const { response, body } = await chamar("gravar", { tipo: "image/jpeg", corpo: JPEG });
    expect(response.status).toBe(200);
    expect(body).toEqual({ caminho: "equipamento-imagens/1/28/abc.jpg" });
    expect(rpc()[0].corpo).toEqual({
      p_tiquete_hash: createHash("sha256").update(TIQUETE).digest("hex"),
      p_operacao: "GRAVAR",
    });
    const upload = storage()[0];
    expect(upload.metodo).toBe("POST");
    expect(upload.caminho).toBe("/storage/v1/object/equipamento-imagens/1/28/abc.jpg");
    expect(upload.headers.get("apikey")).toBe(SERVICE_KEY);
    expect(upload.headers.get("content-type")).toBe("image/jpeg");
    expect(new Uint8Array(upload.corpo as Uint8Array)).toEqual(JPEG);
    expect(JSON.stringify(chamadas.map((c) => c.corpo))).not.toContain(TIQUETE);
  });

  it("recusa conteúdo que não bate com o tipo antes de gastar o tíquete", async () => {
    expect((await chamar("gravar", { tipo: "image/png", corpo: JPEG })).response.status).toBe(415);
    expect((await chamar("gravar", { tipo: "image/gif", corpo: JPEG })).response.status).toBe(415);
    expect((await chamar("gravar", { tipo: "image/jpeg", corpo: new Uint8Array() })).response.status).toBe(413);
    expect((await chamar("gravar", { tipo: "image/jpeg", corpo: new Uint8Array(3 * 1024 * 1024 + 1).fill(0xff) })).response.status).toBe(413);
    expect(rpc()).toHaveLength(0);
    // PNG num caminho .jpg: o tíquete já foi conferido, mas nada sobe.
    expect((await chamar("gravar", { tipo: "image/png", corpo: PNG })).response.status).toBe(415);
    expect(storage()).toHaveLength(0);
  });

  it("tíquete ausente, malformado, vencido ou já usado não passa", async () => {
    expect((await chamar("ler", { tiquete: "" })).response.status).toBe(401);
    expect((await chamar("ler", { tiquete: "xyz" })).response.status).toBe(401);
    caminhosDoTiquete = [];
    const { response, body } = await chamar("ler");
    expect(response.status).toBe(403);
    expect(body.erro).toBe("Tíquete inválido, vencido ou já usado.");
    expect(storage()).toHaveLength(0);
  });

  it("ignora caminho fora do padrão mesmo que o banco devolva", async () => {
    caminhosDoTiquete = ["portal-documentos/1/28/x.pdf", "equipamento-imagens/1/28/../x.jpg"];
    expect((await chamar("ler")).response.status).toBe(403);
    expect(storage()).toHaveLength(0);
  });

  it("ler devolve URLs assinadas por 10 minutos só dos caminhos do tíquete", async () => {
    caminhosDoTiquete = ["equipamento-imagens/1/28/a.jpg", "equipamento-imagens/1/28/b.png"];
    const { response, body } = await chamar("ler");
    expect(response.status).toBe(200);
    expect(storage()[0].corpo).toEqual({ expiresIn: 600, paths: ["1/28/a.jpg", "1/28/b.png"] });
    expect(body).toEqual({
      urls: {
        "equipamento-imagens/1/28/a.jpg": `${SUPABASE_URL}/storage/v1/object/sign/equipamento-imagens/1/28/a.jpg?token=t`,
        "equipamento-imagens/1/28/b.png": `${SUPABASE_URL}/storage/v1/object/sign/equipamento-imagens/1/28/b.png?token=t`,
      },
    });
  });

  it("apagar remove só o que o banco liberou; nada liberado não chama o Storage", async () => {
    const { body } = await chamar("apagar");
    expect(body).toEqual({ apagados: 1 });
    expect(storage()[0]).toMatchObject({ metodo: "DELETE", corpo: { prefixes: ["1/28/abc.jpg"] } });

    chamadas = [];
    caminhosDoTiquete = [];
    expect((await chamar("apagar")).body).toEqual({ apagados: 0 });
    expect(storage()).toHaveLength(0);
  });

  it("falhas viram erro genérico, sem detalhes internos", async () => {
    caminhosDoTiquete = null;
    expect((await chamar("ler")).response.status).toBe(503);
    caminhosDoTiquete = ["equipamento-imagens/1/28/abc.jpg"];
    storageFalha = true;
    const { response, body } = await chamar("gravar", { tipo: "image/jpeg", corpo: JPEG });
    expect(response.status).toBe(502);
    expect(body).toEqual({ erro: "O Storage recusou a foto." });
  });

  it("só aceita POST com ação conhecida", async () => {
    expect((await chamar("ler", { metodo: "GET" })).response.status).toBe(405);
    expect((await chamar("listar")).response.status).toBe(400);
  });
});
