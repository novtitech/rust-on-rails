# 0400. `jobs status --tenant N` na CLI do app

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0397](0397-jobs-discard-tenant.md), [ADR 0398](0398-jobs-failed-tenant.md), [ADR 0399](0399-jobs-retry-tenant.md), [ADR 0390](0390-tenant-nos-jobs.md), [docs/07](../07-cli.md)

## Contexto

O `jobs status` conta os jobs de cada fila: prontos, agendados, rodando e falhos. Num app com muitos tenants, ele não responde à pergunta da operação quando um cliente diz que "as coisas dele não andam": quantos jobs desse cliente estão parados e em que fila. Os outros verbos de tenant da fila já existem: `failed` ([ADR 0398](0398-jobs-failed-tenant.md)), `retry` ([ADR 0399](0399-jobs-retry-tenant.md)) e `discard` ([ADR 0397](0397-jobs-discard-tenant.md)).

## Decisão

1. **`<app> jobs status --tenant <id> [--json]`** conta, por fila, só os jobs gravados com o tenant, com as mesmas colunas e o mesmo JSON do `jobs status`. Uma fila sem jobs do tenant não aparece. Sem nenhum job, o texto é `nenhum job do tenant N na fila` e o JSON é `[]`.
2. **A porta `JobsAdmin` ganha `status_for_tenant(tenant)`**, com um padrão que recusa, como os outros métodos por tenant.
3. **Sem a coluna `tenant_id`, a contagem é vazia**, como no `jobs failed --tenant`: nenhum job foi gravado com tenant.
4. O `--tenant` passa a valer nos quatro verbos da fila (`status`, `failed`, `retry` e `discard`), sem outros argumentos. Em qualquer outra forma, como `jobs schedules --tenant 4`, a CLI recusa com código `2`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma coluna de tenant no `jobs status` de todos | Com milhares de tenants, viraria uma linha por fila e tenant, e a resposta para um cliente se perderia. |
| Métricas por tenant no `/metrics` | Cardinalidade sem limite no Prometheus. A consulta pontual na CLI basta para a operação. |

## Consequências

- `JobsAdmin` ganha mais um método com implementação padrão. Não quebra quem implementa a porta.
- A operação da fila por tenant fica completa na CLI: ver (`status`, `failed`), devolver (`retry`) e apagar (`discard`).

## Fora deste incremento

- O painel `/_rors` filtrado por tenant (chegou no [ADR 0401](0401-painel-de-jobs-por-tenant.md)).
