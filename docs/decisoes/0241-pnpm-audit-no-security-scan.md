# 0241. `pnpm audit` no `rors security scan`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0223](0223-security-scan.md), [docs/09 §9.10](../09-seguranca.md), [docs/07](../07-cli.md#rors-security-scan)

## Contexto

O `rors security scan` (ADR 0223) audita as dependências de `web/` com `npm audit --audit-level=high`. A docs/09 planeja também o `pnpm audit`, que ficou fora daquele incremento.

Um `web/` gerenciado pelo pnpm tem `pnpm-lock.yaml` e nenhum `package-lock.json`. O `npm audit` precisa do `package-lock.json` e falha nesse projeto, e a etapa sai como `failed` mesmo sem nenhum achado. A pessoa fica sem a auditoria de `web/` ou tem de manter dois lockfiles.

## Decisão

1. **O lockfile escolhe a ferramenta.** Com `web/package.json`, a etapa usa:
   - `pnpm audit --audit-level high`, na etapa `pnpm-audit`, quando `web/` tem o `pnpm-lock.yaml` e não tem o `package-lock.json`;
   - `npm audit --audit-level=high`, na etapa `npm-audit`, em todos os outros casos, como antes. Com os dois lockfiles, continua o `npm`: um projeto que já usava o `npm` não muda sem querer.
2. **As mesmas regras do `npm audit`:**
   - o `pnpm` é obrigatório; a ausência é aviso localmente e falha no CI, com `corepack enable pnpm` como instalação;
   - um achado de severidade alta ou crítica é falha;
   - com `--offline`, a etapa sai como `skipped` com o motivo (`o pnpm audit precisa de rede`).
3. **O nome da etapa diz a ferramenta.** No `--json`, `pnpm-audit` é um nome novo; os projetos com `npm` continuam com `npm-audit`, sem mudança no formato.
4. **Fora deste incremento:** o `yarn audit`, o campo `packageManager` do `package.json` como sinal, o baseline DAST e a ferramenta MCP.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ler o campo `packageManager` do `package.json` | O lockfile é o que a auditoria lê de fato; o campo é opcional e pode divergir dele |
| Rodar o `pnpm audit` quando os dois lockfiles existem | Mudaria a ferramenta de um projeto que já passa com o `npm` |
| Manter o nome `npm-audit` para as duas ferramentas | O relatório mentiria sobre o que rodou, e o comando sugerido para ver os achados seria o errado |

## Consequências

- **Positivas:**
  - projetos com pnpm passam a ter a auditoria de `web/` sem manter um `package-lock.json`;
  - o motivo de uma etapa pulada ou ausente nomeia a ferramenta certa.
- **Negativas:**
  - `pnpm-audit` tem 10 caracteres e passa um caractere da coluna dos nomes na saída de texto; a largura é a mesma do `rors verify` e não mudou.
- **Verificação:**
  - testes unitários da escolha pelo lockfile (só `pnpm-lock.yaml`, os dois, sem `package.json`), dos argumentos, da ausência e do motivo do `--offline`; falham sem a escolha e sem o motivo novo;
  - num projeto gerado com `web/pnpm-lock.yaml`, o comando real mostrou a etapa `pnpm-audit` como aviso de ferramenta ausente, e com `--offline` como `skipped` com o motivo;
  - o `pnpm audit` em si não rodou nesta máquina, que não tem o pnpm instalado.
