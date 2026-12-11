# 0337. Parâmetros depreciados no OpenAPI

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0336](0336-campos-depreciados-nos-contratos.md), [ADR 0193](0193-ordenacao-e-paginacao-na-query-tipada.md), [ADR 0194](0194-filtros-na-query-tipada.md), [ADR 0195](0195-pagina-do-openapi.md), [docs/08](../08-sistema-web.md)

## Contexto

O [ADR 0336](0336-campos-depreciados-nos-contratos.md) marcou `deprecated: true` no esquema de um campo com `#[contract(deprecated)]`. Os parâmetros de query do OpenAPI saem dos campos da struct de `Query<T>` e de `Filter<T>` ([ADRs 0193](0193-ordenacao-e-paginacao-na-query-tipada.md) e [0194](0194-filtros-na-query-tipada.md)). Esses parâmetros copiavam o esquema do campo e a `description`, mas não o `deprecated`.

O OpenAPI 3.1 tem `deprecated` no próprio objeto de parâmetro. É ali que geradores de cliente e visualizadores o leem, e não dentro do `schema`. A página `/api/docs` ([ADR 0195](0195-pagina-do-openapi.md)) também não marcava parâmetros nem campos depreciados, só operações.

## Decisão

1. **Um campo da query ou do filtro com `#[contract(deprecated)]` vira um parâmetro com `deprecated: true`.** O esquema do parâmetro continua com o `deprecated` dele e com a `description`. Os outros parâmetros não mudam.
2. **A página `/api/docs` mostra a marca "depreciado"** ao lado do nome de um parâmetro e de um campo de esquema com `deprecated: true`. A operação depreciada já tinha a sua marca.
3. **Não é quebra no `rors contracts`:** o parâmetro continua existindo e opcional como antes ([ADR 0181](0181-quebra-de-compatibilidade-do-openapi.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Deixar o `deprecated` só no `schema` do parâmetro | Os visualizadores e geradores de cliente leem o campo do parâmetro; o aviso não apareceria |
| Um atributo próprio para parâmetros | Duas formas de marcar o mesmo campo; o `#[contract(deprecated)]` já está no campo que vira o parâmetro |

## Consequências

- **Positivas:**
  - o mesmo atributo avisa no `contracts.ts`, no esquema, no parâmetro e na página do OpenAPI.
- **Negativas e riscos:**
  - nenhum além do texto a mais na página.
- **Migração e compatibilidade:**
  - o `openapi.json` muda só nos parâmetros de campos marcados;
  - o `rors contracts --check` acusa o arquivo desatualizado até ser regravado.
- **Fora deste incremento:**
  - variantes depreciadas, como no ADR 0336.
