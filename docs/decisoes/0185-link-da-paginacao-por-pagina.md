# 0185. O `Link` da paginação por número de página

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0178](0178-link-da-paginacao.md), [docs/08](../08-sistema-web.md)

## Contexto

O [ADR 0178](0178-link-da-paginacao.md) pôs o endereço da página seguinte no cabeçalho `Link` (RFC 8288) da paginação por cursor e deixou de fora o `Link` da paginação por offset (`Paginated`, `?page=`), além de `rel="prev"` e `rel="first"`. Na paginação por número, o total de páginas é conhecido, então o cliente pode receber os quatro vizinhos sem montar o endereço à mão.

## Decisão

1. **`links.pages(page, total_pages)`** no extrator `PageLinks` põe no `Link` os elementos que existem:
   - `rel="first"` e `rel="last"` quando há alguma página;
   - `rel="prev"` depois da primeira;
   - `rel="next"` antes da última.

   Uma página além da última aponta `prev` para a última, e sem linhas (`total_pages = 0`) não há `Link`.
2. **O endereço segue a regra do ADR 0178:** relativo, com o caminho e a query da requisição, trocando só o `page`. Os elementos vão num cabeçalho só, separados por `, `, e o `append` preserva outros `Link`, como o de depreciação.
3. **A assinatura recebe números, não o `Paginated`.** O `rors-web` não depende do `rors-record`, e uma paginação montada fora do query builder também serve. O uso é `links.pages(page.page, page.total_pages)`.
4. **O extrator passa a guardar a query inteira** e tira o `cursor` ou o `page` só ao montar o elemento. `next(cursor)` continua igual, e as duas formas podem se somar na mesma resposta.
5. **No exemplo:** `GET /categories` (`categories.index`) no `hello` responde com o `Link`.
6. **Fora deste incremento:**
   - `rel="prev"` na paginação por cursor, que só anda para a frente;
   - o cabeçalho no documento OpenAPI (chegou no [ADR 0187](0187-link-e-status-das-tuplas-no-openapi.md)).

## Alternativas consideradas

- **Um método que recebe o `Paginated`:** exigiria o `rors-web` depender do `rors-record`, ou um trait só para isso.
- **Um cabeçalho `Link` por elemento:** a RFC 8288 aceita os dois, mas alguns clientes só leem o primeiro cabeçalho. Um valor só com os elementos separados por vírgula é o formato mais lido (GitHub, GitLab).

## Consequências

- **Positivas:** a paginação por número ganha a navegação completa no cabeçalho, igual em toda rota.
- **Negativas:** o `Link` também traz o `per_page` e os filtros da query, então o cabeçalho cresce com a query. O teto do tamanho da URI do servidor limita esse crescimento.
