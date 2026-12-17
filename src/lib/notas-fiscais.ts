/**
 * Regras puras das notas fiscais na tela: chave de acesso, arquivos aceitos e o que o XML
 * preenche no formulário. O backend repete as mesmas validações (`commands/notas_fiscais.rs`).
 */
import type { CampoDoXmlNota, DadosXmlNota, SensitivePermission, TipoDocumentoNota } from "@/types";
import { SENSITIVE_PERMISSIONS } from "@/types";

/** Mesmo limite do bucket `notas-fiscais` (migration 0076). */
export const MAX_BYTES_NOTA = 10 * 1024 * 1024;

export const TIPOS_DOCUMENTO: { valor: TipoDocumentoNota; rotulo: string }[] = [
  { valor: "NFE", rotulo: "NF-e" },
  { valor: "NFCE", rotulo: "NFC-e" },
  { valor: "NFSE", rotulo: "NFS-e" },
  { valor: "OUTRO", rotulo: "Outro" },
];

export function rotuloTipoDocumento(tipo: TipoDocumentoNota): string {
  return TIPOS_DOCUMENTO.find((t) => t.valor === tipo)?.rotulo ?? "Outro";
}

/** Quem vê notas: a regra de quem vê faturamento no app (Finanças). */
export function podeVerNotas(temPermissao: (p: SensitivePermission) => boolean): boolean {
  return temPermissao(SENSITIVE_PERMISSIONS.VIEW_EXPENSES);
}

/** Quem anexa, edita, troca arquivo e apaga: Consultar despesas e Ações financeiras (Financeiro e Administrador). */
export function podeGerenciarNotas(temPermissao: (p: SensitivePermission) => boolean): boolean {
  return podeVerNotas(temPermissao) && temPermissao(SENSITIVE_PERMISSIONS.FINANCIAL_ACTIONS);
}

export function soDigitos(valor: string): string {
  return valor.replace(/\D/g, "");
}

/** Letras e números, em maiúsculas: como chave e CNPJ/CPF são guardados ("12.abc.345/01de-35" → "12ABC34501DE35"). */
export function soAlfanumerico(valor: string): string {
  return valor.replace(/[^0-9a-z]/gi, "").toUpperCase();
}

/** Valor do caractere nos DVs do CNPJ alfanumérico e da chave (código ASCII − 48: "7" → 7, "A" → 17). */
function valorAscii(caractere: string): number {
  return caractere.charCodeAt(0) - 48;
}

/** DV módulo 11 com pesos 2 a 9 da direita para a esquerda (resto 0 ou 1 → 0). */
function dvModulo11(base: string): number {
  let soma = 0;
  for (let i = 0; i < base.length; i += 1) {
    soma += valorAscii(base[base.length - 1 - i]) * (2 + (i % 8));
  }
  const resto = soma % 11;
  return resto < 2 ? 0 : 11 - resto;
}

/**
 * Chave de NF-e/NFC-e: 44 posições e DV módulo 11. Com CNPJ alfanumérico (NT 2025.001) o CNPJ do
 * emitente, nas posições 7 a 18, pode ter letras; o resto é só dígitos. Mesma regra do backend.
 */
export function chaveAcessoValida(valor: string): boolean {
  if (!/^[0-9]{6}[0-9A-Z]{12}[0-9]{26}$/.test(valor)) return false;
  return dvModulo11(valor.slice(0, 43)) === Number(valor[43]);
}

/** CNPJ numérico ou alfanumérico (12 posições 0–9/A–Z e 2 DVs numéricos), DVs com ASCII − 48. */
export function cnpjValido(valor: string): boolean {
  if (!/^[0-9A-Z]{12}[0-9]{2}$/.test(valor) || /^(.)\1{13}$/.test(valor)) return false;
  return dvModulo11(valor.slice(0, 12)) === Number(valor[12]) && dvModulo11(valor.slice(0, 13)) === Number(valor[13]);
}

/** CPF: 11 dígitos e os dois DVs. */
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

