# 0091. `group_by` e agregações na projeção

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0086](0086-agregacoes-simples.md), [ADR 0090](0090-projecoes-tipadas.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

As agregações do [ADR 0086](0086-agregacoes-simples.md) devolvem um valor para a consulta inteira. Relatórios como "posts por autor" ou "média por categoria" precisam de uma linha por grupo, e hoje exigem um `sql!`. A docs/04 previa `group_by` com `count_star()` e `avg(..)` numa projeção em tupla, que o [ADR 0090](0090-projecoes-tipadas.md) trouxe.

Há também uma diferença entre os bancos. O SQLite aceita uma coluna fora do `GROUP BY` e devolve o valor de uma linha qualquer do grupo. O PostgreSQL recusa a mesma consulta.

## Decisão

1. **Agregações como itens da projeção:** `count_star()` (`i64`), `sum(col)` (`Option<i64>` ou `Option<f64>`), `avg(col)` (`Option<f64>`), `min(col)` e `max(col)` (`Option<T>`), em `rors::record`, com as mesmas traits `Numeric` e `Ordered` do ADR 0086. Elas se misturam às colunas na tupla do `select` (até 4 itens).
2. **`Selected::group_by(col)` ou `group_by((a, b))`**, depois do `select`. Fica na consulta com projeção, e não na `QueryOf`: um `all()` ou `count()` comum não herda um agrupamento.
3. **A mesma regra nos dois bancos.** Com `group_by` ou com alguma agregação, toda coluna solta da projeção e da ordem precisa estar no `group_by`. Senão, `RORS-DB-031` (código novo), antes de ir ao banco. Só agregações, sem `group_by`, dão uma linha.
4. **Ordem determinística:** a ordem pedida vem primeiro e as colunas do grupo desempatam, sem o `id`, que não está no grupo. Filtros, `limit` e `offset` valem.
5. **Fora deste incremento:** `HAVING`, ordenar por uma agregação (chegou no ADR 0278), e agrupar por colunas de outra tabela (precisa do join; chegou no ADR 0276).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `group_by` na `QueryOf`, antes do `select` (como na docs/04) | O agrupamento vazaria para `all()`, `count()` e `paginate`, que leem o Record inteiro e quebrariam no PostgreSQL |
| Deixar o banco validar | O mesmo código passaria no SQLite dos testes e falharia no PostgreSQL de produção |
| Agregações no prelude | `sum`, `min` e `max` colidem com nomes comuns; ficam em `rors::record` |

## Consequências

- **Positivas:**
  - relatórios por grupo tipados, sem SQL à mão e com o mesmo resultado nos dois bancos.
- **Negativas e riscos:**
  - a ordem de chamada (`select(..).group_by(..)`) é a inversa do SQL e da docs/04 original; a documentação mostra a forma certa.
- **Migração e compatibilidade:**
  - API nova (`Aggregate`, `Item`, `count_star`, `sum`, `avg`, `min`, `max`, `Selected::group_by`). Na `Projection` do ADR 0090, as tuplas passam a aceitar qualquer `Item`, e o código que já compilava continua igual.
