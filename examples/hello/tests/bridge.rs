//! Bridge, lado do servidor (docs/05, ADR 0015): `Page`, protocolo do Inertia e assets do Vite.
#![expect(clippy::expect_used, reason = "requisições e arquivos montados no próprio teste")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::axum::routing::put;
use rors::testing::TestApp;
use serde_json::Value;

const DEV: &str = "http://localhost:5173";

fn dev_app() -> TestApp {
    TestApp::new(hello::app().set("frontend.kind", "react").set("frontend.dev_server", DEV))
}

fn get(uri: &str, headers: &[(&str, &str)]) -> Request<Body> {
    let mut req = Request::builder().uri(uri);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    req.body(Body::empty()).expect("requisição válida")
}

/// Lê a página do `<script data-page>` do shell, como o Inertia 3 faz.
fn data_page(html: &str) -> Value {
    const OPEN: &str = "<script data-page=\"app\" type=\"application/json\">";
    let start = html.find(OPEN).expect("script data-page no shell") + OPEN.len();
    let end = start + html[start..].find("</script>").expect("fim do script");
    serde_json::from_str(&html[start..end]).expect("JSON da página")
}

#[tokio::test]
async fn first_visit_renders_the_html_shell_with_the_page_and_nonced_dev_scripts() {
    let res = dev_app().get("/painel?aba=1").await.assert_status(StatusCode::OK);
    assert_eq!(res.header("content-type"), Some("text/html; charset=utf-8"));
    assert_eq!(res.header("vary"), Some("X-Inertia"));
    let html = res.text();
    let page = data_page(&html);
    assert_eq!(page["component"], "Dashboard");
    assert_eq!(page["url"], "/painel?aba=1");
    assert_eq!(page["version"], "dev");
    assert_eq!(page["props"]["env"], "test");
    assert_eq!(page["props"]["errors"], serde_json::json!({}), "o useForm procura os erros aqui");
    assert!(html.contains("</script>\n<div id=\"app\"></div>"), "{html}");
    assert!(html.contains("<html lang=\"pt-BR\">"));

    // Todo script leva o nonce desta requisição, que a CSP exige.
    let csp = res.header("content-security-policy").expect("CSP");
    let nonce = csp.split("'nonce-").nth(1).and_then(|r| r.split('\'').next()).expect("nonce na CSP");
    // O script da página é JSON (não executa) e fica fora da conta.
    let executable = html.matches("<script").count() - html.matches("<script data-page=").count();
    assert_eq!(executable, html.matches(&format!("nonce=\"{nonce}\"")).count() - 1);
    assert!(html.contains(&format!("src=\"{DEV}/@vite/client\" nonce=\"{nonce}\"")), "{html}");
    assert!(html.contains(&format!("src=\"{DEV}/src/main.tsx\"")));
    assert!(html.contains(&format!("<meta property=\"csp-nonce\" nonce=\"{nonce}\">")));
    // O HMR e os assets do Vite vêm de outra origem: só em desenvolvimento.
    assert!(csp.contains(&format!("default-src 'self' {DEV} ws://localhost:5173")), "{csp}");
}

#[tokio::test]
async fn inertia_visits_get_the_page_object_as_json() {
    let app = dev_app();
    let res = app
        .request(get("/painel", &[("x-inertia", "true"), ("x-inertia-version", "dev")]))
        .await
        .assert_status(StatusCode::OK);
    assert_eq!(res.header("x-inertia"), Some("true"));
    assert_eq!(res.header("vary"), Some("X-Inertia"));
    assert_eq!(res.header("content-type"), Some("application/json"));
    let page: Value = res.json();
    assert_eq!(page["component"], "Dashboard");
    assert_eq!(page["props"]["store_name"], hello_store_name());
    assert_eq!(page["encryptHistory"], false);
}

fn hello_store_name() -> String {
    let app = TestApp::new(hello::app());
    app.ctx().get::<hello::Settings>().store_name.clone()
}

#[tokio::test]
async fn stale_assets_get_409_with_the_location_to_reload() {
    let res = dev_app().request(get("/painel?x=1", &[("x-inertia", "true"), ("x-inertia-version", "velha")])).await;
    let res = res.assert_status(StatusCode::CONFLICT);
    assert_eq!(res.header("x-inertia-location"), Some("/painel?x=1"));
}

