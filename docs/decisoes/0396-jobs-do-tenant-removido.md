# 0396. Os jobs de um tenant removido (`discard_tenant_jobs`)

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0390](0390-tenant-nos-jobs.md), [ADR 0392](0392-tenant-nos-jobs-falhos.md), [ADR 0022](0022-jobs-no-banco.md), [docs/16](../16-mensageria.md)

## Contexto

Com o [ADR 0390](0390-tenant-nos-jobs.md), o job enfileirado num escopo de tenant grava o tenant, e o worker o executa nesse escopo. Quando o app remove um tenant (um cliente cancela a conta), os jobs dele continuam na fila. Os pendentes e os agendados rodam depois, num escopo cujo tenant não existe mais, e falham ou, pior, gravam dados órfãos. Os falhos ficam no `jobs failed` para sempre. Hoje o app teria de escrever SQL à mão contra a `rors_jobs`, que é do framework.

## Decisão

1. **`rors::jobs::discard_tenant_jobs(tenant, exec) -> Result<u64, DiscardTenantError>`** apaga da fila todos os jobs gravados com o tenant e devolve quantos apagou.
2. **Recebe o executor**, como o `enqueue`. Na mesma transação que apaga o tenant, os jobs só somem se ela for confirmada, e um rollback os mantém.
3. **Apaga tudo do tenant:** pendentes, agendados, falhos e os que estão rodando. O worker conclui, devolve ou marca como falho só a linha que ainda existe, com o mesmo `id` e `locked_by`. Por isso o job em execução termina a tentativa atual, que não há como interromper, mas não volta à fila nem fica como falho.
4. **Falha fechada:** sem a coluna `tenant_id`, o banco recusa o comando e o erro é `RORS-JOB-011`, com a migration que corrige. Nesse caso, nenhum job foi gravado com tenant.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Apagar só os que não estão rodando | O que está rodando, se falhar, voltaria à fila e rodaria de novo para um tenant que não existe. |
| O worker descartar sozinho os jobs de tenants que não existem | O framework não sabe qual tabela guarda os tenants, nem o que significa "não existe" para o app. |
| Um comando `jobs discard --tenant N` na CLI do app | Útil para a operação, mas exige mudar a porta pública `JobsAdmin`. Fica para um incremento próprio; a função cobre o caso principal, que é o código que remove o tenant. |
| Conferir a coluna antes de apagar | No PostgreSQL, a consulta que falha dentro de uma transação a aborta. O erro do próprio comando já diz a causa. |

## Consequências

- Remover um tenant passa a ter um passo explícito para a fila, documentado junto do `add_job_tenant`.
- Novo código de erro `RORS-JOB-011`.

## Fora deste incremento

- `jobs discard --tenant N` na CLI do app (chegou no ADR 0397).
- Apagar as entregas de eventos e os agendamentos (`cron`), que não têm tenant.
