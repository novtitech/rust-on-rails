---
name: rors-migration
description: Muda o schema do banco num projeto Rust on Rails com migrations em DSL Rust reversíveis, db migrate e db/schema.rs. Use ao criar ou alterar tabelas, colunas e índices.
---

# Migrations no RoRs

## 1. Gere, não escreva do zero

```bash
rors generate migration CreateProducts name:string price_cents:integer
rors generate migration AddSkuToProducts sku:string:null
rors generate migration RemoveSkuFromProducts sku:string
rors generate migration AddIndexToProducts name
```

O nome escolhe o corpo (`CreateX`, `AddXToY`, `RemoveXFromY`, `AddIndexToY`). O carimbo é sempre crescente e o arquivo é registrado em `db/migrations/mod.rs`. Rode com `--dry-run` (ou a ferramenta MCP `generate`, que simula por padrão) para ver o resultado.

## 2. A DSL

```rust
use rors::prelude::*;

#[migration("20261205120000_create_products")]
fn create_products(m: &mut Migration) {
    m.create_table("products", |t| {
        t.string("name").unique();          // NOT NULL por padrão
        t.integer("stock").default(0);
        t.references("category_id", "categories").on_delete(OnDelete::Cascade);
        t.text("notes").nullable();
        t.timestamps();
    });
    m.add_index("products", &["name"]);
}
```

- A mesma função aplica e desfaz. `create_table`, `alter_table`, `rename_table`, `rename_column`, `add_index`, `add_unique_index` e `m.sql(up, down)` são reversíveis.
- `drop_table`, `drop_column` e `m.irreversible_sql(up)` tornam a migration irreversível: o rollback falha com `RORS-DB-006`. Prefira uma migration nova que desfaça a mudança.
- Coluna `NOT NULL` nova numa tabela existente precisa de `default` (ou `nullable()`).
- Nunca edite uma migration já aplicada em outro ambiente: crie outra.

## 3. Aplique e regenere o schema

```bash
rors db migrate        # MCP: db_migrate (só no banco de desenvolvimento)
rors db status         # MCP: db_status
```

`db migrate` regenera `db/schema.rs`, que o `sql!` lê na compilação. Rode-o **antes** de escrever um `sql!` que use a tabela nova (senão: `RORS-SQL-004`). No CI, `rors db schema --check` falha com `RORS-DB-019` se o arquivo estiver desatualizado.

## 4. Mudanças destrutivas (expand/contract)

Para renomear ou remover uma coluna em uso sem downtime:

1. **Expand:** crie a coluna nova; o código grava nas duas.
2. **Migrate:** copie os dados.
3. **Switch:** o código passa a ler só a nova.
4. **Contract:** em outro deploy, remova a antiga.

Remover coluna ou tabela com dados exige aprovação humana: pare e peça.

`rors db lint` (também na etapa `migrations` do `rors verify`) aponta esses riscos sem consultar o banco: renomear ou apagar tabela ou coluna e criar índice numa tabela que já existia são aviso; uma definição que o `db migrate` recusaria é erro (`RORS-DB-021`). Depois da revisão humana, registre a decisão na migration com `m.allow(rors::record::Lint::DropColumn, "motivo")`; nunca acrescente um `allow` só para silenciar o aviso.

## 5. Pronto

`rors verify` verde, `db/schema.rs` commitado junto com a migration.
