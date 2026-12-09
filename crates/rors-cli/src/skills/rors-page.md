---
name: rors-page
description: Cria uma página React num projeto Rust on Rails pelo Bridge (action que devolve Page, props com derive Contract, componente em web/src/pages e tipos gerados). Use para telas novas do preset fullstack.
---

# Página React pelo Bridge

A action em Rust decide os dados e a rota; o React só renderiza. Não crie API JSON intermediária, `fetch` para carregar a página nem roteador no cliente.

Ponto de partida: `rors g page <fatia>/<Pagina>` gera a action, as props, o componente e o teste
abaixo (em `<fatia>/pages.rs`); depois, `rors contracts`. Os passos mostram o que ajustar.

## 1. Action e props

Na fatia (`src/features/<fatia>/pages.rs` ou `actions.rs`):

```rust
use rors::prelude::*;
use serde::Serialize;

/// Props da página `catalog/ProductsIndex`.
#[derive(Debug, Serialize, Contract)]
pub struct ProductsIndexProps {
    pub products: Vec<ProductRow>,
}

#[derive(Debug, Serialize, Contract)]
pub struct ProductRow {
    pub id: i64,
    pub name: String,
}

#[action(GET "/products", name = "products.index")]
pub async fn index(ctx: Ctx) -> Result<Page> {
    let _ = ctx; // busque os dados com ctx.db()
    Ok(Page::new("catalog/ProductsIndex", ProductsIndexProps { products: Vec::new() }))
}
```

- O nome do componente é o caminho em `web/src/pages/` sem `.tsx`.
- Todo tipo usado nas props também deriva `Contract` (ou é um tipo conhecido: textos, números, `Option`, `Vec`, `Id`, `Timestamp`, `Paginated`).
- Envie só o que a página mostra. As props vão para o HTML da página: nunca coloque segredos, hashes ou dados de outros usuários.
- Ainda não suportados: genéricos, `#[serde(flatten)]` e enums com dados (`RORS-CONTRACT-005`).

## 2. Tipos e rotas

```bash
rors contracts      # grava web/src/generated/contracts.ts, routes.ts e i18n.ts
```

Não edite `web/src/generated/`. Versione os arquivos.

Textos da página: `import { t } from "@/generated/i18n"` e `t("chave", { arg })`, com as chaves de
`config/locales/<idioma>/*.ftl` (as mesmas do `t!` do servidor). Chave nova vai em todos os
idiomas; depois, `rors contracts`.

## 3. Componente

`web/src/pages/catalog/ProductsIndex.tsx`:

```tsx
import { Link } from "@rors/react";
import type { ProductsIndexProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

export default function ProductsIndex({ products }: ProductsIndexProps) {
  return (
    <ul className="space-y-2">
      {products.map((p) => (
        <li key={p.id}>
          {/* `routes.products.show` existe se houver a action `products.show` */}
          <Link href={routes.products.show({ id: p.id })}>{p.name}</Link>
        </li>
      ))}
    </ul>
  );
}
```

- Links e formulários usam `routes.<nome da action>(...)`, nunca URLs escritas à mão.
- Importe de `@rors/react` (código em `web/src/rors/`), não direto de `@inertiajs/react`.
- Formulário que chama uma action JSON:

  ```tsx
  const form = useForm(routes.products.create(), { name: "", price_cents: 0 });
  // <input value={form.data.name} onChange={(e) => form.setData("name", e.target.value)} />
  // {form.errors.name?.map((m) => <p key={m}>{m}</p>)}  ← erros do 422, campo a campo
  // <button disabled={form.processing} onClick={() => form.submit({ visit: routes.products.index() })}>
  ```
- Estilos com classes do Tailwind.
- Texto das props é escapado pelo React; não use `dangerouslySetInnerHTML`.

## 4. Teste e verificação

Em `tests/`, confira o componente e as props pelo HTML da primeira visita ou pelo JSON da navegação:

```rust
use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};

let req = Request::builder().uri("/products").header("X-Inertia", "true").body(Body::empty())?;
let res = app.request(req).await.assert_status(StatusCode::OK);
let page: serde_json::Value = res.json();
assert_eq!(page["component"], "catalog/ProductsIndex");
```

Rode `rors verify`: ele avisa se os tipos gerados estão desatualizados (rode `rors contracts`) e, com as dependências instaladas em `web/`, roda o `typecheck` do TypeScript.
