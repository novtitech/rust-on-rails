# 0086. Agregações simples no query builder: `sum`, `avg`, `min` e `max`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0005](0005-query-builder-e-colunas-tipadas.md), [ADR 0085](0085-update-all.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

O query builder conta (`count`), mas não soma nem acha extremos: um total de pedidos ou a data do último acesso exigiam carregar os Records ou escrever um `sql!` com um `#[derive(Row)]`. A docs/04 prevê agregações com `group_by` e projeções em tupla, um trabalho maior. As agregações sobre a consulta inteira cobrem o caso comum e não dependem dele.

## Decisão

1. **Métodos da consulta**, com os filtros dela (ordem, limite e deslocamento não contam, como no `count`):
   - `sum(col, &db)`: `Option<i64>` em colunas inteiras (`i16`, `i32`, `i64`) e `Option<f64>` nas fracionárias;
   - `avg(col, &db)`: `Option<f64>`;
   - `min(col, &db)` e `max(col, &db)`: `Option<T>`, no tipo da coluna (sem o `Option` de uma coluna anulável).
2. **`None` quando não há linhas** (ou só `NULL`), nunca zero: "sem pedidos" e "pedidos que somam zero" são diferentes. `NULL` é ignorado, como no SQL.
3. **Tipos conferidos na compilação** por duas traits seladas, exportadas para aparecer nas assinaturas e na documentação:
   - `Numeric` (`i16`, `i32`, `i64`, `f32`, `f64`) para `sum`, `avg`, `increment` e `decrement`;
   - `Ordered` (números, `String`, `Timestamp`, `Date`, `Id<T>`) para `min` e `max`. `bool` e bytes ficam de fora: o PostgreSQL não tem `MIN`/`MAX` para eles.
4. **Mesmo resultado nos dois bancos.** A soma é convertida (`CAST(SUM(..) AS BIGINT)` ou `DOUBLE PRECISION`) e a média também (`DOUBLE PRECISION`), porque o PostgreSQL devolve `numeric` para `SUM(bigint)` e `AVG(integer)`. Uma soma inteira acima de `i64` é erro no PostgreSQL (`RORS-DB-003`), nunca um valor truncado.
5. **Fora deste incremento:** `group_by`, projeções em tupla, `HAVING`, `count(col)` e `count_distinct`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Devolver `0` sem linhas | Esconde a diferença entre "nada" e "zero", e o `avg` não tem zero honesto |
| A soma no tipo da coluna (`i32` para `i32`) | Estoura fácil; o PostgreSQL já devolve `bigint` para `SUM(integer)` |
| Agregar respeitando `limit` (subconsulta) | Diverge do `count`, que ignora o limite; "a soma dos 10 maiores" fica para `sql!` ou para o `select` planejado |
| Esperar o `group_by` e o `select` | O caso comum (um total, um máximo) ficaria sem solução tipada até lá |

## Consequências

- **Positivas:**
  - totais, médias e extremos sem SQL à mão e sem carregar Records, com o tipo do resultado decidido pela coluna.
- **Negativas e riscos:**
  - `Numeric` e `Ordered` entram na API pública. Por serem seladas, podem ganhar tipos (um `Decimal`, quando existir) sem quebrar ninguém.
- **Migração e compatibilidade:**
  - API nova; o `increment` e o `decrement` do [ADR 0085](0085-update-all.md) passam a usar a trait `Numeric`, com o mesmo comportamento.