/** CNPJ (com ou sem letras) ou CPF do emitente, já normalizado por `soAlfanumerico`. */
export function documentoValido(valor: string): boolean {
  return cpfValido(valor) || cnpjValido(valor);
}

/** "12ABC34501DE35" → "12.ABC.345/01DE-35"; CPF → "000.000.000-00". Outro tamanho volta como veio. */
export function formatarDocumentoNota(valor: string): string {
  const doc = soAlfanumerico(valor);
  if (doc.length === 11) return doc.replace(/^(.{3})(.{3})(.{3})(.{2})$/, "$1.$2.$3-$4");
  if (doc.length === 14) return doc.replace(/^(.{2})(.{3})(.{3})(.{4})(.{2})$/, "$1.$2.$3/$4-$5");
  return valor;
}

/**
 * Chave da NFS-e do Padrão Nacional (Salvador usa): 50 posições com letras. Mesma estrutura de
 * `chave_nfse_valida` no Rust: município (7) · ambiente (1) · tipo de inscrição (1) · CNPJ/CPF (14)
 * · número (13) · ano e mês (4) · código e DV (10).
 */
export function chaveNfseValida(valor: string): boolean {
  return /^[0-9]{9}[0-9A-Z]{14}[0-9]{17}[0-9A-Z]{10}$/.test(valor);
}

/** Chave como o backend guarda: sem espaços, letras em maiúsculas (NFS-e e CNPJ alfanumérico têm letras). */
export function normalizarChave(_tipo: TipoDocumentoNota, valor: string): string {
  return soAlfanumerico(valor);
}

/** Mensagem da chave inválida para o tipo, ou null se vale. Vazia vale (a chave é opcional). */
export function erroDaChave(tipo: TipoDocumentoNota, valor: string): string | null {
  const chave = normalizarChave(tipo, valor);
  if (!chave) return null;
  if (tipo === "NFSE") {
    return chaveNfseValida(chave) || chaveAcessoValida(chave)
      ? null
      : "Chave da NFS-e inválida: são 50 posições (Padrão Nacional), como no PDF da nota.";
  }
  if (!chaveAcessoValida(chave)) return "Chave inválida: são 44 posições e o dígito verificador não confere.";
  return conflitoTipoChave(tipo, chave);
}

/** Modelo na chave (posições 21–22): "55" NF-e, "65" NFC-e. */
export function modeloDaChave(chave: string): string | null {
  return chave.length === 44 ? chave.slice(20, 22) : null;
}

/** Mesma regra do backend: NF-e com chave de NFC-e (ou o contrário) é engano de tipo. */
export function conflitoTipoChave(tipo: TipoDocumentoNota, chave: string): string | null {
  const modelo = modeloDaChave(chave);
  if (tipo === "NFE" && modelo === "65") return "A chave é de uma NFC-e (modelo 65): troque o tipo para NFC-e.";
  if (tipo === "NFCE" && modelo === "55") return "A chave é de uma NF-e (modelo 55): troque o tipo para NF-e.";
  return null;
}

const ROTULOS_CAMPO: Record<string, string> = {
  tipo_documento: "tipo",
  numero: "número",
  serie: "série",
  chave_acesso: "chave de acesso",
  valor_total: "valor total",
  data_emissao: "emissão",
  emitente_nome: "emitente",
  emitente_documento: "CNPJ ou CPF do emitente",
};

/** ["numero", "valor_total"] → "número e valor total". */
export function listarCampos(campos: readonly (CampoDoXmlNota | string)[]): string {
  const nomes = campos.map((campo) => ROTULOS_CAMPO[campo] ?? campo);
  if (nomes.length <= 1) return nomes.join("");
  return `${nomes.slice(0, -1).join(", ")} e ${nomes[nomes.length - 1]}`;
}

/** "3524 1111 2223 …" para leitura; o valor guardado é só dígitos. */
export function formatarChave(chave: string): string {
  return chave.replace(/[^0-9a-z]/gi, "").toUpperCase().replace(/([0-9A-Z]{4})(?=[0-9A-Z])/g, "$1 ");
}

