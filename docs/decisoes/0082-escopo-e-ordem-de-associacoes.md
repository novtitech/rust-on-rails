# 0082. `scope` e `order` em `has_many` e `has_one`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0006](0006-associacoes.md), [ADR 0079](0079-escopos-encadeaveis.md), [docs/04 §4.7](../04-camada-de-dados.md#47-relacionamentos)

## Contexto

O docs/04 prevê associações ordenadas e filtradas, por exemplo `has_many(Review, scope = "approved", order = "created_at desc")`. Até aqui, as duas opções davam erro de compilação dizendo que ainda não estavam disponíveis. O app repetia o filtro e a ordem em cada navegação, e o `.with(..)` não tinha como aplicá-los.

## Decisão

1. **`scope = "nome"`** (só em `has_many` e `has_one`) chama a função associada do alvo `fn nome(q: QueryOf<Alvo>) -> QueryOf<Alvo>`, a mesma forma dos escopos do [ADR 0079](0079-escopos-encadeaveis.md). Sem essa função, o erro é de compilação.
2. **`order = "coluna [asc|desc], .."`** (só em `has_many` e `has_one`, até 8 colunas) vira `.order(<Alvo>::__COLUMNS.coluna.desc())`. Uma coluna que não existe no alvo é erro de compilação. O `id` continua desempatando no fim.
3. **Onde valem.** O macro gera uma função `fn(QueryOf<Alvo>) -> QueryOf<Alvo>` com o escopo e a ordem e a guarda no descritor (`Refine<T>`, detalhe de implementação). Ela é aplicada:
   - na navegação (`author.drafts()`, `author.latest_post(&db)`): o `has_one` devolve a primeira linha nessa ordem;
   - no `.with(..)`: as linhas de cada Record vêm na ordem da associação;
   - em `has(..)` e `exists()`: só as linhas do escopo contam. A ordem não importa num filtro.
   O `limit` de um escopo vale só na navegação. O `.with(..)` e os filtros o ignoram, porque cortariam linhas de todos os Records juntos.
4. **Erros de compilação:**
   - `scope` ou `order` em `belongs_to`;
   - `order` mal formado (direção que não é `asc`/`desc`, palavras a mais, lista vazia);
   - nome de escopo ou de coluna inválido;
   - `scope` ou `order` junto com `through` ([ADR 0081](0081-has-many-through.md)), ainda não disponível.
   Só `join_table` continua recusada como ainda não disponível.
5. **Duas associações com o mesmo alvo** (`has_many(Post)` e `has_many(Post, name = "drafts", scope = "drafts")`) são o uso esperado. O lint `clippy::duplicated_attributes` as acusa como atributos repetidos. É um falso positivo: silencie-o no struct com `#[expect(clippy::duplicated_attributes, reason = "…")]`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `scope = "approved = true"` como SQL | SQL em texto foge do query builder tipado e da conferência na compilação; um escopo é código Rust já testável |
| `order` como `Order<T>` (expressão Rust) no atributo | Atributos de derive não aceitam bem expressões arbitrárias; a lista de colunas cobre o caso comum e é conferida |
| Aplicar o escopo só na navegação | `.with(..)` e `has(..)` dariam resultados diferentes da navegação para a mesma associação |

## Consequências

- **Positivas:**
  - associações como "rascunhos" ou "último pedido" são declaradas uma vez e valem na navegação, no carregamento e nos filtros.
- **Negativas e riscos:**
  - o falso positivo do `clippy::duplicated_attributes` com duas associações para o mesmo alvo;
  - um escopo com `limit` se comporta diferente na navegação e no `.with(..)`.
- **Migração e compatibilidade:**
  - opções novas. As funções `has_many` e `has_one` de `rors::__private::record` ganham o parâmetro `refine`; são detalhe das macros.
