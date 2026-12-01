import type { SecurityAuditEvent, SecurityProfile, SensitiveAccessStatus } from "@/types";

interface CacheEquipe {
  chave: string;
  perfis?: SecurityProfile[];
  auditoria?: SecurityAuditEvent[];
  recargas: Set<(segundoPlano: boolean) => Promise<void>>;
}

let cache: CacheEquipe | null = null;

export function chaveDaSessaoEquipe(status: SensitiveAccessStatus | null): string | null {
  if (!status?.unlocked || !status.can_manage_profiles || status.active_profile_id == null) return null;
  return JSON.stringify([status.active_profile_id, status.active_empresa_id ?? null]);
}

export function definirSessaoEquipe(chave: string | null) {
  if ((cache?.chave ?? null) === chave) return;
  if (cache) {
    cache.perfis = undefined;
    cache.auditoria = undefined;
    cache.recargas.clear();
  }
  cache = chave == null ? null : { chave, recargas: new Set() };
}

export function cacheDaEquipe(chave: string | null): CacheEquipe | null {
  return cache?.chave === chave ? cache : null;
}

export async function invalidarEquipe(sessao: CacheEquipe | null, segundoPlano = false) {
  if (!sessao || sessao !== cache) return;
  sessao.perfis = undefined;
  if (!segundoPlano) sessao.auditoria = undefined;
  await Promise.all([...sessao.recargas].map((recarregar) => recarregar(segundoPlano)));
}