#[tokio::test]
async fn partial_reloads_return_only_the_requested_props() {
    let app = dev_app();
    let only = [
        ("x-inertia", "true"),
        ("x-inertia-version", "dev"),
        ("x-inertia-partial-component", "Dashboard"),
        ("x-inertia-partial-data", "env"),
    ];
    let page: Value = app.request(get("/painel", &only)).await.json();
    let mut keys: Vec<_> = page["props"].as_object().expect("props").keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["env", "errors"]);

    let other = [
        ("x-inertia", "true"),
        ("x-inertia-version", "dev"),
        ("x-inertia-partial-component", "OutraPagina"),
        ("x-inertia-partial-data", "env"),
    ];
    let page: Value = app.request(get("/painel", &other)).await.json();
    assert!(page["props"].get("store_name").is_some(), "outro componente: recarga completa");

    let except = [
        ("x-inertia", "true"),
        ("x-inertia-version", "dev"),
        ("x-inertia-partial-component", "Dashboard"),
        ("x-inertia-partial-except", "env"),
    ];
    let page: Value = app.request(get("/painel", &except)).await.json();
    assert!(page["props"].get("env").is_none() && page["props"].get("store_name").is_some());
}

#[tokio::test]
async fn found_after_put_becomes_see_other_for_inertia_requests() {
    let app = TestApp::new(
        hello::app()
            .set("frontend.kind", "react")
            .set("frontend.dev_server", DEV)
            .routes(|r| r.route("/legado", put(|| async { (StatusCode::FOUND, [(header::LOCATION, "/painel")]) }))),
    );
    let req = |inertia: bool| {
        let mut b = Request::builder().method("PUT").uri("/legado");
        if inertia {
            b = b.header("x-inertia", "true");
        }
        b.body(Body::empty()).expect("requisição válida")
    };
    app.request(req(true)).await.assert_status(StatusCode::SEE_OTHER);
    app.request(req(false)).await.assert_status(StatusCode::FOUND);
}

#[tokio::test]
async fn pages_without_a_frontend_are_a_coded_error() {
    let res = TestApp::new(hello::app()).get("/painel").await;
    let res = res.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-VIEW-003"));
}

/// Um projeto de mentira numa pasta temporária, com a saída de um `vite build` em
/// `public/build` (o padrão de `frontend.build_dir`).
fn project(with_build: bool) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("tempdir");
    if with_build {
        built(&root.path().join("public/build"));
    }
    root
}

fn built(dir: &std::path::Path) {
    std::fs::create_dir_all(dir.join(".vite")).expect("pasta");
    std::fs::create_dir_all(dir.join("assets")).expect("pasta");
    std::fs::write(
        dir.join(".vite/manifest.json"),
        r#"{"src/main.tsx":{"file":"assets/main-abc.js","isEntry":true,"css":["assets/main-abc.css"],"imports":["_v.js"]},
            "_v.js":{"file":"assets/v-1.js"}}"#,
    )
    .expect("manifest");
    std::fs::write(dir.join("assets/main-abc.js"), "console.log('rors')").expect("asset");
    std::fs::write(dir.join("assets/.segredo"), "oculto").expect("arquivo oculto");
}

/// O `hello` com a raiz em `root`: só a configuração dada aqui vale.
fn app_at(root: &std::path::Path, env: &str) -> rors::AppBuilder {
    hello::app()
        .root(root)
        .env(env)
        .set("frontend.kind", "react")
        .set("settings.store_name", "Loja de Teste")
        .set("database.url", "sqlite::memory:")
        // Fora da raiz do exemplo não há `rors.toml`; em produção, o mailer exige SMTP com TLS.
        .set("mailer.from", "loja@exemplo.com")
        .set("mailer.delivery", "smtp")
        .set("mailer.smtp.host", "smtp.exemplo.invalid")
}

