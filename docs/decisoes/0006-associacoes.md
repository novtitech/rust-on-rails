# 0006. Associações entre Records (M2.4)

- **Status:** Proposta
- **Data:** 2026-12-05
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0003](0003-fundacao-da-camada-de-dados.md), [ADR 0005](0005-query-builder-e-colunas-tipadas.md), [docs/04 §4.7 a §4.9](../04-camada-de-dados.md#47-relacionamentos), [docs/13](../13-roadmap.md)

## Contexto

O M2.3 entregou o query builder, mas ler o autor de um post ou os posts de um autor ainda exige escrever o filtro pela chave estrangeira à mão, e carregar os autores de uma lista de posts sem N+1 exige montar o `eq_any` e o mapa. O documento 04 prevê associações declaradas no `#[record(...)]`, com navegação explícita (`await` visível), carregamento antecipado e filtro pela associação.

A ADR 0003 dividiu o M2 em quatro incrementos e pôs no M2.4 o `sql!`, as associações e os geradores. Juntos, eles não cabem num PR revisável. Este incremento precisa decidir:

- a ordem do que falta no M2;
- como uma associação aparece no Record: campo `Assoc<T>` (desenho do documento 04) ou métodos;
- como o lado `has_many` confere, na compilação, a chave estrangeira que fica no outro Record;
- o formato do carregamento antecipado e do filtro pela associação.

## Decisão

1. **O restante do M2 vira três incrementos.** M2.4: associações (este ADR). M2.5: `rors generate migration`, `model` e `scaffold`, que já geram associações. M2.6: `db/schema.rs` e `sql!`. Isso revê o item 1 da ADR 0003 e move para o M2.6 o `db/schema.rs` que a ADR 0005 punha no M2.4. Joins, projeções, `group_by` e agregações, que a ADR 0005 ligava ao M2.4, ficam sem marco definido (item 9).
2. **Três tipos de associação, declarados no `#[record(...)]`:**

   | Declaração | Chave estrangeira | Navegação gerada |
   |------------|-------------------|------------------|
   | `belongs_to(Category)` | campo `category_id` deste Record | `p.category(&db).await? -> Category` |
   | `belongs_to(Brand)` com `brand_id: Option<BrandId>` | idem, aceita `NULL` | `p.brand(&db).await? -> Option<Brand>` |
   | `has_many(Review)` | campo `product_id` de `Review` | `p.reviews() -> QueryOf<Review>` |
   | `has_one(Inventory)` | campo `product_id` de `Inventory` | `p.inventory(&db).await? -> Option<Inventory>` |

   - **Nomes padrão:** `belongs_to` e `has_one` usam o nome do tipo em snake_case; `has_many` usa o plural em inglês (`Category` → `categories`). A chave de `belongs_to` é `<nome>_id`; a de `has_many` e `has_one` é `<este Record em snake_case>_id`.
   - **`name = "..."` e `fk = "..."`** mudam os padrões. Servem para autorreferência (`belongs_to(Category, name = "parent", fk = "parent_id")` e `has_many(Category, name = "children", fk = "parent_id")`), para duas chaves para a mesma tabela e para plurais irregulares. O documento 04 usava `as`, que é palavra reservada do Rust e não pode ser chave de atributo; `as` dá erro que sugere `name`.
   - **A opcionalidade vem do tipo da chave**, não de uma opção: `belongs_to(Brand, optional)` dá erro que manda declarar `Option<Id<...>>`. As opções planejadas do documento 04 (`through`, `scope`, `order`, `join_table`) dão erro que diz que ainda não estão disponíveis.
   - **O alvo é o nome do Record ou um caminho `crate::...`.** `self::` e `super::` são recusados, porque o descritor vive no módulo de colunas, um nível abaixo do Record, onde esses caminhos apontariam para outro lugar.
3. **A associação é um método, não um campo.** O struct continua só com colunas, então `create`, `update`, `Serialize` e `PartialEq` não mudam, e não existe o estado "não carregado". Toda ida ao banco tem `await` visível (`belongs_to`, `has_one`) ou um `QueryOf` que o chamador executa (`has_many`, que assim aceita `filter`, `order`, `limit` e `paginate`). Sem leitura implícita não há N+1 escondido, e o `strict_loading` do documento 04 deixa de ser necessário.
4. **Tipos conferidos na compilação.**
   - A chave de `belongs_to` precisa ser um campo deste Record. A macro confere o nome e aponta o atributo quando ele falta.
   - O tipo da chave precisa ser `Id<Alvo>` ou `Option<Id<Alvo>>` (trait selada `References<Alvo>`, com nota em pt-BR). Uma chave `Id<Brand>` declarada como `belongs_to(Category)` não compila.
   - `has_many` e `has_one` leem a chave do outro Record por um struct oculto de colunas que o derive gera (`Review::__COLUMNS.product_id`). O campo inexistente ou de outro tipo dá erro de compilação, sem exigir que o outro lado declare `belongs_to`.
5. **Descritores no módulo de colunas.** Cada associação gera, no módulo da tabela, uma constante com o nome dela: `products::category: BelongsTo<Product, Category, CategoryId>`, `products::reviews: HasMany<Product, Review>`, `products::inventory: HasOne<Product, Inventory>`. Um nome de associação igual ao de um campo, ao de outra associação, ao de um método gerado (`find`, `query`, `all`...), aos reservados pela ADR 0004 (`reload`, `exists`, `preload`) ou aos métodos de `With` (`record`, `loaded`, `into_parts`, que esconderiam a navegação num Record carregado) é erro de compilação.
6. **Carregamento antecipado com `with`:** `Product::query().filter(..).with(products::category).all(&db)` devolve `Vec<With<Product, Category>>`.
   - `With<R, L>` dá acesso ao Record por `Deref` e ao que foi carregado por `loaded()`; o tipo prova o carregamento, sem `Result` no acesso. `into_parts()` separa os dois.
   - Várias associações vão numa tupla: `.with((products::category, products::reviews))` carrega `(Category, Vec<Review>)`, até quatro.
   - O carregado é `T` (`belongs_to` obrigatório), `Option<T>` (`belongs_to` opcional e `has_one`) ou `Vec<T>` (`has_many`, em ordem de `id`).
   - Cada associação custa uma consulta com `IN (...)` sobre as chaves, em blocos de 10 000 para ficar abaixo do limite de parâmetros: N Records custam 1 + uma consulta por associação, e não 1 + N.
   - `WithQuery` executa com `all`, `first` e `paginate`. `with` é a última chamada antes da execução.
   - O alvo de `belongs_to` precisa ser `Clone`, porque vários Records podem apontar para a mesma linha.
   - `With` não implementa `Serialize`: a resposta HTTP monta o próprio DTO a partir de `into_parts()`. Assim o formato da API não depende de como os dados foram carregados.
   - Em `has_many`, o `with` carrega **todas** as linhas associadas de cada Record: `limit` e `paginate` limitam os Records, não as linhas associadas. Uma coleção que o cliente pode fazer crescer é lida pela navegação, com `paginate`; o limite por pai (`limit_per`) fica para depois (item 9).
7. **Filtro pela associação com subconsulta, sem join:** `posts::author.has(authors::name.eq("Ana"))` gera `("author_id" IS NOT NULL AND "author_id" IN (SELECT "id" FROM "authors" WHERE ...))`, e `authors::posts.has(posts::title.contains("rust"))` gera `"id" IN (SELECT "author_id" FROM "posts" WHERE "author_id" IS NOT NULL AND (...))`. `exists()` é a mesma subconsulta sem condição.
   - O `IS NOT NULL` dentro da subconsulta é obrigatório. Sem ele, `NOT IN` sobre uma lista com `NULL` é sempre desconhecido, e `authors::posts.exists().not()` não devolveria nenhuma linha.
   - No `belongs_to`, o `IS NOT NULL` fica fora da subconsulta, sobre a chave deste Record, pelo mesmo motivo: sem ele, `NOT (NULL IN (...))` é desconhecido, e `samples::author.exists().not()` deixaria de fora as linhas de chave nula, que justamente não têm alvo.
   - As colunas da subconsulta são as do Record da associação (`Expr<Author>`). Por isso a falta de qualificação por tabela não troca uma coluna interna por uma externa.
   - A subconsulta conta na profundidade e nos parâmetros da consulta (`RORS-DB-015`, `RORS-DB-017`).
8. **Integridade no banco, como no documento 04.** Não há `dependent: :destroy`: a exclusão segue o `ON DELETE` da chave estrangeira. Uma linha de `belongs_to` obrigatório que não existe mais (FK ausente no banco) dá `RORS-DB-012` (`404`) na navegação e no `with`.
9. **Fora deste incremento:**
   - `has_many through`, entregue pelo [ADR 0081](0081-has-many-through.md), `scope` e `order`, entregues pelo [ADR 0082](0082-escopo-e-ordem-de-associacoes.md), `many_to_many`, entregue pelo [ADR 0150](0150-many-to-many.md), e associações polimórficas, entregues pelo [ADR 0154](0154-belongs-to-poly.md);
   - preload filtrado ou com limite por pai (`limit_per`) e preload aninhado (`then`);
   - joins no `QueryOf` e projeções (`select`), que continuam previstos na ADR 0005;
   - `counter_cache` e escrita aninhada; a validação aninhada chegou com o [ADR 0158](0158-changeset-aninhado.md).

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Campo `Assoc<T>` no struct (documento 04) | Exige excluir o campo do insert, do `Serialize` e do `PartialEq`, e o acesso ao que não foi carregado só falha em execução |
| `has_many` exigir o `belongs_to` inverso (trait no outro Record) | Ambíguo com duas chaves para a mesma tabela e na autorreferência; o struct oculto de colunas confere o campo sem isso |
| Coluna da chave estrangeira em string no `has_many` | Erro de digitação só aparece em execução |
| Join no lugar da subconsulta para filtrar | Exige qualificar todas as colunas e duplica linhas em `has_many`; fica com os joins previstos na ADR 0005 |
| `With` serializado (`{"record": ..., "loaded": ...}`) | O formato da resposta passaria a depender de como os dados foram carregados |
| Geradores (`model`, `scaffold`) antes das associações | O gerador precisaria mudar de novo para emitir associações |
| `db/schema.rs` e `sql!` neste incremento | O `sql!` exige um parser de SQL e introspecção por dialeto; é a frente de maior risco e não bloqueia as outras |

## Consequências

- **Positivas:**
  - navegação e carregamento antecipado tipados, com o mesmo código em SQLite e PostgreSQL;
  - nenhuma leitura implícita: o N+1 fica visível no código;
  - chave estrangeira errada não compila, nos dois lados da associação;
  - nenhuma dependência nova.
- **Negativas e riscos:**
  - o plural automático cobre só as regras regulares do inglês. `Person` vira `persons`, e `name = "people"` corrige;
  - o snake_case de siglas é literal (`HTTPLog` → `h_t_t_p_log`), e `name`/`fk` corrigem;
  - o tipo da associação (`products::category`) vive no módulo de colunas, que já tem as mesmas limitações do M2.3 (caminhos relativos de tipo, Records dentro de funções);
  - a mensagem de campo inexistente no `has_many` é a do compilador ("no field `product_id` on type `__Columns`"), sem nota em pt-BR;
  - o `with` carrega as linhas inteiras dos alvos. Para listas grandes, ainda falta projeção;
  - o filtro pela associação consulta a tabela do alvo inteira, sem política de acesso. Quando o módulo de autorização existir, `has(..)` com um valor vindo do cliente pode revelar a existência de linhas que o usuário não pode ler (um oráculo). O módulo precisa aplicar a política também dentro da subconsulta.
- **Migração e compatibilidade:**
  - aditiva. `belongs_to`, `has_many` e `has_one` deixam de ser erro de "planejado";
  - o derive passa a gerar o struct oculto `__Columns` no módulo de colunas e a constante oculta `__COLUMNS`;
  - nomes de associação viram nomes reservados no módulo de colunas e nos métodos do Record.
