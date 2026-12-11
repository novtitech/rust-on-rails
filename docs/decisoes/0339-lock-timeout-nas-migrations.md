# 0339. Espera máxima por lock nas migrations

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0338](0338-prazo-do-job-da-migracao.md), [ADR 0101](0101-indice-concorrente.md), [ADR 0043](0043-lint-de-migrations.md), [docs/04](../04-camada-de-dados.md)

## Contexto

No PostgreSQL, um `ALTER TABLE` precisa de um lock exclusivo da tabela. Se uma transação da aplicação está lendo a tabela, por exemplo uma consulta longa ou uma transação esquecida aberta, o `ALTER TABLE` espera. Enquanto ele espera na fila, toda consulta que chega depois, inclusive um simples `SELECT`, espera atrás dele. Uma migração rápida vira uma parada do app inteiro, que dura tanto quanto a transação mais longa.

O [ADR 0338](0338-prazo-do-job-da-migracao.md) deu prazo ao `Job` da migração no Kubernetes, mas o prazo do processo não resolve isso. Durante os 10 minutos do `Job`, o app fica parado na fila do lock. O ADR 0338 deixou o `lock_timeout` para depois.

## Decisão

1. **Cada migration roda com `SET LOCAL lock_timeout` no PostgreSQL,** na mesma transação, depois do *advisory lock* que serializa os migrators. A espera vale para o `db migrate` e o `db rollback`.
2. **`database.migration_lock_timeout` define o prazo:** padrão `10s`, até `10m`, e `0s` desliga. Passado o prazo, o PostgreSQL cancela o comando (`55P03`). A migration é desfeita e a CLI responde `RORS-DB-040`, dizendo que outra transação segurava a tabela e que basta rodar de novo, de preferência fora do pico. As consultas que estavam na fila seguem.
3. **`Migrator::with_lock_timeout(Duration)`** troca o prazo para quem usa o `Migrator` direto. O `Migrator::new` já sai com 10 segundos.
4. **`SET LOCAL`, não `SET`:** o prazo acaba com a transação e não muda a conexão devolvida ao pool.
5. **No SQLite, não se aplica.** O `BEGIN IMMEDIATE` já pega a trava do banco inteiro, e o SQLite não tem fila de locks por tabela.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Sem prazo, como antes | O `ALTER TABLE` na fila para o app inteiro enquanto a transação mais longa durar |
| `statement_timeout` | Cancela também um comando que está trabalhando, como um `UPDATE` grande de uma migration de dados; o problema é a espera, não a duração |
| Tentar de novo sozinho, algumas vezes | Repete a parada a cada tentativa; quem roda a migração decide a hora, com o erro na mão |
| Padrão de 1 minuto ou mais | Um minuto de app parado já é uma queda; 10 segundos cobrem a espera normal de transações curtas |

## Consequências

- **Positivas:**
  - uma migração que encontra a tabela ocupada desiste em segundos, sem parar o app, e roda de novo depois.
- **Negativas e riscos:**
  - num banco com transações longas frequentes, a migração pode falhar até achar uma janela. A saída é rodá-la fora do pico ou aumentar o prazo.
- **Migração e compatibilidade:**
  - quem rodava migrations que esperavam por muito tempo e passavam agora recebe `RORS-DB-040` depois de 10 segundos;
  - `DbError` ganha a variante `MigrationLockTimeout` (o enum é `#[non_exhaustive]`).
- **Fora deste incremento:**
  - o mesmo prazo nas migrations com índice concorrente, que rodam fora de transação ([ADR 0101](0101-indice-concorrente.md)) e já não bloqueiam as escritas;
  - o prazo nas migrations de dados (`rors g data_migration`) (chegou no [ADR 0341](0341-lock-timeout-nas-migrations-de-dados.md)).
