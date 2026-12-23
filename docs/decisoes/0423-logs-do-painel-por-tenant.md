# 0423. Logs do painel por tenant

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0410](0410-requisicoes-do-painel-por-tenant.md), [ADR 0152](0152-logs-tail.md), [ADR 0153](0153-traces-search.md), [ADR 0389](0389-tenant-da-requisicao.md), [docs/10](../10-observabilidade.md)

## Contexto

O painel `/_rors` filtra por tenant os jobs ([ADR 0401](0401-painel-de-jobs-por-tenant.md)) e as requisições ([ADR 0410](0410-requisicoes-do-painel-por-tenant.md)). O ADR 0410 deixou os logs de fora, porque as linhas de log não levavam o tenant. Quem depura o problema de um cliente via as requisições dele, mas os logs de todos misturados.

O tenant vive num valor *task-local*, aberto por `with_tenant` na camada `Tenant` e nos jobs. A camada que guarda as linhas de log é uma camada do `tracing`, e o `tracing` chama a camada na mesma task que emitiu o evento. Então, no momento do evento, o escopo de tenant da action está visível, sem marca na resposta como a do ADR 0410.

## Decisão

1. **Cada linha guardada leva `tenant`** quando foi emitida no escopo de um tenant (`TenantScope::One`). Fora de escopo, ou em `across_tenants`, o campo fica ausente.
2. **`?tenant=<id>` em `/_rors/api/logs`** mostra só as linhas do tenant, com o campo `tenant` no JSON. Como nas requisições, um valor que não é inteiro positivo dá `error` com a lista vazia, nunca a lista de todos.
3. **Na página**, o mesmo `?tenant=` de `/_rors` filtra também a seção Logs, que vira "Logs do tenant N" com o link de volta a todas. A coluna Tenant aparece quando alguma linha o tem, e cada tenant leva ao filtro.
4. **O `logs_tail` do MCP ganha `tenant`.** O filtro fica na CLI e lê o campo da linha. Um app de uma versão sem o campo dá a lista vazia, nunca a de todos os tenants.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Juntar as linhas ao tenant pelo `request_id` das requisições guardadas | As requisições guardadas são poucas (`panel.max_requests`), e as linhas de um job não têm requisição. |
| Pôr o tenant como campo do span `request` | O span abre antes de o tenant ser resolvido, na camada mais externa. |
| Mandar `?tenant=` ao app no `logs_tail` | Um app sem o filtro devolveria as linhas de todos como se fossem do tenant pedido. |

## Consequências

- `LogLine` ganha `tenant`. A leitura do escopo custa uma consulta ao *task-local* por evento, só com o painel ligado (desenvolvimento).
- As linhas de um job com tenant também levam o campo, porque o worker roda o job em `with_tenant`.
- As linhas guardadas antes da mudança aparecem sem tenant.

## Fora deste incremento

- O `tenant` nos logs em produção (o formato JSON do `log.format`), que entra no contrato dos coletores (chegou no [ADR 0424](0424-tenant-no-log-json.md)).
