import type { SecurityProfile } from "@/types";

/**
 * Avatares geométricos (desenho em `components/perfil/GeometricAvatar.tsx`). Também aceitos
 * pelo backend em `AVATAR_ICONES`. A migration 0046 converte os ícones antigos por ID.
 */
export const AVATAR_SHAPES: { id: string; label: string }[] = [
  { id: "shape-orb", label: "Círculo" },
  { id: "shape-square", label: "Quadrado" },
  { id: "shape-peak", label: "Triângulo" },
  { id: "shape-pill", label: "Cápsula" },
  { id: "shape-bean", label: "Feijão" },
  { id: "shape-hex", label: "Hexágono" },
  { id: "shape-arch", label: "Arco" },
  { id: "shape-cloud", label: "Nuvem" },
  { id: "shape-block", label: "Bloco" },
];

export function isAvatarShape(id: string): boolean {
  return AVATAR_SHAPES.some((item) => item.id === id);
}

/** Mesma lista aceita pelo backend (`AVATAR_CORES` em auth.rs). Todas com contraste para ícone branco. */
export const AVATAR_COLORS: { hex: string; label: string }[] = [
  { hex: "#2563EB", label: "Azul" },
  { hex: "#4F46E5", label: "Índigo" },
  { hex: "#7C3AED", label: "Violeta" },
  { hex: "#C026D3", label: "Magenta" },
  { hex: "#E11D48", label: "Rosa" },
  { hex: "#EA580C", label: "Laranja" },
  { hex: "#B45309", label: "Âmbar" },
  { hex: "#15803D", label: "Verde" },
  { hex: "#0F766E", label: "Petróleo" },
  { hex: "#475569", label: "Grafite" },
];

const SATURACAO_MAXIMA = 40;
const LUMINOSIDADE_MINIMA = 38;
const LUMINOSIDADE_MAXIMA = 46;
const CONTRASTE_MINIMO_COM_BRANCO = 4.5;

function hexParaHsl(hex: string): [number, number, number] | null {
  const limpo = hex.trim().replace(/^#/, "");
  if (!/^[0-9a-f]{6}$/i.test(limpo)) return null;
  const r = parseInt(limpo.slice(0, 2), 16) / 255;
  const g = parseInt(limpo.slice(2, 4), 16) / 255;
  const b = parseInt(limpo.slice(4, 6), 16) / 255;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l * 100];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h: number;
  if (max === r) h = (g - b) / d + (g < b ? 6 : 0);
  else if (max === g) h = (b - r) / d + 2;
  else h = (r - g) / d + 4;
  return [h * 60, s * 100, l * 100];
}

function hslParaHex(h: number, s: number, l: number): string {
  const sat = s / 100;
  const lum = l / 100;
  const k = (n: number) => (n + h / 30) % 12;
  const a = sat * Math.min(lum, 1 - lum);
  const canal = (n: number) => {
    const valor = lum - a * Math.max(-1, Math.min(k(n) - 3, Math.min(9 - k(n), 1)));
    return Math.round(valor * 255).toString(16).padStart(2, "0");
  };
  return `#${canal(0)}${canal(8)}${canal(4)}`.toUpperCase();
}

/** Luminância relativa (WCAG 2.x) de uma cor `#RRGGBB`. */
export function luminanciaRelativa(hex: string): number {
  const limpo = hex.replace(/^#/, "");
  const [r, g, b] = [0, 2, 4].map((i) => {
    const c = parseInt(limpo.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** Contraste WCAG entre a cor e o branco. */
export function contrasteComBranco(hex: string): number {
  return 1.05 / (luminanciaRelativa(hex) + 0.05);
}

/**
 * Cor do avatar na tela (DS, Avatar): mantém o matiz escolhido, com saturação até 40% e
 * luminosidade entre 38% e 46%. Se o branco não passar de 4,5:1 nessa faixa (matizes claros
 * como o verde), escurece mais até passar. O valor salvo no perfil não muda.
 */
export function corDeExibicaoDoAvatar(hex: string): string {
  const hsl = hexParaHsl(hex);
  if (!hsl) return hex;
  const [h, s, l] = hsl;
  const saturacao = Math.min(s, SATURACAO_MAXIMA);
  let luminosidade = Math.min(Math.max(l, LUMINOSIDADE_MINIMA), LUMINOSIDADE_MAXIMA);
  let cor = hslParaHex(h, saturacao, luminosidade);
  while (contrasteComBranco(cor) < CONTRASTE_MINIMO_COM_BRANCO && luminosidade > 0) {
    luminosidade -= 1;
    cor = hslParaHex(h, saturacao, luminosidade);
  }
  return cor;
}

/** `system` segue o claro/escuro do sistema operacional (0056). */
export type ProfileTheme = "light" | "dark" | "system";

export interface ProfileAppearance {
  icon: string;
  color: string;
  theme: ProfileTheme;
}

/**
 * Perfis que ainda não escolheram o visual recebem um padrão estável pelo id,
 * para que a tela de perfis não mostre todos iguais.
 */
export function profileAppearance(profile: Pick<SecurityProfile, "id" | "avatar_icone" | "avatar_cor" | "tema">): ProfileAppearance {
  const fallbackIndex = Math.abs(profile.id);
  return {
    icon: isAvatarShape(profile.avatar_icone ?? "")
      ? profile.avatar_icone!
      : AVATAR_SHAPES[fallbackIndex % AVATAR_SHAPES.length].id,
    color: AVATAR_COLORS.some((item) => item.hex === profile.avatar_cor)
      ? profile.avatar_cor!
      : AVATAR_COLORS[fallbackIndex % AVATAR_COLORS.length].hex,
    theme: profile.tema === "dark" || profile.tema === "system" ? profile.tema : "light",
  };
}

/** Perfil que exige PIN e ainda não foi ativado neste computador. */
export function needsFirstAccessHere(profile: Pick<SecurityProfile, "pin_required" | "pin_configured">): boolean {
  return Boolean(profile.pin_required) && !profile.pin_configured;
}
