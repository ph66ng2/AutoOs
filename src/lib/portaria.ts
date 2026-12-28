/**
 * Regras de tela da Portaria Digital (docs/PORTARIA_DIGITAL.md): rótulos de estados e marcações,
 * limites dos assuntos (lista interativa da Meta) e conversão do horário comercial.
 * Funções puras: a tela e os testes usam as mesmas.
 */
import { parseTimestampPostgres } from "@/lib/date-utils";

export type EstadoSessaoPortaria =
  | "NOVA"
  | "AGUARDANDO_FORMULARIO"
  | "AGUARDANDO_CONFIRMACAO"
  | "AGUARDANDO_ASSUNTO"
  | "AGUARDANDO_PROBLEMA"
  | "ENCAMINHADA"
  | "EM_ATENDIMENTO_HUMANO"
  | "ENCERRADA"
  | "EXPIRADA";

export const ROTULO_ESTADO: Record<EstadoSessaoPortaria, string> = {
  NOVA: "Aberta",
  AGUARDANDO_FORMULARIO: "Aguardando formulário",
  AGUARDANDO_CONFIRMACAO: "Aguardando confirmação",
  AGUARDANDO_ASSUNTO: "Aguardando assunto",
  AGUARDANDO_PROBLEMA: "Aguardando descrição do problema",
  ENCAMINHADA: "Encaminhada",
  EM_ATENDIMENTO_HUMANO: "Atendimento humano",
  ENCERRADA: "Encerrada",
  EXPIRADA: "Expirada",
};

/** Filtro da lista: `null` = todos. "Abertas" é o estado NOVA (registrada, o bot ainda não falou). */
export const FILTROS_ESTADO: { valor: EstadoSessaoPortaria | null; rotulo: string }[] = [
  { valor: null, rotulo: "Todos" },
  { valor: "NOVA", rotulo: "Abertas" },
  { valor: "AGUARDANDO_FORMULARIO", rotulo: ROTULO_ESTADO.AGUARDANDO_FORMULARIO },
  { valor: "AGUARDANDO_CONFIRMACAO", rotulo: ROTULO_ESTADO.AGUARDANDO_CONFIRMACAO },
  { valor: "AGUARDANDO_ASSUNTO", rotulo: ROTULO_ESTADO.AGUARDANDO_ASSUNTO },
  { valor: "AGUARDANDO_PROBLEMA", rotulo: ROTULO_ESTADO.AGUARDANDO_PROBLEMA },
  { valor: "ENCAMINHADA", rotulo: ROTULO_ESTADO.ENCAMINHADA },
  { valor: "EM_ATENDIMENTO_HUMANO", rotulo: ROTULO_ESTADO.EM_ATENDIMENTO_HUMANO },
  { valor: "ENCERRADA", rotulo: ROTULO_ESTADO.ENCERRADA },
  { valor: "EXPIRADA", rotulo: ROTULO_ESTADO.EXPIRADA },
];

/** Cor do estado: tokens de status do design system. */
export function classeEstado(estado: string): string {
  switch (estado) {
    case "ENCAMINHADA":
      return "bg-status-ok-bg text-status-ok";
    case "EM_ATENDIMENTO_HUMANO":
      return "bg-acc-soft text-acc-soft-foreground";
    case "ENCERRADA":
    case "EXPIRADA":
      return "bg-status-neutral-bg text-status-neutral";
    case "NOVA":
      return "bg-status-work-bg text-status-work";
    default:
      return "bg-status-wait-bg text-status-wait";
  }
}

export function rotuloEstado(estado: string): string {
  return ROTULO_ESTADO[estado as EstadoSessaoPortaria] ?? estado;
}

export function sessaoAberta(estado: string): boolean {
  return estado !== "ENCERRADA" && estado !== "EXPIRADA";
}

export const ROTULO_MARCACAO: Record<string, string> = {
  CNPJ_INVALIDO: "CNPJ inválido",
  CPF_INVALIDO: "CPF inválido",
  CNPJ_NAO_ENCONTRADO: "CNPJ não encontrado",
  CNPJ_INATIVO: "CNPJ inativo",
  CONCORRENTE: "Concorrente",
  SEM_CNPJ: "Sem CNPJ",
  CNPJ_NAO_INFORMADO: "CNPJ não informado",
  CONSULTA_INDISPONIVEL: "Consulta indisponível",
  NUMERO_DIFERENTE_DO_CADASTRO: "Número diferente do cadastro",
  FORMULARIO_ABANDONADO: "Formulário abandonado",
  CONFERIR_CADASTRO: "Conferir cadastro",
  ASSUNTO_NAO_ESCOLHIDO: "Assunto não escolhido",
  LIMITE_DE_CORRECOES: "Limite de correções",
  PROBLEMA_NAO_DESCRITO: "Problema não descrito",
};

