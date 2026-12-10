# 0093. `count(col)` e `count_distinct(col)`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0086](0086-agregacoes-simples.md), [ADR 0091](0091-group-by.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

O `count` da consulta e o `count_star()` contam linhas. "Quantos clientes diferentes compraram" ou "quantos autores têm idade informada" contam valores, o que a docs/04 listava como ainda não disponível (`count(col)` e `count_distinct`).

## Decisão

1. **Agregações da projeção**, em `rors::record`, ao lado das do [ADR 0091](0091-group-by.md):
   - `count(col)`: as linhas com a coluna preenchida (`COUNT(coluna)`, sem `NULL`), como `i64`;
   - `count_distinct(col)`: os valores diferentes (`COUNT(DISTINCT coluna)`, sem `NULL`), como `i64`.
   As duas aceitam qualquer tipo de coluna e têm as comparações do `having` ([ADR 0092](0092-having.md)).
2. **`QueryOf::count_distinct(col, &db) -> i64`**, para a consulta inteira, como o `count`. Sem linhas, devolve `0` (contagem não tem `None`, ao contrário da soma).
3. **`count(col)` não vira método da consulta:** `query.filter(col.is_not_null()).count(&db)` já diz o mesmo de forma explícita.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `count_distinct` devolvendo `Option<i64>` | Contar nada é zero; o `None` das somas existe porque "soma de nada" não é zero |
| Um `distinct()` na consulta | Muda o que `all()` devolve e interage com a ordem; a contagem cobre o uso comum |

## Consequências

- **Positivas:**
  - contagens de valores distintos e preenchidos sem SQL à mão, também por grupo.
- **Negativas e riscos:**
  - `count` passa a existir como função em `rors::record` e como método da consulta, com sentidos parecidos (linhas e valores preenchidos); a documentação de cada um diz qual é qual.
- **Migração e compatibilidade:**
  - API nova.