#[tokio::test]
async fn built_assets_come_from_the_manifest_and_only_assets_are_served() {
    let root = project(true);
    std::fs::write(root.path().join("Cargo.toml"), "[package]").expect("arquivo do projeto");
    let app = TestApp::new(app_at(root.path(), "production"));
    let res = app.get("/painel").await.assert_status(StatusCode::OK);
    let html = res.text();
    assert!(html.contains("<script type=\"module\" src=\"/build/assets/main-abc.js\" nonce="), "{html}");
    assert!(html.contains("<link rel=\"stylesheet\" href=\"/build/assets/main-abc.css\" nonce="));
    assert!(html.contains("<link rel=\"modulepreload\" href=\"/build/assets/v-1.js\""));
    assert!(!html.contains("@vite/client"));
    let version = data_page(&html)["version"].as_str().expect("versão").to_owned();
    assert_eq!(version.len(), 16);
    // A origem inteira: o nonce é hexadecimal aleatório e às vezes contém os dígitos `5173`.
    let csp = res.header("content-security-policy").expect("CSP");
    assert!(!csp.contains("localhost:5173"), "{csp}");

    let asset = app.get("/build/assets/main-abc.js").await.assert_status(StatusCode::OK);
    assert_eq!(asset.text(), "console.log('rors')");
    assert_eq!(asset.header("cache-control"), Some("public, max-age=31536000, immutable"));
    // Só `assets/` é pública: nem o manifest, nem arquivos ocultos, nem o resto do projeto.
    for hidden in [
        "/build/.vite/manifest.json",
        "/build/assets/.segredo",
        "/build/assets/%2esegredo",
        "/build/assets/../.vite/manifest.json",
        "/build/assets/%2e%2e/%2e%2e/%2e%2e/Cargo.toml",
        "/build/../Cargo.toml",
    ] {
        app.get(hidden).await.assert_status(StatusCode::NOT_FOUND);
    }
}

#[test]
fn production_refuses_the_dev_server_a_missing_manifest_and_an_unconfined_build_dir() {
    let empty = project(false);
    let err = app_at(empty.path(), "production").set("frontend.dev_server", DEV).build().expect_err("dev_server");
    assert!(err.to_string().contains("RORS-VIEW-001"), "{err}");

    let err = app_at(empty.path(), "production").build().expect_err("sem manifest");
    assert!(err.to_string().contains("RORS-VIEW-002"), "{err}");

    // `build_dir` fora da raiz (ou a própria raiz) exporia o projeto em `/build/assets/`.
    for dir in [".", "..", "/", "/tmp"] {
        let err = app_at(empty.path(), "test").set("frontend.build_dir", dir).build().expect_err(dir);
        assert!(err.to_string().contains("RORS-VIEW-001"), "{dir}: {err}");
    }
}

#[tokio::test]
async fn local_envs_reread_the_manifest_after_each_build() {
    let root = project(false);
    let app = TestApp::new(
        app_at(root.path(), "test").set("security.password.memory_kib", 64).set("security.password.iterations", 1),
    );
    let res = app.get("/painel").await.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-VIEW-002"));
    built(&root.path().join("public/build"));
    app.get("/painel").await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn the_reload_location_never_points_to_another_host() {
    let res = dev_app().request(get("//mal.test/x", &[("x-inertia", "true"), ("x-inertia-version", "velha")])).await;
    let res = res.assert_status(StatusCode::CONFLICT);
    assert_eq!(res.header("x-inertia-location"), Some("/mal.test/x"));
}

#[tokio::test]
async fn pages_keep_the_action_vary_and_are_not_shared_by_caches() {
    let app = TestApp::new(hello::app().set("frontend.kind", "react").set("frontend.dev_server", DEV).routes(|r| {
        r.route(
            "/com-vary",
            rors::axum::routing::get(|| async {
                ([(header::VARY, "Cookie")], rors::Page::new("Dashboard", serde_json::json!({})))
            }),
        )
    }));
    // Com o segredo do CSRF já no navegador, a página não grava cookie secreto e mantém o
    // `Cache-Control` do Bridge.
    let secret = format!("__Host-rors_csrf={}", "ab".repeat(32));
    let res = app.request(get("/com-vary", &[("cookie", &secret)])).await.assert_status(StatusCode::OK);
    let vary: Vec<_> = res.headers.get_all("vary").iter().map(|v| v.to_str().expect("ascii")).collect();
    assert_eq!(vary, ["Cookie", "X-Inertia"]);
    assert_eq!(res.header("cache-control"), Some("private, no-cache"));
    // A primeira visita grava o segredo: nunca entra em cache.
    let first = app.get("/com-vary").await;
    assert_eq!(first.header("cache-control"), Some("no-store"));
}

/// Props compartilhadas de mentira (ADR 0260): o ambiente, o caminho pedido e um bloqueio por
/// cabeçalho para exercitar a rejeição.
#[derive(serde::Serialize)]
struct Compartilhadas {
    env: String,
    caminho: String,
}

impl rors::axum::extract::FromRequestParts<rors::Ctx> for Compartilhadas {
    type Rejection = StatusCode;

    async fn from_request_parts(
        parts: &mut rors::axum::http::request::Parts,
        ctx: &rors::Ctx,
    ) -> Result<Self, Self::Rejection> {
        if parts.headers.contains_key("x-bloqueia") {
            return Err(StatusCode::UNAUTHORIZED);
        }
        Ok(Self { env: ctx.env().to_owned(), caminho: parts.uri.path().to_owned() })
    }
}

fn shared_app() -> TestApp {
    TestApp::new(
        hello::app()
            .set("frontend.kind", "react")
            .set("frontend.dev_server", DEV)
            .shared_props::<Compartilhadas>()
            .routes(|r| {
                r.route(
                    "/colide",
                    rors::axum::routing::get(|| async {
                        rors::Page::new("Dashboard", serde_json::json!({ "shared": 1 }))
                    }),
                )
                .route("/texto", rors::axum::routing::get(|| async { "sem página" }))
            }),
    )
}

#[tokio::test]
async fn every_page_carries_the_shared_props_even_on_partial_reloads() {
    let app = shared_app();
    let html = app.get("/painel").await.assert_status(StatusCode::OK).text();
    let shared = serde_json::json!({ "env": "test", "caminho": "/painel" });
    assert_eq!(data_page(&html)["props"]["shared"], shared);

    let inertia = [("x-inertia", "true"), ("x-inertia-version", "dev")];
    let page: Value = app.request(get("/painel", &inertia)).await.json();
    assert_eq!(page["props"]["shared"], shared);
    assert!(page["props"].get("store_name").is_some(), "as props da página continuam");

    // O layout lê as compartilhadas em toda visita: a recarga parcial não as tira.
    let only = [
        ("x-inertia", "true"),
        ("x-inertia-version", "dev"),
        ("x-inertia-partial-component", "Dashboard"),
        ("x-inertia-partial-data", "env"),
    ];
    let page: Value = app.request(get("/painel", &only)).await.json();
    let mut keys: Vec<_> = page["props"].as_object().expect("props").keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["env", "errors", "shared"]);

    // Sem `shared_props`, a página não ganha a prop.
    let page: Value = dev_app().request(get("/painel", &inertia)).await.json();
    assert!(page["props"].get("shared").is_none());
}

