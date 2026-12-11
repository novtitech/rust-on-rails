//! `rors generate page <fatia>/<Pagina>` (ADR 0216): uma página React pelo Bridge, com a action
//! `GET` e as props em `<fatia>/pages.rs`, o componente em `web/src/pages/<fatia>/<Pagina>.tsx`
//! e um teste que visita a página como o Inertia. Com `--defer <prop>` (ADR 0284), a página
//! traz uma prop adiada de exemplo: a action a calcula só na recarga parcial, o componente a
//! mostra num `<Deferred>` e o teste confere as duas visitas.

use std::path::Path;

use anyhow::{Result, bail};
use heck::{ToKebabCase as _, ToSnakeCase as _, ToTitleCase as _};

use super::fields::check_camel;
use super::scaffold::declare_modules;
use super::{Plan, add_imports};
use crate::generate::validate_ident;

/// O código do `@rors/react`, que só o preset `fullstack` tem.
const RORS_REACT: &str = "web/src/rors/index.ts";
const IMPORTS: [&str; 2] = ["use rors::prelude::*;", "use serde::Serialize;"];
const HEADER: &str = "//! Páginas da fatia (geradas por `rors generate page`): a action decide a rota e os dados, e o\n\
                      //! componente em `web/src/pages/` só renderiza as props.\n\n\
                      use rors::prelude::*;\n\
                      use serde::Serialize;\n";
/// Tamanho máximo do caminho da rota.
const MAX_PATH: usize = 200;

/// Aviso do gerador: a página nasce pública.
pub const WARNING: &str = "a página gerada é pública (`GET` sem login): antes de mostrar dados de alguém, exija o \
                           login na action (`Current<User>`, do `rors generate auth`) e confira o dono";

/// O que o gerador recebe da linha de comando ou do MCP.
#[derive(Debug, Clone, Copy)]
pub struct PageOpts<'a> {
    /// `<fatia>/<Pagina>`, como `orders/Checkout`.
    pub page: &'a str,
    /// Caminho da rota; sem ele, `/<fatia>/<pagina-em-kebab>`.
    pub path: Option<&'a str>,
    /// Prop adiada de exemplo (ADR 0284), em snake_case.
    pub defer: Option<&'a str>,
    /// Põe a página no menu do `AppLayout` (`web/src/layouts/nav.ts`, ADR 0317).
    pub nav: bool,
    pub crate_name: &'a str,
}

/// Planeja a página `opts.page` numa fatia existente de um projeto com frontend.
///
/// # Errors
///
/// Projeto sem `web/`, fatia inexistente, nome, caminho ou prop adiada inválidos, rota, função,
/// props, componente ou teste que já existem.
pub fn page(root: &Path, opts: &PageOpts<'_>) -> Result<Plan> {
    if !root.join(RORS_REACT).is_file() {
        bail!(
            "este projeto não tem frontend ({RORS_REACT} não existe): páginas React vêm do preset `fullstack`. \
             Para uma resposta JSON, use `rors generate action`"
        );
    }
    let Some((slice, name)) = opts.page.split_once('/') else {
        bail!("use `<fatia>/<Pagina>`, como `orders/Checkout`");
    };
    validate_ident("nome de fatia", slice)?;
    check_camel("nome de página", name)?;
    if let Some(prop) = opts.defer {
        validate_ident("nome de prop adiada", prop)?;
    }
    let dir = format!("src/features/{slice}");
    if !root.join(&dir).join("mod.rs").is_file() {
        bail!("a fatia `{slice}` não existe ({dir}/mod.rs); crie com `rors generate slice {slice}`");
    }
    let snake = name.to_snake_case();
    let path = match opts.path {
        Some(path) => check_path(path)?.to_owned(),
        None => format!("/{slice}/{}", name.to_kebab_case()),
    };
    let route = format!("{slice}.{snake}");
    let function = format!("{snake}_page");
    let props = format!("{name}Props");

    let mut plan = Plan::default();
    let pages = format!("{dir}/pages.rs");
    let current = plan.current(root, &pages)?;
    if let Some(existing) = &current {
        if existing.contains(&format!("name = \"{route}\"")) {
            bail!("a rota `{route}` já existe em {pages}; nada foi alterado");
        }
        if existing.contains(&format!("fn {function}(")) || existing.contains(&format!("struct {props} ")) {
            bail!("`{function}` ou `{props}` já existe em {pages}; nada foi alterado");
        }
    }
    let code = match current {
        Some(existing) => add_imports(&existing, &IMPORTS.map(str::to_owned)),
        None => HEADER.to_owned(),
    };
    plan.put(root, &pages, format!("{}\n{}", code.trim_end(), action_code(slice, name, &path, &route, opts.defer)));
    declare_modules(&mut plan, root, slice, &["mod pages;"])?;
    plan.create(root, &format!("web/src/pages/{slice}/{name}.tsx"), component(slice, name, opts.defer))?;
    plan.create(
        root,
        &format!("tests/page_{slice}_{snake}.rs"),
        test_code(opts.crate_name, slice, name, &path, opts.defer),
    )?;
    if opts.nav {
        let (nav_ts, mark) = (super::scaffold::NAV_TS, super::scaffold::NAV_MARK.trim());
        let text = plan.current(root, nav_ts)?.unwrap_or_default();
        let Some(nav) = super::scaffold::with_nav_link(&text, &name.to_title_case(), &format!("routes.{route}()"))
        else {
            bail!(
                "--nav põe a página no menu de {nav_ts}, acima da marca `{mark}`, e o arquivo não existe ou não tem \
                 a marca (uma vez só): crie o menu como o `rors new --preset fullstack` ou acrescente o link à mão. \
                 Nada foi alterado"
            );
        };
        plan.put(root, nav_ts, nav);
    }
    Ok(plan)
}

