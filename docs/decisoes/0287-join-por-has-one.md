# 0287. Join por `has_one`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0155](0155-join-tipado.md), [ADR 0282](0282-join-por-has-many.md), [ADR 0115](0115-join-load-has-one.md), [ADR 0100](0100-limit-per.md), [docs/04 §4.4](../04-camada-de-dados.md)

## Contexto

O join tipado aceita `belongs_to` (ADR 0155) e `has_many` (ADR 0282). O ADR 0282 deixou o `has_one` de fora, e a documentação mandava usar o `join_load`. Só que o `join_load` traz o Record com o alvo e não aceita filtro, ordem nem projeção sobre a tabela ligada. Para listar autores com o título do último post, ou ordenar pelo perfil, era preciso o `sql!`.

Um `has_one` não é um `has_many` com uma linha. A associação escolhe uma linha: a primeira na ordem dela (`order = "id desc"` dá a última) e no escopo dela (`scope = "drafts"`). Um join pela chave estrangeira traria todas as linhas, e o `has_one` deixaria de ser o mesmo do `with`.

## Decisão

1. **`Author::query().join(authors::latest_post)`** junta cada Record à linha que o `has_one` escolhe, um par por Record. A condição é `"j"."id" = (SELECT "id" FROM <alvo> WHERE <fk> = "p"."id" AND (<escopo>) ORDER BY <ordem>, "id" LIMIT 1)`: a mesma subconsulta do `join_load` (ADR 0115), agora num método só para os dois.
2. **O `scope` e o `order` da associação valem.** Eles escolhem a linha, como no `with` (ADR 0100). No `has_many`, o `order` não vale; aqui ele decide qual linha entra.
3. **Records sem linha associada ficam de fora,** como no `has_many` (é um `INNER JOIN`).
4. **Um filtro na tabela ligada vale depois da escolha.** `.filter(posts::title.ne("Tokio"))` tira o Record cuja linha escolhida é `Tokio`, sem trocar pela linha seguinte. Para escolher entre as que passam num filtro, o filtro vai no `scope` da associação.
5. **Tudo o que vale no join continua valendo:** `filter`, `order`, `select`, agregações, `group_by`, `having` e `paginate`. Como há um par por Record, o `id` da consulta basta para desempatar.
6. **A API não muda:** o `HasOne` passa a implementar o `JoinVia`, que é selado.
7. **Fora deste incremento:**
   - join por `through` (chegou no ADR 0289) e `many_to_many` (chegou no ADR 0288);
   - mais de um join por consulta (o segundo join, a partir da tabela da consulta, chegou no [ADR 0343](0343-segundo-join.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Tratar o `has_one` como `has_many` no join | Traria todas as linhas, e não a da associação; com `order = "id desc"`, o resultado seria diferente do `with` e do `join_load` |
| Aplicar o filtro da ligada antes da escolha | O filtro mudaria qual linha é a "do" Record; o escopo da associação já é o lugar dessa escolha |
| `LATERAL` / `ROW_NUMBER()` em vez da subconsulta correlacionada | A subconsulta já funciona nos dois bancos e é a do `join_load`; um caminho só é mais fácil de manter |

## Consequências

- **Positivas:**
  - consultas como "autores com o título do último post" ficam tipadas, sem `sql!`;
  - o `has_one` dá a mesma linha no `with`, no `join_load` e no `join`.
- **Negativas:**
  - a subconsulta correlacionada roda por linha da consulta; um índice na chave estrangeira (e nas colunas do `order`) é o que a mantém rápida.

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `join_by_has_one_pairs_each_record_with_its_chosen_row`, no SQLite e no PostgreSQL. Ele confere:
  - um par por autor, com a linha do `order = "id desc"`, e o `count`;
  - o `scope`, que deixa de fora quem não tem rascunho;
  - o filtro na ligada, que não troca pela linha seguinte;
  - a projeção e o `first` com ordem pela ligada.
- **Provas de falha:**
  - com a condição do `has_many`, o teste falha (vários pares por autor);
  - sem o `order` da associação, falha (`Rust` no lugar de `Rascunho C`);
  - sem o escopo, falha (o primeiro post de cada autor entra no lugar do rascunho).
