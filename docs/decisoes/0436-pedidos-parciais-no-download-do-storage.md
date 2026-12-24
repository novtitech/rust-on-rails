# 0436. Pedidos parciais (`Range`, `206`, `416`) no download do storage

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0434](0434-leitura-em-streaming-e-download-do-storage.md), [ADR 0435](0435-last-modified-no-download-do-storage.md), [ADR 0177](0177-resposta-download.md)

## Contexto

O download do storage ([ADR 0434](0434-leitura-em-streaming-e-download-do-storage.md)) envia o arquivo inteiro. Se um download grande cai no meio, o navegador ou o gerenciador de downloads recomeça do zero. A RFC 9110 (§14) prevê o pedido parcial para retomar a transferência: o cliente manda `Range: bytes=…` com o que falta, mais `If-Range` com a data que tinha, e o servidor responde `206` com o trecho e `Content-Range`. Quando o trecho começa depois do fim do arquivo, a resposta é `416`.

O `Range` vem do cliente, então é entrada não confiável a ser lida na fronteira e com limites.

## Decisão

1. **O extrator `Option<ByteRange>` no `rors-web`.** Ele lê `Range` e `If-Range` e nunca rejeita a requisição.
   - Aceita um único trecho em `bytes`, nas formas `a-b`, `a-` e `-n`, com a unidade sem diferença de maiúsculas.
   - Dá `None` para qualquer outra coisa: vários trechos, outra unidade, `a > b`, número fora de `u64`, caracteres que não são dígitos ou cabeçalho acima de 128 bytes. A RFC permite ignorar o `Range`, e assim o cliente recebe o arquivo inteiro.
   - Vários trechos ficam de fora de propósito. A resposta `multipart/byteranges` é rara, e a combinação de muitos trechos pequenos é um vetor conhecido de amplificação.
2. **`ByteRange::resolve(tamanho, data) -> RangeResolution`.** O resultado é `Full`, `Partial(a..=b)` ou `Unsatisfiable`.
   - O fim além do tamanho é cortado no último byte.
   - O começo além do fim, `-0` ou um conteúdo vazio dão `Unsatisfiable`.
   - Com `If-Range`, o trecho só vale se a data for exatamente a do arquivo. Um `ETag` ou uma data diferente dão `Full`, porque o arquivo pode ter mudado desde o pedaço que o cliente tem, e juntar pedaços de versões diferentes corromperia o download.
3. **`Download::partial`, `Download::range_not_satisfiable` e `Download::accept_ranges`.**
   - `partial` responde `206` com `Content-Range: bytes a-b/total` e o `Content-Length` do trecho.
   - `range_not_satisfiable` responde `416` com `Content-Range: bytes */total`.
   - As duas anunciam `Accept-Ranges: bytes`, e `accept_ranges()` anuncia o mesmo num `200`. Os downloads que não atendem ao `Range` continuam sem o anúncio.
4. **`Storage::download_range(&key, nome, range)`.**
   - Junta tudo: abre o arquivo, resolve o trecho com o tamanho e a data do `fstat` e posiciona a leitura no começo do trecho (`seek` no `disk`, `slice` no `memory`), sem ler o que vem antes.
   - Com `None`, a resposta é igual à de `download`, acrescida de `Accept-Ranges`. As duas formas existem porque `download` atende o caso comum sem pedir um argumento a mais, e `download_range` é a escolha de quem quer retomada. O ganho de ergonomia justifica a segunda API.
5. **Middlewares.** O `ETag` automático e o `304` só agem em `200`, e a compressão também. Assim, o `206` e o `416` passam por eles sem mudança.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Atender a vários trechos com `multipart/byteranges` | É raro no uso real, complexo e abre amplificação com muitos trechos pequenos. A RFC permite responder `200` inteiro. |
| Rejeitar `Range` inválido com `400` ou `416` | A RFC manda ignorar um `Range` inválido. Rejeitar quebraria clientes que mandam formas que não suportamos. |
| Honrar o trecho mesmo com `If-Range` diferente | O cliente juntaria bytes de duas versões do arquivo, e o resultado seria um arquivo corrompido sem nenhum aviso. |
| Tratar o `Range` num middleware para todo `Download` | O middleware não sabe posicionar a origem. Para fazer isso, teria de ler e descartar os bytes iniciais de qualquer corpo, o que custa e esconde o comportamento. Quem conhece a origem posicionável (o storage) resolve o trecho. |
| Trocar a assinatura de `download` para receber o trecho | O caso comum passaria a carregar um `None` em toda chamada. |

## Consequências

- Downloads grandes do storage podem ser retomados por navegadores e gerenciadores de downloads.
- O custo de um trecho é o `seek` mais a leitura dos bytes pedidos.
- A API pública ganha `ByteRange` e `RangeResolution`, no `rors::` e no prelude, mais três métodos do `Download` e `Storage::download_range`.

## Fora deste incremento

- `If-Range` com `ETag`, que depende do checksum por arquivo.
- Pedidos parciais no `Download::file`.
