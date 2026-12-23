# 0424. O tenant na raiz de cada linha do log JSON

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0423](0423-logs-do-painel-por-tenant.md), [ADR 0286](0286-trace-e-request-id-na-raiz-do-log.md), [ADR 0285](0285-servico-ambiente-e-papel-em-todo-evento.md), [ADR 0389](0389-tenant-da-requisicao.md), [docs/10](../10-observabilidade.md)

## Contexto

O [ADR 0423](0423-logs-do-painel-por-tenant.md) passou a guardar no painel o tenant de cada linha de log, e deixou de fora os logs de produção. Num app multi-tenant em produção, o suporte que investiga o problema de um cliente busca os logs dele no coletor (Loki, Elasticsearch, CloudWatch). Sem o tenant nas linhas, a busca depende de o código lembrar de pôr o id em cada `tracing::info!`, e as linhas do framework nunca o têm.

O formato `json` já completa cada linha, depois de formatada, com os campos do processo ([ADR 0285](0285-servico-ambiente-e-papel-em-todo-evento.md)) e com o `trace_id` e o `request_id` ([ADR 0286](0286-trace-e-request-id-na-raiz-do-log.md)). A formatação roda na task que emitiu o evento, onde o escopo de tenant está visível.

## Decisão

1. **No formato `json`, cada linha emitida no escopo de um tenant leva `tenant` na raiz**, com o id numérico. Fora de escopo, ou em `across_tenants`, a chave fica ausente.
2. **Vale para as actions e para os jobs.** A camada `Tenant` abre o escopo na requisição, e o worker roda o job com tenant em `with_tenant`.
3. **A raiz não é trocada.** Um campo `tenant` do evento fica em `fields`, como os outros campos, e uma chave que a raiz já tenha não é sobrescrita, a mesma regra dos campos de correlação.
4. **O `pretty` não muda.** Ele é o formato do desenvolvimento, em que o painel já mostra e filtra o tenant (ADR 0423).
5. **Sem chave de configuração.** É um campo de correlação como o `request_id`: um número escolhido pelo app, não um dado pessoal nem um segredo. Quem não usa `.tenant::<T>()` não vê a chave.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um span `tenant` aberto pela camada `Tenant` | O campo ficaria dentro de `spans`, não na raiz, e os jobs teriam de abrir o mesmo span. |
| Deixar o app pôr o tenant em cada evento | As linhas do framework (consultas lentas, erros, jobs) nunca o teriam. |
| `log.tenant_field = false` para desligar | Uma chave nova para um campo aditivo e sem risco. Os coletores ignoram chaves que não conhecem. |

## Consequências

- O formato JSON ganha um campo aditivo. Os coletores que validam um schema fechado precisam aceitar a chave nova.
- A leitura do escopo custa uma consulta ao *task-local* por linha formatada.

## Fora deste incremento

- O tenant como rótulo das métricas, que aumentaria a cardinalidade de cada série.
