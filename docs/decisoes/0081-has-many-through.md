# 0081. `has_many(T, through = J)`: associação por Record de junção

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0006](0006-associacoes.md), [docs/04 §4.7](../04-camada-de-dados.md#47-relacionamentos)

## Contexto

O M2.4 entregou `belongs_to`, `has_one` e `has_many` ([ADR 0006](0006-associacoes.md)). Muitos-para-muitos (posts e tags, produtos e categorias) pede uma tabela de junção. Até aqui, a opção `through` dava erro de compilação dizendo que ainda não estava disponível. O app navegava em dois passos: as linhas de junção e depois os alvos, com uma consulta por linha se não tomasse cuidado.

O docs/04 prevê `has_many(Tag, through = ProductTag)`, com a junção como Record próprio.

## Decisão

1. **Declaração:** `has_many(Tag, through = Tagging)` no `#[record(..)]` de `Post`. `Tagging` é um Record com uma chave para cada lado:
   - `fk` (padrão `<este Record em snake_case>_id`, como no `has_many` comum) aponta para este Record;
   - `target_fk` (padrão `<alvo em snake_case>_id`) aponta para o alvo.
   As duas chaves são conferidas na compilação pelo tipo (`Id<Post>` e `Id<Tag>`, ou `Option<..>`), como nas outras associações. `name` muda o nome, como antes.
2. **O que é gerado:**
   - a navegação `post.tags() -> QueryOf<Tag>`: `"id" IN (SELECT "tag_id" FROM "taggings" WHERE "tag_id" IS NOT NULL AND "post_id" = ?)`. Cada alvo aparece uma vez, mesmo com linhas de junção repetidas, e a consulta aceita filtro, ordem, contagem e paginação;
   - o descritor `posts::tags` (`HasManyThrough<Post, Tag, Tagging>`), com `has(condição)`, `exists()` e o carregamento antecipado `.with(posts::tags)`.
3. **Carregamento antecipado em duas consultas:** as linhas de junção dos Records da lista e depois os alvos delas. Cada Record recebe os alvos na ordem das linhas de junção (pelo `id` da junção), sem repetir um alvo.
4. **Erros de compilação:**
   - `through` fora de `has_many`;
   - `target_fk` sem `through`;
   - `fk` igual a `target_fk`;
   - `self::` ou `super::` no Record de junção.
   As opções `scope` e `order` continuam recusadas com `through`; `join_table` é do `many_to_many` ([ADR 0150](0150-many-to-many.md)).
5. **Introspecção:** a associação aparece com `kind = "has_many_through"`, e `foreign_key` é a chave da junção que aponta para este Record.
6. **Escrita pela junção:** sem métodos novos. Ligar e desligar são `Tagging::create(..)` e `tagging.delete(..)`, com as validações do changeset da junção.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `many_to_many(Tag, join_table = "post_tags")` sem Record de junção | A junção sem Record não tem changeset nem colunas extras (posição, data). O caso simples veio no [ADR 0150](0150-many-to-many.md) |
| Navegação por `JOIN` em vez de `IN (SELECT ..)` | O query builder ainda não tem join tipado (planejado), e o `IN` não duplica o alvo quando a junção se repete, sem `DISTINCT` |
| Carregar pela junção com `JOIN` numa consulta só | Precisaria de projeção com colunas de duas tabelas; duas consultas reaproveitam o carregamento por chave do `has_many` |

## Consequências

- **Positivas:**
  - muitos-para-muitos com a navegação, o filtro e o carregamento das outras associações, e chaves conferidas na compilação;
  - a junção continua um Record comum, com changeset e colunas extras.
- **Negativas e riscos:**
  - os alvos de `.with(..)` vêm na ordem das linhas de junção, não numa ordem escolhida; para ordenar, ordene a lista carregada ou use a navegação com `order`;
  - como no `has_many`, o `.with(..)` carrega todos os alvos de cada Record.
- **Migração e compatibilidade:**
  - opção nova; associações existentes não mudam. A introspecção ganha o valor `has_many_through` em `kind`.
