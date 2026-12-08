# 0098. `EXISTS` correlacionado: pelo `has` e pelo `in_query`, sem API à parte

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0006](0006-associacoes.md), [ADR 0094](0094-in-query.md), [docs/04 §4.6](../04-camada-de-dados.md#46-query-builder-referência-completa)

## Contexto

A docs/04 previa `.filter(exists(Review::query().filter(reviews::product_id.eq(products::id))))`, uma subconsulta correlacionada. Hoje dois recursos já filtram pela existência de linhas em outra tabela:

- o `has` das associações ([ADR 0006](0006-associacoes.md)): `products::reviews.has(reviews::rating.ge(4))`;
- o `in_query` ([ADR 0094](0094-in-query.md)), sem associação declarada: `products::id.in_query(Review::query().filter(reviews::rating.ge(4)), reviews::product_id)`.

Os dois geram `id IN (SELECT product_id FROM reviews WHERE … AND product_id IS NOT NULL)`. Isso é equivalente ao `EXISTS` correlacionado: devolve as mesmas linhas, e o PostgreSQL e o SQLite planejam as duas formas como semi-join.

## Decisão

1. **Não há `exists(..)` no query builder.** "Produtos com avaliação ≥ 4" se escreve com o `has`, quando a associação existe, ou com o `in_query`, quando não existe.
2. **"Com ao menos uma linha associada"**, sem condição, é o `exists()` da associação (`products::reviews.exists()`), que já existe desde o ADR 0006; sem associação, é o `in_query` com a consulta inteira: `products::id.in_query(Review::query(), reviews::product_id)`.
3. **A negação** (`.not()`) dá "sem nenhuma linha que passe", com o `NULL` tratado como nos ADRs 0006 e 0094: nunca esvazia o resultado.
4. A docs/04 passa a mostrar as duas formas na linha "EXISTS" da referência.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `exists(query)` com coluna comparada à da consulta de fora | Exige um tipo de condição que cita duas tabelas (`reviews::product_id.eq(products::id)`), mais um lugar onde errar a correlação, e daria uma segunda forma de escrever o que `has` e `in_query` já escrevem |
| Trocar o SQL do `has` para `EXISTS` | Mesmo resultado e mesmo plano nos dois bancos; mudaria o SQL que os testes e o `explain` já mostram, sem ganho |

## Consequências

- **Positivas:**
  - uma forma óbvia de filtrar pela existência de linhas;
  - nenhum tipo novo de condição entre tabelas.
- **Negativas e riscos:**
  - quem procura por `exists` não o encontra; a referência da docs/04 aponta para `has` e `in_query`.
- **Migração e compatibilidade:**
  - nenhuma; só documentação.
