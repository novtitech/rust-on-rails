# ADR 0155: join tipado no query builder

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O ADR 0005 previa joins com `filter` sobre as tabelas ligadas, e a docs/04 §4.4 previa `.join(products::category)` com projeção em tupla das duas tabelas. Já existiam três peças vizinhas:

- `has` e `exists` (ADR 0006): filtram pela tabela ligada com uma subconsulta, mas não leem colunas dela nem ordenam por elas;
- `join_load` (ADR 0107): traz o alvo inteiro com `LEFT JOIN`, mas filtros e ordem valem só para a tabela da consulta;
- `select` (ADR 0090): projeção tipada, mas só da própria tabela.

Faltava ordenar pela tabela ligada (posts pelo nome do autor) e ler colunas das duas numa linha só, sem escrever `sql!`.

## Decisão

- **`QueryOf<R>::join(belongs_to)`** devolve `Joined<R, T>`, um tipo próprio. A alternativa prevista, `QueryOf<R, J = ()>`, mudaria a assinatura do tipo mais usado da API.
- **SQL:** `SELECT … FROM (<R>) AS "p" INNER JOIN (<T>) AS "j" ON "j"."id" = "p"."<fk>"`. Cada lado é uma subconsulta com os próprios filtros e o soft delete. Assim as condições de cada lado continuam com colunas sem qualificação, como no resto do builder, e uma coluna de mesmo nome nas duas tabelas não fica ambígua.
- **`INNER JOIN`:** quem não tem alvo fica de fora (chave nula, ou alvo apagado por soft delete). Quem precisa deles usa o `join_load`, que devolve o alvo opcional.
- **O lado de cada item vem do tipo.** `filter`, `order` e `select` são genéricos numa marca: `OnBase` para `Expr<R>`, `Order<R>` e `TypedColumn<R, _>`, e `OnJoined` para os de `T`. Um trait com uma implementação por marca não tem sobreposição, e o compilador deduz a marca pelo Record do item.
- **Join da tabela com ela mesma** (`nodes::parent`): com `R == T`, as duas marcas servem, e o compilador pede a anotação. O lado vem explícito: `.filter::<OnJoined>(..)`, `.order::<OnBase>(..)` e `.select::<(OnBase, OnJoined), _>(..)`.
- **Ordem e limites pedidos antes do `join`** passam para a consulta de fora. Valem para os pares, não para a subconsulta de `R`. A ordem termina no `id` de `R`.
- **Fim da consulta:**
  - `all` devolve `Vec<(R, T)>`;
  - `first` devolve `Option<(R, T)>`;
  - `count` conta os pares;
  - `select` aceita uma coluna ou uma tupla de até 4, de qualquer lado.
- **A trava `for_update` da consulta** vai para a subconsulta de `R` e, como no resto do builder, só vale dentro de uma transação.

## Alternativas consideradas

- **Colunas qualificadas com a tabela em todo o builder:** exigiria mudar a árvore de condições, o `Debug` e as subconsultas das associações, e mesmo assim não resolveria o join da tabela com ela mesma, que precisa de apelidos.
- **`LEFT JOIN` com `Option<T>`:** já existe como `join_load`. Num join para filtrar e ordenar, o caso comum é exigir o alvo.
- **Escolher o lado pelo nome do método (`filter_joined`, `order_joined`):** dobraria a API, e a marca só precisa aparecer no join de uma tabela com ela mesma.

## Consequências

- Listas ordenadas pela tabela ligada e relatórios com colunas das duas tabelas ficam tipados, sem `sql!`.
- Nova API pública: `Joined`, `JoinedSelect`, `JoinFilter`, `JoinOrder`, `JoinColumn`, `JoinProjection`, `OnBase` e `OnJoined`. Os traits são selados, então novos lados (outros joins) podem ser acrescentados sem quebrar ninguém.
- Fora deste incremento:
  - agregações e `group_by` sobre o join (as agregações chegaram no ADR 0274, e o `group_by` no ADR 0276);
  - join por `has_many` (chegou no ADR 0282) e por `has_one` (chegou no ADR 0287) e `many_to_many` (chegou no ADR 0288) e `through` (chegou no ADR 0289);
  - mais de um join por consulta (o segundo join, a partir da tabela da consulta, chegou no [ADR 0343](0343-segundo-join.md));
  - `paginate` no join (chegou no ADR 0275).
