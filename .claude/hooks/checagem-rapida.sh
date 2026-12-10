#!/usr/bin/env bash
# Hook Stop do Claude Code: checagem rápida sobre o que mudou no working tree.
#   - .rs / Cargo.toml / Cargo.lock em src-tauri/  -> cargo check (em src-tauri, igual ao CI)
#   - .ts/.tsx de src/ (sem testes), package*.json, tsconfig*.json -> npm run lint (tsc --noEmit)
# Falha: exit 2 com resumo curto no stderr (o Claude recebe e corrige).
# Nada relevante, já checado com sucesso, ferramenta ausente ou estouro de tempo: exit 0 silencioso.
set -u

entrada=$(cat 2>/dev/null || true)
# Proteção contra laço: se o Claude já está continuando por causa deste hook, não bloqueia de novo.
if printf '%s' "$entrada" | grep -Eq '"stop_hook_active"[[:space:]]*:[[:space:]]*true'; then
  exit 0
fi

raiz="${CLAUDE_PROJECT_DIR:-}"
[ -n "$raiz" ] || raiz=$(git rev-parse --show-toplevel 2>/dev/null) || exit 0
cd "$raiz" 2>/dev/null || exit 0
git rev-parse --verify -q HEAD >/dev/null || exit 0

# Arquivos alterados em relação ao HEAD (staged, unstaged e não rastreados).
alterados=$( { git diff --name-only HEAD; git ls-files --others --exclude-standard; } 2>/dev/null | sort -u)
[ -n "$alterados" ] || exit 0

rust=$(printf '%s\n' "$alterados" | grep -E '^src-tauri/(.*\.rs|Cargo\.(toml|lock))$' | grep -v '^src-tauri/target/' || true)
ts=$(printf '%s\n' "$alterados" | grep -E '^src/.*\.tsx?$|^package(-lock)?\.json$|^tsconfig[^/]*\.json$' \
  | grep -Ev '\.(test|spec)\.tsx?$' || true)
[ -n "$rust$ts" ] || exit 0

# Impressão digital do conteúdo atual: se nada mudou desde a última checagem boa, não roda de novo.
cache_dir=$(git rev-parse --git-path autoos-checagem-rapida 2>/dev/null) || cache_dir=""
digital() { # lista de arquivos -> hash do diff + conteúdo dos não rastreados
  local lista="$1"
  {
    printf '%s\n' "$lista" | xargs -d '\n' git diff HEAD -- 2>/dev/null
    printf '%s\n' "$lista" | while IFS= read -r f; do [ -f "$f" ] && cat -- "$f"; done
  } | sha256sum | cut -d' ' -f1
}
ja_checado() { [ -n "$cache_dir" ] && [ "$(cat "$cache_dir/$1" 2>/dev/null)" = "$2" ]; }
marcar() { [ -n "$cache_dir" ] && mkdir -p "$cache_dir" && printf '%s' "$2" > "$cache_dir/$1"; }

falhou=0
msg=""
resumo() { # saída, padrão -> até 15 linhas de erro (ou o fim da saída, se nada casar)
  local r; r=$(printf '%s\n' "$1" | grep -E "$2" | head -15)
  [ -n "$r" ] || r=$(printf '%s\n' "$1" | tail -15)
  printf '%s\n' "$r"
}

if [ -n "$rust" ] && command -v cargo >/dev/null 2>&1; then
  d=$(digital "$rust")
  if ! ja_checado rust "$d"; then
    saida=$(cd src-tauri && timeout 540 cargo check --quiet --message-format short 2>&1)
    rc=$?
    if [ $rc -eq 0 ]; then
      marcar rust "$d"
    elif printf '%s\n' "$saida" | grep -Eq '\.rs:[0-9]+:[0-9]+: error|failed to parse manifest' \
      || printf '%s\n' "$saida" | grep -A1 '^error' | grep -Eq -- '--> [^ ]*Cargo\.toml:[0-9]'; then
      # Só bloqueia erro do código/manifesto. Toolchain antigo, lib do sistema, rede ou timeout: silêncio.
      falhou=1
      msg+="cargo check falhou (cd src-tauri && cargo check):"$'\n'
      msg+=$(resumo "$(printf '%s\n' "$saida" | grep -A1 -E ': error|^error' | grep -v '^--$')" '.')$'\n'
    fi
  fi
fi

if [ -n "$ts" ] && [ -x node_modules/.bin/tsc ]; then
  d=$(digital "$ts")
  if ! ja_checado ts "$d"; then
    saida=$(timeout 240 npm run --silent lint 2>&1)
    rc=$?
    if [ $rc -eq 0 ]; then
      marcar ts "$d"
    elif printf '%s\n' "$saida" | grep -q 'error TS'; then
      falhou=1
      msg+="npm run lint (tsc --noEmit) falhou:"$'\n'
      msg+=$(resumo "$saida" 'error TS')$'\n'
    fi
  fi
fi

if [ $falhou -ne 0 ]; then
  printf '%sCorrija os erros acima antes de encerrar.\n' "$msg" >&2
  exit 2
fi
exit 0
