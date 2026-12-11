# 0183. Propagação do `traceparent` (W3C Trace Context)

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0062](0062-alocacoes-por-requisicao.md), [docs/08](../08-sistema-web.md), [docs/10 §10.4](../10-observabilidade.md)

## Contexto

A docs/08 prevê que a camada `Trace` propague o `traceparent` do [W3C Trace Context](https://www.w3.org/TR/trace-context/), e a docs/10 prevê a propagação no HTTP de saída. Sem isso, os logs de um app atrás de um gateway ou chamado por outro serviço não se ligam ao trace de quem chamou, e a action que chama um serviço externo não tem como continuar o trace. O OpenTelemetry completo depende de crates novas, o que é uma decisão humana; o cabeçalho em si cabe no framework sem dependência nova.

## Decisão

1. **Leitura estrita da versão `00`.** O cabeçalho só é aceito como `00-<trace-id>-<parent-id>-<flags>`:
   - `trace-id` com 32 e `parent-id` com 16 dígitos hexadecimais minúsculos, `flags` com 2;
   - ids todos zero são inválidos.

   Um cabeçalho inválido é ignorado, nunca recusado.
2. **O span `request` ganha o campo `trace_id`.** Com um `traceparent` válido, o campo recebe o `trace-id` dele; sem um, recebe `-`. O valor é emprestado do cabeçalho, sem alocar, para respeitar o teto de alocações por requisição ([ADR 0062](0062-alocacoes-por-requisicao.md)).
3. **O extrator `rors::TraceContext`** dá à action:
   - `trace_id()`, `parent_id()` e `is_new()`;
   - `traceparent()`, que devolve o cabeçalho para uma chamada de saída: o mesmo `trace-id` e as mesmas flags, com um `parent-id` novo de 8 bytes do CSPRNG do sistema.

   Sem um `traceparent` válido na entrada, o extrator abre um trace novo, com `trace-id` aleatório e flags `01`, já que os logs registram toda requisição. O trace novo é gerado só quando a action pede o extrator.
4. **A chave `web.traceparent`** (padrão `true`) liga a leitura. Com `false`, o cabeçalho é ignorado nos logs e no extrator, e cada `TraceContext` abre um trace novo. O `rors explain action` mostra o estado na camada `trace`.
5. **No exemplo:** `GET /trace` (`home.trace`) no `hello` devolve o `trace_id`, o `parent_id` e o `traceparent` de saída.
6. **Fora deste incremento:**
   - os spans e a exportação OpenTelemetry;
   - o `tracestate` e o `Baggage`;
   - a propagação automática para jobs e brokers.

## Alternativas consideradas

- **Pôr o trace novo no span de toda requisição sem `traceparent`:** custaria uma alocação e uma leitura do CSPRNG por requisição, mesmo nas rotas que nunca chamam um serviço externo. O `request_id` já identifica a requisição nos logs.
- **Recusar um `traceparent` malformado com `400`:** a especificação manda ignorá-lo e abrir um trace novo. Recusar quebraria clientes por causa de um cabeçalho de observabilidade.
- **Adotar `opentelemetry` agora:** exige crates novas, uma decisão humana. O formato do cabeçalho é o mesmo, então a troca futura não muda o que o app vê.

## Consequências

- **Positivas:** os logs de uma requisição se ligam ao trace de quem chamou, e a action passa o trace adiante numa linha.
- **Negativas:** a action leva o `traceparent` à mão nas chamadas de saída até existir um cliente HTTP do framework.
