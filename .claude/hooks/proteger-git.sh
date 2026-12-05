#!/usr/bin/env bash
# Hook PreToolUse: bloqueia operações Git que violam o fluxo do projeto (CONTRIBUTING.md §2).
# Recebe o JSON da ferramenta em stdin; exit 2 bloqueia e devolve o motivo ao agente.
set -u
entrada=$(cat | tr '\n' ' ')
comando=$(printf '%s' "$entrada" | grep -o '"command"[[:space:]]*:[[:space:]]*"[^"]*' | head -1 | sed 's/^"command"[[:space:]]*:[[:space:]]*"//')
[ -z "$comando" ] && exit 0

bloquear() {
  echo "Bloqueado pela política do projeto: $1. Veja CONTRIBUTING.md (modelo de branches)." >&2
  exit 2
}

branch=$(git -C "${CLAUDE_PROJECT_DIR:-.}" branch --show-current 2>/dev/null || true)

if printf '%s' "$comando" | grep -Eq '(^|[;&|[:space:]])git([[:space:]]+(-[Cc][[:space:]]+[^[:space:]]+|-[^[:space:]]+))*[[:space:]]+push'; then
  printf '%s' "$comando" | grep -Eq -- '(--force|--force-with-lease|[[:space:]]-f([[:space:]]|$)|[[:space:]]\+)' \
    && bloquear "force push reescreve histórico compartilhado"
  printf '%s' "$comando" | grep -Eq -- '--no-verify' && bloquear "--no-verify ignora as verificações"
  printf '%s' "$comando" | grep -Eq '[[:space:]:](refs/heads/)?(main|develop)([[:space:]]|$)' \
    && bloquear "push direto em main/develop; envie sua branch e abra um pull request"
  { [ "$branch" = "main" ] || [ "$branch" = "develop" ]; } \
    && bloquear "push a partir de '$branch'; crie uma branch feat/ fix/ docs/ a partir de develop"
fi

if printf '%s' "$comando" | grep -Eq '(^|[;&|[:space:]])git([[:space:]]+(-[Cc][[:space:]]+[^[:space:]]+|-[^[:space:]]+))*[[:space:]]+commit'; then
  printf '%s' "$comando" | grep -Eq -- '--no-verify' && bloquear "--no-verify ignora as verificações"
  { [ "$branch" = "main" ] || [ "$branch" = "develop" ]; } \
    && bloquear "commit direto em '$branch'; crie uma branch feat/ fix/ docs/ a partir de develop"
fi

exit 0
