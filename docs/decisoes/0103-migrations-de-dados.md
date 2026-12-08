# 0103. Migrations de dados: lotes retomáveis, separados das de schema

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0003](0003-fundacao-da-camada-de-dados.md), [ADR 0087](0087-lotes.md), [docs/04 §4.11](../04-camada-de-dados.md#411-migrations)

## Contexto

Copiar `stock` para `quantity`, preencher um `slug` novo ou corrigir dados antigos não cabe numa migration de schema. Ela roda numa transação só ([ADR 0003](0003-fundacao-da-camada-de-dados.md)), trava a tabela inteira enquanto atualiza milhões de linhas e atrasa o deploy. Se falha no meio, tudo é desfeito e começa do zero. A docs/04 previa migrations de dados separadas, em lotes, retomáveis e fora do caminho do deploy.

## Decisão

1. **`#[data_migration("AAAAMMDDhhmmss_nome")]`** registra uma `async fn nome(tx: &mut Tx, after: Option<i64>) -> Result<DataStep, DbError>`, descoberta no link como as de schema. A versão define a ordem, com o mesmo formato e as mesmas regras de duplicidade (`RORS-DB-004`, `RORS-DB-005`).
2. **A função processa um lote** a partir do cursor (`None` no primeiro) e devolve `DataStep::Next(cursor)` ou `DataStep::Done`. O cursor é um `i64`, normalmente o último `id` processado; o framework não impõe como o lote é escolhido.
3. **Um lote por transação, junto com o cursor:** o `DataMigrator` abre a transação, lê o progresso em `rors_data_migrations`, chama a função e grava o cursor novo antes do commit. Um lote vale uma vez só. Uma falha desfaz só o lote (`RORS-DB-033`, com o cursor na mensagem), e a próxima execução retoma dali.
4. **O cursor precisa crescer.** `DataStep::Next` com cursor menor ou igual ao anterior é erro (`RORS-DB-034`), e não um laço infinito.
5. **Exclusão:** a linha de progresso é criada antes do primeiro lote e travada com `FOR UPDATE` no PostgreSQL durante cada lote. No SQLite, as escritas já são serializadas.
6. **Comandos separados:** `db data` roda as pendentes até o fim, e `db data status` mostra o cursor de cada uma, com `--json`, no binário do app e no `rors db data`. O `db migrate` não as roda.
7. **Fora deste incremento:** o gerador `rors g data_migration` e a pasta `db/data_migrations/` no projeto gerado; rodar migrations de dados no `worker`; limite de lotes por execução.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma função que recebe o `Db` e itera sozinha | O framework não saberia onde ela parou; retomar exigiria cada aplicação guardar o próprio progresso |
| Cursor gravado depois do commit do lote | Uma queda entre os dois repetiria o lote; com os dois na mesma transação, não há janela |
| Rodar no `db migrate`, depois das de schema | Uma migration de dados longa atrasaria o deploy, que é o que se quer evitar |
| Cursor genérico (texto ou JSON) | O caso comum é o `id`; um `i64` deixa a regra "precisa crescer" verificável |

## Consequências

- **Positivas:**
  - backfills longos sem travar o deploy, retomáveis e sem repetir lotes.
- **Negativas e riscos:**
  - um lote grande demais segura a transação e as linhas por mais tempo; o tamanho do lote é da aplicação;
  - um passo que não use o cursor (sempre o mesmo lote) só é pego se repetir o cursor.
- **Migração e compatibilidade:**
  - API nova (`#[data_migration]`, `DataStep`, `DataMigrator`), tabela `rors_data_migrations`, métodos novos na porta `DatabaseAdmin` (com implementação padrão), comandos `db data` e `db data status` e os códigos `RORS-DB-033` e `RORS-DB-034`.
