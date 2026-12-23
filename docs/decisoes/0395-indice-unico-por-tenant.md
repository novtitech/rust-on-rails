# 0395. O índice único que não inclui o tenant no `db lint`

- **Status:** Proposta
- **Data:** 2026-12-22
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0387](0387-multi-tenant-por-linha.md), [ADR 0393](0393-indice-do-tenant-no-db-lint.md), [ADR 0394](0394-coluna-do-tenant-obrigatoria.md), [docs/04](../04-camada-de-dados.md)

## Contexto

Num Record com `#[record(tenant = "..")]` ([ADR 0387](0387-multi-tenant-por-linha.md)), as linhas de cada tenant ficam separadas nas consultas, mas não nos índices únicos. Um `t.string("code").unique()` vale para a tabela inteira, com dois efeitos:

- **Funcional:** dois tenants não podem usar o mesmo `code`. O segundo recebe um erro de unicidade por um valor que ele nunca viu.
- **Vazamento:** esse erro conta a um tenant que o valor já existe em outro. Ele vira um oráculo para descobrir códigos, e-mails ou nomes de outros clientes ([OWASP A01](https://owasp.org/Top10/2025/), exposição entre tenants).

O índice certo quase sempre é composto e começa pelo tenant: `(account_id, code)`. O [ADR 0393](0393-indice-do-tenant-no-db-lint.md) já conhece os índices do fim das migrations.

## Decisão

1. **`tenant_global_unique_index` (aviso):** uma tabela de Record com tenant tem um índice único (`.unique()` ou `add_unique_index`) que não inclui a coluna do tenant. Há um aviso por índice, com as colunas dele.
2. **A correção sugere o índice único que começa pelo tenant**, com as mesmas colunas, e apagar o global. Numa tabela com dados, ela sugere a variante concorrente.
3. **Contam como "por tenant"** os índices únicos que incluem a coluna em qualquer posição. `(code, account_id)` também garante unicidade por tenant. A regra do [ADR 0393](0393-indice-do-tenant-no-db-lint.md) continua avisando se nenhum índice começar pelo tenant.
4. **É aviso, e não erro.** Há unicidade global legítima: um `slug` público de tenant, ou um identificador externo único no mundo todo. O aviso explica o vazamento, e o time decide.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Erro | Barraria a unicidade global legítima. |
| Incluir o tenant automaticamente nos índices únicos do DSL | O DSL não sabe quais tabelas são de Records com tenant, e mudaria em silêncio o significado de uma migration. |
| Esconder o erro de unicidade (resposta genérica) | Tira a mensagem útil de quem erra dentro do próprio tenant e não resolve o problema funcional. |

## Consequências

- Apps com multi-tenant e índices únicos globais em tabelas com tenant ganham um aviso por índice.
- A chave primária `id` não é um índice do DSL e fica fora da conta.

## Fora deste incremento

- O mesmo aviso para as validações de unicidade do changeset (`unique`), quando existirem por tenant.
