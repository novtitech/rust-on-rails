#!/usr/bin/env bash
# Coleta fatos sobre a colaboração recente no GitHub para a skill auditando-colaboracao.
# Uso: auditar.sh [dias=14] [repo=<origin>]
# Requer: gh autenticado. Só leitura: nenhuma chamada altera o repositório.
set -euo pipefail

DIAS="${1:-14}"
REPO="${2:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)}"
DESDE=$(date -u -d "-${DIAS} days" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -v-"${DIAS}"d +%Y-%m-%dT%H:%M:%SZ)
CONV='^(feat|fix|docs|refactor|perf|test|build|ci|chore|revert)(\([a-z0-9-]+\))?!?: .+'
GOV='^(\.claude/|\.github/|deny\.toml|AGENTS\.md|CLAUDE\.md|CONTRIBUTING\.md|SECURITY\.md|Cargo\.toml)'

echo "# Auditoria de colaboração: $REPO (desde $DESDE)"

echo; echo "## 1. Proteção das branches"
for b in main develop; do
  if p=$(gh api "repos/$REPO/branches/$b/protection" 2>/dev/null); then
    echo "- $b: protegida | PR obrigatório=$(jq -r '.required_pull_request_reviews != null' <<<"$p")" \
         "| aprovações=$(jq -r '.required_pull_request_reviews.required_approving_review_count // 0' <<<"$p")" \
         "| admins incluídos=$(jq -r '.enforce_admins.enabled' <<<"$p")" \
         "| checks=$(jq -r '[.required_status_checks.contexts[]?] | join(", ")' <<<"$p")" \
         "| force push=$(jq -r '.allow_force_pushes.enabled' <<<"$p")"
  else
    echo "- $b: SEM PROTEÇÃO (ou sem permissão para ler)"
  fi
done

echo; echo "## 2. Commits em main/develop sem pull request associado"
for b in main develop; do
  gh api "repos/$REPO/commits?sha=$b&since=$DESDE&per_page=100" --jq '.[].sha' 2>/dev/null | while read -r sha; do
    n=$(gh api "repos/$REPO/commits/$sha/pulls" --jq 'length' 2>/dev/null || echo "?")
    if [ "$n" = "0" ]; then
      echo "- $b ${sha:0:9} $(gh api "repos/$REPO/commits/$sha" --jq '.commit.author.name + ": " + (.commit.message | split("\n")[0])')"
    fi
  done
done

echo; echo "## 3. PRs mesclados no período"
gh pr list -R "$REPO" --state merged --search "merged:>=${DESDE%%T*}" --limit 100 \
  --json number,title,author,baseRefName,headRefName,mergedBy,reviews,additions,deletions,files \
  | jq -r --arg conv "$CONV" --arg gov "$GOV" '
    .[] |
    ( [ .reviews[]? | select(.state == "APPROVED") | .author.login ] | unique ) as $aprov |
    ( [ .files[]?.path | select(test($gov)) ] ) as $govfiles |
    [ (if ($aprov | length) == 0 then "sem aprovação" else empty end),
      (if .mergedBy.login == .author.login and ($aprov | length) == 0 then "auto-merge do autor" else empty end),
      (if (.title | test($conv)) | not then "título fora do Conventional Commits" else empty end),
      (if .baseRefName == "main" and ((.headRefName | test("^(release|hotfix)/")) | not) then "PR para main fora de release/hotfix" else empty end),
      (if (.additions + .deletions) > 800 then "PR grande (\(.additions + .deletions) linhas)" else empty end),
      (if ($govfiles | length) > 0 then "altera governança: \($govfiles | join(", "))" else empty end)
    ] as $alertas |
    "- #\(.number) [\(.baseRefName) <- \(.headRefName)] \(.title) | autor=\(.author.login) merge=\(.mergedBy.login // "?") aprovações=\($aprov | join(",") | if . == "" then "nenhuma" else . end)" +
    (if ($alertas | length) > 0 then "\n    ⚠ " + ($alertas | join("; ")) else "" end)'

echo; echo "## 4. PRs abertos"
gh pr list -R "$REPO" --state open --limit 100 \
  --json number,title,author,baseRefName,isDraft,updatedAt,reviewDecision,statusCheckRollup \
  | jq -r '.[] |
    ([.statusCheckRollup[]? | select((.conclusion // .state) | test("FAILURE|ERROR|failure|error"))] | length) as $falhas |
    "- #\(.number) \(.title) | autor=\(.author.login) base=\(.baseRefName) draft=\(.isDraft) revisão=\(.reviewDecision // "pendente") checks com falha=\($falhas) atualizado=\(.updatedAt[0:10])"'

echo; echo "## 5. Execuções de CI com falha em main/develop"
for b in main develop; do
  gh run list -R "$REPO" --branch "$b" --limit 20 --json conclusion,workflowName,createdAt,url \
    --jq ".[] | select(.conclusion == \"failure\") | \"- $b \(.workflowName) \(.createdAt[0:10]) \(.url)\"" 2>/dev/null || true
done

echo; echo "## 6. Alertas de segurança abertos"
contar() { local n; n=$(gh api "$1" --jq 'length' 2>/dev/null) && echo "$n" || echo "$2"; }
echo "- Dependabot: $(contar "repos/$REPO/dependabot/alerts?state=open" 'sem acesso ou desativado')"
echo "- Code scanning: $(contar "repos/$REPO/code-scanning/alerts?state=open" 'sem análise ou desativado')"
echo "- Secret scanning: $(contar "repos/$REPO/secret-scanning/alerts?state=open" 'desativado ou sem acesso')"
