/**
 * Última leitura de Finanças por mês, só em memória (nunca em localStorage/disco: são números
 * financeiros da empresa). Serve para a tela abrir na hora com o que já foi lido nesta sessão,
 * enquanto a leitura nova roda por trás.
 *
 * O cache pertence a uma "sessão de Finanças" (perfil + empresa + permissão de gastos, sessão
 * desbloqueada): ver a sessão mudar (troca de perfil, bloqueio, perda da permissão) apaga tudo.
 * Sem sessão válida (`null`) nada é lido nem gravado.
 */
import { SENSITIVE_PERMISSIONS, type CargaFinancas, type SensitiveAccessStatus } from "@/types";

const MAX_ENTRADAS = 12;

let sessaoAtual: string | null = null;
const entradas = new Map<string, CargaFinancas>();

/** Chave da sessão que pode ver Finanças, ou `null` (bloqueada, sem perfil ou sem permissão). */
export function chaveDaSessaoFinancas(status: SensitiveAccessStatus | null | undefined): string | null {
  if (!status?.unlocked || status.active_profile_id == null) return null;
  if (!status.permissions?.includes(SENSITIVE_PERMISSIONS.VIEW_EXPENSES)) return null;
  return `${status.active_profile_id}|${status.active_empresa_id ?? ""}|${SENSITIVE_PERMISSIONS.VIEW_EXPENSES}`;
}

/** Registra a sessão vista agora; se for outra (ou nenhuma), esquece tudo o que estava guardado. */
export function definirSessaoFinancas(sessao: string | null) {
  if (sessao === sessaoAtual) return;
  entradas.clear();
  sessaoAtual = sessao;
}

const chaveDoMes = (mes: number, ano: number) => `${ano}-${mes}`;

export function lerCacheFinancas(sessao: string | null, mes: number, ano: number): CargaFinancas | null {
  definirSessaoFinancas(sessao);
  if (!sessao) return null;
  return entradas.get(chaveDoMes(mes, ano)) ?? null;
}

export function gravarCacheFinancas(sessao: string | null, mes: number, ano: number, carga: CargaFinancas) {
  definirSessaoFinancas(sessao);
  if (!sessao) return;
  const chave = chaveDoMes(mes, ano);
  entradas.delete(chave);
  entradas.set(chave, carga);
  // O mais antigo sai primeiro (Map guarda a ordem de inserção).
  while (entradas.size > MAX_ENTRADAS) {
    const primeira = entradas.keys().next().value;
    if (primeira === undefined) break;
    entradas.delete(primeira);
  }
}

export function esquecerMesFinancas(mes: number, ano: number) {
  entradas.delete(chaveDoMes(mes, ano));
}

/** Depois de gravar um gasto: qualquer mês guardado pode estar desatualizado. */
export function limparCacheFinancas() {
  entradas.clear();
}
