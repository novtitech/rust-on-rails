# 0288. Join por `many_to_many`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0155](0155-join-tipado.md), [ADR 0150](0150-many-to-many.md), [ADR 0282](0282-join-por-has-many.md), [ADR 0287](0287-join-por-has-one.md), [docs/04 §4.4](../04-camada-de-dados.md)

## Contexto

O join tipado aceita `belongs_to`, `has_many` (ADR 0282) e `has_one` (ADR 0287). O `many_to_many` (ADR 0150) ficou de fora. Listar leitores com os títulos da lista de desejos, filtrar pelo alvo ou contar alvos por Record pedia o `with` (sem filtro nem ordem pela outra tabela) ou o `sql!`.

## Decisão

1. **`Reader::query().join(readers::wishlist)`** junta cada Record a cada alvo ligado na tabela de junção, um par `(R, T)` por alvo. A condição é `"j"."id" IN (SELECT <alvo> FROM <junção> WHERE <fk> = "p"."id")`.
2. **A junção não entra como terceira tabela do `FROM`.** Uma ligação repetida na junção (sem o índice único que a migration deve criar) dá um par só, como na navegação.
3. **Records sem alvo ligado ficam de fora** (é um `INNER JOIN`), e um alvo apagado por soft delete também, como no resto do join.
4. **O `id` do alvo desempata depois do da consulta,** como no `has_many`. As páginas do `paginate` ficam estáveis.
5. **Tudo o que vale no join continua valendo:** `filter`, `order`, `select`, agregações, `group_by`, `having` e `paginate`.
6. **A API não muda:** o `ManyToMany` passa a implementar o `JoinVia`, que é selado.
7. **Fora deste incremento:**
   - join por `has_many(.., through = ..)` (chegou no ADR 0289);
   - colunas da tabela de junção no `select` ou no `filter`;
   - mais de um join por consulta (o segundo join, a partir da tabela da consulta, chegou no [ADR 0343](0343-segundo-join.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `INNER JOIN` com a tabela de junção e depois com o alvo | Repetiria o par a cada ligação duplicada, e a junção não tem Record nem colunas tipadas para o `select` |
| `EXISTS` correlacionado em vez de `IN` | O `IN` com a subconsulta é o mesmo formato do `has` e do `exists` do `many_to_many` (ADR 0150), nos dois bancos |

## Consequências

- **Positivas:** listas e relatórios sobre um `many_to_many` ficam tipados, com filtros e ordem nas duas tabelas.
- **Negativas:** a subconsulta roda por linha da consulta; os índices da junção, em `(fk, alvo)`, são o que a mantêm rápida.

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `join_by_many_to_many_pairs_each_record_with_each_linked_target`, no SQLite e no PostgreSQL. Ele confere:
  - um par por alvo, na ordem do Record e do alvo, sem quem não tem alvo;
  - o filtro pelo alvo, o `paginate` e o `group_by` com `count_star`;
  - o alvo apagado por soft delete, que sai do join.
- **Provas de falha:**
  - com as chaves da junção trocadas, o teste falha;
  - sem o desempate pelo `id` do alvo, falha na ordem dos pares;
  - com a condição do `has_many`, falha (a coluna não existe na tabela do alvo).