export function rotuloMarcacao(marcacao: string): string {
  return ROTULO_MARCACAO[marcacao] ?? marcacao.replace(/_/g, " ").toLowerCase();
}

/** Concorrente pede atenção (vermelho); problemas de CNPJ e cadastro, âmbar; o resto, neutro. */
export function classeMarcacao(marcacao: string): string {
  if (marcacao === "CONCORRENTE") return "bg-status-bad-bg text-status-bad";
  if (marcacao.startsWith("CNPJ_") || marcacao === "CPF_INVALIDO" || marcacao === "CONFERIR_CADASTRO" || marcacao === "NUMERO_DIFERENTE_DO_CADASTRO") {
    return "bg-status-wait-bg text-status-wait";
  }
  return "bg-status-neutral-bg text-status-neutral";
}

/** Concorrente vem primeiro: é a marcação que a equipe não pode deixar passar. */
export function ordenarMarcacoes(marcacoes: string[]): string[] {
  return [...marcacoes].sort((a, b) => Number(b === "CONCORRENTE") - Number(a === "CONCORRENTE"));
}

export const LIMITE_ROTULO_ASSUNTO = 24;
export const LIMITE_DESCRICAO_ASSUNTO = 72;

export function formatarCnpj(valor?: string | null): string {
  const d = (valor ?? "").replace(/\D/g, "");
  if (d.length === 11) return `${d.slice(0, 3)}.${d.slice(3, 6)}.${d.slice(6, 9)}-${d.slice(9)}`;
  if (d.length !== 14) return valor ?? "";
  return `${d.slice(0, 2)}.${d.slice(2, 5)}.${d.slice(5, 8)}/${d.slice(8, 12)}-${d.slice(12)}`;
}

/** Telefone do WhatsApp (só dígitos, com DDI) com os 4 últimos visíveis na lista. */
export function formatarTelefoneWa(valor?: string | null): string {
  const d = (valor ?? "").replace(/\D/g, "");
  if (d.length < 10) return valor ?? "";
  const local = d.startsWith("55") ? d.slice(2) : d;
  const ddd = local.slice(0, 2);
  const numero = local.slice(2);
  return `(${ddd}) ${numero.slice(0, numero.length - 4)}-${numero.slice(-4)}`;
}

export function formatarMomento(valor?: string | null): string {
  if (!valor) return "—";
  const data = parseTimestampPostgres(valor);
  if (Number.isNaN(data.getTime())) return "—";
  return data.toLocaleString("pt-BR", { timeZone: "America/Bahia", dateStyle: "short", timeStyle: "short" });
}

/** Responsáveis digitados separados por vírgula → lista limpa, sem repetidos. */
export function lerResponsaveis(texto: string): string[] {
  const vistos = new Set<string>();
  return texto
    .split(",")
    .map((nome) => nome.trim())
    .filter((nome) => {
      const chave = nome.toLocaleLowerCase("pt-BR");
      if (!nome || vistos.has(chave)) return false;
      vistos.add(chave);
      return true;
    });
}

// ─── Horário comercial ──────────────────────────────────────────────────────

export const DIAS_SEMANA = ["seg", "ter", "qua", "qui", "sex", "sab", "dom"] as const;
export type DiaSemana = (typeof DIAS_SEMANA)[number];
export const ROTULO_DIA: Record<DiaSemana, string> = {
  seg: "Segunda", ter: "Terça", qua: "Quarta", qui: "Quinta", sex: "Sexta", sab: "Sábado", dom: "Domingo",
};
export type Faixa = [string, string];
export type HorarioPorDia = Record<DiaSemana, Faixa[]>;
const UTEIS: DiaSemana[] = ["seg", "ter", "qua", "qui", "sex"];
export const MAX_FAIXAS_POR_DIA = 6;

function faixasValidasDoJson(valor: unknown): Faixa[] | null {
  if (!Array.isArray(valor)) return null;
  return valor
    .filter((f): f is [unknown, unknown] => Array.isArray(f) && f.length === 2)
    .map(([a, b]) => [String(a), String(b)] as Faixa);
}

