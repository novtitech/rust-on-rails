# 0102. Lint de migrations contra os Records: coluna apagada ainda lida

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0043](0043-lint-de-migrations.md), [ADR 0054](0054-explain-action-e-model.md), [docs/04 §4.11](../04-camada-de-dados.md#411-migrations)

## Contexto

O lint de migrations ([ADR 0043](0043-lint-de-migrations.md)) avisa que apagar ou renomear uma coluna quebra a release anterior durante o deploy. Ele não pega o erro mais direto: a migration apaga a coluna, e o Record da release nova continua com o campo. Toda consulta desse Record falha em produção (`SELECT` com a coluna que não existe), e o teste só pega se o banco de teste for migrado com a mesma versão. A docs/04 previa conferir a remoção de coluna "contra o schema e os Records".

## Decisão

1. **O lint aplica as migrations em ordem, só pelas operações,** e guarda as tabelas e colunas que terminam apagadas ou renomeadas: `drop_column`, `rename_column` (o nome antigo), `drop_table` e `rename_table` (o nome antigo). Uma coluna recriada depois (`alter_table`, ou a tabela recriada com `create_table`) volta a existir.
2. **Cruza com os Records do binário** (o mesmo registro do `explain model`, [ADR 0054](0054-explain-action-e-model.md)): um Record cuja tabela ou coluna terminou apagada é erro, com a regra `record_reads_removed_column`, atribuído à migration que apagou. Uma tabela apagada dá um achado por Record, não um por coluna.
3. **É erro, e não aceita `m.allow(..)`:** não há caso em que o Record funcione. O conserto é o expand/contract: tirar o campo do Record num deploy e apagar a coluna no seguinte.
4. **Sem banco:** como o restante do lint, roda no `rors db lint`, no `rors verify` e no `rors build`.
5. **Fora deste incremento:**
   - SQL escrito à mão (`m.sql`), que o lint não interpreta;
   - consultas `sql!` que leem a coluna apagada, que pedem conferir o texto do SQL contra o schema final (entregue como aviso pelo [ADR 0159](0159-lint-de-sql-com-coluna-apagada.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Conferir contra o `db/schema.rs` gerado | O arquivo reflete o banco local, que pode estar atrás ou à frente do código; as migrations são a fonte que o deploy aplica |
| Aviso, como os demais riscos do lint | O Record quebrado não é risco, é falha certa; um aviso aceitável com `allow` deixaria passar |
| Comparar só com a migration pendente | O lint não abre conexão e não sabe o que está aplicado; o estado final das migrations é o que vale para o código atual |

## Consequências

- **Positivas:**
  - a quebra mais comum do contract (coluna apagada antes de sair do Record) aparece antes do deploy.
- **Negativas e riscos:**
  - colunas criadas ou apagadas só por SQL à mão ficam de fora.
- **Migração e compatibilidade:**
  - regra nova no `rors db lint` (e no `--json`); um projeto com Record desatualizado passa a falhar no `rors verify`.