#[tokio::test]
async fn the_shared_props_only_run_for_pages_and_their_rejection_is_the_response() {
    let app = shared_app();
    // Uma resposta que não é página não roda o extrator: o bloqueio não a alcança.
    let res = app.request(get("/texto", &[("x-bloqueia", "1")])).await.assert_status(StatusCode::OK);
    assert_eq!(res.text(), "sem página");
    // Numa página, a rejeição do extrator vira a resposta: nada da página vaza.
    let res = app.request(get("/painel", &[("x-bloqueia", "1")])).await.assert_status(StatusCode::UNAUTHORIZED);
    assert!(!res.text().contains("Dashboard"));
}

#[tokio::test]
async fn a_page_prop_named_shared_is_a_coded_error_when_shared_props_are_on() {
    let res = shared_app().get("/colide").await.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-VIEW-005"));
    // Sem `shared_props`, `shared` é uma prop qualquer.
    let app = TestApp::new(hello::app().set("frontend.kind", "react").set("frontend.dev_server", DEV).routes(|r| {
        r.route(
            "/colide",
            rors::axum::routing::get(|| async { rors::Page::new("Dashboard", serde_json::json!({ "shared": 1 })) }),
        )
    }));
    app.get("/colide").await.assert_status(StatusCode::OK);
}

/// Página com uma prop cara (contada) e uma preguiçosa, para o `PartialReload` (ADR 0265).
fn reload_app(computed: std::sync::Arc<std::sync::atomic::AtomicUsize>) -> TestApp {
    TestApp::new(hello::app().set("frontend.kind", "react").set("frontend.dev_server", DEV).routes(move |r| {
        r.route(
            "/relatorio",
            rors::axum::routing::get(move |reload: rors::PartialReload| async move {
                let mut props = serde_json::Map::new();
                props.insert("rapida".into(), 1.into());
                if reload.wants("Relatorio", "lenta") {
                    computed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    props.insert("lenta".into(), 2.into());
                }
                if reload.requested("Relatorio", "sob_demanda") {
                    props.insert("sob_demanda".into(), 3.into());
                }
                rors::Page::new("Relatorio", props)
            }),
        )
    }))
}

