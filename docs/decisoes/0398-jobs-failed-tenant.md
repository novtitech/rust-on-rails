# 0398. `jobs failed --tenant N` na CLI do app

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0392](0392-tenant-nos-jobs-falhos.md), [ADR 0397](0397-jobs-discard-tenant.md), [ADR 0390](0390-tenant-nos-jobs.md), [docs/07](../07-cli.md)

## Contexto

O `jobs failed` mostra o tenant de cada job falho ([ADR 0392](0392-tenant-nos-jobs-falhos.md)), mas lista os 50 mais recentes de todos os tenants. Quando um cliente reclama, a operação precisa dos jobs falhos dele, e não dos 50 últimos da fila inteira, onde os dele podem nem aparecer. O [ADR 0397](0397-jobs-discard-tenant.md) já trouxe a opção `--tenant` para o `jobs discard`.

## Decisão

1. **`<app> jobs failed --tenant <id> [--json]`** lista só os jobs falhos gravados com o tenant, do mais recente ao mais antigo, com o mesmo limite de 50. O texto e o JSON são os do `jobs failed`. Sem nenhum job, o texto é `nenhum job falho do tenant N` e o JSON é `[]`.
2. **A porta `JobsAdmin` ganha `failed_for_tenant(tenant, limit)`**, com um padrão que recusa, como o `discard_tenant` do [ADR 0397](0397-jobs-discard-tenant.md). Uma implementação sem suporte a tenant não devolve uma lista vazia falsa.
3. **Sem a coluna `tenant_id`, a lista é vazia, e não um erro.** Sem a coluna, nenhum job foi gravado com tenant, então "nenhum job falho do tenant" é a verdade. Já apagar por tenant sem a coluna é erro (`RORS-JOB-011`): o comando pediu uma mudança que não pôde fazer.
4. O `--tenant` passa a valer em `jobs discard` e em `jobs failed`, sem outros argumentos. Em qualquer outra forma, a CLI recusa com código `2`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Filtrar na CLI os 50 de `jobs failed` | Os jobs do tenant podem estar fora dos 50 mais recentes da fila inteira. |
| `--limit` no `jobs failed` | Útil, mas é outra decisão e não resolve sozinho: a fila inteira pode ter milhares de falhos. |
| Erro sem a coluna | Trataria como falha uma pergunta cuja resposta é conhecida: nenhum. |

## Consequências

- `JobsAdmin` ganha mais um método com implementação padrão. Não quebra quem implementa a porta.

## Fora deste incremento

- O `jobs status` por tenant (chegou no [ADR 0400](0400-jobs-status-tenant.md)).
- `jobs retry --tenant N`, para devolver à fila os falhos de um tenant de uma vez (chegou no ADR 0399).
