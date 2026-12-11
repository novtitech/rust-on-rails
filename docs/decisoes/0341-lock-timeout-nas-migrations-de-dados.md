# 0341. Espera máxima por lock nas migrations de dados

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0339](0339-lock-timeout-nas-migrations.md), [ADR 0103](0103-migrations-de-dados.md), [ADR 0104](0104-generate-data-migration.md), [docs/04](../04-camada-de-dados.md)

## Contexto

O [ADR 0339](0339-lock-timeout-nas-migrations.md) limitou a espera por lock das migrations de schema e deixou as migrations de dados para depois. Um lote de `rors db data` também pede locks, só que de linhas: um `UPDATE` em lote espera qualquer transação da aplicação que segure uma dessas linhas. Sem prazo, o `db data` fica parado enquanto a transação mais longa durar. Enquanto espera, o lote segura os locks das linhas que já alterou, e as requisições que tocam essas linhas também esperam.

## Decisão

1. **Cada lote roda com `SET LOCAL lock_timeout` no PostgreSQL,** na transação do lote, com o mesmo `database.migration_lock_timeout` das migrations de schema (padrão `10s`, até `10m`; `0s` desliga). Não há chave nova: é a mesma decisão de quanto uma migração pode fazer o app esperar.
2. **O prazo começa depois do `FOR UPDATE` da linha de progresso.** Um segundo `db data` concorrente continua esperando a vez, como antes (ADR 0103), e não falha porque o primeiro está num lote longo. O prazo vale só para os locks que o próprio lote pede.
3. **Passado o prazo, só o lote é desfeito (`RORS-DB-041`).** O cursor fica onde estava e o próximo `db data` retoma do mesmo ponto. O erro tem código próprio, e não `RORS-DB-033` (lote que falhou), porque a correção é outra: não há nada a consertar no código, basta rodar de novo, de preferência fora do pico, ou com lotes menores.
4. **O erro do driver é reconhecido na cadeia de motivos.** O lote devolve um `DbError` que embrulha o `sqlx::Error`; o `DataMigrator` percorre os `source()` atrás do SQLSTATE `55P03`.
5. **`DataMigrator::with_lock_timeout(Duration)`** troca o prazo para quem usa o `DataMigrator` direto; o `DataMigrator::new` já sai com 10 segundos. No SQLite, não se aplica.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Chave própria (`database.data_migration_lock_timeout`) | Mais uma chave para a mesma decisão; quem precisar de prazos diferentes usa `with_lock_timeout` |
| Prazo desde o início da transação do lote | Um `db data` concorrente falharia ao esperar a linha de progresso, travada pelo outro processo durante um lote inteiro |
| Reaproveitar `RORS-DB-033` | A mensagem manda corrigir o código; a espera por lock não é defeito do lote |
| `statement_timeout` | Cancela também um lote grande que está trabalhando; o problema é a espera |

## Consequências

- **Positivas:**
  - um lote que encontra linhas ocupadas desiste em segundos, e a próxima execução retoma do mesmo cursor.
- **Negativas e riscos:**
  - lotes grandes, que tocam muitas linhas, têm mais chance de encontrar uma ocupada; a saída é diminuir o lote ou rodar fora do pico.
- **Migração e compatibilidade:**
  - um lote que esperava mais de 10 segundos por um lock e passava agora recebe `RORS-DB-041`; para o comportamento anterior, `database.migration_lock_timeout = "0s"` (que desliga também o das migrations de schema);
  - `DbError` ganha a variante `DataMigrationLockTimeout` (o enum é `#[non_exhaustive]`).
- **Fora deste incremento:**
  - o prazo nas migrations com índice concorrente, que seguem fora de transação ([ADR 0101](0101-indice-concorrente.md)).
