# 0293. `LastEventId` e SSE sem buffer no proxy

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/08 §8.8](../08-sistema-web.md#88-server-sent-events-sse), [ADR 0174](0174-extrator-idempotency-key.md), [ADR 0012](0012-protecoes-http-padrao.md)

## Contexto

O docs/08 §8.8 planeja o SSE com eventos tipados (`SseEvent<T>`), retomada pelo `Last-Event-ID`, o cabeçalho anti-buffering `X-Accel-Buffering: no` e a fonte de eventos `ctx.events()`. O axum já traz o `Sse`, que o app alcança por `rors::axum::response::sse`, com o `Content-Type: text/event-stream` e o `Cache-Control: no-cache`. Faltavam duas peças que não dependem de nenhuma crate nova:

- a leitura do `Last-Event-ID`, que o `EventSource` envia ao reconectar e que vem do cliente;
- o `X-Accel-Buffering: no`, sem o qual um nginx na frente guarda os eventos até encher o buffer.

O resto do §8.8 (o tipo do fluxo, a fonte durável, o `useEventSource` no TypeScript e o `#[bridge(live)]`) precisa de um tipo `Stream` na API do framework, e uma dependência nova é decisão humana.

## Decisão

1. **O extrator `rors::LastEventId`** lê o cabeçalho `Last-Event-ID`:
   - `as_str()` dá o valor, ou `None` sem o cabeçalho ou com ele vazio (o vazio, no protocolo, apaga o último id);
   - um valor com mais de `MAX_LAST_EVENT_ID_BYTES` (256) bytes, ou fora do ASCII visível e do espaço (a tabulação também), é recusado com `400` (`RORS-WEB-400`), com a mensagem que diz o limite;
   - `Option<LastEventId>` também funciona e recusa o mesmo valor inválido.
2. **Toda resposta `text/event-stream` sai com `X-Accel-Buffering: no`.** O cabeçalho entra na camada de segurança, que já passa por toda resposta. Se a action pôs outro valor, ele prevalece.
3. **Sem chave de configuração.** O cabeçalho só aparece no SSE e não muda nada para quem não tem proxy; a action desliga pondo o próprio valor.
4. **A documentação do extrator lembra que o valor vem do cliente:** a action confere que o evento pertence a quem pede antes de usá-lo.
5. **Fora deste incremento** (dependem de um tipo `Stream` na API, decisão humana):
   - `SseEvent<T>` tipado (chegou no [ADR 0360](0360-eventos-sse-tipados.md)) e o `useEventSource` gerado;
   - a fonte de eventos `ctx.events()` com retomada durável;
   - o `#[bridge(live)]`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ignorar um `Last-Event-ID` inválido, como se não viesse | A action recomeçaria o fluxo do início sem saber; o `400` mostra o erro ao cliente, como o `Idempotency-Key` (ADR 0174) |
| Uma camada própria para o `X-Accel-Buffering` | Uma camada a mais em toda requisição; a de segurança já põe os cabeçalhos de toda resposta |
| Reexportar `futures_core::Stream` e um `Sse` próprio | Dependência nova na API pública, que fica para decisão humana |

## Consequências

- **Positivas:**
  - um app com o `Sse` do axum retoma o fluxo pelo `LastEventId` e passa por um nginx sem atraso;
  - o valor do cabeçalho chega à action já limitado.
- **Negativas:**
  - o fluxo em si continua pedindo uma crate de `Stream` no app.

## Verificação

- **Testes unitários** (`rors-web/src/sse.rs`): a leitura, o vazio como `None`, a recusa do valor longo, com tabulação ou fora do ASCII, e o cabeçalho só no `text/event-stream`, sem trocar o da action.
- **Testes de ponta a ponta** (`examples/hello/tests/sse.rs`): `an_event_stream_is_marked_unbuffered_and_resumes_from_the_last_event_id` e `a_last_event_id_too_long_is_refused`.
- **Provas de falha:**
  - sem a chamada na camada de segurança, o teste de ponta a ponta falha;
  - sem o limite de tamanho, os dois testes de recusa falham;
  - com o vazio como valor, o teste unitário falha.
