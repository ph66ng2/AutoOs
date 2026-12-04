/** Atualiza os dados visíveis após um conflito e mantém o aviso legível até a próxima edição. */
export async function atualizarSmtpAposConflito<T>(
  buscar: () => Promise<T | null>,
  aplicar: (config: T) => void,
  mensagemConflito: string,
): Promise<string> {
  const atualizada = await buscar().catch(() => null);
  if (!atualizada) return mensagemConflito;
  aplicar(atualizada);
  return `${mensagemConflito} A configuração foi atualizada; confira os dados antes de tentar novamente.`;
}
