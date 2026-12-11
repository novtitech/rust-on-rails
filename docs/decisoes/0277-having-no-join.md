# 0277. `having` no join tipado

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0092](0092-having.md), [ADR 0155](0155-join-tipado.md), [ADR 0276](0276-group-by-no-join.md)

## Contexto

O ADR 0276 trouxe o `group_by` e as agregações na projeção do join tipado, mas deixou o `having` de fora. Para filtrar os grupos, como "só os autores com mais de um post", a action precisava ler todos os grupos e descartar no Rust, ou escrever o SQL com `sql!`. O `having` sem join (ADR 0092) recebe um `Having<R>` criado por `agregação.gt(valor)`, com a expressão já pronta e a coluna sem o lado (`SUM("age")`), que fica ambígua no join.

## Decisão

1. **`JoinedSelect::having(condição)`** recebe o mesmo `Having` do `having` sem join, sobre uma agregação de qualquer das duas tabelas, e soma com `AND` às condições anteriores:

   ```rust
   let rows = Post::query()
       .join(posts::author)
       .filter(posts::title.ne("Zig"))
       .select((authors::name, count_star::<Post>()))
       .group_by(authors::name)
       .having(sum(authors::age).ge(30))
       .all(&db)
       .await?;
   ```

   O lado vem do tipo do Record do `Having`, pela marca (`OnBase`/`OnJoined`), como nos filtros. O trait novo é o `JoinHaving`.
2. **A coluna da agregação leva o apelido do lado:**
   - o `Having` guarda as partes da agregação (a função, a coluna e o `CAST`) além da condição pronta;
   - no join, a expressão é refeita com o apelido (`SUM("j"."age")`);
   - sem join, o SQL gerado não muda.
3. **O valor vai como parâmetro,** depois dos parâmetros dos filtros, na ordem do texto, como no `having` sem join.
4. **As regras do `having` sem join (ADR 0092):**
   - a agregação não precisa estar na projeção;
   - sem `group_by` e sem agregação na projeção, o `having` dá `RORS-DB-031`;
   - o `paginate` conta só os grupos que passam na condição.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um `JoinHaving` próprio, criado por funções novas | Duas formas de escrever a mesma condição; o `Having` de sempre já tem o tipo do Record, que diz o lado |
| Refazer a expressão trocando o texto (`"age"` por `"j"."age"`) | Frágil: o nome da coluna pode aparecer em outra parte da expressão; as partes guardadas evitam mexer no texto |

## Consequências

- **Positivas:** relatórios por grupo filtrados pela agregação saem do query builder, com o valor sempre como parâmetro.
- **Negativas:** o `Having` guarda a agregação duas vezes, uma como texto pronto e outra em partes; é um custo pequeno, só na montagem da consulta.
- **Fora deste incremento:**
  - a ordem por uma agregação, no join e fora dele (chegou no ADR 0278);
  - join por `has_many` (chegou no ADR 0282);
  - mais de um join por consulta (o segundo join, a partir da tabela da consulta, chegou no [ADR 0343](0343-segundo-join.md)).

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `join_having_keeps_the_groups_whose_aggregate_of_either_table_passes` roda no SQLite e no PostgreSQL, com quatro posts de três autores. Ele confere:
  - o `having` sobre a tabela da consulta (`count_star::<Post>().gt(1)`);
  - o `having` sobre a tabela ligada, com filtro antes, o que confere a ordem dos parâmetros no PostgreSQL; a idade nula não passa;
  - duas condições somadas com `AND`, uma delas `count(authors::id)`, com `id` nas duas tabelas;
  - o `paginate` com o total só dos grupos que passam;
  - o `RORS-DB-031` para `having` sem `group_by` nem agregação.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o `having` do lado da consulta ignorado;
  - a agregação sem o apelido do lado;
  - as condições somadas com `OR`;
  - o valor fora do parâmetro;
  - o `paginate` sem o `having`;
  - o `having` sem grupo aceito.
