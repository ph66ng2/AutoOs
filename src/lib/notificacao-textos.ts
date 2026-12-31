/** Traduz códigos legados que podem vir no título ou no texto do aviso. */
export function mensagemDoSino(texto: string): string {
  const semCodigo = texto.replace(/^\[?AUTH_005\]?(?=$|[\s:–—-])[\s:–—-]*/, "");
  if (semCodigo !== texto && !semCodigo.trim()) return "Não foi possível autorizar o acesso.";
  if (semCodigo === "RETIRADA") return "Retirada de equipamento";
  return semCodigo.replace(/\bRETIRADA\b/g, "retirada");
}
