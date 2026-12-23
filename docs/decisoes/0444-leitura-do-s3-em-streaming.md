# 0444. Leitura do `s3` em *streaming*, com o `Range` pedido ao bucket

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0443](0443-servico-s3.md), [ADR 0434](0434-leitura-em-streaming-e-download-do-storage.md), [ADR 0436](0436-pedidos-parciais-no-download-do-storage.md)

## Contexto

Na primeira versão do serviço `s3` ([ADR 0443](0443-servico-s3.md)), o `Storage::open` lia o objeto inteiro do bucket para a memória, até `storage.max_object_bytes`, antes de servir o download. Com isso:

- cada download ocupava a memória do arquivo inteiro enquanto durava;
- o `download_range` baixava o objeto inteiro do bucket para responder um trecho;
- o primeiro byte só saía depois do último chegar.

O `disk` já lê aos pedaços e posiciona o arquivo no começo do trecho ([ADR 0434](0434-leitura-em-streaming-e-download-do-storage.md), [ADR 0436](0436-pedidos-parciais-no-download-do-storage.md)). O `s3` deveria se comportar do mesmo jeito.

## Decisão

1. **`open` faz só um `HEAD`.**
   - O `HEAD` devolve o tamanho (`Content-Length`), a data (`Last-Modified`) e a versão (`ETag`).
   - Um objeto acima de `storage.max_object_bytes` é recusado ali mesmo (`RORS-STOR-003`), sem baixar nada.
   - O `StoredFile` devolvido ainda não pediu o corpo.
2. **O `GET` sai na primeira leitura, e o corpo chega aos pedaços em que vem da rede** (`hyper::body::Incoming`), sem ser juntado.
   - `into_stream` pede o objeto inteiro (`200`).
   - `into_range(a..=b)` pede só o trecho, com `Range: bytes=a-b`, e exige `206`. Assim o `download_range` não baixa o resto do objeto.
3. **O `GET` leva `If-Match` com o `ETag` do `HEAD`.**
   - Se o objeto foi gravado de novo entre os dois, o bucket responde `412`, e a leitura falha com `Interrupted`.
   - Sem essa conferência, a resposta juntaria o tamanho e o `Last-Modified` de uma versão com os bytes de outra.
4. **Um corpo diferente do tamanho anunciado é erro.**
   - Se o corpo termina antes do tamanho, a leitura falha com `UnexpectedEof`, nunca com sucesso e menos bytes.
   - Se passa do tamanho, falha com `InvalidData`.
5. **Prazos.**
   - O `storage.s3.timeout` vale do começo da conexão até os cabeçalhos do `GET`.
   - Durante o corpo, o mesmo valor vira um prazo de inatividade: ele recomeça a cada pedaço, e um bucket parado no meio do corpo encerra a leitura com `TimedOut`. Um download longo e ativo não é cortado.
   - Um teto de 6 horas por conexão solta uma leitura esquecida.
   - Descartar o `StoredFile` ou o *stream* (o cliente que desiste do download) fecha a conexão com o bucket.
6. **Escopo.** O `Storage::get`, que devolve o arquivo inteiro como `Bytes`, continua lendo com o prazo da operação inteira. O aviso de memória do boot passa a falar das gravações e do `get`, não mais dos downloads.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Fazer o `GET` já no `open` | Um `download_range` com `If-Range` desatualizado ou um `416` pediria o objeto inteiro para nada. Com o `HEAD` primeiro, o trecho certo é decidido antes de o corpo ser pedido. |
| `GET` sem `If-Match` | Uma gravação entre o `HEAD` e o `GET` serviria a versão nova com o tamanho e a data da antiga, e o navegador juntaria trechos de versões diferentes ao retomar o download. |
| Manter o prazo total da operação também no corpo | Um download grande por uma rede lenta seria cortado no meio mesmo estando ativo. O prazo de inatividade corta só o bucket que parou. |
| Servir o corpo curto como estava | A resposta já anunciou o `Content-Length`; terminar com menos bytes e sucesso deixaria o cliente com um arquivo corrompido sem aviso. |

## Consequências

- Um download do `s3` ocupa a memória de um pedaço da rede, não a do arquivo, e começa a sair assim que o bucket responde.
- Um pedido parcial (retomar um vídeo ou um download) busca no bucket só o trecho.
- Cada download faz duas requisições ao bucket (`HEAD` e `GET`), ambas assinadas. O `HEAD` é a mesma consulta que o `exists` já fazia.
- O bucket falso dos testes passa a responder `ETag`, `Range` (`206`) e `If-Match` (`412`). Os testes cobrem:
  - a leitura aos pedaços, com só o `HEAD` antes da primeira leitura;
  - o `Range` enviado ao bucket;
  - o limite conferido no `HEAD`;
  - o corpo curto;
  - a gravação entre o `HEAD` e o `GET`;
  - o bucket que para no meio do corpo.

## Fora deste incremento

- Envio em partes (*multipart upload*) para gravar sem juntar na memória (chegou no [ADR 0448](0448-envio-em-partes-do-s3.md)).
- URLs pré-assinadas para download direto do bucket (chegou no [ADR 0449](0449-urls-pre-assinadas-do-s3.md)).
- Reaproveitar conexões entre operações.
- Repetir o `GET` sozinho depois de um `412`.