export type TipoArquivoNota = "PDF" | "XML";

export function tipoDoArquivo(nome: string): TipoArquivoNota | null {
  const extensao = nome.split(".").pop()?.toLowerCase();
  if (extensao === "pdf") return "PDF";
  if (extensao === "xml") return "XML";
  return null;
}

/** Junta arquivos novos aos já escolhidos: no máximo um PDF e um XML (o novo substitui). */
export function juntarArquivos(atuais: File[], novos: File[]): { arquivos: File[]; recusados: string[] } {
  const porTipo = new Map<TipoArquivoNota, File>();
  for (const arquivo of atuais) {
    const tipo = tipoDoArquivo(arquivo.name);
    if (tipo) porTipo.set(tipo, arquivo);
  }
  const recusados: string[] = [];
  for (const arquivo of novos) {
    const tipo = tipoDoArquivo(arquivo.name);
    if (!tipo) {
      recusados.push(`${arquivo.name}: envie um PDF ou um XML.`);
    } else if (arquivo.size === 0) {
      recusados.push(`${arquivo.name}: arquivo vazio.`);
    } else if (arquivo.size > MAX_BYTES_NOTA) {
      recusados.push(`${arquivo.name}: arquivo maior que 10 MB.`);
    } else {
      porTipo.set(tipo, arquivo);
    }
  }
  const arquivos = (["PDF", "XML"] as const).flatMap((tipo) => (porTipo.has(tipo) ? [porTipo.get(tipo)!] : []));
  return { arquivos, recusados };
}

/** Conteúdo do arquivo em base64 (sem o prefixo data:), para o comando Rust. */
export async function arquivoEmBase64(arquivo: Blob): Promise<string> {
  const bytes = new Uint8Array(await arquivo.arrayBuffer());
  let binario = "";
  const bloco = 0x8000;
  for (let i = 0; i < bytes.length; i += bloco) {
    binario += String.fromCharCode(...bytes.subarray(i, i + bloco));
  }
  return btoa(binario);
}

export function bytesDeBase64(base64: string): Uint8Array {
  const binario = atob(base64);
  const bytes = new Uint8Array(binario.length);
  for (let i = 0; i < binario.length; i += 1) bytes[i] = binario.charCodeAt(i);
  return bytes;
}

export function tamanhoLegivel(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1).replace(".", ",")} MB`;
}

export interface CamposNotaDoXml {
  tipo_documento: TipoDocumentoNota;
  numero?: string;
  serie?: string;
  chave_acesso?: string;
  valor_total?: number;
  data_emissao?: string;
  emitente_nome?: string;
  emitente_documento?: string;
}

/** Campos lidos do XML → valores do formulário (só os que vieram). */
export function camposDoXml(dados: DadosXmlNota): CamposNotaDoXml {
  const campos: CamposNotaDoXml = { tipo_documento: dados.tipo_documento };
  if (dados.numero) campos.numero = dados.numero;
  if (dados.serie) campos.serie = dados.serie;
  if (dados.chave_acesso) campos.chave_acesso = dados.chave_acesso;
  if (dados.valor_total != null && Number.isFinite(Number(dados.valor_total))) {
    campos.valor_total = Number(dados.valor_total);
  }
  if (dados.data_emissao) campos.data_emissao = dados.data_emissao;
  if (dados.emitente_nome) campos.emitente_nome = dados.emitente_nome;
  if (dados.emitente_documento) campos.emitente_documento = dados.emitente_documento;
  return campos;
}

/** Nome sugerido no "Baixar": mantém o nome original. */
export function rotuloNota(nota: { tipo_documento: TipoDocumentoNota; numero: string | null; serie: string | null }): string {
  const numero = nota.numero ? `${nota.numero}${nota.serie ? `-${nota.serie}` : ""}` : "sem número";
  return `${rotuloTipoDocumento(nota.tipo_documento)} ${numero}`;
}
