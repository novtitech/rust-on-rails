# 0360. Eventos SSE tipados

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0293](0293-last-event-id-e-sse-sem-buffer.md), [docs/08 §8.8](../08-sistema-web.md#88-server-sent-events-sse)

## Contexto

O ADR 0293 deu ao SSE o extrator `LastEventId` e o `X-Accel-Buffering: no`. O fluxo em si continuou sendo o `Sse` do axum, que pede um `Stream` de `Result<Event, E>`. Na prática, isso obrigava o app a declarar uma crate de stream, a montar cada `Event` à mão e a lembrar do keep-alive. O `Event` do axum também entra em pânico com um `id` ou um nome que tenha quebra de linha. O `SseEvent<T>` tipado ficou fora do ADR 0293 por depender de um tipo `Stream` na API pública, e o mantenedor aprovou o `futures-core` em 2026-12-11.

## Decisão

1. **`SseEvent<T>` é um evento cujo `data` é `T` em JSON.**
   - `with_id`, `with_event` e `with_retry` preenchem os campos opcionais.
   - `data()`, `id()` e `event()` leem o que foi preenchido.
2. **`EventStream<S>` é a resposta.**
   - Aceita qualquer `S: Stream<Item = SseEvent<T>> + Send + 'static`.
   - Sai com `text/event-stream`, `Cache-Control: no-cache` e o `X-Accel-Buffering: no` do ADR 0293.
   - O keep-alive vem ligado a cada 15 s (`DEFAULT_KEEP_ALIVE`). `with_keep_alive(..)` troca o intervalo e `without_keep_alive()` o desliga.
3. **`EventStream::channel(capacidade)` dispensa a crate de stream.**
   - Devolve um `EventSender<T>` e a resposta, sobre o `mpsc` do tokio.
   - `send` espera com o canal cheio e devolve `Err(Disconnected)` quando o cliente foi embora, para quem produz parar.
   - A capacidade fica entre 1 e 1024 (`MAX_CHANNEL_CAPACITY`). O valor 0, que faria o tokio entrar em pânico, vira 1.
4. **Um evento que o protocolo não carrega encerra o fluxo ali, sem pânico.**
   - Isso vale para um `id` ou um nome com `\n`, `\r` ou `\0`, e para um `T` cujo `Serialize` falha.
   - Os eventos anteriores já foram entregues.
   - O servidor registra um aviso no log, e nada é enviado no lugar do evento.
5. **O `futures-core` entra no `rors-web`** (`default-features = false`), e a trait é reexportada como `rors::sse::Stream`.
   - `SseEvent`, `EventStream`, `EventSender` e `EventReceiver` ficam na raiz de `rors`.
   - `SseEvent` e `EventStream` também ficam no prelude.
   - O `tokio` do `rors-web` declara a feature `sync`, que antes chegava só pela unificação de features.
6. **O `web.timeout` não corta o fluxo.** Ele vale até a action devolver a resposta, e os eventos seguem depois disso.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Continuar com o `Sse` do axum | Cada app repete a montagem do `Event`, o keep-alive e uma crate de stream, e um `id` errado derruba a tarefa com pânico |
| `futures-util` ou `tokio-stream` | O canal do tokio e um `Stream` próprio de poucas linhas bastam; a trait é tudo o que a API pública precisa |
| Recusar o `id` inválido no `with_id` (`Result`) | Deixa a produção de eventos verbosa; o id quase sempre é um número ou um identificador gerado pelo app |
| Pular o evento inválido e seguir | O cliente perderia um evento sem saber; encerrar faz o `EventSource` reconectar com o último `id` bom |

## Consequências

- **Positivas:**
  - uma action devolve eventos tipados sem dependência nova no app;
  - o cliente que desconecta é percebido no `send`.
- **Negativas e riscos:**
  - o `Stream` do `futures-core` vira parte da API pública: uma versão 0.4 da crate seria mudança incompatível;
  - cada `EventStream` aloca um `Box` para o stream.
- **Migração e compatibilidade:**
  - aditiva: o `Sse` do axum continua disponível em `rors::axum`;
  - o `futures-core` já estava na árvore pelo axum, então não entra crate nova.

## Verificação

- **Testes unitários em `crates/rors-web/src/sse.rs`:**
  - `typed_events_carry_json_data_id_name_and_retry`;
  - `an_event_the_protocol_cannot_carry_ends_the_stream_there`, com `\n` no `id`, `\0` no `id`, `\r` no nome e um `T` que o JSON não representa;
  - `the_channel_clamps_its_capacity_and_reports_a_gone_client`;
  - `the_keep_alive_is_on_by_default_and_can_be_changed_or_turned_off`.
- **Teste de ponta a ponta em `examples/hello/tests/sse.rs`:** `an_action_streams_typed_events_past_the_request_timeout_and_resumes_after_the_last_id`. Uma `#[action]` envia três eventos depois do `web.timeout` e retoma pelo `Last-Event-ID`.
- **`cargo deny check`:** passa sem mudança no `deny.toml`.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - sem a validação de quebra de linha;
  - com o keep-alive desligado por padrão;
  - sem o limite da capacidade;
  - com o `data` vazio quando a serialização falha;
  - com o `id` ignorado.

## Fora deste incremento

- O `useEventSource` gerado pelo `rors contracts`.
- O `text/event-stream` e o esquema de `T` no OpenAPI.
- A fonte durável `ctx.events()` com retomada.
- O `#[bridge(live)]`.
