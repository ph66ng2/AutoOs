// Arquivos das notas fiscais no bucket privado `notas-fiscais` (migration 0076).
//
// Mesmo esquema da `fotos-equipamento`, numa função separada: bucket, tipos e limite próprios e
// publicação independente (uma não derruba a outra). O app desktop não tem chave do Supabase: ele
// confere sessão, permissão e empresa, grava no banco o SHA-256 de um tíquete aleatório
// (5 minutos, uso único, preso à empresa, à operação e aos caminhos) e manda o tíquete aqui no
// cabeçalho `x-autoos-tiquete`. Esta função, a única com a chave de serviço, consome o tíquete
// por `autoos_notas_usar_tiquete` e faz só o que ele permite:
//
//   POST ?acao=gravar  corpo = PDF ou XML (até 10 MB) → grava no único caminho do tíquete
//   POST ?acao=ler                                     → { urls: { caminho: URL assinada (5 min) } }
//   POST ?acao=apagar                                  → apaga os caminhos que o banco já não usa
//
// Nunca registra tíquete, chave nem conteúdo. Sem CORS: só o app desktop chama.

const BUCKET = "notas-fiscais";
const MAX_BYTES = 10 * 1024 * 1024;
const SIGN_SECONDS = 300;
const TICKET_PATTERN = /^[a-f0-9]{64}$/;
const PATH_PATTERN = /^notas-fiscais\/\d+\/[0-9a-f]{32}\/[0-9a-f]{32}\.(pdf|xml)$/;
const OPERACOES: Record<string, "GRAVAR" | "LER" | "APAGAR"> = {
  gravar: "GRAVAR",
  ler: "LER",
  apagar: "APAGAR",
};
/** Tipo declarado → tipo gravado no bucket. XML sempre como application/xml. */
const TIPOS: Record<string, "application/pdf" | "application/xml"> = {
  "application/pdf": "application/pdf",
  "application/xml": "application/xml",
  "text/xml": "application/xml",
};

type Json = Record<string, unknown>;

function json(body: Json, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", "Cache-Control": "no-store" },
  });
}

function getServerKey(): string | null {
  const keysJson = Deno.env.get("SUPABASE_SECRET_KEYS");
  if (keysJson) {
    try {
      const keys = JSON.parse(keysJson) as Record<string, unknown>;
      if (typeof keys.default === "string" && keys.default.length > 0) return keys.default;
    } catch {
      console.error("notas_fiscais_secret_keys_invalid");
      return null;
    }
  }
  return Deno.env.get("SUPABASE_SERVICE_ROLE_KEY") || null;
}

function serviceHeaders(key: string, contentType = "application/json"): Headers {
  const headers = new Headers({ apikey: key, "Content-Type": contentType });
  if (key.startsWith("eyJ")) headers.set("Authorization", `Bearer ${key}`);
  return headers;
}

async function sha256(value: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(value));
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** O conteúdo decide: PDF começa com `%PDF-`; XML com `<` (depois de BOM e espaços). */
function tipoPeloConteudo(bytes: Uint8Array): "application/pdf" | "application/xml" | null {
  const pdf = [0x25, 0x50, 0x44, 0x46, 0x2d];
  if (bytes.length >= pdf.length && pdf.every((byte, index) => bytes[index] === byte)) return "application/pdf";
  let inicio = bytes.length >= 3 && bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf ? 3 : 0;
  while (inicio < bytes.length && [0x20, 0x09, 0x0a, 0x0d].includes(bytes[inicio])) inicio += 1;
  return bytes[inicio] === 0x3c ? "application/xml" : null;
}

function chaveNoBucket(caminho: string): string {
  return caminho.slice(BUCKET.length + 1);
}

async function usarTiquete(url: string, key: string, tiquete: string, operacao: string): Promise<string[] | null> {
  let response: Response;
  try {
    response = await fetch(`${url}/rest/v1/rpc/autoos_notas_usar_tiquete`, {
      method: "POST",
      headers: serviceHeaders(key),
      body: JSON.stringify({ p_tiquete_hash: await sha256(tiquete), p_operacao: operacao }),
    });
  } catch {
    console.error("notas_fiscais_rpc_unreachable");
    return null;
  }
  if (!response.ok) {
    console.error("notas_fiscais_rpc_failed", response.status);
    return null;
  }
  const rows = await response.json().catch(() => null);
  if (!Array.isArray(rows)) return null;
  return rows
    .map((row) => (row as Json)?.caminho)
    .filter((caminho): caminho is string => typeof caminho === "string" && PATH_PATTERN.test(caminho));
}

