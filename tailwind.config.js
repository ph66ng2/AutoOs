/** @type {import('tailwindcss').Config} */
export default {
  darkMode: ["class"],
  content: [
    "./index.html",
    "./src/**/*.{js,ts,jsx,tsx}",
  ],
  theme: {
    container: {
      center: true,
      padding: "2rem",
      screens: {
        "2xl": "1400px",
      },
    },
    extend: {
      // Régua de 8 por relação (redesign, decisão 30): o espaço diz o que é do mesmo assunto.
      // gap-junto 8 · gap-grupo 16 · p-borda 24 · space-y-secao 32 (20 e 24 em tela baixa).
      spacing: {
        junto: "var(--espaco-junto)",
        grupo: "var(--espaco-grupo)",
        borda: "var(--espaco-borda)",
        secao: "var(--espaco-secao)",
      },
      colors: {
        border: "hsl(var(--border))",
        input: "hsl(var(--input))",
        ring: "hsl(var(--ring))",
        background: "hsl(var(--background))",
        foreground: "hsl(var(--foreground))",
        primary: {
          DEFAULT: "hsl(var(--primary))",
          foreground: "hsl(var(--primary-foreground))",
        },
        secondary: {
          DEFAULT: "hsl(var(--secondary))",
          foreground: "hsl(var(--secondary-foreground))",
        },
        destructive: {
          DEFAULT: "hsl(var(--destructive))",
          foreground: "hsl(var(--destructive-foreground))",
        },
        warning: {
          DEFAULT: "hsl(var(--warning))",
          foreground: "hsl(var(--warning-foreground))",
        },
        info: {
          DEFAULT: "hsl(var(--info))",
          foreground: "hsl(var(--info-foreground))",
        },
        muted: {
          DEFAULT: "hsl(var(--muted))",
          foreground: "hsl(var(--muted-foreground))",
        },
        accent: {
          DEFAULT: "hsl(var(--accent))",
          foreground: "hsl(var(--accent-foreground))",
        },
        popover: {
          DEFAULT: "hsl(var(--popover))",
          foreground: "hsl(var(--popover-foreground))",
        },
        card: {
          DEFAULT: "hsl(var(--card))",
          foreground: "hsl(var(--card-foreground))",
        },
        sidebar: {
          DEFAULT: "hsl(var(--sidebar))",
          foreground: "hsl(var(--sidebar-foreground))",
          border: "hsl(var(--sidebar-border))",
        },
        "acc-soft": {
          DEFAULT: "hsl(var(--acc-soft))",
          foreground: "hsl(var(--acc-soft-foreground))",
        },
        track: "hsl(var(--track))",
        ctl: "hsl(var(--ctl))",
        "nav-active": {
          DEFAULT: "hsl(var(--nav-active))",
          foreground: "hsl(var(--nav-active-foreground))",
        },
        status: {
          neutral: { DEFAULT: "hsl(var(--st-neutral))", bg: "hsl(var(--st-neutral-bg))" },
          work: { DEFAULT: "hsl(var(--st-work))", bg: "hsl(var(--st-work-bg))" },
          wait: { DEFAULT: "hsl(var(--st-wait))", bg: "hsl(var(--st-wait-bg))" },
          ok: { DEFAULT: "hsl(var(--st-ok))", bg: "hsl(var(--st-ok-bg))" },
          bad: { DEFAULT: "hsl(var(--st-bad))", bg: "hsl(var(--st-bad-bg))" },
        },
        chart: {
          1: "hsl(var(--chart-1))",
          2: "hsl(var(--chart-2))",
          3: "hsl(var(--chart-3))",
        },
      },
      transitionDuration: {
        rapida: "var(--dur-rapida)",
        padrao: "var(--dur-padrao)",
        lenta: "var(--dur-lenta)",
      },
      transitionTimingFunction: {
        saida: "var(--ease-saida)",
      },
      fontFamily: {
        sans: ["Manrope Variable", "Manrope", "Segoe UI", "system-ui", "sans-serif"],
        mono: ["IBM Plex Mono", "ui-monospace", "Consolas", "monospace"],
      },
      borderRadius: {
        lg: "var(--radius)",
        md: "calc(var(--radius) - 2px)",
        sm: "calc(var(--radius) - 4px)",
      },
      keyframes: {
        "accordion-down": {
          from: { height: 0 },
          to: { height: "var(--radix-accordion-content-height)" },
        },
        "accordion-up": {
          from: { height: "var(--radix-accordion-content-height)" },
          to: { height: 0 },
        },
        // Feixe de luz do Skeleton: atravessa o bloco da esquerda para a direita.
        "feixe-skeleton": {
          from: { transform: "translateX(-100%)" },
          to: { transform: "translateX(100%)" },
        },
      },
      animation: {
        "accordion-down": "accordion-down 0.2s ease-out",
        "accordion-up": "accordion-up 0.2s ease-out",
        "feixe-skeleton": "feixe-skeleton 1.6s ease-in-out infinite",
      },
    },
  },
  plugins: [require("tailwindcss-animate")],
}
