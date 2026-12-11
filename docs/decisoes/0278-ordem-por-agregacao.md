# 0278. Ordem por agregação nas projeções

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0091](0091-group-by.md), [ADR 0092](0092-having.md), [ADR 0276](0276-group-by-no-join.md), [ADR 0277](0277-having-no-join.md)

## Contexto

O `group_by` (ADR 0091) e o `having` (ADR 0092) deixaram de fora a ordem por uma agregação, e os ADRs 0276 e 0277 também, no join. "Os autores com mais posts primeiro" é o relatório agrupado mais comum, e pedia ler todos os grupos e ordenar no Rust, ou escrever o SQL com `sql!`. A ordem do query builder só aceitava colunas, e era pedida antes do `select`: a agregação só existe depois dele.

## Decisão

1. **`agregação.asc()` e `agregação.desc()`** criam um `AggregateOrder`, com os nulos como nas colunas: no fim na ordem crescente e no começo na decrescente, nos dois bancos (`NULLS LAST`/`NULLS FIRST`).
2. **`Selected::order` e `JoinedSelect::order`** aceitam a ordem por uma coluna ou por uma agregação, pelos traits `SelectOrder` e `JoinSelectOrder`; no join, de qualquer das duas tabelas:

   ```rust
   let top = Post::query()
       .join(posts::author)
       .select((authors::name, count_star::<Post>()))
       .group_by(authors::name)
       .order(count_star::<Post>().desc())
       .order(authors::name.desc())
       .all(&db)
       .await?;
   ```

3. **A ordem é a pedida, na sequência das chamadas:**
   - primeiro a da consulta, pedida antes do `select` (ou do `join`);
   - depois a do `select`, misturando colunas e agregações na ordem das chamadas;
   - por fim o desempate de sempre: o `id` sem agrupamento, as colunas do grupo que ainda não estão na ordem com agrupamento.
4. **As regras do agrupamento:**
   - a ordem por agregação exige `group_by` ou uma agregação na projeção, senão `RORS-DB-031`;
   - com uma função de janela (ADR 0108), a ordem por agregação também dá `RORS-DB-031`, como a agregação comum;
   - uma coluna pedida no `order` do `select` precisa estar no grupo, como a pedida antes dele;
   - sem agrupamento, a ordem por coluna depois do `select` vale como a pedida antes.
5. **No join, a coluna da agregação leva o apelido do lado** (`MAX("j"."id")`), como no `group_by` e no `having`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ordem pelo apelido da projeção (`ORDER BY "p1"`) | Só ordena pelo que está na projeção, e depende da posição do item, que muda quando a tupla muda |
| Um método à parte, `order_by_aggregate` | Duas formas de pedir a ordem na mesma projeção; o `order` aceitando os dois tipos é a forma óbvia |
| Pôr a ordem por agregação sempre antes da ordem da consulta | A ordem pedida antes do `select` seria ignorada no primeiro critério sem aviso; a sequência das chamadas é previsível |

## Consequências

- **Positivas:** os relatórios agrupados ("os mais", "os menos") saem do query builder, no join e fora dele.
- **Negativas:** a ordem pode ser pedida em dois lugares, antes e depois do `select`. A regra é única: a de antes vem primeiro.
- **Fora deste incremento:**
  - `or` e `not` entre condições de `having` (chegaram no ADR 0279);
  - join por `has_many` (chegou no ADR 0282);
  - mais de um join por consulta (o segundo join, a partir da tabela da consulta, chegou no [ADR 0343](0343-segundo-join.md)).

## Verificação

- **Testes em `crates/rors/tests/records.rs`,** os dois no SQLite e no PostgreSQL.
- **`selected_orders_by_aggregates_and_columns_in_the_requested_sequence` confere:**
  - `count_star()` crescente e decrescente;
  - `max(authors::age)` com uma idade nula, no começo na decrescente e no fim na crescente;
  - uma coluna pedida depois da agregação desempatando ao contrário do grupo;
  - a ordem da consulta antes da agregação;
  - a ordem por coluna depois do `select` sem agrupamento;
  - o `RORS-DB-031` para agregação sem grupo, coluna fora do grupo e janela.
- **`join_select_orders_by_aggregates_and_columns_of_either_table` confere:**
  - a ordem por `count_star::<Post>()` com uma coluna da tabela ligada no empate;
  - a ordem por `max(authors::id)`, com `id` nas duas tabelas;
  - colunas das duas tabelas sem agrupamento, também no `paginate`;
  - o `RORS-DB-031` para agregação sem grupo e coluna fora do grupo.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - a decrescente sem `NULLS FIRST`;
  - a agregação antes da ordem da consulta;
  - a agregação sem grupo aceita (sem e com join);
  - a coluna do `select` fora do grupo aceita (sem e com join);
  - a janela com ordem por agregação aceita;
  - a ordem por agregação ignorada;
  - a agregação da tabela ligada sem o apelido;
  - a ordem do `select` no join ignorada, sem e com agrupamento.
