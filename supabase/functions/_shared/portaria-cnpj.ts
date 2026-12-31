export type CnpjResult = { resultado: "ENCONTRADO" | "NAO_ENCONTRADO" | "INDISPONIVEL"; razao_social?: string | null; nome_fantasia?: string | null; situacao?: string | null; municipio?: string | null; uf?: string | null; fonte?: string | null };

function normalize(value: unknown, source: "BRASILAPI" | "RECEITAWS"): Omit<CnpjResult, "resultado"> | null {
  if (!value || typeof value !== "object") return null;
  const x = value as Record<string, unknown>;
  const razao = source === "BRASILAPI" ? x.razao_social : x.nome;
  const situacao = source === "BRASILAPI" ? x.descricao_situacao_cadastral ?? x.situacao_cadastral : x.situacao;
  if (typeof razao !== "string" || !razao.trim() || typeof situacao !== "string") return null;
  return { razao_social: razao.slice(0, 200), nome_fantasia: String(source === "BRASILAPI" ? x.nome_fantasia ?? "" : x.fantasia ?? "").slice(0, 200) || null, situacao: String(situacao).slice(0, 60), municipio: String(source === "BRASILAPI" ? x.municipio ?? "" : x.municipio ?? "").slice(0, 100) || null, uf: String(source === "BRASILAPI" ? x.uf ?? "" : x.uf ?? "").slice(0, 2) || null, fonte: source };
}

export async function consultarCnpj(cnpj: string, fetcher: typeof fetch = fetch): Promise<CnpjResult> {
  for (const [source, url] of [["BRASILAPI", `https://brasilapi.com.br/api/cnpj/v1/${cnpj}`], ["RECEITAWS", `https://receitaws.com.br/v1/cnpj/${cnpj}`]] as const) {
    try {
      const response = await fetcher(url, { signal: AbortSignal.timeout(8_000) });
      // Fonte que ainda não conhece CNPJ com letras responde 404: isso não prova que ele não existe.
      if (response.status === 404 && !/[A-Z]/.test(cnpj)) return { resultado: "NAO_ENCONTRADO" };
      if (!response.ok) continue;
      const data = normalize(await response.json(), source);
      if (data) return { resultado: "ENCONTRADO", ...data };
    } catch { /* tenta a fonte seguinte */ }
  }
  return { resultado: "INDISPONIVEL" };
}
