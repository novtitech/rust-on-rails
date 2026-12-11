# 0095. `m.sql_for`: SQL de migration para um dialeto só

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0043](0043-lint-de-migrations.md), [docs/04 §4.11](../04-camada-de-dados.md#411-migrations)

## Contexto

As migrations são escritas uma vez e rodam em SQLite (desenvolvimento e testes) e PostgreSQL (produção). O `m.sql(up, down)` roda nos dois. Recursos de um banco só (extensões, índices de expressão ou parciais, tipos próprios) não tinham lugar: o SQL quebrava no outro banco, e a saída era abandonar a portabilidade. A docs/04 previa `m.sql_for(Dialect::Postgres, "...")`.

## Decisão

1. **`m.sql_for(dialect, up, down)`** registra SQL que só roda no `dialect`. Nos outros bancos a operação é ignorada, na aplicação e no rollback.
2. **Sempre com `down`.** Não há `irreversible_sql_for`: SQL de um banco só costuma ser aditivo (extensão, índice), e o `irreversible_sql` continua disponível para os casos raros.
3. **A ordem é preservada:** a operação fica no mesmo lugar da lista; o rollback a desfaz na ordem inversa, como as demais.
4. **Nada muda no `m.sql`,** que continua rodando em todos os bancos.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `if dialect == …` dentro da função da migration | A função não recebe o dialeto; recebê-lo mudaria a assinatura de todas as migrations e deixaria o `db lint` dependente do banco em cada ramo |
| Um par `sql(postgres: …, sqlite: …)` obrigatório | Muitos recursos não têm equivalente; obrigar o outro lado incentiva SQL vazio ou falso |
| Só o `up`, como na docs/04 | O rollback do outro banco seria irreversível sem motivo |

## Consequências

- **Positivas:**
  - extensões e índices específicos do PostgreSQL sem perder o SQLite no desenvolvimento.
- **Negativas e riscos:**
  - o schema dos dois bancos pode divergir; o `rors db schema` de cada ambiente mostra a diferença, e os testes em SQLite não cobrem o que só existe no PostgreSQL.
- **Migração e compatibilidade:**
  - API nova (`Migration::sql_for`).
