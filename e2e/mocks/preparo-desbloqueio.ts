/** `preparar_desbloqueio` dos mocks: o que o backend leria do status simulado no momento. */
type StatusSimulado = {
  active_profile_id?: number | null;
  keyring_bloqueado?: boolean;
  profiles: Array<{ id: number; nome: string; role: string; pin_configured: boolean; pin_required?: boolean }>;
};

export function preparoDoStatus(status: StatusSimulado) {
  const ativo = status.profiles.find((profile) => profile.id === status.active_profile_id) ?? status.profiles[0];
  return {
    active_profile_id: ativo?.id ?? 0,
    nome: ativo?.nome ?? "",
    role: ativo?.role ?? "",
    pin_configured: Boolean(ativo?.pin_configured),
    pin_required: Boolean(ativo?.pin_required),
    keyring_bloqueado: Boolean(status.keyring_bloqueado),
  };
}
