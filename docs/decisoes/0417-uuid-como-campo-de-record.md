# 0417. `Uuid` como tipo de campo dos Records

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0004](0004-records-e-changesets.md), [ADR 0359](0359-coluna-json-no-record.md), [ADR 0368](0368-tipo-da-coluna-do-dual-write.md), [docs/04](../04-camada-de-dados.md)

## Contexto

O DSL das migrations cria colunas `t.uuid(..)` desde o M2.1: `UUID` no PostgreSQL e `BLOB` no SQLite. Nenhum tipo de campo de Record lia ou gravava essas colunas, e o `sql!` deixava passar o parâmetro sem conferência. Quem precisava de um identificador público que não revela a quantidade de linhas (um token de convite, um id exposto na URL) guardava o UUID como `String`, com duas grafias possíveis para o mesmo valor. O docs/07 lista o tipo `uuid` dos geradores como planejado, e ele depende do tipo de campo.

## Decisão

1. **`rors::record::Uuid`**, um tipo do RoRs sobre a crate `uuid`, como `Timestamp` e `Date` são sobre o `time`. Nenhum tipo da crate aparece na API pública. A API:
   - `Uuid::now_v7()`: ordenado pelo instante, o que mantém os índices compactos, e aleatório no resto;
   - `from_u128` e `as_u128`;
   - `Display` na forma canônica, com hífens e em minúsculas;
   - `FromStr` e `Deserialize` só na forma `8-4-4-4-12`, com maiúsculas ou minúsculas. Sem hífens, entre chaves ou `urn:uuid:` é recusado, para uma só grafia na entrada. A mensagem de erro corta o valor em 64 caracteres.
2. **Armazenamento, na coluna que o DSL já cria:** `UUID` no PostgreSQL e os 16 bytes no `BLOB` do SQLite, a codificação nativa do `sqlx`. A ordem dos bytes é a ordem do valor, então `order(coluna)` segue o tempo para a versão 7. Outro valor na coluna é erro de leitura (`RORS-DB-003`, com `tabela.coluna`).
3. **Integrações:**
   - o query builder compara (`eq`, `is_null`, `order`);
   - o `sql!` aceita o `Uuid` como parâmetro e o confere contra uma coluna `Uuid` do `db/schema.rs`. No SQLite, o schema vê a coluna como `Binary`, e o `Uuid` também é aceito ali;
   - os contratos o descrevem como `string`, com `format: "uuid"` no JSON Schema;
   - o lint do `dual_write` confere que um campo `Uuid` grava numa coluna `uuid` ([ADR 0368](0368-tipo-da-coluna-do-dual-write.md)).
4. **Dependências:** o `rors-record` passa a depender do `uuid` do workspace, que o `rors-web`, o `rors-jobs` e o `rors-mailer` já usam, e o `sqlx` ganha a feature `uuid`. Nenhuma crate nova entra na árvore.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gravar no SQLite o texto canônico, em `TEXT` | O DSL já cria `BLOB` para `t.uuid(..)` no SQLite. Mudar o tipo da coluna faria bancos criados antes e depois divergirem. Gravar texto num `BLOB` confundiria o `db/schema.rs`. |
| Reexportar `uuid::Uuid` | Prenderia a API pública à crate. Com o tipo próprio, a implementação pode mudar, como mudou a de data e hora ([ADR 0004](0004-records-e-changesets.md)). |
| Aceitar todas as formas que a crate lê | Duas grafias do mesmo valor numa URL ou num corpo atrapalham o cache e a comparação de texto. A forma canônica é a que o RoRs escreve. |
| Trocar a chave primária `Id<T>` por UUID | Mudança muito maior: associações, rotas, contratos e cursores dependem do `i64`. O `Uuid` como campo resolve o identificador público sem mexer na chave. |

## Consequências

- Um Record pode ter `pub public_id: Uuid` com `t.uuid("public_id").unique()`, e a action pode buscar por ele com `find_by(tabela::public_id.eq(id))`.
- O tipo `uuid` nos geradores (`campo:uuid`) fica para um incremento seguinte.

## Fora deste incremento

- `campo:uuid` nos geradores (`model`, `resource`, `scaffold`, `migration`) e no `rors g api` (chegou no ADR 0418).
- O `Uuid` como chave primária.
