# 0087. `batches`: percorrer uma consulta em lotes pela chave primária

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0005](0005-query-builder-e-colunas-tipadas.md), [ADR 0072](0072-paginacao-por-cursor.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

Jobs de manutenção, backfills e exportações precisam passar por todas as linhas de uma tabela. O `all` carrega tudo na memória, e o `paginate` usa `OFFSET`, que fica mais lento a cada página e repete ou pula linhas quando a tabela muda no meio do caminho. A docs/04 previa lotes pela chave primária (`find_in_batches`, do Rails). O `cursor_page` ([ADR 0072](0072-paginacao-por-cursor.md)) já faz o keyset para APIs, mas com um cursor em texto, pensado para o cliente.

## Decisão

1. **`QueryOf::batches(tamanho) -> Batches<R>`** e **`Batches::next(&db) -> Result<Option<Vec<R>>, DbError>`**:

   ```rust
   let mut lotes = Author::query().filter(authors::active.eq(true)).batches(500);
   while let Some(lote) = lotes.next(&db).await? {
       for author in lote { /* … */ }
   }
   ```

2. **Keyset pelo `id`:** cada lote é `WHERE <filtros> AND id > <último> ORDER BY id LIMIT <tamanho>`. A memória fica limitada a um lote, o custo não cresce com o avanço, e uma linha incluída ou apagada no meio do caminho não faz outra se repetir nem sumir.
3. **O tamanho fica entre 1 e 1000** (`MAX_PAGE_SIZE`). A ordem, o limite e o deslocamento da consulta não contam: a ordem é sempre a do `id`.
4. **Um laço com `next`, não um closure nem um `Stream`.** O `while let` aceita `?`, `break` e `.await` no corpo sem tipos de closure assíncrono, e não traz dependência nova. Cada `next` recebe o executor, então funciona com `&db` e com `&mut tx`. Depois de um erro, o mesmo lote pode ser pedido de novo.
5. **Fora deste incremento:** `stream()` com cursor do servidor, lotes por outra coluna que não o `id`, e lotes em paralelo.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `find_in_batches(1000, \|lote\| async { … })` | Closures assíncronos que pegam emprestado o executor e propagam erro complicam os tipos; o laço é mais simples de ler e de parar |
| `impl Stream` | Dependência nova (`futures`) na API pública e menos óbvio para quem lê; pode vir depois sobre o `Batches` |
| Reusar o `cursor_page` | O cursor em texto é para o cliente HTTP; aqui o estado fica no próprio `Batches`, sem conversão |
| Respeitar a `order` da consulta | Keyset por outra coluna precisa de desempate e de índice próprio; com o `id`, a ordem é estável e indexada |

## Consequências

- **Positivas:**
  - tarefas sobre tabelas grandes com memória limitada e sem `OFFSET`.
- **Negativas e riscos:**
  - a ordem e o limite da consulta são ignorados sem erro; a documentação do método diz isso.
- **Migração e compatibilidade:**
  - API nova (`Batches`, `QueryOf::batches`), sem mudança no que existe.
