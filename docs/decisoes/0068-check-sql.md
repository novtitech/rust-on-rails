# 0068. `rors check sql`: as consultas `sql!` preparadas no banco

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0008](0008-schema-e-sql-verificado.md), [ADR 0043](0043-lint-de-migrations.md), [docs/04](../04-camada-de-dados.md), [docs/07](../07-cli.md)

## Contexto

O `sql!` é conferido na compilação contra o `db/schema.rs` (ADR 0008): tabelas, colunas e o tipo dos parâmetros. Essa conferência não vê o que só o banco sabe:

- funções, operadores e tipos que o dialeto não tem;
- colunas ambíguas num `JOIN` e expressões malformadas que o parser do `sql!` aceita;
- um `db/schema.rs` desatualizado em relação ao banco em que o app vai rodar (migration pendente, banco de outra branch).

O ADR 0008 deixou para depois a "validação online com cache em `.rors/queries/` (`rors check sql`)".

## Decisão

1. **Registro na compilação.** Cada `sql!` registra no slice `SQL_QUERIES` (`linkme`, como `ACTIONS` e `RECORDS`) o arquivo, a linha e o texto já traduzido para os dois dialetos. O registro não custa nada em execução, nem com `sql!(unchecked: …)`, que também é registrado.
2. **`<app> check sql [--json]` e `rors check sql [--json] [--env <ambiente>]`.** O comando pede ao banco da configuração que *prepare* cada consulta, sem executá-la (`DatabaseAdmin::check_sql`). Preparar confere a sintaxe, as tabelas, as colunas e os tipos sem ler nem gravar dados. O comando sai com `1` se o banco recusar alguma consulta, com o novo código `RORS-SQL-008`, `arquivo:linha`, o SQL e a mensagem do banco.
3. **Falha de conexão não é recusa.** Se o banco não responde (conexão recusada, pool esgotado), o comando falha com `RORS-DB-003` sem listar as consultas, para não acusar SQL correto. A URL sai mascarada, como em todos os comandos `db`.
4. **Fora do `rors verify`.** O `verify` não depende de um banco ativo; o `check sql` entra no CI depois do `db migrate`, contra o banco de teste, uma vez por dialeto suportado.

## Alternativas

| Alternativa | Por que não |
|-------------|-------------|
| Cache em `.rors/queries/`, como o `sqlx prepare` | O objetivo do cache seria compilar sem banco, e isso o `db/schema.rs` já dá. Um segundo arquivo versionado por consulta só repetiria o schema e poderia ficar desatualizado |
| Executar as consultas dentro de uma transação desfeita | Lê e grava dados, dispara gatilhos e sequências e precisa de valores para os parâmetros |
| Conferir no `rors verify` com um banco SQLite temporário | Só cobre um dialeto, e o problema mais comum (o banco real atrás do schema) ficaria de fora |

## Consequências

- O SQL escrito à mão passa a ter uma conferência contra o banco real, no CI ou antes do deploy.
- O SQLite prepara a consulta sem conhecer o tipo dos parâmetros, então diferenças de tipo só aparecem no PostgreSQL, que infere os tipos na preparação.
- `DatabaseAdmin` ganha `check_sql`, com implementação padrão que responde "não suportado"; camadas de dados de terceiros não quebram.
- Fica de fora: conferir as colunas do resultado contra o struct do `fetch_*` (continua falhando em execução, com `RORS-DB-003`).
