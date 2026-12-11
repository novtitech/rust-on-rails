# 0286. `trace_id` e `request_id` na raiz da linha `json`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0183](0183-traceparent.md), [ADR 0283](0283-versao-e-commit-em-todo-evento.md), [ADR 0285](0285-servico-ambiente-e-papel-em-todo-evento.md), [docs/10 §10.2](../10-observabilidade.md#102-logging-estruturado)

## Contexto

O exemplo de linha de log do docs/10 traz o `trace_id` na raiz. Hoje ele vai no span `request` (ADR 0183), junto do `request_id`. No formato `json` do `tracing-subscriber`, os campos dos spans ficam em `span` (o atual) e em `spans` (a lista, do mais externo ao mais interno). Para achar todas as linhas de uma requisição, o agregador precisava procurar dentro de dois objetos, e o caminho muda quando a action abre um span próprio.

## Decisão

1. **No formato `json`, o `trace_id` e o `request_id` sobem para a raiz da linha.** O valor vem do span mais interno que tem o campo, em `spans`; sem a lista, de `span`.
2. **O `-` não sobe.** O span `request` usa `-` quando não há `traceparent` válido ou `request_id`. Nesse caso, a raiz fica sem a chave.
3. **Os spans continuam com os campos.** Quem já filtrava por `span.trace_id` não perde nada.
4. **Uma chave que a raiz já tem não é trocada,** como os campos do processo do ADR 0283.
5. **A subida é depois da redação (ADR 0197).** Um `log.filter_fields` que esconde o campo esconde também a cópia da raiz.
6. **O formato `pretty` não muda.**
7. **Fora deste incremento:** o `span_id` do exemplo do docs/10, que só existe com os spans do OpenTelemetry.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Tirar o campo do span ao subir | Quebraria quem já filtra por `span.trace_id` e mudaria o formato sem ganho |
| Gerar um `trace_id` quando o cliente não manda o `traceparent` | É decisão do OpenTelemetry, que ainda não existe; o `request_id` já identifica a requisição |
| `span_id` igual ao `parent-id` recebido | O `parent-id` é o span do cliente, não o deste serviço; o campo mentiria |

## Consequências

- **Positivas:**
  - um filtro só, `trace_id` ou `request_id` na raiz, acha todas as linhas de uma requisição, também as dos spans da action;
  - a linha `json` chega ao exemplo do docs/10, menos o `span_id`.
- **Negativas:**
  - o valor aparece duas vezes na linha, na raiz e no span.

## Verificação

- O teste `the_trace_and_request_ids_of_the_innermost_span_go_to_the_root` (`rors-web/src/log_redaction.rs`) confere a subida, o span mais interno vencendo, o `-` que não sobe e a linha fora de span.
- O `hello serve` com `RORS__LOG__FORMAT=json` e `RORS__LOG__LEVEL=debug`, chamado com `traceparent: 00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01`, registrou (sem o `spans`):
  ```json
  {"env":"development","fields":{"latency":"1 ms","message":"finished processing request","status":200},"level":"DEBUG","request_id":"01a25f27-feef-734a-ae50-7ead979633c6","role":"serve","service":"hello","service_version":"0.4.0","span":{"method":"GET","name":"request","path":"/","request_id":"01a25f27-feef-734a-ae50-7ead979633c6","trace_id":"4bf92f3577b34da6a3ce929d0e0e4736"},"target":"tower_http::trace::on_response","timestamp":"2026-12-10T08:53:06.417340Z","trace_id":"4bf92f3577b34da6a3ce929d0e0e4736"}
  ```
