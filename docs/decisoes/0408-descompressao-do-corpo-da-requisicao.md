# 0408. Descompressão do corpo da requisição (`web.request_decompression`)

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0388](0388-compressao-gzip-das-respostas.md), [ADR 0406](0406-compressao-por-action.md), [ADR 0139](0139-body-limit-por-action.md), [ADR 0167](0167-idempotency-key.md), [docs/08](../08-sistema-web.md)

## Contexto

O app comprime as respostas ([ADR 0388](0388-compressao-gzip-das-respostas.md)), mas não aceitava corpo comprimido na entrada. Um cliente de API que envia lotes grandes em gzip, com `Content-Encoding: gzip`, chegava à action com os bytes comprimidos. O `Json` então recusava o corpo como JSON inválido.

Descomprimir na entrada tem um risco conhecido, a *decompression bomb*: poucos KiB em gzip podem virar GiB na memória. O limite de corpo da action ([ADR 0139](0139-body-limit-por-action.md)) só olhava o corpo como chegou.

## Decisão

1. **`web.request_decompression`** (padrão `false`) descomprime o corpo com `Content-Encoding: gzip` (ou `x-gzip`) antes da action. O `Content-Encoding` sai da requisição e o `Content-Length` passa a ser o do corpo descomprimido.
2. **O limite de corpo da rota vale para os dois tamanhos.** O limite é o `body_limit` da action ou, sem ele, os 2 MiB dos extratores. O corpo comprimido é lido até o limite, e o descomprimido para de ser lido um byte depois dele. Acima, a resposta é `413` (`RORS-WEB-413`), sem descomprimir o resto. A memória por requisição continua limitada ao que a rota já aceitava.
3. **Só um gzip.** Outra codificação (`br`, `deflate`) e o gzip aplicado duas vezes são `415` (`RORS-WEB-415`). Um gzip corrompido é `400` (`RORS-WEB-400`). `identity` é ignorado. Vários membros gzip seguidos são aceitos, como no RFC 1952.
4. **Fica na camada do prazo, antes da idempotência e da sessão.** O hash da `Idempotency-Key`, o token CSRF do formulário e a action veem o corpo descomprimido. A descompressão conta no prazo da rota e roda fora das threads do runtime (`spawn_blocking`).
5. **A requisição sem `Content-Encoding` não paga nada**, nem com a chave ligada: o limite da rota só é consultado quando o cabeçalho existe.
6. **Desligada (o padrão), nada muda:** o corpo e o `Content-Encoding` chegam à action como vieram, para o app que já tratava a compressão por conta própria.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ligada por padrão, como a compressão das respostas | Descomprimir aumenta o trabalho que um cliente qualquer pode pedir ao servidor, e quase nenhum cliente de navegador envia corpo comprimido. Liga quem tem clientes de API que precisam. |
| `RequestDecompressionLayer` do `tower-http` | Puxa o `async-compression`, uma dependência nova, e não conhece o limite de cada action. O `flate2` já é dependência aprovada. |
| Um teto próprio de descompressão (`web.request_decompression_max`) | Duas medidas para o mesmo fim. O `body_limit` da action já diz quanto ela aceita. |
| Descomprimir na rota da action, como o `compress = false` | Ficaria por dentro da idempotência e da sessão: o hash da chave e o token do formulário veriam o corpo comprimido. |

## Consequências

- `RouteTimeouts` virou `PerRoute<T>`, reaproveitado para os limites de corpo das actions.
- Um webhook cuja assinatura é calculada sobre o corpo comprimido não confere com a chave ligada, porque a action recebe o corpo descomprimido. Os provedores comuns assinam o corpo sem compressão.
- A verificação de CSRF por `Origin` e Fetch Metadata não lê o corpo e não muda.

## Fora deste incremento

- Brotli e zstd na entrada.
- Ligar ou desligar por action (chegou no ADR 0409).
