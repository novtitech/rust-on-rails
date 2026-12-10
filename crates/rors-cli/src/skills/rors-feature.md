---
name: rors-feature
description: Implementa uma funcionalidade nova num projeto Rust on Rails (fatia, actions, domínio e testes) usando os geradores e terminando com rors verify. Use ao criar um caso de uso, endpoint ou regra de negócio nova.
---

# Funcionalidade nova no RoRs

Siga os passos na ordem. Não pule o último.

## 1. Entenda antes de escrever

- Leia o `AGENTS.md` (ou chame a ferramenta MCP `conventions_get`).
- Confira as rotas existentes com `rors routes --json` (MCP: `routes_list`) e o schema em `db/schema.rs` (MCP: `schema_get`).
- Não suponha APIs do framework: busque na documentação da versão instalada com a ferramenta MCP `docs_search` (ex.: `"query builder paginate"`) e leia com `docs_get`.

## 2. Escolha a fatia

Cada funcionalidade vive em `src/features/<fatia>/`. Use uma fatia existente se o caso de uso pertence a ela; senão:

```bash
rors generate slice orders
rors generate action orders apply_coupon --method POST --path /orders/{id}/coupon
```

Para um recurso com banco (tabela, Record, changeset, 5 actions JSON e teste HTTP), prefira a skill `rors-crud`.

## 3. Escreva a action

```rust
use rors::prelude::*;

#[action(POST "/orders/{id}/coupon", name = "orders.apply_coupon")]
pub async fn apply_coupon(ctx: Ctx, Path(id): Path<OrderId>, Json(form): Json<CouponForm>) -> Result<Json<Order>> {
    let db = ctx.db();
    let mut order = Order::find(id, &db).await?; // 404 com RORS-DB-012 se não existir
    // ...
    Ok(Json(order))
}
```

- A action é uma função: não existem controllers. A rota se registra sozinha; não edite tabela de rotas.
- `GET`/`HEAD` não alteram estado. Os demais métodos são comandos.
- Corpos JSON usam um struct com `#[serde(deny_unknown_fields)]`; para gravar, um `#[derive(Changeset)]`.
- Erros: `?` em `rors::Result`. Para erros próprios, `AppError::not_found(..)` ou `Validation::new().check(..).finish()?`. A resposta sai em `application/problem+json` com código `RORS-*`.

## 4. Regras de negócio

Lógica pura (cálculos, decisões) fica em `domain.rs` da fatia, sem I/O, com testes unitários no próprio arquivo. Integrações externas ficam atrás de uma `trait` registrada em `src/lib.rs` com `.provide::<dyn Porta>(...)`.

## 5. Testes

Toda action de comando nova tem teste em `tests/`, cobrindo sucesso **e** erro (status e `code` do problem+json). Em app com banco, migre o `TestApp` antes de chamar a rota: copie o `async fn app()` do `tests/<plural>.rs` gerado por `rors generate resource`.

```rust
use rors::axum::http::StatusCode;
use rors::testing::TestApp;

#[tokio::test]
async fn apply_coupon_rejects_an_unknown_order() {
    let app = TestApp::new(minha_app::app());
    app.post_json("/orders/999/coupon", &serde_json::json!({ "code": "X" }))
        .await
        .assert_status(StatusCode::NOT_FOUND);
}
```

## 6. Pronto

```bash
rors verify     # MCP: verify
```

Só termine com tudo verde. Se aparecer um código `RORS-*`, explique-o com `rors explain <código>` (MCP: `explain`) e corrija a causa; não silencie lints nem apague asserções.
