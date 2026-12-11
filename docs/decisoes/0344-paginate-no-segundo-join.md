# 0344. `paginate` no segundo join

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0343](0343-segundo-join.md), [ADR 0275](0275-paginate-no-join.md), [docs/04](../04-camada-de-dados.md)

## Contexto

O [ADR 0343](0343-segundo-join.md) criou o `Joined2`, com `all`, `first` e `count`, e deixou o `paginate` para depois. Uma listagem com dois joins precisa de páginas com o total, como o join simples ganhou no [ADR 0275](0275-paginate-no-join.md). Sem isso, a aplicação monta a página com `limit`, `offset` e um `count` separado.

## Decisão

1. **`Joined2::paginate(page, per_page, &db)`** devolve o `Paginated<(R, T, U)>` de sempre: os trios da página, a página, o tamanho e o total de trios que passam nos filtros.
2. **As mesmas regras do `paginate` do join simples:**
   - o tamanho fica entre 1 e `MAX_PAGE_SIZE`, e a página começa em 1;
   - o `limit` e o `offset` pedidos antes são ignorados;
   - a ordem termina nos `id` (ADR 0343), então as páginas não se sobrepõem;
   - são duas consultas no mesmo executor, e numa transação o total e a página são consistentes.
3. **O total conta trios, não Records:** com um `has_many` num dos joins, um post com duas tags conta duas vezes, como no `count`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Total por Record da consulta (`COUNT(DISTINCT "p"."id")`) | A página é de trios; um total de outra unidade faria a última página parecer incompleta |
| Respeitar o `limit` anterior como teto | O join simples ignora; duas regras para o mesmo nome confundem |

## Consequências

- **Positivas:**
  - listagens com dois joins usam o mesmo `Paginated` das outras consultas.
- **Negativas e riscos:**
  - duas consultas por página, como no join simples.
- **Migração e compatibilidade:**
  - aditiva.
- **Fora deste incremento:**
  - `select`, agregações, `group_by` e `having` no `Joined2` (o `select` de colunas chegou no [ADR 0345](0345-select-no-segundo-join.md));
  - o segundo join a partir da tabela ligada e um terceiro join.

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `a_second_join_gives_trios_filtered_and_ordered_by_the_three_tables` confere, no SQLite e no PostgreSQL:
  - a primeira e a segunda páginas com o total;
  - o `limit` anterior ignorado;
  - a página e o tamanho corrigidos para 1;
  - o total com filtro.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - a página sem o deslocamento;
  - o total igual ao tamanho da página;
  - o `limit` anterior valendo como tamanho.
