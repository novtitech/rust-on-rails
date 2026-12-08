# 0101. Índices concorrentes: `add_index_concurrently` fora de transação

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0003](0003-fundacao-da-camada-de-dados.md), [ADR 0043](0043-lint-de-migrations.md), [docs/04 §4.11](../04-camada-de-dados.md#411-migrations)

## Contexto

No PostgreSQL, `CREATE INDEX` bloqueia as escritas na tabela enquanto o índice é construído: numa tabela grande, são minutos de pedidos parados. O lint já avisa (`index_on_existing_table`, [ADR 0043](0043-lint-de-migrations.md)), mas a única saída era aceitar o risco. `CREATE INDEX CONCURRENTLY` não bloqueia, só que não roda dentro de transação, e toda migration roda numa ([ADR 0003](0003-fundacao-da-camada-de-dados.md)). A docs/04 previa o recurso, com a migration fora de transação.

## Decisão

1. **`m.add_index_concurrently(tabela, &[colunas])`** e **`m.add_unique_index_concurrently(..)`** geram `CREATE [UNIQUE] INDEX CONCURRENTLY` no PostgreSQL. O rollback é `DROP INDEX CONCURRENTLY`. No SQLite, que não tem a opção nem bloqueia por linha, são índices comuns, na transação de sempre.
2. **Sozinho na migration.** Fora de transação, uma falha no meio deixaria as outras operações aplicadas pela metade. Uma migration com índice concorrente só pode ter outros índices concorrentes; misturada, a definição é recusada antes de tocar no banco (`RORS-DB-009`) e o `rors db lint` aponta o erro.
3. **Exclusão entre migrators:** a migration roda numa conexão com o *advisory lock* de sessão, com o mesmo número do lock de transação das demais, e confere de novo se a versão já foi aplicada antes de rodar. O `CREATE INDEX CONCURRENTLY` espera as transações abertas no banco terminarem; se outro migrator esperasse o lock dentro de uma transação, os dois ficariam presos (o PostgreSQL acusa *deadlock*). Por isso todo migrator passa a pegar o lock com `pg_try_advisory_xact_lock` (e `pg_try_advisory_lock`, na sessão), desfazendo a transação e tentando de novo a cada 50 ms, sem esperar dentro dela.
4. **Limpeza na falha:** um `CREATE INDEX CONCURRENTLY` que falha (índice único com valores repetidos, `statement_timeout`) deixa um índice inválido, que faria a próxima tentativa falhar com "já existe". O migrator roda `DROP INDEX CONCURRENTLY IF EXISTS` nos índices da migration antes de devolver o erro (`RORS-DB-007`), e a versão fica pendente.
5. **Lint:** o índice concorrente não é apontado como `index_on_existing_table`, e a correção sugerida para esse aviso passa a ser usá-lo.
6. **Limite conhecido:** se o processo morrer durante a criação, não há quem limpe; o índice inválido fica, e a documentação diz como apagá-lo.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `m.without_transaction()` para a migration inteira | Libera qualquer operação fora de transação, e uma falha no meio deixa o schema pela metade |
| Tornar todo `add_index` concorrente no PostgreSQL | Mudaria o comportamento das migrations existentes e exigiria que todo índice ficasse sozinho |
| Apagar, antes de criar, um índice com o mesmo nome | Apagaria um índice válido criado à mão, sem aviso |

## Consequências

- **Positivas:**
  - índices em tabelas grandes sem parar as escritas;
  - a falha comum (valores repetidos) não deixa lixo no banco.
- **Negativas e riscos:**
  - uma migration a mais por índice concorrente;
  - o processo morto no meio exige limpeza manual.
- **Migração e compatibilidade:**
  - API nova (`Migration::add_index_concurrently`, `Migration::add_unique_index_concurrently`). A mensagem de correção do aviso `index_on_existing_table` mudou.
