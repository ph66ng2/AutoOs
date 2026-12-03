import { useEffect, useRef } from "react";
import { useTheme } from "next-themes";
import { trocarTemaComRevelacao } from "@/lib/troca-de-tema";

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

  // Mesmo perfil e tema salvo diferente (salvou em Perfil ou Configurações): troca com a
  // revelação circular. Entrar num perfil ou trocar de perfil aplica direto.
  const anterior = useRef<{ tema: TemaDoPerfil; perfilId: number | undefined } | null>(null);
  useEffect(() => {
    if (!tema) {
      anterior.current = null;
      return;
    }
    const antes = anterior.current;
    anterior.current = { tema, perfilId };
    const aplicar = () => setThemeRef.current(tema);
    if (antes && antes.perfilId === perfilId && antes.tema !== tema) trocarTemaComRevelacao(tema, aplicar);
    else aplicar();
  }, [tema, perfilId]);
}
