# 0433. `Storage::put_stream`: gravação em *streaming* com limite por pedaço

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0431](0431-armazenamento-de-arquivos.md), [ADR 0432](0432-limpeza-das-sobras-do-storage.md)

## Contexto

O `Storage::put` do [ADR 0431](0431-armazenamento-de-arquivos.md) recebe o arquivo inteiro em `Bytes`. Para guardar o corpo de uma requisição, a action precisa primeiro juntar tudo na memória. Com o limite padrão de 25 MiB e várias requisições simultâneas, isso vira pressão de memória. A faixa de `storage.max_object_bytes` vai até 5 GiB, e com esses valores o uso de memória fica inviável.

O corpo de uma requisição no axum já é um `Stream` de pedaços (`Body::into_data_stream()`), e o trait `Stream` vem do `futures-core`, dependência já aprovada.

## Decisão

1. **`put_stream(&key, chunks)`.** O `chunks` é qualquer `Stream<Item = Result<Bytes, E>> + Send`, com `E: Into<Box<dyn Error + Send + Sync>>`, e o retorno é o tamanho gravado.
   - No `disk`, cada pedaço vai direto para o arquivo temporário. O `memory` junta os pedaços, porque guarda tudo em memória de qualquer forma.
   - O consumo usa `std::future::poll_fn` sobre o `Stream`, sem trazer `futures-util`.
2. **O limite é conferido a cada pedaço.** Quando o total passa de `storage.max_object_bytes`, a leitura para naquele pedaço e o erro é `RORS-STOR-003`, com o que já tinha chegado. A mensagem do `RORS-STOR-003` passou a dizer "passa de ... nada foi gravado", o que vale para os três casos: `put`, `put_stream` e `get`.
3. **A gravação é atômica, como a do `put`.** O arquivo só passa a existir em `key` no `commit`, que renomeia o temporário. Se a gravação parar no meio, o arquivo anterior em `key` continua intacto.
4. **O temporário sai quando a gravação não chega ao fim.** Uma guarda (`Drop`) apaga o arquivo de `.rors-tmp/` em todos estes casos:
   - erro de disco;
   - limite estourado;
   - origem que falhou;
   - *future* descartado no meio, por timeout da action ou cliente que saiu.

   A remoção roda em `spawn_blocking`, para não bloquear o runtime. Fora de um runtime Tokio, a sobra fica para a limpeza do boot ([ADR 0432](0432-limpeza-das-sobras-do-storage.md)). O `put` passou a usar o mesmo caminho (`begin`, `write` e `commit`).
5. **A origem que falha recebe um código novo, `RORS-STOR-006`.** O caso típico é o cliente que desconecta no meio do upload. A mensagem não traz o erro da origem, que pode ter detalhes internos como endereço ou caminho. Esse erro fica em `Error::source`, para o log.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Receber `impl AsyncRead` | O corpo do axum é um `Stream` de `Bytes`, e convertê-lo exigiria `tokio-util`. Já o `Stream` cobre o corpo diretamente e também outras origens. |
| Usar `futures-util` (`StreamExt::next`) | Seria uma crate nova para uma única chamada, e o `poll_fn` da biblioteca padrão resolve. |
| Reusar `RORS-STOR-004` para a origem que falha | O 004 é falha do serviço de arquivos, como disco ou permissão, e a ação é outra: conferir o disco. Já a origem que falha pede outra ação, que é reenviar. |
| Apagar o temporário com `std::fs` direto no `Drop` | É I/O síncrono dentro de código assíncrono, o que bloqueia o worker do runtime. |
| Gravar direto no destino durante o *streaming* | Um upload interrompido deixaria o arquivo truncado em `key` e destruiria o anterior. |

## Consequências

- O corpo de uma requisição vai para o disco com memória limitada ao pedaço da vez, e o limite protege o disco.
- Quem escreve a action liga `Body::into_data_stream()` ao `put_stream`. O limite de corpo do servidor continua valendo antes disso, então o menor dos dois limites decide.
- O `disk` não faz `fsync`, como no [ADR 0431](0431-armazenamento-de-arquivos.md).

## Fora deste incremento

- Leitura em *streaming*, para download de arquivo grande (chegou no [ADR 0434](0434-leitura-em-streaming-e-download-do-storage.md)).
- Extrator de upload multipart, que depende de aprovação do crate `multer` (chegou no [ADR 0438](0438-upload-multipart.md)).
- Checksum calculado durante a gravação.
