# 0420. Lint do `SET NOT NULL` escrito à mão

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0043](0043-lint-de-migrations.md), [ADR 0159](0159-lint-de-sql-com-coluna-apagada.md), [ADR 0415](0415-fase-switch-do-rename-column.md), [docs/04 §4.11](../04-camada-de-dados.md)

## Contexto

O [ADR 0043](0043-lint-de-migrations.md) deixou de fora o `NOT NULL` aplicado depois a uma coluna existente, porque a DSL não tem `change_column`. Quem precisa dele escreve o SQL à mão, com `m.sql("ALTER TABLE products ALTER COLUMN name SET NOT NULL", ..)`. É o passo que fecha um backfill, e o que o expand/contract do `rors g rename_column` pede para a coluna nova ([ADR 0415](0415-fase-switch-do-rename-column.md)).

No PostgreSQL, esse comando pega o lock mais forte da tabela e confere todas as linhas antes de soltá-lo. Leituras e escritas esperam durante a varredura. Se uma linha tiver `NULL`, a migration falha no meio do deploy. O lint não via nada disso, porque não lia o SQL escrito à mão.

## Decisão

1. **Regra `set_not_null` (`Lint::SetNotNull`), como aviso.** Ela aponta todo `ALTER TABLE .. SET NOT NULL` no `m.sql(..)` sobre uma tabela criada em migration anterior. A mensagem traz a tabela, com o schema quando o SQL o escreve.
2. **O SQL é lido como o lint do [ADR 0159](0159-lint-de-sql-com-coluna-apagada.md) já lia:**
   - fora de textos e comentários;
   - sem diferenciar maiúsculas;
   - um comando por `;`;
   - com `IF EXISTS`, `ONLY` e nomes entre aspas.

   Um `UPDATE .. SET note = 'set not null'` não conta.
3. **O que não é acusado:**
   - a tabela criada na mesma migration, porque está vazia e fora de uso;
   - o `sql_for(Sqlite, ..)`, porque o SQLite não tem esse comando.
4. **A correção sugerida** é a sequência do PostgreSQL 12 ou mais novo, em migrations separadas:
   1. `ADD CONSTRAINT .. CHECK (coluna IS NOT NULL) NOT VALID`;
   2. `VALIDATE CONSTRAINT ..`, que confere as linhas sem travar as escritas;
   3. o `SET NOT NULL`, que usa a restrição validada sem varrer a tabela.

   O último passo continua acusado, e a migration o aceita com `m.allow(rors::record::Lint::SetNotNull, "motivo")`, que fica no relatório.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Criar `change_column` na DSL primeiro | Muda a DSL, o SQL dos dois dialetos e o rebuild de tabela do SQLite. O risco existe hoje no SQL escrito à mão. |
| Calar a regra quando uma migration anterior valida um `CHECK` na tabela | O lint teria de provar que o `CHECK` é o `IS NOT NULL` da mesma coluna. Um `allow` com motivo é explícito e revisável. |
| Erro em vez de aviso | Numa tabela pequena o lock é curto, e as outras regras de risco de deploy também são aviso. |

## Consequências

- O `Lint` ganhou a variante `SetNotNull`. O enum é `#[non_exhaustive]`, então a mudança é compatível.
- Nenhuma migration do framework usa `SET NOT NULL`, e o `db lint` do `hello` continua com um só achado.

## Fora deste incremento

- O `change_column` na DSL.
- Outras mudanças de coluna escritas à mão que travam a tabela, como a troca de tipo (`ALTER COLUMN .. TYPE`; chegou no [ADR 0421](0421-lint-de-alter-column-type.md)).
