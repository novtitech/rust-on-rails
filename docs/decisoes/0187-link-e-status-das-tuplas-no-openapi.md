# 0187. O `Link` e o status das respostas em tupla no OpenAPI

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0075](0075-documento-openapi.md), [ADR 0170](0170-respostas-rest.md), [ADR 0178](0178-link-da-paginacao.md), [ADR 0181](0181-quebra-de-compatibilidade-do-openapi.md), [ADR 0185](0185-link-da-paginacao-por-pagina.md)

## Contexto

Os ADRs 0178 e 0185 deixaram fora do documento OpenAPI o cabeçalho `Link` que o `PageLinks` põe na resposta. Havia também um defeito ao lado: o [ADR 0075](0075-documento-openapi.md) documenta toda resposta em tupla como `2XX`, porque `(StatusCode, Json<T>)` escolhe o status em tempo de execução. Com isso, `(PageLinks, Json<T>)`, que o `rors g api` gera na lista, e `(ETag, Json<T>)` também saíam como `2XX`, embora sempre respondam o status do corpo.

## Decisão

1. **Status da tupla:** uma tupla em que tudo antes do corpo é parte da resposta (`PageLinks`, `ETag` ou `Cookie`) tem o status do corpo:
   - `(PageLinks, Json<T>)` é `200`;
   - `(ETag, Cookie, Created<T>)` é `201`.

   Com um `StatusCode` ou outro tipo na tupla, a action escolhe o status e continua `2XX`.
2. **O `Link` documentado:** quando a tupla do retorno tem `PageLinks`, a resposta de sucesso ganha `headers.Link` (texto, com a descrição dos `rel`). Receber o extrator sem devolvê-lo não documenta o cabeçalho.
3. **Compatibilidade sem quebra:** o `rors contracts` ([ADR 0181](0181-quebra-de-compatibilidade-do-openapi.md)) passa a aceitar a troca de `2XX` por um status específico (`200`, `201`…), porque um cliente que aceitava qualquer `2XX` aceita o novo. O contrário, de `200` para `2XX`, alarga o contrato e continua sendo quebra.

   Assim, um projeto com o `openapi.json` versionado, cuja lista do `rors g api` mude de `2XX` para `200`, regenera o snapshot sem o `RORS-CONTRACT-006`.

## Alternativas consideradas

- **Só documentar o `Link` e manter o `2XX`:** o cabeçalho ficaria num status vago, e o cliente gerado continuaria sem saber que a lista responde `200`.
- **Corrigir o status sem mexer na regra de compatibilidade:** todo projeto com o snapshot versionado teria o `rors contracts` recusado depois da atualização, por uma mudança que não quebra nenhum cliente.

## Consequências

- **Positivas:** o documento diz o status real das listas paginadas e das respostas com `ETag` e cookies, e o cliente gerado conhece o `Link`.
- **Negativas:** o `openapi.json` versionado muda ao atualizar o framework, e o `rors contracts --check` acusa o snapshot desatualizado até o `rors contracts` ser rodado de novo.
