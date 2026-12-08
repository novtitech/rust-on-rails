# 0106. Preload filtrado (`has_many.filter(..)` no `with`)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0006](0006-associacoes.md), [ADR 0082](0082-escopo-e-ordem-de-associacoes.md), [ADR 0099](0099-preload-aninhado.md), [ADR 0100](0100-limit-per.md), [docs/04 §4.9](../04-camada-de-dados.md#49-carregamento-antecipado-com-with)

## Contexto

O `with` carrega as linhas de um `has_many` com o escopo e a ordem declarados no `#[record(..)]` ([ADR 0082](0082-escopo-e-ordem-de-associacoes.md)), e o `limit_per` limita quantas por Record ([ADR 0100](0100-limit-per.md)). Uma tela que mostra "as 3 avaliações com nota 5 mais recentes de cada produto" precisava declarar uma associação só para isso, ou consultar à mão e agrupar. A docs/04 previa `.with(products::reviews.filter(..).order(..).limit_per(3))`.

## Decisão

1. **`HasMany::filter(expr)`** devolve `Filtered<R, T>`, que implementa `Load` como as outras associações e aceita `.filter(..)` (junta com `AND`), `.order(..)` e `.limit_per(n)`. É uma consulta por nível, como no `with` sem filtro, com o `ROW_NUMBER()` do `limit_per` quando há limite.
2. **O escopo da associação continua valendo:** o filtro é acrescentado a ele. Uma associação declarada com `scope = "publicados"` não passa a mostrar rascunhos por causa de um filtro.
3. **A ordem pedida substitui a declarada.** Acrescentá-la depois do `order = ".."` da associação não mudaria nada quando a coluna declarada não tem empates. O `id` continua desempatando no fim, para a ordem ser determinística.
4. **Os Records da consulta principal não são filtrados.** Um autor sem linha que passa no filtro aparece com a lista vazia. Filtrar os Records pela associação continua sendo `has` ([ADR 0006](0006-associacoes.md)), e os dois combinam: `.filter(authors::posts.has(c)).with(authors::posts.filter(c))`.
5. **Só `has_many` neste incremento.** `has_one` já traz uma linha, a primeira na ordem declarada; filtrar `belongs_to` deixaria `T` sem valor e exigiria outro formato (`Option<T>`). Ficam para quando houver necessidade concreta.
6. **`Filtered` fica em `rors::record`**, fora do prelude, como `LimitPer` e `Then`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `authors::posts.query(\|q\| q.filter(..))` com uma closure | Daria acesso a `limit`, `offset` e `for_update`, que não fazem sentido no carregamento; o filtro e a ordem são o que a forma prevista na docs/04 pede |
| A ordem pedida depois da declarada | Ficaria sem efeito quando a coluna declarada não repete valores, o que surpreende |
| Declarar uma associação por caso de uso | Uma associação por tela polui o Record e não aceita valores vindos da requisição |

## Consequências

- **Positivas:**
  - "as N mais recentes que passam em X" de cada Record em uma consulta, com valores vindos da requisição e sem SQL à mão.
- **Negativas e riscos:**
  - um filtro sem índice na chave estrangeira e nas colunas filtradas pode ficar lento em tabelas grandes; o `explain` ([ADR 0096](0096-explain.md)) ajuda a conferir.
- **Migração e compatibilidade:**
  - método e tipo novos. O `fetch_by` interno passou a receber a consulta base em vez do `refine`, sem mudança na API pública.