/**
 * JSON do banco → um dia por linha. Chave do dia tem prioridade sobre `seg_sex`, igual a
 * `portaria_situacao_horario`; sábado e domingo sem chave ficam fechados.
 */
export function horarioParaDias(horario: unknown): HorarioPorDia {
  const obj = horario && typeof horario === "object" && !Array.isArray(horario) ? (horario as Record<string, unknown>) : {};
  const segSex = faixasValidasDoJson(obj.seg_sex) ?? [];
  const dias = {} as HorarioPorDia;
  for (const dia of DIAS_SEMANA) {
    const proprio = faixasValidasDoJson(obj[dia]);
    dias[dia] = proprio ?? (UTEIS.includes(dia) ? segSex.map((f) => [...f] as Faixa) : []);
  }
  return dias;
}

const mesmaLista = (a: Faixa[], b: Faixa[]) => JSON.stringify(a) === JSON.stringify(b);

/**
 * Um dia por linha → JSON do banco. Dias úteis iguais viram `seg_sex`; senão cada dia útil
 * vai com a sua chave (lista vazia = fechado, porque a chave do dia tem prioridade).
 */
export function diasParaHorario(dias: HorarioPorDia): Record<string, Faixa[]> {
  const saida: Record<string, Faixa[]> = {};
  const primeiro = dias.seg;
  if (primeiro.length > 0 && UTEIS.every((dia) => mesmaLista(dias[dia], primeiro))) {
    saida.seg_sex = primeiro;
  } else {
    for (const dia of UTEIS) saida[dia] = dias[dia];
  }
  if (dias.sab.length > 0) saida.sab = dias.sab;
  if (dias.dom.length > 0) saida.dom = dias.dom;
  return saida;
}

const HORA = /^([01]\d|2[0-3]):[0-5]\d$/;
const HORA_FIM = /^(([01]\d|2[0-3]):[0-5]\d|24:00)$/;

/** Mesma regra do gatilho `portaria_validar_config`; devolve a primeira mensagem de erro. */
export function validarHorario(dias: HorarioPorDia): string | null {
  for (const dia of DIAS_SEMANA) {
    const faixas = dias[dia];
    if (faixas.length > MAX_FAIXAS_POR_DIA) return `${ROTULO_DIA[dia]}: no máximo ${MAX_FAIXAS_POR_DIA} faixas.`;
    for (const [inicio, fim] of faixas) {
      if (!HORA.test(inicio) || !HORA_FIM.test(fim)) return `${ROTULO_DIA[dia]}: use horas no formato HH:MM.`;
      if (inicio >= fim) return `${ROTULO_DIA[dia]}: o início (${inicio}) precisa ser antes do fim (${fim}).`;
    }
  }
  return null;
}

export const DATA_ISO = /^\d{4}-\d{2}-\d{2}$/;

export const LIMITE_NOME_WHATSAPP_ENCAMINHAMENTO = 80;

/** Normaliza o WhatsApp de encaminhamento: aceita vazio (opcional), completa DDI 55 em números BR (10–11 dígitos) e valida 10–15 dígitos. */
export function normalizarTelefoneWhatsappEncaminhamento(valor: string): { valor: string | null; erro: string | null } {
  const digits = valor.replace(/\D/g, "");
  if (!digits) return { valor: null, erro: null };
  const comDdi = digits.length === 10 || digits.length === 11 ? `55${digits}` : digits;
  if (comDdi.length < 10 || comDdi.length > 15) {
    return { valor: null, erro: "Informe o WhatsApp com DDD (ou DDI 55), entre 10 e 15 dígitos." };
  }
  return { valor: comDdi, erro: null };
}

/** Formata número WhatsApp (ex.: 5571984214556 -> +55 71 98421-4556) para exibição na tabela. */
export function formatarTelefoneWhatsapp(telefone: string | null | undefined): string {
  if (!telefone) return "";
  const d = telefone.replace(/\D/g, "");
  if (d.length === 13 && d.startsWith("55")) {
    return `+55 ${d.slice(2, 4)} ${d.slice(4, 9)}-${d.slice(9)}`;
  }
  if (d.length === 12 && d.startsWith("55")) {
    return `+55 ${d.slice(2, 4)} ${d.slice(4, 8)}-${d.slice(8)}`;
  }
  return `+${d}`;
}
