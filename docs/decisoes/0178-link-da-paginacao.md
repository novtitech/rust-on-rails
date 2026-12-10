# 0178. Cabeçalho `Link` na paginação por cursor

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0072](0072-paginacao-por-cursor.md), [ADR 0164](0164-deprecation-e-sunset.md), [docs/08 §8.4](../08-sistema-web.md)

## Contexto

A docs/08 promete a paginação por cursor "com `Link` header". O `CursorPage` já devolve o `next_cursor` no corpo, mas o cliente precisa montar sozinho o endereço da página seguinte. Para isso, precisa repetir os filtros e o `limit` e trocar só o `cursor`. Clientes HTTP genéricos e agentes seguem o `Link: <…>; rel="next"` (RFC 8288) sem conhecer o formato do corpo.

## Decisão

1. **`rors::PageLinks`**, um extrator que guarda o caminho e a query da requisição, os de antes de um `nest`:
   - `links.next(page.next_cursor.as_deref())` devolve o próprio `PageLinks` com o endereço da página seguinte;
   - na resposta, como parte, acrescenta `Link: </api/v1/products?limit=20&cursor=42>; rel="next"`;
   - com `None` (a última página), não acrescenta nada.
2. **O endereço é relativo** (um URI-reference, que a RFC 8288 aceita): não depende do `Host`, que o cliente controla, nem da configuração de URL pública.
3. **A query é preservada** na ordem em que veio, menos o `cursor` anterior. O novo `cursor` vai no fim, codificado em `%XX` fora dos caracteres não reservados.
4. **`append`, não `insert`:** o prefixo depreciado também põe um `Link` ([ADR 0164](0164-deprecation-e-sunset.md)).
5. **O `rors g api` gera a lista com `PageLinks`**, também na versão com dono, e o teste gerado confere que a última página não tem `Link`.
6. **No exemplo:** `GET /numeros` (`home.numbers`) no `hello` pagina uma lista fixa.
7. **Fora deste incremento:**
   - `rel="prev"` e `rel="first"` (o `first` chegou no [ADR 0305](0305-link-first-na-paginacao-por-cursor.md));
   - o `Link` na paginação por offset (`Paginated`);
   - o cabeçalho no documento OpenAPI (chegou no [ADR 0187](0187-link-e-status-das-tuplas-no-openapi.md)).

## Alternativas consideradas

- **Pôr o `Link` sozinho em toda resposta `CursorPage`:** a resposta não conhece a requisição. Um middleware que lesse o corpo JSON custaria uma cópia em toda resposta.
- **URL absoluta com o `Host`:** um `Host` forjado viraria um link para outro domínio. Uma URL pública configurada só seria necessária para clientes que não resolvem endereços relativos.

## Consequências

- **Positivas:** a página seguinte é descoberta pelo protocolo, sem conhecer o corpo.
- **Negativas:** a action precisa receber `PageLinks` e devolvê-lo na tupla. O gerador já faz isso.
