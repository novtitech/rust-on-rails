# 0204. Trace de cada requisição no painel `/_rors`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0035](0035-painel-de-desenvolvimento.md), [ADR 0152](0152-logs-tail.md), [ADR 0153](0153-traces-search.md), [ADR 0171](0171-plano-no-painel.md), [docs/10 §10.10](../10-observabilidade.md#1010-painel-de-desenvolvimento-_rors)

## Contexto

O painel mostra as requisições recentes com as consultas de cada uma e, numa seção à parte, as últimas linhas de log. Desde a ADR 0153, cada linha emitida dentro de uma requisição traz o `request_id`, e o `traces_search` do MCP junta as duas coisas para o agente. No navegador, a pessoa ainda precisava procurar à mão, entre centenas de linhas, as que eram da requisição com erro. A docs/10 §10.10 registrava os traces no painel como planejados.

## Decisão

1. **`<panel.path>/trace?request_id=<id>`** mostra, para o id:
   - as requisições com ele (normalmente uma), com status, duração e as consultas, com o link do plano de cada uma (ADR 0171);
   - as linhas de log emitidas durante elas.

   Tudo aparece na ordem em que aconteceu. **`<panel.path>/api/trace?request_id=<id>`** dá o mesmo em JSON (`request_id`, `requests`, `logs`), para agentes e scripts.
2. **Link na lista de requisições:** o `request_id` de cada linha leva ao trace.
3. **Formato do id:** até 128 caracteres entre letras, dígitos, `.`, `_`, `:` e `-`.
   - Os ids gerados pelo framework passam.
   - Um id enviado pelo cliente fora desse formato aparece escapado e sem link.
   - Pedir o trace com ele é `400`.

   Assim, o id vai na URL sem codificação e nunca monta HTML.
4. **Janela:** é a do painel, `panel.max_requests` requisições e 500 linhas de log. Se a requisição já saiu da lista, mas os logs dela ainda estão guardados, o trace mostra só os logs. Se nada tem o id, a resposta é `404`.
5. **As mesmas travas do painel:** só em `development` e `test`, só de conexão direta do loopback (fora dela, `404`), só `GET` e `HEAD`, `Cache-Control: no-store` e o `<style>` com o nonce da CSP.

## Alternativas consideradas

- **Filtrar a seção de logs da página principal por `?request_id=`:** misturaria o filtro com a lista geral e não mostraria as consultas ao lado dos logs.
- **Guardar spans com tempos (a árvore do trace):** é o que o OTLP trará. Por enquanto, a requisição, as consultas e os logs já respondem "o que aconteceu nesta requisição" sem custo de memória por span.
- **Aceitar qualquer id e codificá-lo na URL:** um id do cliente com caracteres arbitrários exigiria codificar e decodificar em dois lugares, para um caso que o framework não gera.

## Consequências

- Do `x-request-id` de uma resposta com erro, a pessoa chega aos logs e às consultas daquela requisição num clique, como o agente já chegava pelo `traces_search`.
- Os eventos de domínio no painel continuam planejados.