/// O caminho de `--path`: começa em `/`, só minúsculas, dígitos, `-`, `_` e `/`, sem parâmetros
/// (`{id}`), sem `//` nem `..` e até [`MAX_PATH`] caracteres.
fn check_path(path: &str) -> Result<&str> {
    let allowed = path.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_/".contains(&b));
    if !path.starts_with('/') || path.len() > MAX_PATH || !allowed || path.contains("//") || path.contains("..") {
        bail!(
            "caminho inválido `{path}`: comece com `/` e use minúsculas, dígitos, `-`, `_` e `/`, até {MAX_PATH} \
             caracteres. Páginas com parâmetros (`{{id}}`) são escritas à mão, como no `rors generate scaffold`"
        );
    }
    Ok(path)
}

fn action_code(slice: &str, name: &str, path: &str, route: &str, defer: Option<&str>) -> String {
    let snake = name.to_snake_case();
    if let Some(prop) = defer {
        return format!(
            r#"
/// Props da página `{slice}/{name}` (`web/src/pages/{slice}/{name}.tsx`).
/// Envie só o que a página mostra: as props vão no HTML.
#[derive(Debug, Serialize, Contract)]
pub struct {name}Props {{
    /// Prop adiada (ADR 0266): fica de fora da primeira visita, e o `<Deferred>` da página a
    /// busca numa recarga parcial logo depois. Troque o tipo e o cálculo pelo dado lento.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub {prop}: Option<String>,
}}

/// Página `{slice}/{name}` pelo Bridge, com a prop adiada `{prop}`.
#[action(GET "{path}", name = "{route}")]
pub async fn {snake}_page(reload: PartialReload) -> Page {{
    // Só a recarga parcial que pede a prop a calcula: a primeira visita não espera por ela.
    let {prop} = reload.requested("{slice}/{name}", "{prop}").then(|| "pronto".to_owned());
    Page::new("{slice}/{name}", {name}Props {{ {prop} }}).defer("{prop}")
}}
"#
        );
    }
    format!(
        r#"
/// Props da página `{slice}/{name}` (`web/src/pages/{slice}/{name}.tsx`).
/// Envie só o que a página mostra: as props vão no HTML.
#[derive(Debug, Serialize, Contract)]
pub struct {name}Props {{}}

/// Página `{slice}/{name}` pelo Bridge.
#[action(GET "{path}", name = "{route}")]
pub async fn {snake}_page() -> Page {{
    Page::new("{slice}/{name}", {name}Props {{}})
}}
"#
    )
}

fn component(slice: &str, name: &str, defer: Option<&str>) -> String {
    let title = name.to_title_case();
    if let Some(prop) = defer {
        return format!(
            r#"import {{ Deferred }} from "@rors/react";
import type {{ {name}Props }} from "@/generated/contracts";

/** Página `{slice}/{name}` (gerada por `rors generate page`), com a prop adiada `{prop}`. */
export default function {name}({{ {prop} }}: {name}Props) {{
  return (
    <main className="mx-auto max-w-4xl p-8">
      <h1 className="text-2xl font-bold">{title}</h1>
      <Deferred data="{prop}" fallback={{<p>Carregando…</p>}}>
        <p>{{{prop}}}</p>
      </Deferred>
    </main>
  );
}}
"#
        );
    }
    format!(
        r#"import type {{ {name}Props }} from "@/generated/contracts";

/** Página `{slice}/{name}` (gerada por `rors generate page`). */
export default function {name}(_props: {name}Props) {{
  return (
    <main className="mx-auto max-w-4xl p-8">
      <h1 className="text-2xl font-bold">{title}</h1>
    </main>
  );
}}
"#
    )
}

