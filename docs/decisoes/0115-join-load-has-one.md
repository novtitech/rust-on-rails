# 0115. `join_load` para `has_one`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0082](0082-escopo-e-ordem-de-associacoes.md), [ADR 0100](0100-limit-per.md), [ADR 0107](0107-join-load.md), [docs/04 §4.9](../04-camada-de-dados.md)

## Contexto

O `join_load` ([ADR 0107](0107-join-load.md)) traz o alvo de um `belongs_to` no mesmo `SELECT`. O `has_one` ficou planejado, porque o `JOIN` direto pela chave estrangeira repete o Record quando há mais de uma linha associada. O `with` resolve isso com `ROW_NUMBER()` e pega a primeira linha na ordem da associação, entre as do `scope` ([ADR 0100](0100-limit-per.md)). O `join_load` precisa devolver a mesma linha.

## Decisão

1. **`join_load` aceita `has_one`** e devolve `With<R, Option<T>>`, o mesmo tipo do `with`.
2. **A linha vem de uma subconsulta correlacionada no `ON`:** `LEFT JOIN "t" AS "j" ON "j"."id" = (SELECT "id" FROM "t" WHERE "fk" = "p"."id" AND (<scope>) ORDER BY <order>, "id" LIMIT 1)`. Ela funciona igual no SQLite e no PostgreSQL, que não têm `LATERAL` em comum, e com um índice na chave estrangeira custa uma busca por Record. Os parâmetros do `scope` vêm depois dos da consulta principal, na ordem do texto.
3. **Uma trait selada, `JoinLoad<R>`,** descreve as associações aceitas (`BelongsTo` e `HasOne`). O `JoinQuery` passa de `JoinQuery<R, T, F>` para `JoinQuery<R, A>`, com a associação como parâmetro. Como o `JoinQuery` do ADR 0107 ainda não saiu numa versão, a troca não exige migração.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `ROW_NUMBER()` numa subconsulta da tabela inteira | Numera todas as linhas da tabela associada a cada consulta, não só as dos Records da página |
| `LEFT JOIN LATERAL` | O SQLite não tem |
| Um tipo à parte para o `has_one` | Repetiria `all`, `first` e `paginate` |

## Consequências

- **Positivas:**
  - `has_one` no mesmo `SELECT`, com a mesma linha que o `with` escolhe.
- **Negativas e riscos:**
  - sem índice na chave estrangeira, a subconsulta varre a tabela associada para cada Record;
  - o `with` continua sendo a escolha quando muitos Records compartilham poucas linhas.
- **Migração e compatibilidade:**
  - `JoinQuery` ganhou outra forma de parâmetros, ainda não publicada; o código que só encadeia `join_load(..).all(..)` não muda.
