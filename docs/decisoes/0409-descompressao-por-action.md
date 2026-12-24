# 0409. `#[action(.., decompress = true|false)]`: a descompressão de uma action só

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0408](0408-descompressao-do-corpo-da-requisicao.md), [ADR 0406](0406-compressao-por-action.md), [ADR 0139](0139-body-limit-por-action.md), [docs/08](../08-sistema-web.md)

## Contexto

O `web.request_decompression` ([ADR 0408](0408-descompressao-do-corpo-da-requisicao.md)) liga a descompressão do corpo em gzip no app inteiro. Na prática, quem precisa dela costuma ser um endpoint só, como uma importação em lote de um cliente de API. Ligar no app inteiro aumenta o trabalho que qualquer cliente pode pedir em todas as rotas.

O caso contrário também existe. Com a chave ligada, uma action pode precisar dos bytes como chegaram, como um webhook cuja assinatura é calculada sobre o corpo comprimido.

## Decisão

1. **`#[action(POST "/..", decompress = true)]`** descomprime o corpo só nessa action, com a chave desligada. **`decompress = false`** tira a action da descompressão com a chave ligada: o corpo e o `Content-Encoding` chegam como vieram.
2. **Os dois valores são aceitos**, ao contrário do `compress = false` ([ADR 0406](0406-compressao-por-action.md)): cada um tem efeito diante de um valor da chave. Um valor que não é booleano e a repetição são erro de compilação.
3. **As regras são as do [ADR 0408](0408-descompressao-do-corpo-da-requisicao.md)**: o limite de corpo da action vale para o tamanho descomprimido, outra codificação é `415` e um gzip corrompido é `400`.
4. **A pilha só olha o `Content-Encoding` quando alguma rota descomprime.** Com a chave desligada e nenhuma action com `decompress = true`, nada é montado.
5. **O `rors routes --json` mostra `"decompress"`** na action que o declara. O campo fica ausente nas demais.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só `decompress = true`, como o `compress = false` aceita um valor só | Com a chave ligada, uma action não teria como receber o corpo comprimido, como o webhook que assina esses bytes. |
| Uma lista de paths em `web.request_decompression_paths` | Separa a decisão da action, e um path renomeado deixa a lista para trás sem aviso. O atributo vai junto do código. |

## Consequências

- `ActionDef` ganha `decompress` (preenchido pela macro) e `RouteInfo` também. Os dois são construídos pelo framework; `RouteInfo` é `#[non_exhaustive]`.
- O `decompress` vale para a rota da action, como o prazo e o limite de corpo.

## Fora deste incremento

- Brotli e zstd na entrada.
