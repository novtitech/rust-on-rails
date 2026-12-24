# 0425. Lint do `ADD COLUMN` escrito à mão que reescreve a tabela

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0420](0420-lint-de-set-not-null.md), [ADR 0421](0421-lint-de-alter-column-type.md), [ADR 0043](0043-lint-de-migrations.md), [ADR 0103](0103-migrations-de-dados.md), [docs/04 §4.11](../04-camada-de-dados.md)

## Contexto

Desde o PostgreSQL 11, `ADD COLUMN .. DEFAULT <constante>` só grava o padrão no catálogo, sem tocar nas linhas. Uma expressão estável, como `now()`, também. A exceção é a coluna que precisa de um valor próprio em cada linha existente:

- o padrão volátil, como `gen_random_uuid()`, `random()` e `clock_timestamp()`;
- os tipos `serial`, que são um `DEFAULT nextval(..)`;
- a coluna `GENERATED .. AS IDENTITY`;
- a coluna `GENERATED ALWAYS AS (..) STORED`.

Nesses casos, o PostgreSQL reescreve a tabela inteira com o lock mais forte. O DSL não gera nenhum deles, então aparecem só no SQL escrito à mão, que o lint lê desde o [ADR 0420](0420-lint-de-set-not-null.md).

## Decisão

1. **Regra `add_column_rewrite` (`Lint::AddColumnRewrite`), como aviso.** Ela aponta o `ALTER TABLE .. ADD [COLUMN] [IF NOT EXISTS]` sobre uma tabela criada em migration anterior quando a coluna tem:
   - um `DEFAULT` com uma das funções voláteis conhecidas (`gen_random_uuid`, `uuidv4`, `uuidv7`, `uuid_generate_v1`, `uuid_generate_v1mc`, `uuid_generate_v4`, `random`, `clock_timestamp`, `timeofday`, `nextval`, `txid_current`, `gen_random_bytes`);
   - um tipo `serial` (`serial`, `bigserial`, `smallserial`, `serial2`, `serial4`, `serial8`);
   - `AS IDENTITY`;
   - `GENERATED .. STORED`.
2. **Cada cláusula de um `ALTER TABLE` é lida sozinha.** O leitor passou a separar `(`, `)` e `,`, e as cláusulas são separadas pelas vírgulas fora de parênteses. Assim, `ADD COLUMN a int, ALTER COLUMN b SET DEFAULT gen_random_uuid()` não conta: o `SET DEFAULT` vale só para as linhas novas. `ADD CONSTRAINT .. CHECK (random() > 0)` e um texto `'random()'` também não contam.
3. **Valem as regras do [ADR 0420](0420-lint-de-set-not-null.md):**
   - a tabela criada na mesma migration fica de fora, assim como o `sql_for(Sqlite, ..)`;
   - a migration revisada aceita o risco com `m.allow(rors::record::Lint::AddColumnRewrite, "motivo")`.
4. **A correção sugerida:**
   1. a coluna anulável, sem padrão ou com um padrão constante;
   2. as linhas preenchidas em lotes por uma migration de dados (`rors g data_migration`, [ADR 0103](0103-migrations-de-dados.md));
   3. depois, o `SET DEFAULT` e o `NOT NULL`, com a sequência segura do ADR 0420.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Acusar todo `DEFAULT` que chama uma função | `now()` e `current_timestamp` são estáveis e não reescrevem; o aviso viraria ruído no caso mais comum. |
| Perguntar ao banco a volatilidade da função | O lint roda sem banco ([ADR 0043](0043-lint-de-migrations.md)). As funções do app ficam de fora; a lista cobre as do PostgreSQL e das extensões comuns. |

## Consequências

- O `Lint` ganhou a variante `AddColumnRewrite`. O enum é `#[non_exhaustive]`, então a mudança é compatível.
- O leitor de SQL entrega mais pontuação. As regras que só leem palavras (como a das colunas apagadas no `sql!`, [ADR 0159](0159-lint-de-sql-com-coluna-apagada.md)) não mudam.

## Fora deste incremento

- As funções voláteis do próprio app usadas como padrão.
