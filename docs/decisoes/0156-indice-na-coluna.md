# ADR 0156: índice declarado na coluna da migration

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

A docs/04 §4.12 previa "índices declarados na coluna". Uma chave estrangeira quase sempre precisa de índice: o `has_many`, o `with` e o `ON DELETE` procuram por ela. Até aqui, o índice pedia uma linha a mais, `m.add_index("posts", &["author_id"])`, longe da coluna e fácil de esquecer.

## Decisão

- **`Column::index()`** marca a coluna. Depois do `create_table` (ou do `alter_table`), a migration ganha um `add_index` de uma coluna por coluna marcada, com o nome de sempre, `idx_<tabela>_<coluna>`.
- **Rollback:** é a mesma operação do `add_index`. A inversa roda em ordem reversa, então o índice é apagado antes da coluna ou da tabela. Isso é necessário no SQLite, que não apaga uma coluna com índice.
- **Coluna `unique`:** `.index()` não cria um segundo índice, porque a restrição de unicidade já tem o dela.
- **Lint:** sem regra nova. Numa tabela que já existe, o índice é apontado como `index_on_existing_table`, como qualquer `add_index`.
- Índices de várias colunas, únicos e concorrentes continuam com `add_index`, `add_unique_index` e `add_index_concurrently`.

## Alternativas consideradas

- **Indexar toda chave de `references` por padrão:** seria uma mudança silenciosa no schema de migrations já escritas, e há casos em que um índice composto (`author_id`, `created_at`) torna o simples redundante.
- **Índice dentro do `CREATE TABLE`:** nem o SQLite nem o PostgreSQL aceitam um índice comum na definição da tabela; seriam instruções separadas de qualquer forma.

## Consequências

- A chave estrangeira e o índice dela ficam na mesma linha da migration.
- Nova API pública: `Column::index`.
