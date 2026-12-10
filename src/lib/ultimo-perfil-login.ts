type PerfilDisponivel = {
  id: number | string;
  ativo?: boolean;
};

/** Resolve o perfil a pré-selecionar sem depender de estado global ou browser. */
export function selecionarUltimoPerfilLogin<T extends PerfilDisponivel>(
  perfis: T[],
  idSalvo: string | null,
  idAtivo: number | null,
): string {
  const salvo = perfis.find((perfil) => String(perfil.id) === idSalvo && perfil.ativo !== false);
  return salvo ? String(salvo.id) : idAtivo ? String(idAtivo) : "";
}

/** Lê apenas o id lembrado; localStorage pode estar indisponível no runtime. */
export function lerUltimoPerfilLogin(): string | null {
  try {
    return localStorage.getItem("autoos_last_profile_id");
  } catch {
    return null;
  }
}

/** Persiste somente o id numérico do perfil, nunca credenciais. */
export function salvarUltimoPerfilLogin(id: number | string): void {
  try {
    localStorage.setItem("autoos_last_profile_id", String(id));
  } catch {
    // Storage indisponível não deve impedir o login.
  }
}
