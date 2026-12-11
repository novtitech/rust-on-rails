# 0274. Agregações sobre o join tipado

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0086](0086-agregacoes-simples.md), [ADR 0093](0093-count-distinct.md), [ADR 0155](0155-join-tipado.md)

## Contexto

O join tipado (ADR 0155) junta cada Record ao alvo do `belongs_to` e aceita filtros, ordem e projeção com colunas das duas tabelas. O `count` existia, mas as agregações do query builder simples (`sum`, `avg`, `min`, `max`, `count_distinct`) não. Uma pergunta como "a soma do valor dos pedidos de clientes ativos" ou "quantos autores distintos têm posts publicados" precisava de `rors::sql!` ou de duas consultas. O ADR 0155 deixou as agregações para depois.

## Decisão

1. **O `Joined` ganha `sum`, `avg`, `min`, `max` e `count_distinct`,** com uma coluna de qualquer das duas tabelas:

   ```rust
   let joined = Post::query().join(posts::author);
   joined.sum(authors::age, &db).await?;            // Option<i64>
   joined.count_distinct(authors::id, &db).await?;  // i64
   joined.min(posts::title, &db).await?;            // Option<String>
   ```

   O lado de cada coluna sai do tipo do Record dela, como nos filtros. O nome da coluna e o apelido da subconsulta vêm do derive, nunca de texto externo.
2. **Os mesmos tipos e regras das agregações sem join:**
   - `sum` e `avg` só em colunas numéricas (`Numeric`): `i64` para inteiros e `f64` para fracionários;
   - `min` e `max` só em colunas com ordem (`Ordered`);
   - uma coluna anulável agrega o tipo de base (`Option<i32>` dá `Option<i64>` na soma);
   - `NULL` é ignorado, e sem pares o resultado é `None` (`0` no `count_distinct`).
3. **Uma linha por par.** Um autor com dois posts conta duas vezes na soma da idade dele. É o que o `INNER JOIN` devolve; para contar cada autor uma vez, há o `count_distinct`.
4. **Ordem, limite e deslocamento não contam,** como no `count` do join e nas agregações sem join. Isso vale também para os pedidos antes do `join`, que passam para ele. Os filtros das duas tabelas e o soft delete de cada lado valem.
5. **Recebem `&self`,** como as agregações sem join: a mesma consulta pode ser agregada várias vezes.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Agregação na projeção do `select` (`select((authors::name, sum(posts::views)))`) | É o caminho do `group_by` sobre o join, que exige conferir as colunas soltas contra o agrupamento; fica para um incremento próprio |
| Aplicar o limite antes de agregar (uma subconsulta com `LIMIT`) | Diferente do `count` e das agregações sem join; um `limit` esquecido mudaria uma soma em silêncio |
| Somar cada autor uma vez por padrão | Não é o que o SQL do join faz, e esconderia a duplicação de quem soma valores dos posts |

## Consequências

- **Positivas:** relatórios simples sobre duas tabelas sem `rors::sql!`, com os tipos conferidos na compilação.
- **Negativas:** a contagem por par pode surpreender ao somar uma coluna do lado "um" (o autor). A documentação e o exemplo mostram o `count_distinct` para esse caso.
- **Fora deste incremento:**
  - `group_by` e `having` sobre o join (o `group_by`, com a agregação na projeção, chegou no ADR 0276, e o `having` no ADR 0277);
  - join por `has_many`;
  - mais de um join por consulta (o segundo join, a partir da tabela da consulta, chegou no [ADR 0343](0343-segundo-join.md)).

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `join_aggregates_columns_of_either_table_over_the_matching_pairs` roda no SQLite e no PostgreSQL. Com quatro posts de três autores, confere:
  - a soma da idade com o autor de dois posts contado duas vezes e a idade nula fora (`88`);
  - a média dos pontos (`7.25`);
  - o `count_distinct` dos autores (`3`) e das idades sem o `NULL` (`2`);
  - o `min` de uma coluna de `posts` e o `max` de uma anulável de `authors`;
  - filtros nas duas tabelas (`15.0` e `"SQL"`);
  - sem pares, `None` e `0`;
  - com `limit` antes do join e `offset` depois, a soma de todos (`29.0`), igual ao `count` (`4`).
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - a coluna sempre do lado da consulta, sem o apelido do lado dela;
  - `MAX` no lugar de `MIN`;
  - `COUNT` sem `DISTINCT`.

  Trocar o padrão `0` do `count_distinct` não quebra o teste: o `COUNT(DISTINCT ..)` já devolve `0` sem linhas, e o padrão é só defesa.
- **Primeira versão do teste:** esperava que o limite pedido antes do join valesse para a soma (`16.5`). O resultado real foi `29.0`, porque o `join` passa o limite para o próprio join, e as agregações o ignoram como o `count`. O teste foi corrigido para a regra do ADR, e o código não mudou.
