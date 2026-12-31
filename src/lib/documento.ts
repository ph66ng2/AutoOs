/**
 * CPF e CNPJ: normalização, dígitos verificadores e máscara, num lugar só. Sem dependências,
 * porque o Portal do Cliente (`src/public-status`) também usa.
 *
 * CNPJ alfanumérico (IN RFB 2.229/2024): 14 posições, as 12 primeiras (raiz e filial) com 0-9 ou
 * A-Z e os 2 dígitos verificadores sempre numéricos. O CNPJ só de números é o caso particular de
 * sempre. CPF continua com 11 dígitos.
 *
 * Mesma regra em `src-tauri/src/commands/documento.rs`, em `supabase/functions/_shared/documento.ts`
 * e na função SQL `autoos_documento_normalizado` (0082).
 */

/** Rótulo colado junto com o número ("CNPJ: 00.000.000/E08G-12"). */
const ROTULO = /^\s*(?:cpf|cnpj)(?![0-9a-z])/i;

/** Letras e números, em maiúsculas ("12.abc.345/01de-35" → "12ABC34501DE35"). */
export function soAlfanumerico(valor: string): string {
  return valor.replace(/[^0-9a-z]/gi, "").toUpperCase();
}

/** CPF ou CNPJ como é guardado: sem máscara, sem rótulo e com as letras em maiúsculas. */
export function normalizarDocumento(valor: string | null | undefined): string {
  return soAlfanumerico((valor ?? "").replace(ROTULO, ""));
}

/** Tipo pelo formato (sem conferir os DVs): 11 dígitos é CPF, 12 posições + 2 dígitos é CNPJ. */
export function tipoDocumento(valor: string | null | undefined): "CPF" | "CNPJ" | null {
  const doc = normalizarDocumento(valor);
  if (/^[0-9]{11}$/.test(doc)) return "CPF";
  if (/^[0-9A-Z]{12}[0-9]{2}$/.test(doc)) return "CNPJ";
  return null;
}

/** Valor do caractere nos DVs do CNPJ e da chave de acesso (código ASCII − 48: "7" → 7, "A" → 17). */
function valorAscii(caractere: string): number {
  return caractere.charCodeAt(0) - 48;
}

/** DV módulo 11 com pesos 2 a 9 da direita para a esquerda (resto 0 ou 1 → 0). */
export function dvModulo11(base: string): number {
  let soma = 0;
  for (let i = 0; i < base.length; i += 1) {
    soma += valorAscii(base[base.length - 1 - i]) * (2 + (i % 8));
  }
  const resto = soma % 11;
  return resto < 2 ? 0 : 11 - resto;
}

/** CNPJ já normalizado, numérico ou alfanumérico, com os dois DVs conferidos. */
export function cnpjValido(valor: string): boolean {
  if (!/^[0-9A-Z]{12}[0-9]{2}$/.test(valor) || /^(.)\1{13}$/.test(valor)) return false;
  return dvModulo11(valor.slice(0, 12)) === Number(valor[12]) && dvModulo11(valor.slice(0, 13)) === Number(valor[13]);
}

/** CPF já normalizado: 11 dígitos e os dois DVs. */
export function cpfValido(valor: string): boolean {
  if (!/^\d{11}$/.test(valor) || /^(\d)\1{10}$/.test(valor)) return false;
  const dv = (n: number) => {
    let soma = 0;
    for (let i = 0; i < n; i += 1) soma += Number(valor[i]) * (n + 1 - i);
    const resto = soma % 11;
    return resto < 2 ? 0 : 11 - resto;
  };
  return dv(9) === Number(valor[9]) && dv(10) === Number(valor[10]);
}

/** CPF ou CNPJ (com ou sem letras), já normalizado. */
export function documentoValido(valor: string): boolean {
  return cpfValido(valor) || cnpjValido(valor);
}

/** CPF ou CNPJ completo com máscara; null quando não é um dos dois. */
export function formatarDocumentoCompleto(valor: string | null | undefined): string | null {
  const doc = normalizarDocumento(valor);
  const tipo = tipoDocumento(doc);
  if (tipo === "CPF") return doc.replace(/^(.{3})(.{3})(.{3})(.{2})$/, "$1.$2.$3-$4");
  if (tipo === "CNPJ") return doc.replace(/^(.{2})(.{3})(.{3})(.{4})(.{2})$/, "$1.$2.$3/$4-$5");
  return null;
}

/** Máscara de CNPJ, completo ou pela metade, de um documento já normalizado. */
function aplicarMascaraCnpj(doc: string): string {
  const base = doc.slice(0, 12);
  const dv = doc.slice(12).replace(/[^0-9]/g, "").slice(0, 2);
  let saida = base.slice(0, 2);
  if (base.length > 2) saida += `.${base.slice(2, 5)}`;
  if (base.length > 5) saida += `.${base.slice(5, 8)}`;
  if (base.length > 8) saida += `/${base.slice(8)}`;
  return dv ? `${saida}-${dv}` : saida;
}

/**
 * Máscara do campo só de CNPJ enquanto a pessoa digita, com as letras em maiúsculas. Letra na
 * posição dos dígitos verificadores é descartada.
 */
export function mascararCnpj(valor: string): string {
  return aplicarMascaraCnpj(normalizarDocumento(valor));
}

/**
 * Máscara do campo "CPF ou CNPJ" enquanto a pessoa digita. Até a 11ª posição é CPF, e a partir da
 * 12ª é CNPJ. Letra nas 9 primeiras já é CNPJ; nas duas últimas do CPF ela fica à mostra
 * ("529.982.247-2A"), porque ainda pode ser erro de digitação.
 */
export function mascararDocumento(valor: string): string {
  const doc = normalizarDocumento(valor);
  if (!/^(?:[0-9]{0,9}|[0-9]{9}[0-9A-Z]{1,2})$/.test(doc)) return aplicarMascaraCnpj(doc);
  return doc
    .replace(/^(\d{3})(\d)/, "$1.$2")
    .replace(/^(\d{3}\.\d{3})(\d)/, "$1.$2")
    .replace(/^(\d{3}\.\d{3}\.\d{3})(.)/, "$1-$2");
}
