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
- Genéricos sem limites, lifetimes (`&'a str`), enums com dados e `#[serde(flatten)]` (também num `Option`) são aceitos. Limites e `const` nos genéricos, e o `flatten` num mapa ou com `skip_serializing_if`, ainda não (`RORS-CONTRACT-005`).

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

## 4. Dados de toda página, flash e dados lentos

- **O que toda página recebe** (flash e usuário logado) não entra nas props de cada action: fica no
  `SharedProps` de `src/shared/layouts.rs`, que chega em `props.shared`. O `AppLayout` o lê com
  `useShared<SharedProps>()`. Nada ali que o usuário não possa ver.
- **Confirmação depois de um comando:** a action de escrita recebe `flash: Flash` e chama
  `flash.notice("Registro criado.")?` (ou `flash.alert(..)?`) antes de responder; a mensagem
  aparece uma vez, na página seguinte.
- **Consulta cara numa página com recarga parcial** (`router.reload({ only: ["products"] })`):
  receba `reload: PartialReload` e calcule a prop só se `reload.wants("Pagina", "prop")`.
- **Dado lento fora do primeiro paint:** anuncie com `.defer("prop")` e calcule só quando o
  cliente pedir:

  ```rust
  let mut props = rors::serde_json::Map::new();
  if reload.requested("Painel", "relatorio") {
      props.insert("relatorio".into(), rors::serde_json::json!([]));
  }
  Ok(Page::new("Painel", props).defer("relatorio"))
  ```

  No componente, `<Deferred data="relatorio" fallback={<p>Carregando…</p>}>` (de `@rors/react`)
  mostra o `fallback` até a prop chegar.

## 5. Teste e verificação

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
