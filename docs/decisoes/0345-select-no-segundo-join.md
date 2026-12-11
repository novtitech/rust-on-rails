# 0345. `select` no segundo join

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0343](0343-segundo-join.md), [ADR 0344](0344-paginate-no-segundo-join.md), [ADR 0155](0155-join-tipado.md), [docs/04](../04-camada-de-dados.md)

## Contexto

O `Joined2` ([ADR 0343](0343-segundo-join.md)) devolve trios de Records inteiros. Uma listagem costuma precisar de poucas colunas, como o título do post, o nome do autor e o da tag. Com os Records inteiros, a aplicação lê todas as colunas das três tabelas para usar três. O join simples tem `select` desde o [ADR 0155](0155-join-tipado.md).

## Decisão

1. **`Joined2::select(projeção)`** lê só as colunas pedidas, de qualquer das três tabelas: `select((posts::title, authors::name, tags::name))` devolve `(String, String, String)` por linha. A projeção aceita uma coluna ou uma tupla de até 4, como no join simples.
2. **O lado de cada coluna sai do tipo do Record dela,** pelas marcas `OnBase`, `OnJoined` e `OnSecond`. Quando a mesma tabela aparece nos dois joins, o lado vem explícito: `.select::<(OnJoined, OnSecond), _>((books::title, books::title))`.
3. **O `Joined2Select` termina em `all`, `first` ou `paginate`.** Os filtros, a ordem e os limites pedidos antes do `select` continuam valendo. O `paginate` segue as regras do [ADR 0344](0344-paginate-no-segundo-join.md), com o total de trios.
4. **Só colunas, sem agregações.** Agregações, `group_by` e `having` sobre três tabelas multiplicam as marcas de tipo de cada trait. O caso comum, listar colunas, não precisa delas.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Reaproveitar os traits do join simples (`JoinItem`) | Eles têm dois lados no tipo (`JoinItem<R, T, M>`); um terceiro lado pede outro trait |
| Agregações desde já | Mais traits e marcas, sem um caso pedido; a contagem dos trios já existe no `count` |

## Consequências

- **Positivas:**
  - listagens com dois joins leem só as colunas usadas, com o tipo de cada uma conferido na compilação.
- **Negativas e riscos:**
  - mais três tipos públicos (`Join2Column`, `Join2Projection`, `Joined2Select`).
- **Migração e compatibilidade:**
  - aditiva.
- **Fora deste incremento:**
  - agregações, `group_by` e `having` no `Joined2`;
  - o segundo join a partir da tabela ligada e um terceiro join.

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `a_second_join_gives_trios_filtered_and_ordered_by_the_three_tables` confere, no SQLite e no PostgreSQL:
  - a tupla de colunas das três tabelas com filtro;
  - uma coluna só;
  - `first` com ordem;
  - `paginate` com o total;
  - a mesma tabela nos dois joins, com os lados explícitos.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - a coluna do segundo join lida no lado do primeiro;
  - o total da página igual ao tamanho dela;
  - a projeção sem `limit` e `offset`.
