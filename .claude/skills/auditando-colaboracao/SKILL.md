---
name: auditando-colaboracao
description: Audita o desenvolvimento colaborativo do Rust on Rails no GitHub (proteção de branches, commits sem PR, PRs mesclados sem aprovação ou fora do fluxo, mudanças em arquivos de governança, CI quebrado e alertas de segurança) e produz um relatório com riscos e ações. Use periodicamente, antes de uma release ou quando pedirem para auditar ou monitorar a colaboração.
argument-hint: "[dias=14]"
allowed-tools: Bash(bash *) Bash(gh *) Bash(git log *) Read
---

# Auditando colaboração

Somente leitura: esta skill **não** altera o repositório, não comenta em PRs e não muda configurações. Ações corretivas são propostas para os mantenedores decidirem.

## Passos

1. Rode o coletor (precisa de `gh` autenticado e `jq`):
   ```bash
   bash .claude/skills/auditando-colaboracao/scripts/auditar.sh ${ARGUMENTS:-14}
   ```
2. Para cada alerta, confirme o fato antes de relatar (por exemplo `gh pr view <n> --json reviews,files`). Não relate como violação o que tem explicação registrada no próprio PR.
3. Classifique com a tabela abaixo e escreva o relatório no formato indicado.

## Severidade

| Severidade | Exemplos |
|------------|----------|
| **Crítica** | `main` sem proteção; force push ou commit direto em `main`; secret exposto |
| **Alta** | PR para `main` fora de `release/*`/`hotfix/*`; mudança em `.claude/`, `.github/`, `deny.toml` sem aprovação de CODEOWNER; alerta de segurança aberto há mais de 7 dias |
| **Média** | PR mesclado sem aprovação (quando há mais de um mantenedor); CI falhando em `develop`; PR com mais de 800 linhas |
| **Baixa** | Título fora do Conventional Commits; PR aberto parado há mais de 14 dias |

## Formato do relatório

```markdown
# Auditoria de colaboração: <repo>, <período>

**Resumo:** <1–2 frases com o estado geral>

| Severidade | Achado | Evidência | Ação sugerida |
|------------|--------|-----------|---------------|

## Métricas
- PRs mesclados: N (com aprovação: X%)
- Commits sem PR em main/develop: N
- Tempo de CI vermelho em develop: …

## Não verificado
- <o que o token não pôde ler, por exemplo alertas sem permissão>
```

Se o usuário pedir para publicar o relatório (issue, discussão), mostre o texto e peça confirmação antes.
