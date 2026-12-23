# 0394. A coluna do tenant que aceita `NULL` no `db lint`

- **Status:** Proposta
- **Data:** 2026-12-12
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0387](0387-multi-tenant-por-linha.md), [ADR 0393](0393-indice-do-tenant-no-db-lint.md), [docs/04](../04-camada-de-dados.md)

## Contexto

Um Record com `#[record(tenant = "..")]` filtra toda consulta por `coluna = tenant` ([ADR 0387](0387-multi-tenant-por-linha.md)). Uma linha com a coluna em `NULL` não casa com nenhum tenant. O Record não a grava assim, porque toda escrita preenche a coluna com o tenant do escopo. Mas ela pode surgir por SQL escrito à mão, por um import ou por outro sistema no mesmo banco. Essa linha some para todos, sem erro. Uma coluna `.nullable()` deixa isso possível, e é fácil de criar por engano, por exemplo ao acrescentar a coluna numa tabela que já tem linhas.

O [ADR 0393](0393-indice-do-tenant-no-db-lint.md) já confere a existência e o índice da coluna do tenant no `db lint`.

## Decisão

1. **`tenant_column_nullable` (aviso):** a coluna do tenant, no fim das migrations, aceita `NULL`. A mensagem diz o efeito (a linha sem tenant não aparece para nenhum tenant). A correção diz como resolver: preencher as linhas sem tenant e tornar a coluna obrigatória, ou criá-la sem `.nullable()`.
2. Como o DSL não muda a nulidade de uma coluna existente, a correção numa tabela com dados é um `m.sql(.. SET NOT NULL ..)`. Uma tabela cujo `m.sql` cita a coluna fica de fora da conta, como nas outras regras do tenant, e o aviso some depois dessa migration.
3. É aviso, e não erro: o caminho seguro para acrescentar o tenant numa tabela com dados passa por uma fase em que a coluna é nula (expand/contract). Barrar essa fase seria pior.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Erro | Barraria a fase intermediária legítima de acrescentar o tenant numa tabela existente. |
| Um `change_null` no DSL | É outra decisão, sobre o DSL de migrations, e não sobre o tenant. O `m.sql` resolve hoje. |
| Conferir as linhas com `NULL` no banco | Precisaria de conexão e de varrer a tabela. O lint roda sem conexão. |

## Consequências

- Apps com a coluna do tenant nula ganham um aviso por Record até a migration que a torna obrigatória.

## Fora deste incremento

- Conferir os índices únicos que deveriam incluir o tenant (um `code` único por tenant, e não global) (chegou no ADR 0395).
