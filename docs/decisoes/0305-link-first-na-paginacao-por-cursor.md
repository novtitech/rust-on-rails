# 0305. `rel="first"` na paginação por cursor

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0178](0178-link-da-paginacao.md), [ADR 0185](0185-link-da-paginacao-por-pagina.md), [docs/08 §8.4](../08-sistema-web.md)

## Contexto

O `PageLinks::next` põe `Link: <…&cursor=…>; rel="next"` na paginação por cursor (ADR 0178). Na paginação por número, `pages` já põe `first`, `prev`, `next` e `last` (ADR 0185). Um cliente que seguia os `next` até o fim não tinha, pelo protocolo, o caminho de volta ao começo: precisava saber que tirar o `cursor` da query dá a primeira página. O ADR 0178 deixou `rel="first"` e `rel="prev"` de fora.

## Decisão

1. **O `next` põe também `rel="first"` fora da primeira página,** antes do `next`: a mesma query, na ordem em que veio, sem o `cursor`. Sem outra query, o endereço é o caminho sozinho (`</numeros>`), sem `?`.
2. **A primeira página é a que chega sem `cursor`,** com `cursor` vazio (`?cursor=`) ou sem valor (`?cursor`). Nela não há `first`, como no `pages`, que só omite o `prev`. Um nome que começa com `cursor` (`cursorx`) não é o cursor.
3. **A última página, que não tem `next`, leva só o `first`.** Antes, ela saía sem `Link`.
4. **Sem método novo.** Toda action que já chama `links.next(..)` (também as geradas pelo `rors g api`) passa a pôr o `first` sem mudar o código. Pela RFC 8288, um cliente escolhe o `Link` pelo `rel`, e um `rel` a mais não muda o que ele já lia.
5. **A descrição do cabeçalho no OpenAPI** diz o `first` na paginação por cursor.
6. **Fora deste incremento:**
   - `rel="prev"`, porque o cursor só anda para a frente;
   - `rel="last"`, que pediria contar as linhas.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um método `first()` à parte | Toda action e todo projeto gerado precisaria mudar, e o caso comum é querer os dois |
| `first` em toda página, também na primeira | Aponta para a própria página, e o `pages` não faz isso com o `prev` |
| Tratar `?cursor=` como página seguinte | O cursor vazio não aponta para lugar nenhum; o app o lê como o começo |

## Consequências

- **Positivas:**
  - o cliente volta ao começo pelo protocolo, sem conhecer a query;
  - a paginação por cursor e a por número seguem a mesma regra: cada `rel` só quando existe.
- **Negativas:**
  - um teste de app que conferia o `Link` inteiro de uma página depois da primeira, ou a ausência dele na última, precisa incluir o `first`. O teste gerado pelo `rors g api` confere a primeira página e não muda.

## Verificação

- **Testes:**
  - `the_first_link_appears_only_after_the_first_page` (`rors-web/src/page_links.rs`) confere a primeira página sem `cursor`, vazio ou sem valor, o nome parecido e a query preservada;
  - `the_next_link_keeps_the_query_and_replaces_the_cursor` confere o `first` antes do `next`, a última página e a página única;
  - `each_page_links_to_the_next_until_the_last` (`examples/hello/tests/page_links.rs`) confere a sequência no `GET /numeros`.
- **No `hello serve`,** o `curl -D -` respondeu:
  ```text
  /numeros?limit=4          → link: </numeros?limit=4&cursor=4>; rel="next"
  /numeros?limit=4&cursor=4 → link: </numeros?limit=4>; rel="first", </numeros?limit=4&cursor=8>; rel="next"
  /numeros?cursor=8&limit=4 → link: </numeros?limit=4>; rel="first"
  ```
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - sem o `first`;
  - o `cursor` vazio tratado como página seguinte;
  - um nome que começa com `cursor` tratado como o cursor;
  - o `?` sem query;
  - o `first` depois do `next`.
