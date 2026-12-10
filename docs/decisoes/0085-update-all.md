# 0085. `update_all`: alteração em massa com `set`, `increment` e `decrement`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0005](0005-query-builder-e-colunas-tipadas.md), [ADR 0006](0006-associacoes.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

O query builder apaga em massa (`delete_all`), mas não altera: para marcar vários registros ou somar a um contador, era preciso carregar cada Record e gravar pelo changeset (uma ida ao banco por linha), ou escrever um `sql!`. A docs/04 lista o `update_all` como não disponível e prevê contadores atualizados "no mesmo comando SQL" no lugar do `counter_cache` do Rails.

## Decisão

1. **Atribuições tipadas, criadas pela coluna** (`Assign<R>`):
   - `col.set(v)` recebe `impl Into<T>`, o tipo da coluna. Numa coluna `Option<T>`, `None` grava `NULL`;
   - `col.increment(n)` e `col.decrement(n)` só existem em colunas numéricas (`i16`, `i32`, `i64`, `f32`, `f64`, também em `Option`). A soma é feita pelo banco (`"c" = "c" + ?`), sem ler antes, então incrementos concorrentes não se perdem. Em `NULL`, continua `NULL`;
   - uma atribuição de outra tabela não compila, como as condições.
2. **`QueryOf::update_all(atribuições, &db)`** gera um só `UPDATE … SET … WHERE …` com os filtros da consulta (ordem, limite e deslocamento não contam) e devolve as linhas alteradas.
   - Sem filtro, é recusado com `RORS-DB-028` (código novo), como o `delete_all` (`RORS-DB-016`): um filtro opcional que não veio não altera a tabela inteira. `update_all_rows` faz isso de forma explícita;
   - sem atribuições, com a mesma coluna duas vezes (o PostgreSQL recusa, o SQLite fica com a última) ou atribuindo o `id`: `RORS-DB-029` (código novo), antes de ir ao banco;
   - uma restrição violada vira `RORS-DB-013` ou `RORS-DB-014` (`409`), e nada muda.
3. **Não passa pelo changeset:** sem validações, sem `prepare` e sem tocar o `updated_at`. Quem quer o carimbo inclui `col.set(Timestamp::now())`. O valor nunca aparece no `Debug` de `Assign`.
4. **Fora deste incremento:** upsert, expressões entre colunas (`a = b`) e `RETURNING` das linhas alteradas.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `update_all` com um changeset parcial | O changeset valida um registro; aplicado a várias linhas, as mensagens por campo e o `prepare` não têm a quem se referir. E não expressa `c = c + 1` |
| Atualizar `updated_at` automaticamente | Esconderia uma escrita que o código não mostra; em contadores, mudaria o carimbo a cada visita |
| `.increment(col)` como método da consulta, sem `update_all` | Duas APIs para o mesmo `UPDATE`; com atribuições, `set` e `increment` se combinam num comando só |

## Consequências

- **Positivas:**
  - alterações em massa e contadores sem carregar Records e sem SQL à mão, com tipos conferidos na compilação;
  - mesmo comportamento no SQLite e no PostgreSQL, conferido pelos testes nos dois.
- **Negativas e riscos:**
  - pular o changeset é fácil: as validações do domínio não valem aqui, o que a documentação diz.
- **Migração e compatibilidade:**
  - API nova (`Assign`, `TypedColumn::{set, increment, decrement}`, `QueryOf::{update_all, update_all_rows}`), sem mudança no que existe.
