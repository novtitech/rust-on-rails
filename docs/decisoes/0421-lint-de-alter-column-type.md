# 0421. Lint da troca de tipo de coluna escrita à mão

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0420](0420-lint-de-set-not-null.md), [ADR 0043](0043-lint-de-migrations.md), [ADR 0350](0350-dual-write-no-expand-contract.md), [docs/04 §4.11](../04-camada-de-dados.md)

## Contexto

O [ADR 0420](0420-lint-de-set-not-null.md) passou a ler o `ALTER TABLE` escrito à mão em `m.sql(..)` para achar o `SET NOT NULL`, e deixou de fora a troca de tipo. A DSL não tem `change_column`, então `ALTER TABLE products ALTER COLUMN stock TYPE bigint` também só aparece à mão.

No PostgreSQL, a troca de tipo em geral reescreve a tabela e todos os índices dela com o lock mais forte: leituras e escritas esperam até o fim. As exceções são as conversões binárias compatíveis, como `varchar(n)` para um `n` maior ou para `text`. Além disso, a release anterior, que ainda roda durante o deploy, lê e grava o tipo antigo.

## Decisão

1. **Regra `alter_column_type` (`Lint::AlterColumnType`), como aviso.** Ela aponta toda troca de tipo num `ALTER TABLE` escrito à mão sobre uma tabela criada em migration anterior. Valem as três formas do PostgreSQL:
   - `ALTER COLUMN c TYPE ..`;
   - `ALTER c TYPE ..`;
   - `ALTER [COLUMN] c SET DATA TYPE ..`.
2. **O mesmo leitor do ADR 0420:**
   - fora de textos e comentários, por comando;
   - com `IF EXISTS`, `ONLY`, schema e aspas;
   - sem a tabela criada na mesma migration nem o `sql_for(Sqlite, ..)`.

   Um comando com `SET NOT NULL` e troca de tipo gera os dois avisos, cada um aceito pelo próprio `allow`. O `ALTER TYPE` (de um tipo do banco, não de uma coluna) não conta.
3. **A correção sugerida é o expand/contract:**
   1. uma coluna nova com o tipo novo, gravada nas duas pelo `dual_write` ([ADR 0350](0350-dual-write-no-expand-contract.md));
   2. a cópia em lotes;
   3. a troca do campo.

   Quando a conversão não reescreve a tabela, a migration aceita o risco com `m.allow(rors::record::Lint::AlterColumnType, "motivo")`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Calar a regra nas conversões que não reescrevem | O lint teria de conhecer o tipo atual da coluna, que pode ter vindo de SQL escrito à mão, e as regras de compatibilidade de cada versão do PostgreSQL. O `allow` com motivo deixa a decisão explícita. |
| Uma regra só para todo `ALTER TABLE` escrito à mão | Avisaria também o `ADD CONSTRAINT .. NOT VALID` da correção do ADR 0420, que é seguro. |

## Consequências

- O `Lint` ganhou a variante `AlterColumnType`. O enum é `#[non_exhaustive]`, então a mudança é compatível.
- Nenhuma migration do framework troca tipo de coluna, e o `db lint` do `hello` não muda.

## Fora deste incremento

- O `change_column` na DSL.
- O `ADD COLUMN .. DEFAULT` com função volátil escrito à mão, que também reescreve a tabela (chegou no [ADR 0425](0425-lint-de-add-column-que-reescreve.md)).