async function gravar(url: string, key: string, caminho: string, tipo: string, bytes: Uint8Array): Promise<Response> {
  // Caminho sempre novo e aleatório: sem upsert, nada existente é sobrescrito.
  const response = await fetch(`${url}/storage/v1/object/${BUCKET}/${chaveNoBucket(caminho)}`, {
    method: "POST",
    headers: serviceHeaders(key, tipo),
    body: bytes,
  }).catch(() => null);
  if (!response?.ok) {
    console.error("notas_fiscais_upload_failed", response?.status ?? "rede");
    return json({ erro: "O Storage recusou o arquivo." }, 502);
  }
  return json({ caminho });
}

async function assinar(url: string, key: string, caminhos: string[]): Promise<Response> {
  const response = await fetch(`${url}/storage/v1/object/sign/${BUCKET}`, {
    method: "POST",
    headers: serviceHeaders(key),
    body: JSON.stringify({ expiresIn: SIGN_SECONDS, paths: caminhos.map(chaveNoBucket) }),
  }).catch(() => null);
  if (!response?.ok) {
    console.error("notas_fiscais_sign_failed", response?.status ?? "rede");
    return json({ erro: "O Storage não assinou o arquivo." }, 502);
  }
  const assinados = await response.json().catch(() => null);
  const urls: Record<string, string> = {};
  if (Array.isArray(assinados)) {
    for (const item of assinados as Json[]) {
      const caminho = `${BUCKET}/${String(item?.path ?? "")}`;
      const relativo = item?.signedURL;
      if (!caminhos.includes(caminho) || typeof relativo !== "string" || !relativo.startsWith("/object/sign/")) continue;
      urls[caminho] = `${url}/storage/v1${relativo}`;
    }
  }
  return json({ urls });
}

async function apagar(url: string, key: string, caminhos: string[]): Promise<Response> {
  if (caminhos.length === 0) return json({ apagados: 0 });
  const response = await fetch(`${url}/storage/v1/object/${BUCKET}`, {
    method: "DELETE",
    headers: serviceHeaders(key),
    body: JSON.stringify({ prefixes: caminhos.map(chaveNoBucket) }),
  }).catch(() => null);
  if (!response?.ok) {
    console.error("notas_fiscais_delete_failed", response?.status ?? "rede");
    return json({ erro: "O Storage não apagou os arquivos." }, 502);
  }
  return json({ apagados: caminhos.length });
}

Deno.serve(async (request: Request) => {
  if (request.method !== "POST") return json({ erro: "Método não permitido." }, 405);
  const operacao = OPERACOES[new URL(request.url).searchParams.get("acao") ?? ""];
  if (!operacao) return json({ erro: "Ação inválida." }, 400);
  const tiquete = request.headers.get("x-autoos-tiquete") ?? "";
  if (!TICKET_PATTERN.test(tiquete)) return json({ erro: "Tíquete ausente." }, 401);

  const url = Deno.env.get("SUPABASE_URL")?.replace(/\/+$/, "");
  const key = getServerKey();
  if (!url || !key) {
    console.error("notas_fiscais_config_missing");
    return json({ erro: "Serviço de notas indisponível." }, 503);
  }

  // O corpo é conferido antes de gastar o tíquete.
  let bytes = new Uint8Array();
  let tipo = "";
  if (operacao === "GRAVAR") {
    const declarado = request.headers.get("content-type")?.split(";")[0].trim().toLowerCase() ?? "";
    tipo = TIPOS[declarado] ?? "";
    if (!tipo) return json({ erro: "Use PDF ou XML." }, 415);
    if (Number(request.headers.get("content-length") ?? "0") > MAX_BYTES) return json({ erro: "Arquivo maior que 10 MB." }, 413);
    bytes = new Uint8Array(await request.arrayBuffer());
    if (bytes.length === 0 || bytes.length > MAX_BYTES) return json({ erro: "Arquivo vazio ou maior que 10 MB." }, 413);
    if (tipoPeloConteudo(bytes) !== tipo) return json({ erro: "O conteúdo não é o arquivo declarado." }, 415);
  }

  const caminhos = await usarTiquete(url, key, tiquete, operacao);
  if (caminhos === null) return json({ erro: "Serviço de notas indisponível." }, 503);
  if (operacao !== "APAGAR" && caminhos.length === 0) {
    return json({ erro: "Tíquete inválido, vencido ou já usado." }, 403);
  }

  if (operacao === "GRAVAR") {
    const caminho = caminhos[0];
    if (caminho.endsWith(".pdf") !== (tipo === "application/pdf")) return json({ erro: "Extensão diferente do conteúdo." }, 415);
    return gravar(url, key, caminho, tipo, bytes);
  }
  if (operacao === "LER") return assinar(url, key, caminhos);
  return apagar(url, key, caminhos);
});
