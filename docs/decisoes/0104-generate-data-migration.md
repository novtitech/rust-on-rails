# 0104. `rors generate data_migration`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0007](0007-geradores-de-dados.md), [ADR 0103](0103-migrations-de-dados.md), [docs/07](../07-cli.md#rors-generate-data_migration-backfillproductslugs)

## Contexto

As migrations de dados existem desde o [ADR 0103](0103-migrations-de-dados.md), mas escrevê-las à mão pede quatro passos fáceis de errar: o arquivo com o carimbo, o `mod` na pasta, o `#[path]` no `src/lib.rs` e a assinatura exata da função. A docs/04 previa `rors g data_migration`.

## Decisão

1. **`rors g data_migration <NomeEmCamel>`** (também `data-migration`, e `kind: "data_migration"` no MCP) cria `db/data_migrations/d<carimbo>_<nome>.rs` e acrescenta o `mod` em `db/data_migrations/mod.rs`, criado na primeira vez. O prefixo `d` separa os arquivos dos de schema (`m…`), e o carimbo segue a mesma regra de nunca repetir.
2. **Liga o módulo uma vez:** se `src/lib.rs` ainda não declara `mod data_migrations;`, o gerador o põe logo depois de `mod migrations;`. Sem esse ponto de referência, não edita o arquivo e avisa com o trecho a colar.
3. **A função gerada falha até ser escrita,** com `RORS-DB-035` e o caminho do arquivo. Uma função que devolvesse `DataStep::Done` ficaria marcada como concluída no primeiro `db data`, e a migration escrita depois nunca rodaria. O `db data` devolve esse erro sem o embrulho do `RORS-DB-033`, porque ele já diz o que fazer.
4. **O exemplo de lote vai no comentário** da função (filtro por `id > cursor`, ordem por `id`, `limit`), e o projeto gerado continua passando no `rors verify` sem edição.
5. **O `rors new` não muda:** a pasta aparece na primeira migration de dados.
6. **Recusa** nome fora de CamelCase, palavra reservada, nome repetido e projeto sem banco, antes de escrever.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Corpo gerado com `DataStep::Done` | O primeiro `db data` marcaria a migration como concluída sem fazer nada |
| Corpo com `todo!()` | Pânico no meio do `db data`, sem código de erro nem caminho do arquivo |
| Criar `db/data_migrations/` no `rors new` | Uma pasta e um módulo vazios em todo projeto, para um recurso usado de vez em quando |

## Consequências

- **Positivas:**
  - a migration de dados certa em um comando, com o lugar de escrever o lote apontado pelo erro.
- **Negativas e riscos:**
  - um `src/lib.rs` muito alterado pode não ter o ponto de referência; nesse caso o gerador avisa em vez de editar.
- **Migração e compatibilidade:**
  - comando novo, variante `DbError::UnimplementedDataMigration` e o código `RORS-DB-035`.
