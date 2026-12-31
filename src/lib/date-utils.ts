/** Utilitários para datas sem horário armazenadas como YYYY-MM-DD. */
export function todayLocalIsoDate(date = new Date()): string {
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

/** Formata uma data sem deixá-la passar pelo fuso horário UTC. */
export function formatDatePtBr(value?: string | null, fallback = "—"): string {
  if (!value) return fallback;
  const dateOnly = value.match(/^(\d{4})-(\d{2})-(\d{2})$/);
  if (dateOnly) return `${dateOnly[3]}/${dateOnly[2]}/${dateOnly[1]}`;
  if (/^\d{1,2}\/\d{1,2}\/\d{4}$/.test(value)) {
    return isoDateToBr(parseDateBrToIso(value) ?? "") || fallback;
  }
  const parsed = parseDbTimestampUtc(value);
  return parsed?.toLocaleDateString("pt-BR", { timeZone: "America/Bahia" }) ?? fallback;
}

/**
 * Formata um instante para o fuso operacional da AutoOS (Salvador, Bahia).
 * O fuso explícito evita que histórico e documentos mudem de horário conforme
 * a configuração regional do computador que abriu o sistema.
 */
export function formatDateTimeSalvador(value?: string | Date | null, fallback = "—"): string {
  if (!value) return fallback;
  const parsed = value instanceof Date ? value : new Date(value);
  if (Number.isNaN(parsed.getTime())) return fallback;

  return parsed.toLocaleString("pt-BR", {
    timeZone: "America/Bahia",
  });
}

/**
 * Colunas `TIMESTAMP` (sem fuso) do PostgreSQL chegam como texto "2026-10-18 21:35:12.345678" e o
 * banco as grava em UTC. `new Date()` lê esse texto como horário do computador, o que desloca
 * o instante em algumas horas; aqui ele é lido como UTC. Textos que já trazem fuso ficam como são.
 * Para `TIMESTAMPTZ` (com deslocamento, ex.: "+00"), use `parseTimestampPostgres`.
 */
export function parseDbTimestampUtc(value?: string | null): Date | null {
  if (!value) return null;
  // PostgreSQL grava NOW() em coluna TEXT como "2026-11-22 11:36:00.123456+00": o deslocamento
  // só com horas ("+00", "-03") não é ISO e vira data inválida; completa com ":00".
  const iso = value
    .trim()
    .replace(" ", "T")
    .replace(/(\.\d{3})\d+/, "$1")
    .replace(/(T[\d:.]+[+-]\d{2})$/, "$1:00");
  const hasZone = /T.*(Z|[+-]\d{2}(:?\d{2})?)$/.test(iso);
  const parsed = new Date(hasZone ? iso : `${iso}Z`);
  return Number.isNaN(parsed.getTime()) ? null : parsed;
}

/**
 * Lê o instante que o PostgreSQL devolve como texto ("2026-10-20 14:03:05.123456+00").
 * Normaliza para ISO 8601 antes de criar a data, porque nem todo WebView aceita o espaço
 * no lugar do "T" nem o deslocamento "+00" sem minutos.
 */
export function parseTimestampPostgres(value: string): Date {
  const iso = value
    .trim()
    .replace(" ", "T")
    .replace(/(\.\d{3})\d+/, "$1")
    .replace(/([+-]\d{2})$/, "$1:00");
  return new Date(iso);
}

/** Converte uma data sem horário para meio-dia local, seguro para ordenação. */
export function dateOnlyToLocalDate(value: string): Date {
  return /^\d{4}-\d{2}-\d{2}$/.test(value) ? new Date(`${value}T12:00:00`) : new Date(value);
}

export function isoDateToBr(value: string): string {
  const match = value.trim().match(/^(\d{4})-(\d{2})-(\d{2})/);
  return match ? `${match[3]}/${match[2]}/${match[1]}` : "";
}

export function maskDateBr(value: string): string {
  const digits = value.replace(/\D/g, "").slice(0, 8);
  if (digits.length <= 2) return digits;
  if (digits.length <= 4) return `${digits.slice(0, 2)}/${digits.slice(2)}`;
  return `${digits.slice(0, 2)}/${digits.slice(2, 4)}/${digits.slice(4)}`;
}

/** "03/11/2026" ou "3/11/2026" → "2026-11-03". Recusa dia/mês impossíveis. */
export function parseDateBrToIso(value: string): string | null {
  const match = value.trim().match(/^(\d{1,2})\/(\d{1,2})\/(\d{4})$/);
  if (!match) return null;
  const day = Number(match[1]);
  const month = Number(match[2]);
  const year = Number(match[3]);
  const parsed = new Date(year, month - 1, day);
  if (parsed.getFullYear() !== year || parsed.getMonth() !== month - 1 || parsed.getDate() !== day) {
    return null;
  }
  return `${year}-${String(month).padStart(2, "0")}-${String(day).padStart(2, "0")}`;
}

const dataPorExtenso = new Intl.DateTimeFormat("pt-BR", { dateStyle: "long", timeZone: "America/Bahia" });
const horaCurta = new Intl.DateTimeFormat("pt-BR", { timeStyle: "short", timeZone: "America/Bahia" });

export function formatDateLongPtBr(value?: string | null, fallback = "—"): string {
  if (!value) return fallback;
  const dia = /^\d{4}-\d{2}-\d{2}$/.test(value) ? value : parseDateBrToIso(value);
  const data = dia ? new Date(`${dia}T12:00:00Z`) : parseDbTimestampUtc(value);
  if (!data || Number.isNaN(data.getTime())) return fallback;
  const texto = dataPorExtenso.format(data);
  return dia ? texto : `${texto} às ${horaCurta.format(data)}`;
}

export function formatRelativeTimePtBr(value: string | Date, now = Date.now()): string {
  const data = typeof value === "string" ? parseDbTimestampUtc(value) : value;
  if (!data || Number.isNaN(data.getTime())) return "—";
  const minutos = Math.floor((now - data.getTime()) / 60_000);
  if (minutos < 1) return "agora";
  if (minutos < 60) return `há ${minutos} min`;
  if (minutos < 1440) return `há ${Math.floor(minutos / 60)} h`;
  return `há ${Math.floor(minutos / 1440)} d`;
}
