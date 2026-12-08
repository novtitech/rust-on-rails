# 0088. `Record::upsert`: incluir ou alterar pela chave única num só comando

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0004](0004-records-e-changesets.md), [ADR 0085](0085-update-all.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

Importações, sincronizações e webhooks repetidos precisam de "inclui, ou altera se já existe". Com `find_by` seguido de `create` ou `update`, duas requisições ao mesmo tempo podem incluir a mesma chave, e uma delas falha com `422`. O banco resolve isso num comando atômico (`INSERT … ON CONFLICT … DO UPDATE`), que o SQLite e o PostgreSQL aceitam com a mesma sintaxe. A docs/04 previa `Product::upsert(form).on_conflict(products::slug).update([products::price])`.

## Decisão

1. **`Record::upsert(changeset)`** (gerado pelo `#[derive(Record)]`) devolve um `Upsert<C>`:
   - `.on_conflict(col)` ou `.on_conflict((a, b))` (até 4 colunas, trait selada `Columns<R>`): a chave, que precisa ser um índice único ou a chave primária;
   - `.update(col)` ou `.update((a, b))` (opcional): na alteração, só essas colunas mudam;
   - `.save(&db)`: executa e devolve o registro incluído ou alterado.
2. **O changeset vale como no `create`:** `prepare` e validações rodam antes, e uma violação de outra coluna única é `422` (`RORS-VAL-001`).
3. **O que muda na alteração:** por padrão, todos os campos do changeset fora da chave (`c = excluded.c`). Com `timestamps`, o `updated_at` muda sempre e o `created_at` fica. Se não sobra nada a alterar, a chave recebe o próprio valor, para o `RETURNING` devolver a linha existente.
4. **`RORS-DB-030`** (código novo), antes de ir ao banco: sem `on_conflict`, com uma coluna da chave que o changeset não grava (o conflito dependeria de um valor padrão), ou com `update` que cita a chave ou uma coluna fora do changeset. Uma chave sem índice único é recusada pelo banco (`RORS-DB-003`).
5. **Colunas em tupla, não em lista.** `[products::slug, products::price]` não compila quando as colunas têm tipos diferentes; uma tupla de `TypedColumn<R, _>` compila e continua presa ao Record.
6. **Fora deste incremento:** `DO NOTHING`, upsert em massa (`insert_all`) e `MERGE` para outros bancos.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `find_by` e depois `create`/`update` | Duas consultas e uma corrida entre requisições; o comando atômico não tem janela |
| Nomes de coluna em texto (`on_conflict(&["slug"])`) | Perde a conferência do Record na compilação |
| `.update([..])` com lista | Não compila com colunas de tipos diferentes |
| Alterar também o `created_at` | O registro não foi criado de novo; o carimbo de criação deixaria de significar algo |

## Consequências

- **Positivas:**
  - inclusão idempotente pela chave natural, sem corrida e com validação.
- **Negativas e riscos:**
  - o upsert grava mesmo que nada tenha mudado (o `updated_at` avança).
- **Migração e compatibilidade:**
  - o `#[derive(Record)]` passa a gerar `upsert`. Um Record com um método `upsert` próprio deixa de compilar (nome duplicado); renomeie o método.
