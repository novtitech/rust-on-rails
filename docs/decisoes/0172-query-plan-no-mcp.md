# 0172. Plano das consultas em JSON e no MCP (`query_plan`)

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0171](0171-plano-no-painel.md), [ADR 0153](0153-traces-search.md), [docs/14 §14.5](../14-ia-nativa.md)

## Contexto

O [ADR 0171](0171-plano-no-painel.md) pôs o plano de cada consulta gravada no painel `/_rors`, em HTML, e deixou de fora o JSON e o MCP. Um agente que acha uma requisição lenta com `traces_search` ou `requests_recent` não tinha como pedir o plano das consultas dela.

## Decisão

1. **`GET /_rors/api/plan?request=<id>&query=<n>`:** o mesmo plano em JSON (`request`, `query`, `sql`, `plan` e `error`). Valem as regras do painel e do ADR 0171:
   - só o SQL que o painel gravou chega ao `EXPLAIN`;
   - um plano que o banco recusou é `200`, com `plan: null` e o `error`, porque a consulta existe e o problema é dela;
   - `404` se a requisição saiu do painel e `400` sem os parâmetros.
2. **Ferramenta MCP `query_plan`** (`request` obrigatório, `query` com padrão `0`):
   - lê `<panel.path>/api/plan` do app em `rors server`, como `logs_tail` e `traces_search`: só em `127.0.0.1`, na porta de `server.port`;
   - `request` é o `id` de `requests_recent`, e `query` é a posição da consulta na lista da requisição;
   - a saída vem marcada como `untrusted_data`, e um `404` vira uma mensagem que aponta para `requests_recent`;
   - é somente leitura e não roda código do projeto.
3. **O leitor HTTP do MCP** passou a devolver o status, e não só "200 ou erro", para que cada ferramenta explique o próprio `404`.

## Alternativas consideradas

- **Pôr o plano em toda consulta do `/_rors/api/requests`:** um `EXPLAIN` por consulta a cada leitura da lista, pago mesmo por quem só quer a lista.
- **Rodar o `EXPLAIN` pelo `db_query`:** ele só aceita `SELECT`/`WITH`, e o agente teria de copiar o SQL, com o risco de alterá-lo.

## Consequências

- **Positivas:** de `traces_search` ao plano da consulta lenta sem sair do MCP.
- **Negativas:** o plano depende de a requisição ainda estar no painel (`panel.max_requests`).
