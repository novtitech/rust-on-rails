# 0370. `rors db lint` avisa sobre `sql!` que cita uma `deprecated_column`

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0369](0369-deprecated-column.md), [ADR 0159](0159-lint-de-sql-com-coluna-apagada.md), [ADR 0068](0068-check-sql.md), [docs/04](../04-camada-de-dados.md)

## Contexto

Na fase "switch", o Record troca o campo da coluna antiga pela marca `#[record(deprecated_column = "stock")]` ([ADR 0369](0369-deprecated-column.md)). As consultas `sql!` não passam pelo Record, e uma delas pode continuar lendo `stock`. Ela funciona até a fase "contract". Quando a migration apaga a coluna, o lint avisa (`sql_reads_removed_column`, [ADR 0159](0159-lint-de-sql-com-coluna-apagada.md)), mas o aviso chega no mesmo deploy que quebra a consulta. A marca diz antes qual coluna vai sair, e o lint pode avisar já na fase "switch".

## Decisão

1. **Nova regra `sql_reads_deprecated_column`, como aviso.** Uma consulta `sql!` cita a tabela e uma coluna que algum Record marca como `deprecated_column`, ainda existente no fim das migrations. O achado fica na última migration e traz o arquivo e a linha da consulta, a coluna e o Record que a marca.
2. **A leitura do SQL é a mesma do [ADR 0159](0159-lint-de-sql-com-coluna-apagada.md):** identificadores fora de textos e comentários, sem interpretar a consulta. Por isso é aviso: uma coluna de mesmo nome noutra tabela da consulta também casa.
3. **Um achado por consulta e coluna,** mesmo que dois Records da tabela marquem a mesma coluna.
4. **O que fica quieto:**
   - a coluna que as migrations já apagaram, que fica com o `sql_reads_removed_column`, sem achado duplicado;
   - a tabela que o DSL não criou.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Erro em vez de aviso | O SQL não é interpretado; um falso positivo bloquearia o `verify` |
| Só o aviso de coluna apagada (ADR 0159) | Chega no deploy do contract, tarde para corrigir sem atrasar a remoção |
| Conferir no `rors check sql`, contra o banco | O banco ainda tem a coluna na fase "switch"; a consulta passa |

## Consequências

- **Positivas:**
  - a fase "switch" passa a apontar também o SQL à mão que ainda lê a coluna que vai sair.
- **Negativas e riscos:**
  - mais um aviso possível no `rors db lint` de projetos com `deprecated_column`.
- **Migração e compatibilidade:**
  - aditiva. Só aparece com a marca.
- **Fora deste incremento:**
  - silenciar o aviso de `drop_column` ([ADR 0043](0043-lint-de-migrations.md)) quando a coluna apagada está marcada (chegou no ADR 0412, como achado aceito);
  - o gerador das fases (`rors g migration --rename`) (as fases "expand" e "migrate" chegaram no ADR 0413, como `rors g rename_column`).

## Verificação

- **Teste unitário em `crates/rors-record/src/migration/lint.rs`:** `sql_queries_that_cite_a_deprecated_column_are_warned_about` cobre:
  - a consulta que cita a tabela e a coluna, com a mensagem;
  - a citação em texto e a coluna de outra tabela, que ficam quietas;
  - dois Records com a mesma marca, que dão um achado só;
  - a coluna já apagada;
  - o Record sem marca.
- **Teste de ponta a ponta em `examples/hello/tests/sql.rs`:** `db_lint_warns_about_sql_queries_that_read_a_deprecated_column` usa o Record `CategorySwitched`, que marca `categories.parent_id`. As consultas `sql!` do arquivo que leem `parent_id` ganham o aviso, e a coluna anulável não dá `deprecated_column_required`. O teste da coluna apagada confere que o aviso da marca some quando a migration apaga a coluna.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - a coluna apagada ainda avisada;
  - a marca repetida contada duas vezes;
  - a tabela ignorada na comparação;
  - nenhuma consulta conferida;
  - a regra desligada no `Migrator::lint()`.
