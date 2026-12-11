# 0351. `rors db lint` confere a coluna nova do `dual_write`

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0350](0350-dual-write-no-expand-contract.md), [ADR 0102](0102-lint-de-records.md), [ADR 0043](0043-lint-de-migrations.md), [docs/04](../04-camada-de-dados.md)

## Contexto

Com `#[record(dual_write(stock = "quantity"))]` ([ADR 0350](0350-dual-write-no-expand-contract.md)), toda escrita de `stock` grava também em `quantity`. Se nenhuma migration cria `quantity`, ou se uma migration posterior a renomeia, toda escrita do campo falha no banco. O erro só aparece em produção, na primeira escrita depois do deploy. O `rors db lint` já cruza os Records do binário com as migrations para achar colunas apagadas ([ADR 0102](0102-lint-de-records.md)), sem consultar o banco.

## Decisão

1. **Nova regra `dual_write_column_missing`, com severidade de erro.** O lint aplica as migrations em ordem, só pelas operações do DSL, e calcula as colunas de cada tabela no fim. Um `dual_write` cuja coluna nova não está entre elas é um achado. Ele fica na última migration e traz o Record com o arquivo e a linha, a tabela e a coluna. A correção sugerida é a migration com `m.alter_table`.
2. **Uma tabela que o DSL não criou fica de fora.** Pode ter vindo de SQL escrito à mão ou de um banco legado, e o lint não sabe as colunas dela.
3. **Também fica de fora a coluna que o SQL à mão (`m.sql`) cita junto com a tabela.** O lint não interpreta esse SQL e não pode afirmar que a coluna falta. O silêncio aqui evita um erro falso que bloquearia o `verify`.
4. **Erro, como o `record_reads_removed_column`, e sem `m.allow(..)`.** Não há caso em que a escrita funcione sem a coluna. Como os demais erros do lint, ele falha o `rors db lint`, a etapa de migrations do `rors verify` e o `rors build`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Conferir no boot, contra o banco | O boot de produção cairia depois do deploy; o lint acha o problema antes, no CI |
| Aviso em vez de erro | A escrita falha sempre; um aviso deixaria o deploy passar |
| Interpretar o SQL à mão | O lint de SQL ([ADR 0159](0159-lint-de-sql-com-coluna-apagada.md)) só reconhece identificadores; afirmar que a coluna falta exigiria entender o SQL |

## Consequências

- **Positivas:**
  - a fase "expand" é conferida antes do deploy. Sem a migration da coluna nova, o lint aponta o Record e diz qual migration falta.
- **Negativas e riscos:**
  - a conferência só vale para tabelas criadas pelo DSL;
  - `RecordDef` (oculto, preenchido pelo derive) ganha o campo `dual_writes`.
- **Migração e compatibilidade:**
  - aditiva: só aparece em Records com `dual_write`.
- **Fora deste incremento:**
  - conferir o tipo da coluna nova contra o do campo (chegou no ADR 0368);
  - o `#[deprecated_column]` da fase "switch" (chegou no ADR 0369).

## Verificação

- **Teste unitário em `crates/rors-record/src/migration/lint.rs`:** `a_dual_write_needs_its_new_column_in_the_migrations` cobre:
  - a coluna ausente, com a mensagem e a correção;
  - a coluna criada depois por `alter_table`;
  - a coluna renomeada por uma migration seguinte;
  - o SQL à mão que cita a coluna;
  - a tabela que o DSL não criou.
- **Teste de ponta a ponta em `crates/rors/tests/records.rs`:** `db_lint_reports_a_dual_write_whose_new_column_no_migration_creates` roda o `Migrator::lint()` com o Record `Bin` do binário de teste. Com o schema dos testes, não há achado; com uma migration sem `quantity`, há um, com o Record e a coluna.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o `Migrator::lint()` sem a regra;
  - a renomeação de coluna que mantém o nome antigo;
  - a conferência que aceita qualquer coluna;
  - o SQL à mão ignorado.
