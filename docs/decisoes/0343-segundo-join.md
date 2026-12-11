# 0343. Segundo join na mesma consulta (`Joined2`)

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0155](0155-join-tipado.md), [ADR 0282](0282-join-por-has-many.md), [ADR 0287](0287-join-por-has-one.md), [ADR 0288](0288-join-por-many-to-many.md), [ADR 0289](0289-join-por-has-many-through.md), [docs/04](../04-camada-de-dados.md)

## Contexto

O join tipado ([ADR 0155](0155-join-tipado.md)) junta a tabela da consulta a uma associação: `Post::query().join(posts::author)` dá pares `(Post, Author)`. Os ADRs seguintes acrescentaram outras associações e a projeção, mas todos deixaram de fora o mesmo item: mais de um join por consulta. Para listar posts com o autor e as tags, a aplicação faz dois joins separados e cruza os resultados na memória, ou escreve SQL à mão.

## Decisão

1. **`Joined<R, T>::join(associação)` devolve um `Joined2<R, T, U>`.** A associação é do Record da consulta (`R`), como no primeiro join, e pode ser qualquer uma aceita pelo `QueryOf::join`: `belongs_to`, `has_many`, `has_one`, `many_to_many` e `has_many(.., through = ..)`. O SQL acrescenta `INNER JOIN (<U>) AS "k" ON ..` com a mesma condição do join simples, sob o apelido `"k"`.
2. **O resultado é um trio por linha:**
   - `all` devolve `Vec<(R, T, U)>`;
   - `first` devolve o primeiro trio, e `count` conta os trios.

   Com dois `has_many`, cada combinação vira uma linha (o produto das duas listas de cada Record), como em SQL.
3. **`filter`, `order`, `limit` e `offset` aceitam as três tabelas.** O filtro de cada tabela entra na subconsulta dela, como no join simples. A marca nova `OnSecond` diz ao compilador que o item é da tabela do segundo join. Quando a mesma tabela aparece duas vezes, o lado vem explícito (`.filter::<OnSecond>(..)`), como no join de uma tabela com ela mesma.
4. **A ordem termina nos `id`:** primeiro o da tabela da consulta e, quando um Record pode ter várias linhas ligadas, o de cada tabela ligada. Assim `limit` e `offset` não pulam nem repetem linhas.
5. **Primeiro incremento:** projeção (`select`), agregações, `group_by`, `having` e `paginate` continuam só no join simples. O trio cobre o caso comum (listar com os dois lados), e a projeção sobre três tabelas multiplica as marcas de tipo de cada trait.
6. **Sem mudança no join simples:** o `write` do `Joined` foi dividido em `write_from` e `write_tail` para o `Joined2` reaproveitar, e as consultas geradas pelo `Joined` são as mesmas.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Joins encadeados a partir da tabela ligada (`posts → author → company`) | Exige a condição relativa a `"j"`, não a `"p"`, e um caminho de tipos por nível; o caso comum é o de duas associações do mesmo Record |
| Um tipo genérico para N joins (lista de tipos) | As marcas de lado viram aritmética de tipos e as mensagens do compilador ficam ilegíveis; dois joins cobrem o que os ADRs pediam |
| `LEFT JOIN` no segundo | Muda a regra do join simples (Records sem alvo ficam de fora); para o alvo opcional, há o `join_load` (§4.9) |

## Consequências

- **Positivas:**
  - posts com autor e tags, ou leitores com empréstimos e lista de desejos, saem numa consulta só, com filtros e ordem nas três tabelas.
- **Negativas e riscos:**
  - dois `has_many` multiplicam as linhas; o `count` conta os trios, não os Records.
- **Migração e compatibilidade:**
  - aditiva: `Joined2`, `OnSecond`, `Join2Filter` e `Join2Order` são novos, e o join simples não muda.
- **Fora deste incremento:**
  - `select`, agregações, `group_by`, `having` e `paginate` no `Joined2` (o `paginate` chegou no [ADR 0344](0344-paginate-no-segundo-join.md), e o `select` de colunas no [ADR 0345](0345-select-no-segundo-join.md));
  - o segundo join a partir da tabela ligada;
  - um terceiro join.

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `a_second_join_gives_trios_filtered_and_ordered_by_the_three_tables` roda no SQLite e no PostgreSQL. Ele confere:
  - os trios na ordem do post e da tag, sem o post sem tags;
  - o `count`;
  - filtros e ordem em cada uma das três tabelas;
  - `first`, `limit` e `offset`;
  - a mesma tabela nos dois joins, com `filter::<OnJoined>` e `filter::<OnSecond>`.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - a condição do segundo join com o apelido do primeiro;
  - sem o desempate pelo `id` do segundo;
  - o filtro do segundo ignorado;
  - a ordem do segundo no lado do primeiro.
- **Os 18 testes de join que já existiam** passam sem mudança depois da divisão do `write`.
