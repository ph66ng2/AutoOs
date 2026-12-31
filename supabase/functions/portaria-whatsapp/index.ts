import { consultarCnpj } from "../_shared/portaria-cnpj.ts";
import { normalizarDocumento } from "../_shared/documento.ts";
import { buildPortariaMessage } from "../_shared/portaria-textos.ts";

type Env = (name: string) => string | undefined;
type Rpc = (name: string, args: Record<string, unknown>) => Promise<{ ok: boolean; data?: any }>;
async function concluirComRetry(rpc: Rpc, args: Record<string, unknown>): Promise<boolean> {
  for (let tentativa = 0; tentativa < 3; tentativa++) {
    if ((await rpc("portaria_concluir_acao", args)).ok) return true;
    if (tentativa < 2) await new Promise((resolve) => setTimeout(resolve, 50 * (tentativa + 1)));
  }
  return false;
}
const json = (body: Record<string, unknown>, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" } });
const CNPJ_LOOKUP_DEADLINE_MS = 3_000;

function keepAlive(promise: Promise<unknown>): void {
  const runtime = (globalThis as { EdgeRuntime?: { waitUntil?: (promise: Promise<unknown>) => void } }).EdgeRuntime;
  try { runtime?.waitUntil?.(promise); } catch { /* O resultado tardio é apenas uma otimização de cache. */ }
}

async function equalSecret(a: string | null, b: string): Promise<boolean> {
  if (a === null) return false;
  const enc = new TextEncoder();
  const [x, y] = await Promise.all([crypto.subtle.digest("SHA-256", enc.encode(a)), crypto.subtle.digest("SHA-256", enc.encode(b))]);
  const aa = new Uint8Array(x), bb = new Uint8Array(y); let diff = 0;
  for (let i = 0; i < aa.length; i++) diff |= aa[i] ^ bb[i];
  return diff === 0;
}
function headers(key: string) { const h = new Headers({ apikey: key, "content-type": "application/json" }); if (key.startsWith("eyJ")) h.set("authorization", `Bearer ${key}`); return h; }
function idFrom(data: any): string | null { const id = data?.messages?.[0]?.id; return typeof id === "string" ? id.slice(0, 200) : null; }

// Mesmo formato do envio-whatsapp: WHATSAPP_TOKENS é um JSON { "<empresa_id>": "<token>" }.
function loadProviderTokens(env: Env): Record<string, string> {
  try {
    const parsed = JSON.parse(env("WHATSAPP_TOKENS") ?? "{}") as unknown;
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    return Object.fromEntries(Object.entries(parsed as Record<string, unknown>).filter((e): e is [string, string] => typeof e[1] === "string" && e[1].length > 0));
  } catch { return {}; }
}

export async function handlePortariaRequest(req: Request, env: Env = (n) => Deno.env.get(n), fetcher: typeof fetch = fetch): Promise<Response> {
  const secret = env("PORTARIA_CRON_SECRET"), service = env("SUPABASE_SERVICE_ROLE_KEY");
  // Reaproveita o segredo do processador central (mesmo padrão do job pg_cron envio-whatsapp), só se tiver 32+ caracteres.
  const processorEnv = env("ENVIO_WHATSAPP_PROCESSOR_SECRET");
  const processor = processorEnv && processorEnv.length >= 32 ? processorEnv : undefined;
  if (!secret && !service && !processor) return json({ error: "autenticacao_indisponivel" }, 503);
  const token = req.headers.get("authorization")?.replace(/^Bearer\s+/i, "") ?? null;
  let authorized = false;
  for (const candidate of [secret, service].filter((x): x is string => !!x)) authorized = (await equalSecret(token, candidate)) || authorized;
  if (processor) authorized = (await equalSecret(req.headers.get("x-processador-secret"), processor)) || authorized;
  if (!authorized) return json({ error: "nao_autorizado" }, 401);
  if (req.method !== "POST") return json({ error: "metodo_nao_permitido" }, 405);
  const url = env("SUPABASE_URL"), key = service;
  if (!url || !key) return json({ error: "configuracao_indisponivel" }, 503);
  const rpc: Rpc = async (name, args) => {
    try { const res = await fetcher(`${url}/rest/v1/rpc/${name}`, { method: "POST", headers: headers(key), body: JSON.stringify(args), signal: AbortSignal.timeout(10_000) }); return { ok: res.ok, data: res.ok ? await res.json().catch(() => null) : null }; }
    catch { return { ok: false }; }
  };
  let body: any = {};
  try { body = await req.json(); } catch { return json({ error: "json_invalido" }, 400); }
  const limit = Math.max(1, Math.min(50, Number.isInteger(body.limite) ? body.limite : 10));
  const expired = await rpc("portaria_expirar_sessoes", {});
  if (!expired.ok) return json({ error: "manutencao_indisponivel" }, 503);
  const problemTimeout = await rpc("portaria_encaminhar_problemas_expirados", {});
  if (!problemTimeout.ok) return json({ error: "manutencao_indisponivel" }, 503);
  let retention: any = null;
  if (body.limpar_retencao === true) { const r = await rpc("portaria_limpar_retencao", {}); if (!r.ok) return json({ error: "retencao_indisponivel" }, 503); retention = r.data; }
  const result = { expiradas: Number(expired.data?.[0]?.expiradas ?? 0), abandonos: Number(expired.data?.[0]?.abandonos ?? 0), processadas: 0, enviadas: 0, falhas: 0, incertas: 0, ...(retention ? { retencao: retention } : {}) };
  // Token dedicado tem prioridade; sem ele, usa o token do BMIBOT já salvo em WHATSAPP_TOKENS (por empresa).
  const dedicatedAccess = env("WHATSAPP_PORTARIA_ACCESS_TOKEN") || env("WHATSAPP_ACCESS_TOKEN");
  const providerTokens = dedicatedAccess ? {} : loadProviderTokens(env);
  const accessFor = (a: any): string | undefined => dedicatedAccess || (a?.empresa_id === null || a?.empresa_id === undefined ? undefined : providerTokens[String(a.empresa_id)]);
  // Uma reserva por ação, logo antes de processá-la: as checagens de silêncio do SQL rodam a cada envio
  // e nenhuma reserva fica parada esperando as anteriores do lote.
  for (let i = 0; i < limit; i++) {
    const reserved = await rpc("portaria_reservar_acoes", { p_limite: 1 });
    if (!reserved.ok) { if (i === 0) return json({ error: "fila_indisponivel" }, 503); break; }
    const action = Array.isArray(reserved.data) ? reserved.data[0] : null;
    if (!action) break;
    result.processadas++;
    if (action.tipo === "CONSULTAR_CNPJ") {
      const cnpj = normalizarDocumento(action.payload?.cnpj);
      const cached = await rpc("portaria_cnpj_cache_obter", { p_cnpj: cnpj });
      const cachedRow = Array.isArray(cached.data) && cached.data.length ? cached.data[0] : null;
      const fromCache = Boolean(cachedRow);
      let lookup: any;
      if (cachedRow) {
        lookup = { resultado: "ENCONTRADO", ...cachedRow };
      } else {
        const consulta = consultarCnpj(cnpj, fetcher).catch(() => ({ resultado: "INDISPONIVEL" as const }));
        let timer: ReturnType<typeof setTimeout> | undefined;
        const terminou = Symbol("consulta-cnpj-pendente");
        const resultado = await Promise.race([
          consulta,
          new Promise<typeof terminou>((resolve) => { timer = setTimeout(() => resolve(terminou), CNPJ_LOOKUP_DEADLINE_MS); }),
        ]);
        if (timer !== undefined) clearTimeout(timer);
        if (resultado === terminou) {
          lookup = { resultado: "INDISPONIVEL" };
          // Nunca aplicar esse resultado à sessão: portaria_aplicar_consulta pode enfileirar
          // outra confirmação. O cache é a única gravação segura após a resposta imediata.
          keepAlive(consulta.then(async (tardio) => {
            if (tardio.resultado === "ENCONTRADO" && tardio.fonte) {
              await rpc("portaria_cnpj_cache_gravar", { p_cnpj: cnpj, p_razao_social: tardio.razao_social, p_nome_fantasia: tardio.nome_fantasia, p_situacao: tardio.situacao, p_municipio: tardio.municipio, p_uf: tardio.uf, p_fonte: tardio.fonte });
            }
          }).catch(() => undefined));
        } else {
          lookup = resultado;
        }
      }
      if (!fromCache && lookup.resultado === "ENCONTRADO" && lookup.fonte) {
        await rpc("portaria_cnpj_cache_gravar", { p_cnpj: cnpj, p_razao_social: lookup.razao_social, p_nome_fantasia: lookup.nome_fantasia, p_situacao: lookup.situacao, p_municipio: lookup.municipio, p_uf: lookup.uf, p_fonte: lookup.fonte });
      }
      const registered = await rpc("portaria_registrar_consulta_cnpj", {
        p_sessao: action.sessao_id, p_cnpj_consultado: cnpj, p_resultado: lookup.resultado,
        p_razao_social: lookup.razao_social ?? null, p_nome_fantasia: lookup.nome_fantasia ?? null,
        p_situacao: lookup.situacao ?? null, p_municipio: lookup.municipio ?? null, p_uf: lookup.uf ?? null,
        p_fonte: fromCache ? null : (lookup.fonte ?? null),
      });
      if (!registered.ok) { await rpc("portaria_concluir_acao", { p_acao: action.acao_id, p_estado: "FALHOU", p_wamid: null, p_erro: "O resultado da consulta de CNPJ não foi gravado." }); result.falhas++; continue; }
      await rpc("portaria_concluir_acao", { p_acao: action.acao_id, p_estado: "ENVIADA", p_wamid: null, p_erro: null }); result.enviadas++; continue;
    }
    // Cartão de contato enfileirado pelo banco ao concluir a PASSAGEM: não é mais enviado;
    // o encaminhamento fica só com a mensagem de protocolo e link wa.me. A ação é encerrada
    // sem chamar o provedor. Como ENVIADA exige wamid, ela fica FALHOU com motivo próprio,
    // sem contar como falha do motor.
    if (action.tipo === "CARTAO_CONTATO") {
      const ok = await concluirComRetry(rpc, { p_acao: action.acao_id, p_estado: "FALHOU", p_wamid: null, p_erro: "Cartão de contato desativado: o encaminhamento usa apenas o link wa.me." });
      if (!ok) result.falhas++;
      continue;
    }
    if (!accessFor(action) || !(action.destino || action.wa_user_id) || !action.phone_number_id) { await rpc("portaria_concluir_acao", { p_acao: action.acao_id, p_estado: "FALHOU", p_wamid: null, p_erro: "Configuração de envio indisponível." }); result.falhas++; continue; }
    const request = buildPortariaMessage(action);
    const version = env("WHATSAPP_GRAPH_VERSION") || "v21.0";
    try {
      const response = await fetcher(`https://graph.facebook.com/${version}/${action.phone_number_id}/messages`, { method: "POST", headers: { authorization: `Bearer ${accessFor(action)}`, "content-type": "application/json" }, body: JSON.stringify(request), signal: AbortSignal.timeout(15_000) });
      const data = await response.json().catch(() => null); const wamid = response.ok ? idFrom(data) : null;
      const state = response.ok && wamid ? "ENVIADA" : response.ok ? "INCERTA" : "FALHOU";
      const concluirArgs: Record<string, unknown> = {
        p_acao: action.acao_id,
        p_estado: state,
        p_wamid: wamid,
        p_erro: state === "ENVIADA" ? null : `Falha no provedor de WhatsApp (HTTP ${response.status}).`,
      };
      const persisted = await concluirComRetry(rpc, concluirArgs);
      if (!persisted) result.falhas++;
      else result[state === "ENVIADA" ? "enviadas" : state === "FALHOU" ? "falhas" : "incertas"]++;
    } catch {
      await rpc("portaria_concluir_acao", { p_acao: action.acao_id, p_estado: "INCERTA", p_wamid: null, p_erro: "O provedor não confirmou o envio; a mensagem pode ter sido enviada." }); result.incertas++;
    }
  }
  return json(result);
}

if (typeof Deno !== "undefined") Deno.serve((req) => handlePortariaRequest(req));
