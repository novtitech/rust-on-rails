# 0410. Requisições recentes do painel por tenant

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0401](0401-painel-de-jobs-por-tenant.md), [ADR 0389](0389-tenant-da-requisicao.md), [ADR 0035](0035-painel-de-desenvolvimento.md), [docs/10](../10-observabilidade.md)

## Contexto

O painel `/_rors` já filtra os jobs por tenant ([ADR 0401](0401-painel-de-jobs-por-tenant.md)). As requisições recentes não diziam em que tenant cada uma rodou. Num app com `.tenant::<T>()` ([ADR 0389](0389-tenant-da-requisicao.md)), quem depura um problema relatado por um cliente via as requisições de todos misturadas e não tinha como separar as dele.

O painel é a camada mais externa da pilha. O tenant é resolvido lá dentro, na sessão, e vive num valor *task-local* que o painel não alcança.

## Decisão

1. **A camada `Tenant` marca a resposta** com o tenant em que a action rodou. A marca vai nas extensões da resposta, como o resumo das consultas, e o painel a lê ao guardar a requisição.
2. **Só com o painel ligado.** A marca custa uma alocação por requisição. A camada só a põe quando o painel existe, ou seja, em `development` e `test`. Em produção, nada muda.
3. **O campo `tenant`** entra em cada requisição de `/_rors/api/requests` quando ela rodou num tenant, e fica ausente quando não rodou.
4. **`?tenant=<id>`** em `/_rors/api/requests` e em `/_rors` mostra só as requisições do tenant. É o mesmo parâmetro da seção de jobs, então a página filtra as duas seções juntas. O JSON filtrado traz o campo `tenant`. Um valor que não é inteiro positivo dá `error` com a lista vazia, nunca a lista de todos, como na API de jobs.
5. **Na página**, a coluna Tenant aparece quando alguma requisição o tem, e cada tenant leva ao filtro (`/_rors?tenant=<id>#requisicoes`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ler o tenant do valor *task-local* no painel | O escopo termina antes de a resposta chegar ao painel, que está por fora da sessão. |
| A marca sempre, também em produção | Uma alocação por requisição para um dado que só o painel usa. |
| Um parâmetro próprio para as requisições (`?requests_tenant=`) | Dois filtros para a mesma pergunta: "o que aconteceu com este tenant". |

## Consequências

- `Entry` ganha `tenant` e `TenantLayer` sabe se o painel está ligado. Os dois são internos.
- As requisições guardadas antes de o app ter `.tenant::<T>()` aparecem sem tenant.

## Fora deste incremento

- Filtrar por tenant os logs do painel: as linhas de log não levam o tenant (chegou no [ADR 0423](0423-logs-do-painel-por-tenant.md)).
