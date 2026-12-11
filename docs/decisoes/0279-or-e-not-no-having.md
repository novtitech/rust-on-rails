# 0279. `or` e `not` entre condições de `having`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0092](0092-having.md), [ADR 0277](0277-having-no-join.md), [ADR 0278](0278-ordem-por-agregacao.md)

## Contexto

O `having` (ADR 0092) recebe uma comparação sobre uma agregação (`count_star().gt(10)`), e várias chamadas somam com `AND`. O ADR 0092 deixou `or` e `not` para depois. Um filtro como "os autores com um post só ou com mais de dez" pedia duas consultas e juntar os resultados no Rust. A alternativa era o `sql!`, que perde a conferência das colunas e o join tipado.

## Decisão

1. **`Having::and`, `Having::or` e `Having::not`** combinam as condições, como no `Expr` dos filtros:

   ```rust
   let rows = Author::query()
       .select(authors::name)
       .group_by(authors::name)
       .having(max(authors::age).ge(30).or(max(authors::score).ge(9.0)).and(max(authors::score).lt(5.0)))
       .all(&db)
       .await?;
   ```

2. **Cada combinação vai entre parênteses** (`(a OR b) AND c`), então a precedência é a das chamadas, e não a do SQL. O `not` vira `(NOT …)`.
3. **O limite de profundidade do `Expr` vale também aqui:**
   - `and` e `or` são n-ários, e `a.or(b).or(c)` em laço não aprofunda a árvore;
   - acima de 32 níveis, a condição falha ao executar com `RORS-DB-017`, como nos filtros;
   - a árvore é percorrida por recursão (montagem do SQL e `Debug`), e o limite impede que uma condição montada em laço estoure a pilha.
4. **Os valores vão como parâmetros, na ordem do texto,** e o `Debug` mostra a condição com `?` no lugar deles: `Having((COUNT(*) > ? OR (NOT COUNT(*) < ?)))`.
5. **No join (ADR 0277),** a condição combinada leva o apelido do lado em cada agregação.
6. **No join, uma combinação junta agregações da mesma tabela:** o `Having<R>` tem o tipo do Record, e o `or` recebe outro `Having<R>`. Condições de tabelas diferentes continuam somando com `AND`, por chamadas separadas.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Aceitar `or` entre `Having` de tabelas diferentes no join | Exige um tipo de condição próprio do join, com o lado em cada folha; fica para quando houver o caso |
| Parênteses só onde a precedência do SQL pede | Mais frágil e sem ganho: o banco ignora os parênteses a mais |

## Consequências

- **Positivas:** os filtros de grupo com alternativas saem de uma consulta só, tipados.
- **Negativas:** o `Having` guarda uma árvore em vez de uma comparação; o SQL de uma comparação sozinha não muda.
- **Fora deste incremento:**
  - `or` entre agregações das duas tabelas no join;
  - join por `has_many` (chegou no ADR 0282);
  - mais de um join por consulta (o segundo join, a partir da tabela da consulta, chegou no [ADR 0343](0343-segundo-join.md)).

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `having_combines_conditions_with_or_and_not_in_parentheses` roda no SQLite e no PostgreSQL. Ele confere:
  - `or` e `not` sobre `count_star`;
  - a precedência das chamadas (`(a OR b) AND c`);
  - o `not` com uma agregação nula, que continua de fora;
  - 50 `or` em laço sem passar do limite;
  - 40 `not` em laço com `RORS-DB-017`;
  - o texto do `Debug`.
- **No join:** `join_having_keeps_the_groups_whose_aggregate_of_either_table_passes` ganhou um `or` com `max(authors::id)` e `count(authors::id)`, com `id` nas duas tabelas.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - as combinações sem parênteses (a Ana passa a entrar);
  - o `or` gerado como `AND`;
  - o `not` ignorado;
  - o `or` em laço sem achatar;
  - a árvore sem limite de profundidade;
  - o excesso de profundidade sem erro;
  - a comparação sem o apelido do lado no join.
