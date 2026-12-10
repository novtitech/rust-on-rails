#!/usr/bin/env bash
# Testes do hook proteger-git.sh: cada caso monta o JSON que o Claude Code envia ao hook e
# confere o código de saída (2 = bloqueado, 0 = liberado).
# Uso: bash .claude/hooks/proteger-git.test.sh
set -u
dir=$(cd "$(dirname "$0")" && pwd)
hook="$dir/proteger-git.sh"
falhas=0

# O texto do comando vira uma string JSON (escapa barra invertida, aspas e quebras de linha).
json() {
  local s=${1//\\/\\\\}
  s=${s//\"/\\\"}
  s=${s//$'\n'/\\n}
  printf '{"tool_name":"Bash","tool_input":{"command":"%s","description":"teste"}}' "$s"
}

caso() {
  local esperado=$1 branch=$2 comando=$3 obtido repo
  repo=$(mktemp -d)
  git -C "$repo" init -q -b "$branch" 2>/dev/null || { git -C "$repo" init -q && git -C "$repo" checkout -q -b "$branch"; }
  json "$comando" | CLAUDE_PROJECT_DIR="$repo" bash "$hook" 2>/dev/null
  obtido=$?
  rm -r "$repo"
  if [ "$obtido" != "$esperado" ]; then
    echo "FALHOU (esperado $esperado, obtido $obtido) [$branch]: $comando"
    falhas=$((falhas + 1))
  fi
}

# Bloqueados
caso 2 feat/x 'git push --force origin feat/x'
caso 2 feat/x 'git push -f origin feat/x'
caso 2 feat/x 'git push -uf origin feat/x'
caso 2 feat/x 'git push --force-with-lease'
caso 2 feat/x 'git push origin +feat/x'
caso 2 feat/x 'git push --no-verify origin feat/x'
caso 2 feat/x 'git push origin main'
caso 2 feat/x 'git push origin HEAD:develop'
caso 2 feat/x 'git -C /repo push --force'
caso 2 feat/x 'cd /repo && git push --force origin feat/x'
caso 2 feat/x 'echo "a" && git push --force origin feat/x'
caso 2 feat/x "git commit -m \"x\"
git push -f origin feat/x"
caso 2 feat/x 'git commit --no-verify -m x'
caso 2 feat/x 'git commit -n -m x'
caso 2 main 'git commit -m x'
caso 2 develop 'git push origin feat/x'

# Liberados
caso 0 feat/x 'git push origin feat/x'
caso 0 feat/x 'git push -q origin feat/x'
caso 0 feat/x 'git push -u origin feat/x'
caso 0 feat/x 'git worktree remove --force /tmp/wt && git push -q origin feat/x'
caso 0 feat/x 'rm -f target/a.log; git push -q origin feat/x'
caso 0 feat/x 'git commit -q -F - <<EOF
fix: algo

Co-Authored-By: Fulano <f@exemplo.com>
EOF
rm -f x; git push -q origin feat/x'
caso 0 feat/x 'git commit -m "texto com \"aspas\""'
caso 0 feat/x 'cargo test --workspace'
caso 0 main 'git status'

if [ "$falhas" -eq 0 ]; then
  echo "proteger-git.sh: todos os casos passaram"
else
  echo "proteger-git.sh: $falhas caso(s) falharam"
  exit 1
fi
