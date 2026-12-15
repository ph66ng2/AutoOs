// Modelo `mensagem_orcamento_v3` (UTILITY, pt_BR) do orçamento de venda. Usado pelo processador
// central (Edge Function envio-whatsapp) e pela prévia da tela de Vendas, para a pessoa ver
// exatamente o parâmetro que vai à Meta. Sem dependência de Deno nem do navegador.
//
// O corpo abaixo é o texto aprovado na Meta (id 1622793749534634); ele só serve para contar
// caracteres e montar a prévia. O que vai na chamada são os três parâmetros.

export const MODELO_ORCAMENTO_VENDA = "mensagem_orcamento_v3";
/** Limite da Cloud API para `text.body` da mensagem livre. */
export const LIMITE_MENSAGEM_LIVRE = 4096;
/** O corpo do modelo, já com os parâmetros, precisa ficar abaixo de 1024 caracteres. */
export const LIMITE_CORPO_MODELO = 1024;

const corpo = (nome: string, numero: string, texto: string) =>
  `Olá, ${nome}. A BMI TAG enviou uma mensagem sobre o seu orçamento ${numero}: ${texto} Em caso de dúvidas, fale com a nossa equipe pelo botão abaixo.`;

/**
 * Parâmetro de modelo da Meta: sem quebra de linha, tabulação nem mais de 4 espaços seguidos.
 * Cada linha vira um trecho; marcadores de item ("- ", "• ", "* ") saem; uma linha que não
 * termina em pontuação é separada da seguinte por "; " (itens de uma lista ficam legíveis).
 */
export function normalizarParametro(texto: string): string {
  const linhas = texto
    .split(/\r\n|\r|\n/u)
    .map((linha) => linha.replace(/\s+/gu, " ").trim().replace(/^[-•*·]\s+/u, "").trim())
    .filter(Boolean);
  let resultado = "";
  for (const linha of linhas) {
    if (!resultado) resultado = linha;
    else resultado += (/[.!?:;,…]$/u.test(resultado) ? " " : "; ") + linha;
  }
  return resultado.replace(/\s+/gu, " ").trim();
}

/** Corta em `limite` unidades (UTF-16, como a contagem da Meta), sem partir um caractere, com "…". */
function limitar(texto: string, limite: number): string {
  if (texto.length <= limite) return texto;
  let prefixo = "";
  for (const caractere of texto) {
    if (prefixo.length + caractere.length >= limite) break;
    prefixo += caractere;
  }
  return `${prefixo.trimEnd()}…`;
}

/** O mesmo corpo e a mesma contagem são usados na prévia e no envio. */
export function modeloOrcamentoVenda(nome: string, numero: string, mensagem: string) {
  const nomeNormalizado = limitar(normalizarParametro(nome) || "Cliente", 200);
  const numeroNormalizado = normalizarParametro(numero);
  const texto = normalizarParametro(mensagem);
  const limite = LIMITE_CORPO_MODELO - 1 - corpo(nomeNormalizado, numeroNormalizado, "").length;
  const parametro = limitar(texto, limite);
  return {
    parametros: [nomeNormalizado, numeroNormalizado, parametro],
    corpo: corpo(nomeNormalizado, numeroNormalizado, parametro),
    resumido: parametro !== texto,
  };
}
