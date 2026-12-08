# 0094. `in_query`: filtrar pelos valores de outra consulta

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0005](0005-query-builder-e-colunas-tipadas.md), [ADR 0006](0006-associacoes.md), [ADR 0090](0090-projecoes-tipadas.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

"Produtos das categorias em destaque" filtra uma tabela pelos valores de outra. Com associação declarada, o `has` resolve ([ADR 0006](0006-associacoes.md)). Sem ela, ou por uma coluna que não é chave, era preciso buscar os ids e passar a lista para `eq_any`: duas idas ao banco, a lista inteira na memória e o limite de parâmetros (`RORS-DB-015`). A docs/04 previa `col.eq_any(Category::query().featured().select(categories::id))`.

## Decisão

1. **`col.in_query(consulta, coluna_da_consulta) -> Expr<R>`** gera `col IN (SELECT coluna FROM outra WHERE <filtros>)` numa consulta só:

   ```rust
   Product::query().filter(products::category_id.in_query(Category::query().featured(), categories::id))
   ```

2. **Os tipos batem na compilação:** a coluna de fora e a de dentro têm o mesmo tipo base (`Id<Category>` com `Id<Category>`, `i32` com `i32`).
3. **Só os filtros da subconsulta contam.** Ordem, `limit` e `offset` são ignorados, como no `count`. A consulta e a coluna vão separadas, e não um `select(..)`, para que um `group_by` ou um `having` nunca entrem num `IN`.
4. **`NULL` nunca está no conjunto,** dos dois lados (`col IS NOT NULL AND col IN (… WHERE coluna IS NOT NULL …)`). Com `.not()`, uma linha com a coluna `NULL` entra no resultado. Isso evita a armadilha do `NOT IN` do SQL, em que um único `NULL` na subconsulta esvazia tudo.
5. **Usa o mesmo nó das associações** (`has`), com a mesma profundidade máxima (`RORS-DB-017`).
6. **Fora deste incremento:** `EXISTS` correlacionado, comparação com o resultado de uma agregação, e subconsultas com `limit`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `eq_any(query.select(col))`, como na docs/04 | `eq_any` recebe valores; o `Selected` aceita `group_by` e `having`, que não cabem num `IN` |
| Buscar os ids e passar para `eq_any` | Duas consultas, a lista na memória e o limite de parâmetros |
| Respeitar o `limit` da subconsulta | O MySQL não aceita `LIMIT` em `IN`; manter o comportamento portátil desde já evita surpresa quando houver outro banco |

## Consequências

- **Positivas:**
  - filtros por outra tabela numa consulta só, sem associação declarada e sem limite de lista.
- **Negativas e riscos:**
  - a ordem e o limite da subconsulta são ignorados sem erro; a documentação do método diz isso.
- **Migração e compatibilidade:**
  - API nova (`TypedColumn::in_query`).
