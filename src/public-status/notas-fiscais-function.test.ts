// @vitest-environment node

import { createHash, webcrypto } from "node:crypto";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const SUPABASE_URL = "https://projeto-teste.supabase.co";
const FUNCTION_URL = `${SUPABASE_URL}/functions/v1/notas-fiscais`;
const TIQUETE = "cd".repeat(32);
const SERVICE_KEY = "sb_secret_test_only";
const PASTA = "0123456789abcdef0123456789abcdef";
const PDF_PATH = `notas-fiscais/1/${PASTA}/${"a".repeat(32)}.pdf`;
const XML_PATH = `notas-fiscais/1/${PASTA}/${"b".repeat(32)}.xml`;
const PDF = new TextEncoder().encode("%PDF-1.7\n%%EOF");
const XML = new TextEncoder().encode("﻿\n<?xml version=\"1.0\"?><nfeProc/>");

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
  await import("../../supabase/functions/notas-fiscais/index.ts");
});

beforeEach(() => {
  chamadas = [];
  caminhosDoTiquete = [PDF_PATH];
  storageFalha = false;
  vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(input instanceof Request ? input.url : input.toString());
    const headers = new Headers(init?.headers);
    const corpo = typeof init?.body === "string" ? JSON.parse(init.body) : init?.body;
    chamadas.push({ metodo: init?.method ?? "GET", caminho: url.pathname, headers, corpo });
    if (url.pathname === "/rest/v1/rpc/autoos_notas_usar_tiquete") {
      if (caminhosDoTiquete === null) return mockResponse({ message: "erro" }, 500);
      return mockResponse(caminhosDoTiquete.map((caminho) => ({ empresa_id: 1, caminho })));
    }
    if (storageFalha) return mockResponse({ message: "falhou" }, 500);
    if (url.pathname === "/storage/v1/object/sign/notas-fiscais") {
      const paths = (corpo as { paths: string[] }).paths;
      return mockResponse(paths.map((path) => ({ path, signedURL: `/object/sign/notas-fiscais/${path}?token=t`, error: null })));
    }
    if (url.pathname.startsWith("/storage/v1/object/notas-fiscais")) return mockResponse({ Key: "ok" });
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

describe("notas-fiscais", () => {
  it("grava o PDF no único caminho do tíquete, sem upsert e sem o tíquete em claro", async () => {
    const { response, body } = await chamar("gravar", { tipo: "application/pdf", corpo: PDF });
    expect(response.status).toBe(200);
    expect(body).toEqual({ caminho: PDF_PATH });
    expect(rpc()[0].corpo).toEqual({
      p_tiquete_hash: createHash("sha256").update(TIQUETE).digest("hex"),
      p_operacao: "GRAVAR",
    });
    const upload = storage()[0];
    expect(upload.caminho).toBe(`/storage/v1/object/${PDF_PATH}`);
    expect(upload.headers.get("apikey")).toBe(SERVICE_KEY);
    expect(upload.headers.get("content-type")).toBe("application/pdf");
    expect(upload.headers.get("x-upsert")).toBeNull();
    expect(JSON.stringify(chamadas.map((c) => c.corpo))).not.toContain(TIQUETE);
  });

  it("XML declarado como text/xml vai para o bucket como application/xml", async () => {
    caminhosDoTiquete = [XML_PATH];
    const { response } = await chamar("gravar", { tipo: "text/xml", corpo: XML });
    expect(response.status).toBe(200);
    expect(storage()[0].headers.get("content-type")).toBe("application/xml");
  });

  it("recusa conteúdo que não bate com o tipo antes de gastar o tíquete", async () => {
    expect((await chamar("gravar", { tipo: "application/pdf", corpo: XML })).response.status).toBe(415);
    expect((await chamar("gravar", { tipo: "application/xml", corpo: PDF })).response.status).toBe(415);
    expect((await chamar("gravar", { tipo: "image/jpeg", corpo: PDF })).response.status).toBe(415);
    expect((await chamar("gravar", { tipo: "application/pdf", corpo: new Uint8Array() })).response.status).toBe(413);
    const grande = new Uint8Array(10 * 1024 * 1024 + 1);
    grande.set(PDF);
    expect((await chamar("gravar", { tipo: "application/pdf", corpo: grande })).response.status).toBe(413);
    expect(rpc()).toHaveLength(0);
    // XML num caminho .pdf: o tíquete já foi conferido, mas nada sobe.
    expect((await chamar("gravar", { tipo: "application/xml", corpo: XML })).response.status).toBe(415);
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
    caminhosDoTiquete = [
      "equipamento-imagens/1/28/abc.jpg",
      `notas-fiscais/1/${PASTA}/../x.pdf`,
      `notas-fiscais/1/${PASTA}/${"a".repeat(32)}.exe`,
    ];
    expect((await chamar("ler")).response.status).toBe(403);
    expect(storage()).toHaveLength(0);
  });

  it("ler devolve URL assinada por 5 minutos só dos caminhos do tíquete", async () => {
    caminhosDoTiquete = [PDF_PATH, XML_PATH];
    const { response, body } = await chamar("ler");
    expect(response.status).toBe(200);
    expect(storage()[0].corpo).toEqual({
      expiresIn: 300,
      paths: [PDF_PATH, XML_PATH].map((c) => c.slice("notas-fiscais/".length)),
    });
    expect(Object.keys(body.urls as object)).toEqual([PDF_PATH, XML_PATH]);
  });

  it("apagar remove só o que o banco liberou; nada liberado não chama o Storage", async () => {
    const { body } = await chamar("apagar");
    expect(body).toEqual({ apagados: 1 });
    expect(storage()[0]).toMatchObject({ metodo: "DELETE", corpo: { prefixes: [PDF_PATH.slice("notas-fiscais/".length)] } });

    chamadas = [];
    caminhosDoTiquete = [];
    expect((await chamar("apagar")).body).toEqual({ apagados: 0 });
    expect(storage()).toHaveLength(0);
  });

  it("falhas viram erro genérico, sem detalhes internos", async () => {
    caminhosDoTiquete = null;
    expect((await chamar("ler")).response.status).toBe(503);
    caminhosDoTiquete = [PDF_PATH];
    storageFalha = true;
    const { response, body } = await chamar("gravar", { tipo: "application/pdf", corpo: PDF });
    expect(response.status).toBe(502);
    expect(body).toEqual({ erro: "O Storage recusou o arquivo." });
  });

  it("só aceita POST com ação conhecida", async () => {
    expect((await chamar("ler", { metodo: "GET" })).response.status).toBe(405);
    expect((await chamar("listar")).response.status).toBe(400);
  });
});
