# 0092. `having`: filtrar os grupos pelas agregações

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0091](0091-group-by.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

O `group_by` do [ADR 0091](0091-group-by.md) devolve todos os grupos. "Autores com dois posts ou mais" ou "categorias com média acima de 100" filtram pelo resultado da agregação, o que o `filter` (`WHERE`) não alcança. A docs/04 previa `.having(count_star().gt(10))`.

## Decisão

1. **As agregações ganham comparações:** `eq`, `ne`, `gt`, `ge`, `lt` e `le` em `Aggregate`, com o operando no tipo base do resultado: `i64` em `count_star()` e no `sum` de inteiros, `f64` no `avg`, o tipo da coluna no `min`/`max`. Elas devolvem um `Having<R>`.
2. **`Selected::having(condição)`**, que pode ser repetido; as condições somam com `AND`. A agregação do `having` não precisa estar na projeção (`select(posts::author_id).group_by(..).having(count_star().ge(2))`).
3. **O `filter` continua no `WHERE`**, antes de agrupar; o `having` vale depois.
4. **`having` sem `group_by` nem agregação na projeção** é `RORS-DB-031`, o mesmo código das consultas agrupadas inválidas.
5. **Os valores vão como parâmetros;** as expressões (`COUNT(*)`, `SUM("coluna")`) são geradas pelo framework, nunca texto de quem chama.
6. **Fora deste incremento:** `or` e `not` entre condições de `having` (chegaram no ADR 0279), e ordenar por uma agregação (chegou no ADR 0278).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `having` com `Expr` (as condições do `filter`) | `Expr` compara colunas; misturar colunas e agregações no mesmo tipo deixaria passar `having(products::price.gt(..))`, que o PostgreSQL recusa fora do grupo |
| Filtrar os grupos em Rust depois do `all` | Traz todos os grupos do banco e quebra `limit` e `offset` |

## Consequências

- **Positivas:**
  - relatórios com corte pelo agregado sem SQL à mão, com o operando conferido na compilação.
- **Negativas e riscos:**
  - só `AND` entre condições, por enquanto.
- **Migração e compatibilidade:**
  - API nova (`Having`, comparações em `Aggregate`, `Selected::having`).
