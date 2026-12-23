# 0393. A coluna do tenant e o índice dela no `db lint`

- **Status:** Proposta
- **Data:** 2026-12-12
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0387](0387-multi-tenant-por-linha.md), [ADR 0391](0391-check-tenant.md), [ADR 0043](0043-lint-de-migrations.md), [ADR 0102](0102-lint-de-records.md), [ADR 0351](0351-lint-do-dual-write.md), [docs/04](../04-camada-de-dados.md)

## Contexto

Um Record com `#[record(tenant = "..")]` ([ADR 0387](0387-multi-tenant-por-linha.md)) põe `coluna = tenant` em toda consulta, escrita e associação. Dois erros passam despercebidos até produção:

- Se as migrations não criam a coluna (nome errado no atributo, ou migration esquecida), toda consulta do Record falha.
- Se nenhum índice começa pela coluna, cada consulta varre a tabela. Isso não aparece no desenvolvimento, com poucas linhas, e aparece em produção, com todas as linhas de todos os tenants.

O registro do Record já leva a coluna do tenant ([ADR 0391](0391-check-tenant.md)), e o `db lint` já cruza os Records com as colunas que as migrations criam (ADRs [0102](0102-lint-de-records.md) e [0351](0351-lint-do-dual-write.md)).

## Decisão

1. **`tenant_column_missing` (erro):** as migrations criam a tabela do Record e não criam a coluna do tenant. A correção sugere `t.references("<coluna>", "<tabela do tenant>").index()` ou corrigir o nome no atributo.
2. **`tenant_column_without_index` (aviso):** a coluna existe, mas nenhum índice começa por ela. Contam:
   - o `add_index` (e o `add_index_concurrently`) cuja primeira coluna é a do tenant, inclusive um índice composto como `(account_id, created_at)`;
   - o `.index()` e o `.unique()` da coluna.

   Um índice em que a coluna do tenant não é a primeira não serve ao filtro e não conta. Renomear a coluna leva o índice junto, e apagá-la leva os índices dela.
3. **Fora da conta, como nas outras regras de Records:** uma tabela que o DSL não criou, ou que um `m.sql` cita junto com a coluna, porque o lint não interpreta SQL escrito à mão.
4. É aviso, e não erro, porque uma tabela pequena por natureza pode dispensar o índice. O aviso diz o custo e a correção, com `add_index_concurrently` para não travar a tabela com dados ([ADR 0101](0101-indice-concorrente.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Conferir o índice no banco, no `check tenant` | Precisaria de uma conexão e de consultas ao catálogo por dialeto. O `db lint` roda sem conexão, no `verify` e no CI, e já conhece as migrations. |
| Criar o índice automaticamente para a coluna do tenant | A migration é do app. Um índice que o framework cria por fora sai do `db/schema.rs`, do rollback e do controle de quem revisa a migration. |
| Erro para a falta de índice | Barraria tabelas pequenas por natureza, em que o índice não compensa. |

## Consequências

- Apps com multi-tenant ganham um aviso por Record sem índice no tenant. A correção é uma migration.
- O lint não sabe se a coluna do tenant é a mesma do índice criado em SQL à mão; nesse caso ele não diz nada.

## Fora deste incremento

- Conferir que a coluna do tenant é `NOT NULL` (chegou no ADR 0394).
- Conferir os índices únicos que deveriam incluir o tenant (um `code` único por tenant, e não global) (chegou no ADR 0395).
