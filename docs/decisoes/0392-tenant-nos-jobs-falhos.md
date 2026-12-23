# 0392. O tenant nos jobs falhos (`jobs failed` e painel)

- **Status:** Proposta
- **Data:** 2026-12-12
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0390](0390-tenant-nos-jobs.md), [ADR 0022](0022-jobs-no-banco.md), [docs/07](../07-cli.md), [docs/16](../16-mensageria.md)

## Contexto

Com o [ADR 0390](0390-tenant-nos-jobs.md), o job enfileirado num escopo de tenant grava o tenant na coluna `tenant_id` da `rors_jobs`. Quando um desses jobs esgota as tentativas, o `<app> jobs failed` e o painel `/_rors` mostram o job, a fila e o erro, mas não de que tenant ele era. Para saber, a pessoa teria de consultar a tabela à mão antes de decidir entre `jobs retry` e `jobs discard`, ou de avisar o cliente certo.

## Decisão

1. **`FailedJob` ganha `tenant: Option<i64>`**, com `with_tenant(..)` para quem o monta. Ele fica fora do JSON quando é `None`, e o JSON de quem não usa multi-tenant não muda.
2. **A consulta lê a coluna só quando a tabela a tem.** O worker já confere uma vez se a `rors_jobs` tem `tenant_id` (ADR 0390), e a listagem usa o mesmo resultado. Assim, um app sem a migration de `add_job_tenant` lista os jobs falhos como antes.
3. **O texto do `jobs failed` mostra `tenant N`** entre a fila e as tentativas, só nos jobs que têm tenant: `#7 RecordAudit (fila audit, tenant 4, 3 tentativas)`.
4. **O painel `/_rors` ganha a coluna Tenant** na tabela "Últimos que falharam", só quando algum dos jobs listados tem tenant. O `/_rors/api/jobs` traz o campo como o `--json`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Sempre mostrar o tenant, vazio quando não há | Muda a saída e o JSON de todos os apps, inclusive os sem multi-tenant, sem ganho para eles. |
| Filtrar o `jobs failed` por tenant (`--tenant N`) | Útil, mas é outra decisão (filtros no `retry` e no `discard` também). Fica para quando houver demanda. |
| Ler a coluna com um `SELECT *` | Acoplaria a listagem ao formato da tabela inteira e quebraria com colunas futuras. |

## Consequências

- `FailedJob` ganha um campo público. Ele é `#[non_exhaustive]`, então isso não quebra quem o lê.
- A listagem faz a mesma conferência da coluna que o worker, uma vez por processo.

## Fora deste incremento

- `jobs failed --tenant N` e o `jobs status` por tenant (chegaram nos ADRs [0398](0398-jobs-failed-tenant.md) e [0400](0400-jobs-status-tenant.md)).
- Limpar os jobs pendentes de um tenant removido (chegou no ADR 0396).
