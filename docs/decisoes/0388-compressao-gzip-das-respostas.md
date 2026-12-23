# 0388. Compressão gzip das respostas (`web.compression`)

- **Status:** Proposta
- **Data:** 2026-12-12
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0062](0062-alocacoes-por-requisicao.md), [ADR 0163](0163-etag.md), [ADR 0358](0358-orcamento-medido-em-gzip.md), [docs/08 §8.2](../08-sistema-web.md#82-middleware)

## Contexto

A pilha padrão do docs/08 §8.2 tem a camada `Compression` (linha 7, "br / zstd / gzip por negociação"), que ainda não existia. Sem ela, um JSON de listagem ou uma página HTML trafegam sem compressão, a menos que haja um proxy ou CDN na frente. Em JSON e HTML o gzip costuma reduzir o tamanho de 70% a 90%.

O `flate2` já estava aprovado para o orçamento em gzip da CLI ([ADR 0358](0358-orcamento-medido-em-gzip.md)) e foi liberado também para o `rors-web`. Brotli e zstd exigiriam crates novas, não aprovadas.

## Decisão

1. **`web.compression` (padrão `true`)** comprime em gzip, no nível 6, as respostas que reúnem todas estas condições:
   - a requisição aceita gzip no `Accept-Encoding`: `gzip`, `x-gzip` ou `*` com peso maior que zero, e um `gzip;q=0` explícito vence o `*`;
   - o status é `200`;
   - o tipo é texto: `text/*` (menos `text/event-stream`), JSON, XML, JavaScript, SVG e os sufixos `+json` e `+xml`, como o problem+json;
   - o corpo tem tamanho conhecido entre 1 KiB e 8 MiB;
   - a resposta não tem `Content-Encoding` próprio nem `Cache-Control: no-transform`.

   Se o gzip não ficar menor, sai o corpo original. `false` desliga, para quando a compressão fica num proxy ou CDN.
2. **Toda resposta elegível ganha `Vary: Accept-Encoding`**, comprimida ou não, para que um cache não entregue gzip a quem não pediu.
3. **Fica na camada do prazo, logo depois do `ETag`**, sem camada própria, pelo custo por requisição ([ADR 0062](0062-alocacoes-por-requisicao.md)).
   - O `ETag` continua o do corpo sem compressão. Assim, o `If-None-Match` e o `If-Match` (`ETag::of_json`) valem igual com e sem gzip, e o `304` não muda.
   - A resposta guardada pelo `Idempotency-Key` também é a sem compressão; a repetição é comprimida conforme o pedido de quem repete.
4. **A compressão roda em `spawn_blocking`**, fora das threads que atendem as requisições. Se a tarefa falhar, a resposta sai sem compressão.
5. **Stream, SSE e `HEAD` passam intactos:** o corpo sem tamanho conhecido não é lido para a memória.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `CompressionLayer` do `tower-http` | Puxa o `async-compression` e as crates de cada algoritmo, dependências não aprovadas, e uma camada a mais por requisição. |
| Brotli e zstd além do gzip | Exigem crates novas. O gzip é aceito por todos os clientes. Fica para quando forem aprovadas. |
| `ETag` do corpo comprimido, ou `W/` no comprimido | O cliente que lê em gzip mandaria no `If-Match` uma etiqueta que o `ETag::of_json` da action nunca produz: todo `PATCH` condicional viraria `412`. |
| Desligado por padrão | A maioria dos apps não tem CDN na frente na primeira implantação, e a economia é grande. Quem tem desliga com uma chave. |

## Consequências

- **BREACH:** um corpo comprimido que reflete a entrada do usuário ao lado de um segredo pode, em teoria, vazar o segredo pelo tamanho, sob HTTPS. O CSRF do framework é por origem, sem token no HTML ([ADR 0012](0012-protecoes-http-padrao.md)), o que tira o alvo mais comum. Uma action que põe um segredo no corpo responde com `Cache-Control: no-transform`, e então não é comprimida.
- **Mesmo `ETag` nas duas formas:** a RFC 9110 recomenda etiquetas fortes diferentes por codificação. O framework não serve `Range` nessas respostas, que é onde isso importa, e o `Vary` separa as formas nos caches.
- **CPU:** o custo por requisição sobe nas respostas grandes. A compressão em `spawn_blocking` não prende o atendimento das outras requisições.

## Fora deste incremento

- Brotli e zstd, e os arquivos pré-comprimidos no build (docs/05).
- Compressão por action (`#[action(.., compress = false)]`); por enquanto, `Cache-Control: no-transform` exclui a resposta (chegou no [ADR 0406](0406-compressao-por-action.md)).
- Descompressão do corpo da requisição (`Content-Encoding` na entrada) (chegou no ADR 0408, com o gzip).
