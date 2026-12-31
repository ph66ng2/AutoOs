// CPF/CNPJ nas Edge Functions. Mesma regra de `src/lib/documento.ts` (o deploy não alcança `src/`);
// `src/lib/documento.test.ts` confere que as duas cópias concordam.

/** Sem máscara nem rótulo, letras em maiúsculas: "00.000.000/e08g-12" → "00000000E08G12". */
export function normalizarDocumento(valor: unknown): string {
  if (typeof valor !== "string") return "";
  return valor.replace(/^\s*(?:cpf|cnpj)(?![0-9a-z])/i, "").replace(/[^0-9a-z]/gi, "").toUpperCase();
}

/** Tipo pelo formato: 11 dígitos é CPF; 12 posições (0-9, A-Z) e 2 dígitos é CNPJ (IN RFB 2.229/2024). */
export function tipoDocumento(valor: unknown): "CPF" | "CNPJ" | null {
  const doc = normalizarDocumento(valor);
  if (/^[0-9]{11}$/.test(doc)) return "CPF";
  if (/^[0-9A-Z]{12}[0-9]{2}$/.test(doc)) return "CNPJ";
  return null;
}
