# 0363. Resposta com o corpo gerado aos poucos

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0206](0206-download-de-arquivo.md), [ADR 0360](0360-eventos-sse-tipados.md), [docs/08 §8.3](../08-sistema-web.md)

## Contexto

A tabela de respostas do docs/08 prevê o `Stream<S>`, "um corpo gerado aos poucos, que não é um arquivo": um relatório em CSV montado linha a linha, uma exportação grande, uma resposta de LLM em NDJSON. O `Download::file` (ADR 0206) só serve para arquivos em disco. A action não tinha como devolver um corpo em fluxo sem uma crate de stream, e um erro no meio de um corpo assim é fácil de esconder: se o produtor para e o corpo termina normalmente, o cliente recebe um arquivo truncado que parece inteiro. O `futures-core` foi aprovado em 2026-12-11 (ADR 0360).

## Decisão

1. **A resposta é `StreamBody<S>`, não `Stream<S>`.** O nome `Stream` já é a trait `rors::sse::Stream`.
   - `StreamBody::new(stream)` aceita qualquer `S: Stream<Item = Result<B, StreamAborted>>`, com `B` em `Bytes`, `Vec<u8>`, `String` ou `&'static str`.
   - A resposta é `200` com `application/octet-stream` (`.content_type(..)` troca; um valor inválido é `500`) e `Cache-Control: no-store`, sem `Content-Length` e sem o `ETag` automático.
2. **Um `Err` corta a conexão sem o fim do corpo.** No HTTP/1.1, falta o último pedaço do `chunked`, então o cliente percebe a resposta incompleta. O motivo vai para o log `rors.stream`, nunca para o cliente.
3. **`StreamBody::channel(capacidade)` dispensa a crate de stream.**
   - Devolve um `ChunkSender` e a resposta, sobre o `mpsc` do tokio, com a capacidade entre 1 e 1024.
   - `send(..)` espera com o canal cheio e devolve `Err(ClientGone)` quando o cliente foi embora.
   - **O corpo só termina bem com `finish()`.** O emissor descartado sem ele, ou o `abort(motivo)`, corta a resposta. Um pânico ou um `?` no meio da produção nunca parece um download completo.
   - O fim é uma marca compartilhada (`AtomicBool`), gravada antes de o emissor sair, e não um item no canal. Com o canal cheio, o fim não se perde.
4. **`StreamBody::ndjson(stream)` grava cada valor em JSON numa linha** (`application/x-ndjson`). Um valor que não serializa corta a resposta ali.
5. **O `web.timeout` vale até a action devolver a resposta**, como no SSE. O corpo segue depois disso.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| O nome `Stream<S>` do docs/08 | Colide com a trait `Stream`, que a action também importa |
| Terminar o corpo quando o emissor some | Um erro no meio vira um arquivo truncado que parece inteiro |
| O fim como um item no canal (`try_send`) | Com o canal cheio, o item não entra, e a resposta completa seria cortada |
| `Content-Disposition` e nome de arquivo no `StreamBody` | O `Download` já cuida disso para arquivos; fica para quando um caso pedir |

## Consequências

- **Positivas:**
  - exportações e respostas longas saem sem ocupar a memória com o corpo inteiro;
  - o corte no meio é visível ao cliente.
- **Negativas e riscos:**
  - sem `Content-Length`, o cliente não sabe o tamanho de antemão;
  - quem esquece o `finish()` vê a resposta cortada: o erro aparece no primeiro teste.
- **Migração e compatibilidade:**
  - aditiva: `StreamBody`, `ChunkSender`, `ChunkReceiver` e o módulo `rors::stream` são novos;
  - o docs/08 troca `Stream<S>` por `StreamBody<S>` na tabela.

## Verificação

- **Testes unitários em `crates/rors-web/src/stream_body.rs`:**
  - `a_finished_channel_delivers_every_chunk_and_ends_the_body`, com o canal cheio antes do `finish`;
  - `a_sender_dropped_or_aborted_without_finish_cuts_the_body`;
  - `the_sender_learns_when_the_client_is_gone`;
  - `ndjson_writes_one_json_value_per_line_and_cuts_on_a_value_it_cannot_write`;
  - `a_content_type_that_does_not_fit_a_header_is_a_500`.
- **Teste de ponta a ponta em `examples/hello/tests/stream_body.rs`:** uma `#[action]` envia um CSV depois do `web.timeout`, sem `Content-Length` nem `ETag`.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o `finish` sem a marca;
  - o fechamento sempre tratado como fim normal;
  - o NDJSON sem a quebra de linha;
  - sem o `no-store`;
  - sem o limite da capacidade.

## Fora deste incremento

- O nome de arquivo (`Content-Disposition`) num corpo em fluxo (chegou no [ADR 0364](0364-anexo-no-corpo-em-fluxo.md)).
- A compressão do corpo em fluxo.