fn test_code(krate: &str, slice: &str, name: &str, path: &str, defer: Option<&str>) -> String {
    let snake = name.to_snake_case();
    if let Some(prop) = defer {
        return format!(
            r#"//! Página `{slice}/{name}` (gerado por `rors generate page`).

use rors::axum::body::Body;
use rors::axum::http::{{Request, StatusCode}};
use rors::testing::TestApp;

#[tokio::test]
async fn the_{snake}_page_defers_{prop}_to_a_partial_reload() {{
    let app = TestApp::new({krate}::app());
    // Primeira visita: a prop fica de fora e é anunciada em `deferredProps`.
    let req = Request::builder().uri("{path}").header("X-Inertia", "true").body(Body::empty()).expect("requisição");
    let res = app.request(req).await;
    assert_eq!(res.status, StatusCode::OK);
    let page: serde_json::Value = res.json();
    assert_eq!(page["component"], "{slice}/{name}");
    assert!(page["props"].get("{prop}").is_none(), "{{page}}");
    assert_eq!(page["deferredProps"]["default"], serde_json::json!(["{prop}"]));

    // A recarga parcial do `<Deferred>` traz a prop.
    let req = Request::builder()
        .uri("{path}")
        .header("X-Inertia", "true")
        .header("X-Inertia-Partial-Component", "{slice}/{name}")
        .header("X-Inertia-Partial-Data", "{prop}")
        .body(Body::empty())
        .expect("requisição");
    let page: serde_json::Value = app.request(req).await.json();
    assert_eq!(page["props"]["{prop}"], "pronto");
    assert!(page.get("deferredProps").is_none(), "{{page}}");
}}
"#
        );
    }
    format!(
        r#"//! Página `{slice}/{name}` (gerado por `rors generate page`).

use rors::axum::body::Body;
use rors::axum::http::{{Request, StatusCode}};
use rors::testing::TestApp;

#[tokio::test]
async fn the_{snake}_page_renders_through_the_bridge() {{
    let app = TestApp::new({krate}::app());
    let req = Request::builder().uri("{path}").header("X-Inertia", "true").body(Body::empty()).expect("requisição");
    let res = app.request(req).await;
    assert_eq!(res.status, StatusCode::OK);
    let page: serde_json::Value = res.json();
    assert_eq!(page["component"], "{slice}/{name}");
}}
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (rel, text) in
            [(RORS_REACT, "export {};\n"), ("src/features/orders/mod.rs", "//! Fatia `orders`.\n\nmod actions;\n")]
        {
            let path = dir.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    fn opts(page: &str) -> PageOpts<'_> {
        PageOpts { page, path: None, defer: None, nav: false, crate_name: "loja" }
    }

    #[test]
    fn nav_puts_the_page_in_the_menu_and_needs_the_mark() {
        let dir = project();
        let nav_ts = "web/src/layouts/nav.ts";
        let menu =
            "import type { Route } from \"@rors/react\";\n\nexport const nav: NavLink[] = [\n  // rors:nav\n];\n";
        // Sem o nav.ts, o --nav é recusado; sem o --nav, a página sai sem menu.
        let err = page(dir.path(), &PageOpts { nav: true, ..opts("orders/OrderHistory") }).unwrap_err().to_string();
        assert!(
            err.contains("--nav") && err.contains("web/src/layouts/nav.ts") && err.contains("Nada foi alterado"),
            "{err}"
        );
        let plan = page(dir.path(), &opts("orders/OrderHistory")).unwrap();
        assert!(plan.content(nav_ts).is_none());
        std::fs::create_dir_all(dir.path().join("web/src/layouts")).unwrap();
        std::fs::write(dir.path().join(nav_ts), menu).unwrap();
        let plan = page(dir.path(), &opts("orders/OrderHistory")).unwrap();
        assert!(plan.content(nav_ts).is_none(), "sem o --nav, o menu fica como está");
        let plan = page(dir.path(), &PageOpts { nav: true, ..opts("orders/OrderHistory") }).unwrap();
        let nav = plan.content(nav_ts).unwrap();
        assert_eq!(
            nav,
            "import type { Route } from \"@rors/react\";\nimport { routes } from \"@/generated/routes\";\n\n\
             export const nav: NavLink[] = [\n  { label: \"Order History\", href: routes.orders.order_history() },\n  \
             // rors:nav\n];\n"
        );
        // Sem a marca, recusado: o menu é do projeto.
        std::fs::write(dir.path().join(nav_ts), menu.replace("  // rors:nav\n", "")).unwrap();
        let err = page(dir.path(), &PageOpts { nav: true, ..opts("orders/OrderHistory") }).unwrap_err().to_string();
        assert!(err.contains("não tem a marca"), "{err}");
    }

    #[test]
    fn the_action_the_component_and_the_test_are_planned() {
        let dir = project();
        let plan = page(dir.path(), &opts("orders/OrderHistory")).unwrap();
        let pages = plan.content("src/features/orders/pages.rs").unwrap();
        assert!(pages.contains("#[action(GET \"/orders/order-history\", name = \"orders.order_history\")]"), "{pages}");
        assert!(pages.contains("Page::new(\"orders/OrderHistory\", OrderHistoryProps {})"), "{pages}");
        assert!(plan.content("src/features/orders/mod.rs").unwrap().contains("mod pages;"));
        let tsx = plan.content("web/src/pages/orders/OrderHistory.tsx").unwrap();
        assert!(tsx.contains("export default function OrderHistory(_props: OrderHistoryProps)"), "{tsx}");
        let test = plan.content("tests/page_orders_order_history.rs").unwrap();
        assert!(test.contains(".uri(\"/orders/order-history\")") && test.contains("TestApp::new(loja::app())"));
    }

    #[test]
    fn a_second_page_joins_pages_rs_and_a_repeated_one_is_refused() {
        let dir = project();
        page(dir.path(), &opts("orders/Checkout")).unwrap().apply(dir.path(), false).unwrap();
        let with = PageOpts { path: Some("/carrinho"), ..opts("orders/Cart") };
        let plan = page(dir.path(), &with).unwrap();
        let pages = plan.content("src/features/orders/pages.rs").unwrap();
        assert!(pages.contains("fn checkout_page(") && pages.contains("#[action(GET \"/carrinho\""), "{pages}");
        assert_eq!(pages.matches("use rors::prelude::*;").count(), 1, "{pages}");

        // Mesmo sem o componente, a rota repetida é recusada.
        std::fs::remove_file(dir.path().join("web/src/pages/orders/Checkout.tsx")).unwrap();
        let err = page(dir.path(), &opts("orders/Checkout")).unwrap_err().to_string();
        assert!(err.contains("a rota `orders.checkout` já existe"), "{err}");
    }

    #[test]
    fn invalid_input_is_refused() {
        let dir = project();
        let refused = |page_arg: &str, path: Option<&str>| {
            page(dir.path(), &PageOpts { page: page_arg, path, defer: None, nav: false, crate_name: "loja" })
                .unwrap_err()
                .to_string()
        };
        assert!(refused("Checkout", None).contains("<fatia>/<Pagina>"));
        assert!(refused("billing/Checkout", None).contains("rors generate slice billing"));
        assert!(refused("orders/checkout", None).contains("CamelCase"));
        for path in ["carrinho", "/orders/{id}", "/a/../b", "/a//b", "/Carrinho", "/a b"] {
            assert!(refused("orders/Cart", Some(path)).contains("caminho inválido"), "{path}");
        }
        assert!(refused("orders/Cart", Some(&format!("/{}", "a".repeat(MAX_PATH)))).contains("caminho inválido"));

        for prop in ["Resumo", "1resumo", "type"] {
            let with = PageOpts { defer: Some(prop), ..opts("orders/Cart") };
            let err = page(dir.path(), &with).unwrap_err().to_string();
            assert!(err.contains("nome de prop adiada"), "{prop}: {err}");
        }

        std::fs::remove_file(dir.path().join(RORS_REACT)).unwrap();
        assert!(refused("orders/Cart", None).contains("fullstack"));
    }

    #[test]
    fn a_deferred_prop_is_left_for_the_partial_reload_and_shown_in_deferred() {
        let dir = project();
        let plan = page(dir.path(), &PageOpts { defer: Some("resumo"), ..opts("orders/Report") }).unwrap();
        let pages = plan.content("src/features/orders/pages.rs").unwrap();
        assert!(
            pages.contains("#[serde(skip_serializing_if = \"Option::is_none\")]\n    pub resumo: Option<String>,"),
            "{pages}"
        );
        assert!(pages.contains("pub async fn report_page(reload: PartialReload) -> Page {"), "{pages}");
        assert!(pages.contains("reload.requested(\"orders/Report\", \"resumo\")"), "{pages}");
        assert!(pages.contains(".defer(\"resumo\")"), "{pages}");
        let tsx = plan.content("web/src/pages/orders/Report.tsx").unwrap();
        assert!(tsx.contains("import { Deferred } from \"@rors/react\";"), "{tsx}");
        assert!(tsx.contains("<Deferred data=\"resumo\" fallback={<p>Carregando…</p>}>"), "{tsx}");
        assert!(tsx.contains("export default function Report({ resumo }: ReportProps)"), "{tsx}");
        let test = plan.content("tests/page_orders_report.rs").unwrap();
        assert!(test.contains(".header(\"X-Inertia-Partial-Data\", \"resumo\")"), "{test}");
        assert!(test.contains("page[\"deferredProps\"][\"default\"]"), "{test}");
    }
}
