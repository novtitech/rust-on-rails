# 0276. `group_by` no join tipado

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0091](0091-group-by.md), [ADR 0155](0155-join-tipado.md), [ADR 0274](0274-agregacoes-no-join.md), [ADR 0275](0275-paginate-no-join.md)

## Contexto

O join tipado (ADR 0155) projeta colunas das duas tabelas, e o ADR 0274 trouxe agregações de um valor só sobre ele (`joined.sum(authors::age, &db)`). Um relatório por grupo, como quantos posts cada autor tem e qual o último título, ainda pedia `sql!`, porque a projeção do join só aceitava colunas. O ADR 0274 deixou a agregação na projeção e o `group_by` sobre o join para um incremento próprio. A dificuldade era conferir as colunas soltas contra o agrupamento, como o `Selected::group_by` faz numa tabela só (ADR 0091).

## Decisão

1. **A projeção do join aceita agregações.** São as mesmas funções da projeção sem join: `count_star`, `count`, `count_distinct`, `sum`, `avg`, `min` e `max`, sobre uma coluna de qualquer das duas tabelas. O trait novo `JoinItem` cobre a coluna e a agregação; o `JoinColumn` continua sendo o que as agregações de um valor só (ADR 0274) e o `group_by` aceitam.
2. **`JoinedSelect::group_by(colunas)`** agrupa por uma coluna ou por uma tupla de até 4, de qualquer das duas tabelas:

   ```rust
   let views = Post::query()
       .join(posts::author)
       .select((authors::name, count_star::<Post>(), max(posts::title)))
       .group_by(authors::name)
       .all(&db)
       .await?;               // Vec<(String, i64, Option<String>)>
   ```

   O `count_star` não tem coluna, e o lado vem no tipo (`count_star::<Post>()`); qualquer dos dois lados dá o mesmo resultado.
3. **A coluna da agregação leva o apelido do lado** (`COUNT("p"."id")`). Assim uma coluna com o mesmo nome nas duas tabelas, como `id`, nunca fica ambígua.
4. **As regras do `group_by` sem join (ADR 0091):**
   - com agrupamento, ou com uma agregação na projeção, toda coluna solta da projeção e da ordem precisa estar no grupo, senão `RORS-DB-031`, com a coluna como `tabela.coluna`;
   - só agregações, sem `group_by`, dão uma linha sobre todos os pares;
   - a ordem pedida vem primeiro, e as colunas do grupo desempatam, sem o `id`;
   - o `limit` e o `offset` valem para os grupos.
5. **`paginate` conta os grupos:** o total vem de `SELECT COUNT(*) FROM (<consulta agrupada>)`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Aceitar o `Item` da projeção sem join | O `Item` gera a coluna sem o lado (`SUM("views")`), que fica ambígua no join; o lado vem do tipo do Record pela marca (`OnBase`/`OnJoined`), como nos filtros |
| `group_by` no `Joined`, antes do `select` | Sem projeção, o grupo não tem o que devolver; o `Selected::group_by` também vem depois do `select` |
| `having` junto | A condição precisa do lado da agregação, que hoje sai do `Aggregate`; fica para um incremento próprio |

## Consequências

- **Positivas:** relatórios por grupo com dados das duas tabelas saem do query builder, tipados e conferidos antes de ir ao banco.
- **Negativas:**
  - o `Aggregate` passou a guardar a função e a coluna separadas, para qualificar a coluna no join, sem mudar o SQL gerado sem join;
  - a ordem por uma agregação ainda não existia, nem no join nem fora dele (chegou no ADR 0278).
- **Fora deste incremento:**
  - `having` sobre o join (chegou no ADR 0277);
  - join por `has_many` (chegou no ADR 0282);
  - mais de um join por consulta (o segundo join, a partir da tabela da consulta, chegou no [ADR 0343](0343-segundo-join.md)).

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `join_groups_by_columns_of_either_table_with_aggregates_in_the_projection` roda no SQLite e no PostgreSQL, com quatro posts de três autores. Ele confere:
  - um grupo por autor com `count_star` e `max` do título, na ordem do grupo;
  - `count(posts::id)` agrupado por `authors::id`, em ordem decrescente, com `id` nas duas tabelas;
  - `sum(authors::age)` agrupado pelo título, com filtro e limite;
  - só agregações, entre elas `count(authors::id)`, numa linha;
  - o `paginate` com o total de grupos;
  - o `RORS-DB-031` para coluna solta fora do grupo, na projeção e na ordem.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - a agregação do lado da consulta sem o apelido;
  - a agregação do lado ligado sem o apelido (`ambiguous column name: id`);
  - a consulta sem o `GROUP BY`;
  - o `paginate` contando os pares;
  - a coluna solta da projeção sem conferência;
  - a ordem sem conferência;
  - a ordem sem o desempate pelas colunas do grupo.
