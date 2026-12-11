# 0282. Join por `has_many`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0082](0082-escopo-e-ordem-de-associacoes.md), [ADR 0155](0155-join-tipado.md), [ADR 0275](0275-paginate-no-join.md), [ADR 0276](0276-group-by-no-join.md)

## Contexto

O join tipado (ADR 0155) só aceitava um `belongs_to`: `Post::query().join(posts::author)`. O caminho inverso, do autor para os posts, ficava sem join. Um relatório como "os autores com o título de cada post, filtrados pelos dois lados" pedia uma de duas saídas:

- partir da outra tabela, o que muda o tipo do par e a tabela dos filtros;
- carregar com `with`, que traz as linhas inteiras e não filtra nem ordena pela tabela ligada.

Os ADRs 0155 a 0279 deixaram o join por `has_many` de fora.

## Decisão

1. **`query.join(..)` aceita um `has_many`:** `Author::query().join(authors::posts)` devolve um `Joined<Author, Post>`, com um par por post. Todo o resto do join vale igual:
   - os filtros, a ordem, a projeção e o `paginate` (ADR 0275);
   - o `group_by` e o `having` (ADRs 0276 e 0277);
   - a ordem por agregação (ADR 0278).
2. **O trait `JoinVia` é o que o `join` aceita,** selado: o `BelongsTo` e o `HasMany`. A chamada com `belongs_to` não muda.
3. **A condição inverte:** `ON "j"."<fk>" = "p"."id"`, com a chave estrangeira na tabela ligada.
   - Records sem linhas associadas ficam de fora, como no `INNER JOIN`.
   - As linhas ligadas marcadas por soft delete também ficam de fora, pela subconsulta de cada lado.
4. **O `scope` da associação (ADR 0082) filtra as linhas ligadas,** como na navegação e no `with`. Assim, `join(authors::drafts)` só junta os rascunhos. O `order` da associação não vale: a ordem é a do join.
5. **Desempate:** um Record pode ter vários pares. Por isso, depois do `id` da tabela da consulta, desempata o `id` da tabela ligada, e o `paginate` continua sem repetir nem pular pares.
6. **`has_one`, `through` e `many_to_many` não entram:**
   - o `has_one` é a primeira linha na ordem da associação, e um `INNER JOIN` pela chave traria todas; o `join_load` (ADR 0115) já o carrega;
   - os outros dois juntam três tabelas, o que pede mais de um join por consulta.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um método à parte, `join_many` | Duas formas de juntar; o tipo do descritor já diz de que lado está a chave |
| Aplicar também o `order` da associação | O join tem a própria ordem, pedida antes ou depois dele; misturar as duas não seria previsível |

## Consequências

- **Positivas:** relatórios do lado "um" da associação, filtrados e agrupados pelas duas tabelas, saem do query builder sem trocar a tabela da consulta.
- **Negativas:** o par se repete por linha associada, como no SQL. Para contar Records, e não pares, use `count_distinct(authors::id)` ou o `group_by`.
- **Fora deste incremento:**
  - join por `has_one` (chegou no ADR 0287), `through` (chegou no ADR 0289) e `many_to_many` (chegou no ADR 0288);
  - mais de um join por consulta (o segundo join, a partir da tabela da consulta, chegou no [ADR 0343](0343-segundo-join.md)).

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `join_by_has_many_pairs_each_record_with_each_associated_row` roda no SQLite e no PostgreSQL. Ele confere:
  - os quatro pares na ordem do autor e do post, sem os autores sem posts, e o `count`;
  - o `scope` de `authors::drafts` filtrando as linhas ligadas;
  - filtros das duas tabelas;
  - a segunda página de um par, com o total;
  - a ordem por uma coluna da ligada;
  - o `group_by` pelo autor contando os posts.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o `has_many` com o `ON` do `belongs_to`;
  - o `has_many` sem o `scope`;
  - a ordem sem o desempate pelo `id` da ligada.
