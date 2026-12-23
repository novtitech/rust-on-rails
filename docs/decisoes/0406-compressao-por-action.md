# 0406. `#[action(.., compress = false)]`: a action que não quer gzip

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0388](0388-compressao-gzip-das-respostas.md), [ADR 0140](0140-timeout-por-action.md), [ADR 0334](0334-depreciacao-por-action.md), [docs/08](../08-sistema-web.md)

## Contexto

O `web.compression` comprime em gzip as respostas de texto elegíveis do app inteiro ([ADR 0388](0388-compressao-gzip-das-respostas.md)). Para tirar uma action, havia só o `Cache-Control: no-transform` na resposta. Esse cabeçalho também pede a todo cache e proxy do caminho que não mexam no corpo. Além disso, cada caminho da action precisava lembrar de pô-lo, inclusive as respostas de erro.

Os casos que pedem uma action sem compressão:
- **BREACH:** uma resposta que reflete a entrada do usuário ao lado de um segredo, como um token mostrado uma vez;
- **CPU:** uma rota quente que um proxy na frente já comprime;
- **Cliente:** um cliente que trata mal o gzip numa rota específica.

## Decisão

1. **`#[action(GET "/..", compress = false)]`** tira a action da compressão. Todas as respostas dela saem sem gzip, inclusive as de erro, mesmo com `web.compression` ligada, e sem `Vary: Accept-Encoding`, como as não elegíveis.
2. **Só `false` é aceito.** `compress = true` é o padrão e não se declara: a macro recusa, dizendo isso. Um valor que não é booleano e a repetição também são erro de compilação.
3. **A marca vai nas extensões da resposta.** Uma camada só na rota da action, a mesma forma do `body_limit` e da depreciação por action ([ADR 0334](0334-depreciacao-por-action.md)), põe a marca. A compressão, que vive na camada do prazo, pula a resposta marcada. Não há tabela por rota nem custo nas outras actions.
4. **O `rors routes --json` mostra `"compress": false`** na action que o declara. O campo fica ausente nas demais.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Continuar só com `Cache-Control: no-transform` | O cabeçalho muda o comportamento dos caches e proxies no caminho, não só o do app, e cada resposta da action precisa lembrar dele. |
| Uma tabela de rotas sem compressão, como a dos prazos ([ADR 0140](0140-timeout-por-action.md)) | Uma busca por requisição em todas as actions, para um caso raro. A marca na resposta custa só na action que a declara. |
| `compress = true` aceito e ignorado | Duas formas de escrever o padrão. A recusa ensina que é o padrão. |

## Consequências

- `ActionDef` ganha `compress` (preenchido pela macro) e `RouteInfo` também. Os dois são construídos pelo framework; `RouteInfo` é `#[non_exhaustive]`.
- O `Cache-Control: no-transform` continua valendo para quem quer também que os proxies não comprimam.

## Fora deste incremento

- Brotli e zstd, e os arquivos pré-comprimidos no build.
- A descompressão do corpo da requisição (chegou no ADR 0408).
