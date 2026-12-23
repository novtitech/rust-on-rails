# 0390. O tenant nos jobs (`add_job_tenant`)

- **Status:** Proposta
- **Data:** 2026-12-12
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0387](0387-multi-tenant-por-linha.md), [ADR 0389](0389-tenant-da-requisicao.md), [ADR 0045](0045-unicidade-de-jobs.md), [ADR 0080](0080-prioridade-de-jobs.md), [ADR 0346](0346-eventos-de-dominio-pela-fila-de-jobs.md), [docs/16](../16-mensageria.md)

## Contexto

Com o [ADR 0389](0389-tenant-da-requisicao.md), a action roda no escopo do tenant da requisição. Um job enfileirado ali, porém, roda no worker, em outra tarefa e sem escopo. Lá, um Record com `#[record(tenant = "..")]` falha com `RORS-DB-044`. Para contornar, o app teria de pôr o id do tenant nos dados de cada job e abrir o escopo à mão em cada `perform`.

## Decisão

1. **`rors::jobs::add_job_tenant(m)`** acrescenta à `rors_jobs` a coluna `tenant_id` (inteiro, nula), numa migration da aplicação, como a da prioridade ([ADR 0080](0080-prioridade-de-jobs.md)).
2. **O job enfileirado dentro de `with_tenant(id, ..)` grava o `id`.** Isso vale para o `enqueue` e o `enqueue_in` e para cada entrega de um evento publicado com `emit`.
   - O tenant é lido quando o futuro roda, e não quando é criado. Em `with_tenant(7, job.enqueue(&db))`, o futuro nasce antes de o escopo abrir.
   - Fora de um escopo, ou em `across_tenants`, o job não leva tenant e a coluna não é tocada. Assim, apps sem multi-tenant não precisam da migration.
3. **O worker executa o job no escopo do tenant gravado.** A tarefa própria do job não herda o escopo do worker, então o `with_tenant` envolve a tarefa. O worker confere uma vez se a tabela tem a coluna; com ela, lê o `tenant_id` do job reservado.
4. **A unicidade é por tenant:** a chave do `unique_for` ([ADR 0045](0045-unicidade-de-jobs.md)) inclui o tenant. Sem isso, o job igual de outro tenant seria tratado como cópia e não entraria na fila. Sem tenant, a chave é a mesma de antes.
5. **Falha fechada:** enfileirar dentro de um escopo de tenant numa tabela sem a coluna é `RORS-JOB-010`, com a migration que corrige. O job não é gravado sem o tenant, para não rodar depois sem escopo, ou num escopo errado.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| O tenant dentro do JSON dos dados | Mistura os dados do app com os do framework e pode colidir com um campo do job. Também deixaria de ser visível e consultável na tabela, por exemplo para limpar os jobs de um tenant. |
| `RETURNING tenant_id` na própria reserva | Dobraria as quatro variantes de SQL da reserva para a tabela com e sem a coluna. A leitura separada custa uma consulta por job, só nas tabelas com a coluna. |
| Ignorar o tenant sem a coluna, com um aviso | Falha aberta: o job rodaria sem escopo e falharia mais tarde, longe da causa. |
| O tenant como parâmetro do `enqueue` | Cada chamada teria de repeti-lo, e o esquecimento voltaria a ser silencioso. O escopo já diz qual é. |

## Consequências

- Um app com multi-tenant precisa da migration antes de enfileirar dentro de uma requisição com tenant. O erro diz qual é.
- Os jobs recorrentes (`cron`) são enfileirados pelo agendador, fora de qualquer escopo, e rodam sem tenant. Um job que atravessa tenants usa `across_tenants` ou enfileira um job por tenant.
- O worker faz uma consulta a mais por job, só com a coluna.

## Fora deste incremento

- O tenant na listagem de `jobs failed` (chegou no ADR 0392) e no `jobs status` por tenant.
- Limpar os jobs pendentes de um tenant removido (chegou no ADR 0396).
