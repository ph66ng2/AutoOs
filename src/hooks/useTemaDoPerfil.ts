import { useEffect, useRef } from "react";
import { useTheme } from "next-themes";

export type TemaDoPerfil = "light" | "dark" | "system";

/**
 * Aplica o tema do perfil quando a sessão dele abre ou quando o tema salvo muda.
 *
 * O `setTheme` do next-themes muda de identidade a cada troca de tema. Se ele entrasse
 * nas dependências, trocar o tema reexecutaria este efeito com o tema ainda salvo no
 * perfil (o antigo) e a tela piscaria: novo → antigo → novo.
 */
export function useTemaDoPerfil(tema: TemaDoPerfil | null, perfilId: number | undefined) {
  const { setTheme } = useTheme();
  const setThemeRef = useRef(setTheme);
  useEffect(() => {
    setThemeRef.current = setTheme;
  }, [setTheme]);

  useEffect(() => {
    if (tema) setThemeRef.current(tema);
  }, [tema, perfilId]);
}
