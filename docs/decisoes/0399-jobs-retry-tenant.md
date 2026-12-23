# 0399. `jobs retry --tenant N` na CLI do app

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0398](0398-jobs-failed-tenant.md), [ADR 0397](0397-jobs-discard-tenant.md), [ADR 0390](0390-tenant-nos-jobs.md), [docs/07](../07-cli.md)

## Contexto

Um incidente que afeta um só cliente, como uma credencial dele expirada ou um dado dele inválido, deixa vários jobs falhos daquele tenant. Depois de corrigir a causa, a operação quer devolvê-los à fila. Hoje isso é `jobs retry <id>` um por um, depois de achar cada id com o `jobs failed --tenant N` ([ADR 0398](0398-jobs-failed-tenant.md)).

## Decisão

1. **`<app> jobs retry --tenant <id>`** devolve à fila todos os jobs falhos gravados com o tenant, como o `jobs retry <id>` faz com um: tentativas zeradas, prontos agora e sem o último erro. O comando imprime quantos (`✔ 2 jobs falhos do tenant 4 de volta à fila`, ou `✔ nenhum job falho do tenant 4`).
2. **Só os falhos.** Os pendentes, os agendados e os que estão rodando não mudam.
3. **A porta `JobsAdmin` ganha `retry_tenant(tenant)`**, com um padrão que recusa, como `discard_tenant` e `failed_for_tenant`.
4. **Sem a coluna `tenant_id`, devolve zero**, como o `jobs failed --tenant` devolve a lista vazia ([ADR 0398](0398-jobs-failed-tenant.md)): nenhum job foi gravado com tenant.
5. O `--tenant` vale em `jobs failed`, `jobs retry` e `jobs discard`, sem outros argumentos. Em qualquer outra forma, a CLI recusa com código `2`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `jobs retry --all` | Devolveria a fila inteira de todos os tenants, inclusive os jobs de causas que ainda não foram corrigidas. É outra decisão. |
| Devolver também os pendentes atrasados | Eles já estão na fila. Mexer neles mudaria a ordem sem motivo. |

## Consequências

- `JobsAdmin` ganha mais um método com implementação padrão. Não quebra quem implementa a porta.
- Os três verbos de tenant da fila (`failed`, `retry` e `discard`) ficam completos e com a mesma forma.

## Fora deste incremento

- O `jobs status` por tenant (chegou no ADR 0400).
