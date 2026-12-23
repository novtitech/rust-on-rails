# 0434. Leitura em *streaming* e download de arquivos do storage

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0431](0431-armazenamento-de-arquivos.md), [ADR 0433](0433-gravacao-em-streaming-no-storage.md), [ADR 0177](0177-resposta-download.md), [ADR 0206](0206-download-de-arquivo.md)

## Contexto

O `Storage::get` do [ADR 0431](0431-armazenamento-de-arquivos.md) devolve o arquivo inteiro em `Bytes`. Servir um arquivo grande por ele carrega tudo na memória a cada download. O [ADR 0433](0433-gravacao-em-streaming-no-storage.md) resolveu o mesmo problema do lado da gravação.

A resposta `Download` do `rors-web` já tem dois construtores: `Download::new`, com o conteúdo em memória ([ADR 0177](0177-resposta-download.md)), e `Download::file`, que lê em blocos a partir de um caminho ([ADR 0206](0206-download-de-arquivo.md)). O storage, porém, não expõe caminhos: a chave é o único endereço, e um serviço remoto futuro nem terá caminho. Falta o meio de levar um conteúdo em blocos até o `Download`, com nome seguro, `Content-Length` e `Cache-Control`.

## Decisão

1. **`Storage::open(&key) -> Option<StoredFile>`.**
   - O `StoredFile` traz o tamanho (`len`) e os pedaços (`into_stream`, que devolve um `ObjectStream`, `Stream` de `Result<Bytes, io::Error>`).
   - O `disk` lê em pedaços de 64 KiB do arquivo aberto, com no máximo um pedaço na memória por vez.
   - O `memory` entrega um pedaço só, ou nenhum se o arquivo estiver vazio.
   - O limite `storage.max_object_bytes` vale como no `get`: o arquivo acima dele é recusado com `RORS-STOR-003`.
2. **O tamanho vem do arquivo aberto, e o *stream* entrega exatamente esse tamanho.**
   - O tamanho é lido com `fstat` no arquivo aberto, não com `stat` no caminho.
   - A gravação atômica nunca altera um arquivo no lugar. Por isso, um `put` na mesma chave durante a leitura troca o arquivo da chave, e a leitura continua no antigo inteiro.
   - Um arquivo encurtado por fora no meio da leitura termina em `UnexpectedEof`, nunca em sucesso com menos bytes. No HTTP, isso encerra a conexão em vez de entregar um arquivo truncado como se estivesse completo.
3. **`Download::stream(nome, len, stream)` no `rors-web`.**
   - Envia qualquer `Stream<Item = Result<Bytes, E>> + Send + 'static` com `Content-Length: len`.
   - O nome passa pela mesma limpeza dos outros construtores, e os padrões (`no-store`, `application/octet-stream`) são os mesmos.
   - É genérico porque o mesmo caso aparece fora do storage: conteúdo gerado em blocos com tamanho conhecido.
4. **`Storage::download(&key, nome) -> Result<Download, AppError>`.**
   - É o caminho óbvio na action: `ctx.storage().download(&key, &report.file_name).await`.
   - A chave inexistente vira `404`.
   - Falha do serviço ou arquivo acima do limite vira `500`, e o `RORS-STOR-*` vai para o log, não para a resposta.
   - O `rors-storage` passa a depender do `rors-web`, como o `rors-i18n` e o `rors-webhooks`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Expor o caminho do arquivo e usar `Download::file` | Quebra a regra de que a chave é o único endereço e não funciona com serviço remoto. |
| `tokio-util::ReaderStream` | É uma crate nova para um laço de `poll_read` de poucas linhas. |
| `Download::stream` sem `len`, com envio *chunked* | Sem `Content-Length`, o navegador não mostra progresso, e um corte no meio passa por fim de arquivo. Como o tamanho é conhecido, ele vai no cabeçalho. |
| `download` como função livre na fachada | Seria uma segunda forma de chegar ao mesmo resultado. Como método do `Storage`, aparece no autocompletar de `ctx.storage()`. |
| Sem limite no `open`, já que o *streaming* não pressiona a memória | O limite também é a fronteira do que o app aceita guardar. Mantê-lo igual ao do `get` evita que as duas leituras deem respostas diferentes para o mesmo arquivo. |

## Consequências

- Servir um arquivo do storage custa memória de um pedaço por download, qualquer que seja o tamanho.
- A action continua responsável pela autorização. `download` não confere quem pode baixar, e a documentação do método mostra a policy antes da chamada.
- `Download::stream` passa a fazer parte da API pública do `rors-web`.

## Fora deste incremento

- Pedidos parciais (`Range` e `206`) para retomar downloads (chegaram no [ADR 0436](0436-pedidos-parciais-no-download-do-storage.md)).
- `ETag` e `Last-Modified` no download do storage. O `Last-Modified` chegou no [ADR 0435](0435-last-modified-no-download-do-storage.md); o `ETag` precisa do checksum por arquivo.
- URLs assinadas para download direto, sem passar pela action.
