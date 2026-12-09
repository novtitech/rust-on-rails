# 0184. O extrator `Headers`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0173](0173-cookies.md), [ADR 0174](0174-extrator-idempotency-key.md), [docs/08](../08-sistema-web.md), [docs/09](../09-seguranca.md)

## Contexto

A docs/08 lista o `Headers` entre os extratores de contexto da requisição. O `HeaderMap` do Axum já chega à action, mas obriga cada uma a converter o valor para texto à mão com `to_str()` e tratar o erro. O `Debug` dele também mostra tudo, inclusive o `Authorization` e o `Cookie`, então um `tracing::debug!(?headers)` grava o token da sessão no log ([A09](https://owasp.org/Top10/2025/)).

## Decisão

1. **O extrator `rors::Headers`** guarda os cabeçalhos da requisição e nunca recusa a requisição.
2. **Leitura como texto:**
   - `get(nome)` dá o primeiro valor;
   - `get_all(nome)` dá todos os valores, na ordem de chegada;
   - `contains(nome)` diz se o cabeçalho veio, com qualquer valor.

   O nome não diferencia maiúsculas. Um valor fora do ASCII visível conta como ausente em `get` e `get_all`, e um nome inválido também, sem pânico.
3. **O `Debug` esconde credenciais.** Ele mostra os nomes e os valores, com `[oculto]` no lugar dos valores de `Authorization`, `Proxy-Authorization`, `Cookie` e `X-Api-Key`. É a mesma lista que o limitador de requisições já usava para não guardar segredos em claro, agora num lugar só.
4. **No exemplo:** `GET /cabecalhos` (`home.headers`) no `hello` devolve o `User-Agent`, os `X-Tag` e se veio `Authorization`.

## Alternativas consideradas

- **Só reexportar o `HeaderMap`:** mantém a conversão à mão em toda action e o `Debug` que vaza credenciais.
- **Um extrator por cabeçalho tipado, como o `TypedHeader` do `axum-extra`:** exige uma dependência nova, uma decisão humana. Os cabeçalhos com regra própria já têm extratores dedicados (`BearerToken`, `IfMatch`, `IdempotencyKey`, `Accept`, `TraceContext`).
- **Recusar a requisição com um valor que não é texto:** um cabeçalho que a action nem lê derrubaria a rota. Tratar como ausente deixa a decisão para a action.

## Consequências

- **Positivas:** ler um cabeçalho é uma linha, e um log com `?headers` não vaza credenciais.
- **Negativas:** o extrator copia o `HeaderMap`, uma alocação só nas actions que o usam. Um valor com bytes UTF-8 legítimos (raro em cabeçalhos) não é lido como texto.
