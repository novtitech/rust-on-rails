#!/usr/bin/env bash
# Hook PreToolUse: bloqueia operações Git que violam o fluxo do projeto (CONTRIBUTING.md §2).
# Recebe o JSON da ferramenta em stdin; exit 2 bloqueia e devolve o motivo ao agente.
# Testes: bash .claude/hooks/proteger-git.test.sh
set -u
entrada=$(cat | tr '\n' ' ')

# O valor de "command" inteiro, respeitando os escapes do JSON: parar no primeiro `"` deixava
# de fora o que vem depois de uma aspa escapada (`echo \"a\" && git push --force` passava).
bruto=$(printf '%s' "$entrada" | grep -oE '"command"[[:space:]]*:[[:space:]]*"([^"\\]|\\.)*"' | head -1)
[ -z "$bruto" ] && exit 0
comando=$(printf '%s' "$bruto" | sed -E 's/^"command"[[:space:]]*:[[:space:]]*"//; s/"$//; s/\\n/ ; /g; s/\\t/ /g; s/\\"/"/g; s/\\\\/\\/g')

bloquear() {
  echo "Bloqueado pela política do projeto: $1. Veja CONTRIBUTING.md (modelo de branches)." >&2
  exit 2
}

branch=$(git -C "${CLAUDE_PROJECT_DIR:-.}" branch --show-current 2>/dev/null || true)
git_cmd='(^|[[:space:](])git([[:space:]]+(-[Cc][[:space:]]+[^[:space:]]+|-[^[:space:]]+))*[[:space:]]+'

# Cada comando simples separado: as flags de um (`rm -f`, `git worktree remove --force`) não
# valem para o `git push` ou o `git commit` ao lado.
while IFS= read -r trecho; do
  if printf '%s' "$trecho" | grep -Eq "${git_cmd}push([[:space:]]|$)"; then
    printf '%s' "$trecho" | grep -Eq -- '(--force|--force-with-lease|--force-if-includes|[[:space:]]-[a-zA-Z]*f[a-zA-Z]*([[:space:]]|$)|[[:space:]]\+)' \
      && bloquear "force push reescreve histórico compartilhado"
    printf '%s' "$trecho" | grep -Eq -- '--no-verify' && bloquear "--no-verify ignora as verificações"
    printf '%s' "$trecho" | grep -Eq '[[:space:]:](refs/heads/)?(main|develop)([[:space:]]|$)' \
      && bloquear "push direto em main/develop; envie sua branch e abra um pull request"
    { [ "$branch" = "main" ] || [ "$branch" = "develop" ]; } \
      && bloquear "push a partir de '$branch'; crie uma branch feat/ fix/ docs/ a partir de develop"
  fi
  if printf '%s' "$trecho" | grep -Eq "${git_cmd}commit([[:space:]]|$)"; then
    printf '%s' "$trecho" | grep -Eq -- '(--no-verify|[[:space:]]-[a-zA-Z]*n[a-zA-Z]*([[:space:]]|$))' \
      && bloquear "--no-verify ignora as verificações"
    { [ "$branch" = "main" ] || [ "$branch" = "develop" ]; } \
      && bloquear "commit direto em '$branch'; crie uma branch feat/ fix/ docs/ a partir de develop"
  fi
done < <(printf '%s\n' "$comando" | sed -E 's/(\&\&|\|\||[;&|])/\n/g')

exit 0