fn reload_keys(page: &Value) -> Vec<String> {
    let mut keys: Vec<_> = page["props"].as_object().expect("props").keys().cloned().collect();
    keys.sort();
    keys
}

#[tokio::test]
async fn the_action_computes_only_the_props_a_partial_reload_asks_for() {
    use std::sync::atomic::Ordering;
    let computed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let app = reload_app(std::sync::Arc::clone(&computed));
    let partial = |only: Option<&'static str>, except: Option<&'static str>, component: &'static str| {
        let mut headers =
            vec![("x-inertia", "true"), ("x-inertia-version", "dev"), ("x-inertia-partial-component", component)];
        if let Some(only) = only {
            headers.push(("x-inertia-partial-data", only));
        }
        if let Some(except) = except {
            headers.push(("x-inertia-partial-except", except));
        }
        get("/relatorio", &headers)
    };

    // Primeira visita: a cara é calculada, a preguiçosa não.
    let page = data_page(&app.get("/relatorio").await.assert_status(StatusCode::OK).text());
    assert_eq!(reload_keys(&page), ["errors", "lenta", "rapida"]);
    assert_eq!(computed.load(Ordering::SeqCst), 1);

    // Recarga parcial só da rápida: a cara não é calculada.
    let page: Value = app.request(partial(Some("rapida"), None, "Relatorio")).await.json();
    assert_eq!(reload_keys(&page), ["errors", "rapida"]);
    assert_eq!(computed.load(Ordering::SeqCst), 1, "a prop não pedida não foi calculada");

    // `except` também poupa o cálculo.
    let page: Value = app.request(partial(None, Some("lenta"), "Relatorio")).await.json();
    assert_eq!(reload_keys(&page), ["errors", "rapida"]);
    assert_eq!(computed.load(Ordering::SeqCst), 1);

    // A preguiçosa só vem quando pedida pelo nome.
    let page: Value = app.request(partial(Some("sob_demanda"), None, "Relatorio")).await.json();
    assert_eq!(reload_keys(&page), ["errors", "sob_demanda"]);
    assert_eq!(computed.load(Ordering::SeqCst), 1);

    // Recarga parcial de outra página: esta vai inteira, sem a preguiçosa.
    let page: Value = app.request(partial(Some("rapida"), None, "OutraPagina")).await.json();
    assert_eq!(reload_keys(&page), ["errors", "lenta", "rapida"]);
    assert_eq!(computed.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn deferred_props_are_announced_on_the_first_visit_and_fetched_by_a_partial_reload() {
    let app = TestApp::new(hello::app().set("frontend.kind", "react").set("frontend.dev_server", DEV).routes(|r| {
        r.route(
            "/adiada",
            rors::axum::routing::get(|reload: rors::PartialReload| async move {
                let mut props = serde_json::Map::new();
                props.insert("rapida".into(), 1.into());
                for prop in ["relatorio", "grafico", "lista"] {
                    if reload.requested("Painel", prop) {
                        props.insert(prop.into(), prop.into());
                    }
                }
                rors::Page::new("Painel", props)
                    .defer("relatorio")
                    .defer("relatorio")
                    .defer_in("lentas", "grafico")
                    .defer_in("lentas", "lista")
            }),
        )
    }));

    // Primeira visita: as adiadas ficam de fora e são anunciadas por grupo, sem repetição.
    let page = data_page(&app.get("/adiada").await.assert_status(StatusCode::OK).text());
    assert_eq!(page["deferredProps"], serde_json::json!({ "default": ["relatorio"], "lentas": ["grafico", "lista"] }));
    assert_eq!(reload_keys(&page), ["errors", "rapida"]);

    // O cliente busca um grupo numa recarga parcial: a prop vem, e nada é anunciado de novo.
    let headers = [
        ("x-inertia", "true"),
        ("x-inertia-version", "dev"),
        ("x-inertia-partial-component", "Painel"),
        ("x-inertia-partial-data", "grafico,lista"),
    ];
    let page: Value = app.request(get("/adiada", &headers)).await.json();
    assert_eq!(reload_keys(&page), ["errors", "grafico", "lista"]);
    assert!(page.get("deferredProps").is_none(), "{page}");

    // Sem `defer`, o objeto da página não tem a chave.
    let page: Value =
        dev_app().request(get("/painel", &[("x-inertia", "true"), ("x-inertia-version", "dev")])).await.json();
    assert!(page.get("deferredProps").is_none(), "{page}");
}
