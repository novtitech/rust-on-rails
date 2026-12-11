# 0275. `paginate` no join tipado

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0155](0155-join-tipado.md), [ADR 0274](0274-agregacoes-no-join.md)

## Contexto

O join tipado (ADR 0155) devolve os pares `(Record, alvo)` ou uma projeção com colunas das duas tabelas. Para uma lista paginada, como os posts com o nome do autor, a action precisava chamar o `count` e o `all` com `limit` e `offset` e montar o `Paginated` à mão. Isso repetia o cálculo da página, do tamanho máximo e do total, que o `QueryOf::paginate` já faz. O ADR 0155 deixou o `paginate` no join para depois.

## Decisão

1. **`Joined::paginate(page, per_page, &db)`** devolve um `Paginated<(R, T)>`, e **`JoinedSelect::paginate`** um `Paginated` da projeção:

   ```rust
   let page = Post::query()
       .join(posts::author)
       .order(posts::title.asc())
       .select((posts::title, authors::name))
       .paginate(2, 20, &db)
       .await?;                 // Paginated<(String, String)>
   ```

   O formato JSON é o mesmo do `QueryOf::paginate`: `items`, `page`, `per_page`, `total` e `total_pages`.
2. **As mesmas regras do `QueryOf::paginate`:**
   - a página começa em 1, e `0` vira `1`;
   - o tamanho fica entre 1 e `MAX_PAGE_SIZE` (1000), então um `per_page` vindo da query string nunca pede mais;
   - o `limit` e o `offset` do join, inclusive os pedidos antes do `join`, são ignorados;
   - o total conta os pares que passam nos filtros das duas tabelas.
3. **Ordem estável:** a ordem do join já termina no `id` da tabela da consulta. Cada Record tem no máximo um par (é um `belongs_to`), então duas páginas não repetem nem pulam linhas, com qualquer ordem pedida.
4. **Duas consultas no mesmo executor,** a contagem e a página. Numa transação, os dois são consistentes.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Paginação por cursor no join (`cursor_page`) | O cursor do `QueryOf` usa o `id` e recusa `order`; num join, a ordem costuma vir da outra tabela. Fica para quando houver o caso |
| Uma só consulta com `COUNT(*) OVER ()` | Repete o total em cada linha e não devolve o total numa página vazia; o `paginate` sem join já usa duas consultas |

## Consequências

- **Positivas:** uma lista paginada com dados das duas tabelas sai em uma chamada, com o limite de tamanho aplicado.
- **Negativas:** o custo do `OFFSET` cresce com a página, como no `paginate` sem join.
- **Fora deste incremento:**
  - paginação por cursor no join;
  - `group_by` sobre o join (chegou no ADR 0276);
  - join por `has_many` (chegou no ADR 0282);
  - mais de um join por consulta (o segundo join, a partir da tabela da consulta, chegou no [ADR 0343](0343-segundo-join.md)).

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `join_paginates_pairs_and_projections_with_the_total` roda no SQLite e no PostgreSQL. Com quatro posts de três autores, confere:
  - a primeira página de três pares, com cada post e o próprio autor (`total` 4, `total_pages` 2), a segunda com o último e a terceira vazia;
  - a página `0` e o tamanho `0` ajustados para `1`, sem o `limit` e o `offset` pedidos antes do join;
  - a projeção com filtro na tabela ligada, com o total só dos pares filtrados.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o deslocamento sem o `- 1` da página;
  - o total limitado à página;
  - o tamanho sem o mínimo de 1;
  - a projeção sem o deslocamento.
