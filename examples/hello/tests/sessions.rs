//! Sessões de navegador e token contra CSRF (docs/09 §9.3 e §9.7, ADR 0018).
#![expect(clippy::expect_used, reason = "cookies e requisições montados no próprio teste")]

use std::sync::Arc;

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode, header};
use rors::session::{MemoryStore, SessionData, SessionStore, SessionStoreError, StoreFuture};
use rors::testing::{TestApp, TestResponse};
use serde_json::{Value, json};

const SESSION: &str = "__Host-rors_session";
const SECRET: &str = "__Host-rors_csrf";
const XSRF: &str = "XSRF-TOKEN";

fn app() -> TestApp {
    TestApp::new(hello::app())
}

/// Requisição com os cookies `cookies` e, se houver, o token em `X-XSRF-TOKEN`.
fn req(method: &str, uri: &str, cookies: &[(&str, &str)], token: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut r = Request::builder().method(method).uri(uri);
    if !cookies.is_empty() {
        let line: Vec<String> = cookies.iter().map(|(k, v)| format!("{k}={v}")).collect();
        r = r.header(header::COOKIE, line.join("; "));
    }
    if let Some(token) = token {
        r = r.header("x-xsrf-token", token);
    }
    match body {
        Some(body) => r.header(header::CONTENT_TYPE, "application/json").body(Body::from(body.to_string())),
        None => r.body(Body::empty()),
    }
    .expect("requisição válida")
}

fn set_cookie_line(res: &TestResponse, name: &str) -> String {
    res.headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with(&format!("{name}=")))
        .expect("Set-Cookie")
        .to_owned()
}

/// Cookies de CSRF de uma página HTML: (segredo, token mascarado).
async fn csrf(app: &TestApp) -> (String, String) {
    let res = app.get("/").await.assert_status(StatusCode::OK);
    (res.cookie(SECRET).expect("segredo do CSRF"), res.cookie(XSRF).expect("token mascarado"))
}

#[tokio::test]
async fn login_sets_a_hardened_session_cookie_that_identifies_the_user() {
    let app = app();
    let res = app
        .request(req("POST", "/conta/login", &[], None, Some(json!({ "user": "ana" }))))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let line = set_cookie_line(&res, SESSION);
    for attr in ["Path=/", "Max-Age=604800", "SameSite=Lax", "Secure", "HttpOnly"] {
        assert!(line.contains(attr), "{attr} em {line}");
    }
    assert!(!line.contains("Domain"), "{line}");
    let token = res.cookie(SESSION).expect("cookie da sessão");
    assert_eq!(token.len(), 64, "256 bits em hexadecimal");

    let me = app.request(req("GET", "/conta", &[(SESSION, &token)], None, None)).await;
    assert_eq!(me.json::<Value>()["subject"], "ana");
    // Um GET em JSON não ganha cookies: APIs continuam sem estado.
    assert!(me.headers.get(header::SET_COOKIE).is_none());
}

#[tokio::test]
async fn pages_carry_a_fresh_masked_token_for_the_same_secret() {
    let app = app();
    let first = app.get("/").await;
    let secret = first.cookie(SECRET).expect("segredo");
    assert!(set_cookie_line(&first, SECRET).contains("HttpOnly"));
    assert!(!set_cookie_line(&first, XSRF).contains("HttpOnly"), "o JavaScript precisa ler o token");
    let again = app.request(req("GET", "/", &[(SECRET, &secret)], None, None)).await;
    assert!(again.cookie(SECRET).is_none(), "o segredo não muda entre páginas");
    assert_ne!(again.cookie(XSRF), first.cookie(XSRF), "a máscara muda a cada página");
}

#[tokio::test]
async fn state_changes_with_the_app_cookies_require_the_csrf_token() {
    let app = app();
    let (secret, token) = csrf(&app).await;
    let body = || Some(json!({ "theme": "escuro" }));

    let missing = app.request(req("POST", "/conta/tema", &[(SECRET, &secret)], None, body())).await;
    assert_eq!(missing.status, StatusCode::FORBIDDEN);
    assert_eq!(missing.problem_code().as_deref(), Some("RORS-SEC-007"));

    let forged = "0".repeat(128);
    let wrong = app.request(req("POST", "/conta/tema", &[(SECRET, &secret)], Some(&forged), body())).await;
    assert_eq!(wrong.problem_code().as_deref(), Some("RORS-SEC-007"));

    // Token de outro navegador (outro segredo) não vale.
    let (_, other) = csrf(&app).await;
    let foreign = app.request(req("POST", "/conta/tema", &[(SECRET, &secret)], Some(&other), body())).await;
    assert_eq!(foreign.problem_code().as_deref(), Some("RORS-SEC-007"));

    let ok = app
        .request(req("POST", "/conta/tema", &[(SECRET, &secret)], Some(&token), body()))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let session = ok.cookie(SESSION).expect("sessão anônima criada");
    let me = app.request(req("GET", "/conta", &[(SESSION, &session)], None, None)).await;
    assert_eq!(me.json::<Value>()["theme"], "escuro");

    // O cookie da sessão sozinho (sem o segredo) também exige o token.
    let no_secret = app.request(req("POST", "/conta/logout", &[(SESSION, &session)], Some(&token), None)).await;
    assert_eq!(no_secret.problem_code().as_deref(), Some("RORS-SEC-007"));
}

#[tokio::test]
async fn login_rotates_the_session_and_the_csrf_secret() {
    let app = app();
    let (secret, token) = csrf(&app).await;
    let jar = [(SECRET, secret.as_str())];
    let anon = app.request(req("POST", "/conta/tema", &jar, Some(&token), Some(json!({ "theme": "claro" })))).await;
    let before = anon.cookie(SESSION).expect("sessão anônima");

    let cookies = [(SECRET, secret.as_str()), (SESSION, before.as_str())];
    let res = app
        .request(req("POST", "/conta/login", &cookies, Some(&token), Some(json!({ "user": "bia" }))))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let after = res.cookie(SESSION).expect("token novo");
    assert_ne!(after, before, "fixação de sessão: o token troca no login");
    let new_secret = res.cookie(SECRET).expect("segredo novo");
    assert_ne!(new_secret, secret);
    assert!(res.cookie(XSRF).is_some());

    let old = app.request(req("GET", "/conta", &[(SESSION, &before)], None, None)).await;
    assert_eq!(old.json::<Value>()["subject"], Value::Null, "o token antigo não vale mais");
    let new = app.request(req("GET", "/conta", &[(SESSION, &after)], None, None)).await;
    assert_eq!(new.json::<Value>(), json!({ "subject": "bia", "theme": "claro", "flash": null }), "os valores ficam");
}

#[tokio::test]
async fn logout_discards_the_token_even_when_the_action_writes_afterwards() {
    let app = app();
    let login = app.request(req("POST", "/conta/login", &[], None, Some(json!({ "user": "caio" })))).await;
    let session = login.cookie(SESSION).expect("sessão");
    let secret = login.cookie(SECRET).expect("segredo novo no login");
    let token = login.cookie(XSRF).expect("token");

    // A action faz `logout()` e depois grava um aviso: sessão anônima nova, outro token.
    let cookies = [(SESSION, session.as_str()), (SECRET, secret.as_str())];
    let res = app
        .request(req("POST", "/conta/logout", &cookies, Some(&token), None))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let fresh = res.cookie(SESSION).expect("sessão anônima nova");
    assert!(!fresh.is_empty() && fresh != session, "o token antigo não é reaproveitado");
    assert_ne!(res.cookie(SECRET).as_deref(), Some(secret.as_str()), "o segredo troca no logout");

    let old = app.request(req("GET", "/conta", &[(SESSION, &session)], None, None)).await;
    assert_eq!(old.json::<Value>()["subject"], Value::Null);
    assert!(set_cookie_line(&old, SESSION).contains("Max-Age=0"), "o cookie antigo é apagado");
    let new = app.request(req("GET", "/conta", &[(SESSION, &fresh)], None, None)).await;
    assert_eq!(new.json::<Value>(), json!({ "subject": null, "theme": null, "flash": "Você saiu." }));
}

#[tokio::test]
async fn revoking_a_subject_ends_all_of_its_sessions() {
    let app = app();
    let login = |user: &'static str| app.request(req("POST", "/conta/login", &[], None, Some(json!({ "user": user }))));
    let first = login("davi").await;
    let laptop = first.cookie(SESSION).expect("sessão 1");
    let phone = login("davi").await.cookie(SESSION).expect("sessão 2");
    let other = login("eva").await.cookie(SESSION).expect("outra pessoa");

    let secret = first.cookie(SECRET).expect("segredo");
    let token = first.cookie(XSRF).expect("token");
    let cookies = [(SESSION, laptop.as_str()), (SECRET, secret.as_str())];
    let res = app.request(req("POST", "/conta/sair-de-todas", &cookies, Some(&token), None)).await;
    let res = res.assert_status(StatusCode::OK);
    assert!(set_cookie_line(&res, SESSION).contains("Max-Age=0"), "a sessão atual também termina");
    assert_eq!(res.json::<Value>()["revoked"], 2);

    for (token, expected) in [(&laptop, Value::Null), (&phone, Value::Null), (&other, json!("eva"))] {
        let me = app.request(req("GET", "/conta", &[(SESSION, token)], None, None)).await;
        assert_eq!(me.json::<Value>()["subject"], expected);
    }
}

#[tokio::test]
async fn idle_sessions_expire_and_the_stale_cookie_is_cleared() {
    let app = TestApp::new(hello::app().set("security.session.idle_timeout", "1s"));
    let login = app.request(req("POST", "/conta/login", &[], None, Some(json!({ "user": "fabi" })))).await;
    let session = login.cookie(SESSION).expect("sessão");
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let me = app.request(req("GET", "/conta", &[(SESSION, &session)], None, None)).await;
    assert_eq!(me.json::<Value>()["subject"], Value::Null);
    assert!(set_cookie_line(&me, SESSION).contains("Max-Age=0"));
}

#[tokio::test]
async fn session_values_are_validated_before_being_stored() {
    let app = app();
    let res = app.request(req("POST", "/conta/tema", &[], None, Some(json!({ "theme": "x".repeat(33) })))).await;
    assert_eq!(res.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(res.cookie(SESSION).is_none(), "nada foi gravado");
}

#[tokio::test]
async fn responses_that_set_secret_cookies_are_never_cached() {
    let app = app();
    let page = app.get("/").await;
    assert_eq!(page.header("cache-control"), Some("no-store"), "a primeira página grava o segredo");
    let login = app.request(req("POST", "/conta/login", &[], None, Some(json!({ "user": "hana" })))).await;
    assert_eq!(login.header("cache-control"), Some("no-store"));
    let session = login.cookie(SESSION).expect("sessão");
    let me = app.request(req("GET", "/conta", &[(SESSION, &session)], None, None)).await;
    assert!(me.headers.get_all(header::VARY).iter().any(|v| v == "Cookie"), "a resposta depende da sessão");
}

/// Simula a corrida: a sessão é revogada (por outra requisição) logo depois de carregada.
#[derive(Debug)]
struct RevokedWhileRunning(MemoryStore);

impl SessionStore for RevokedWhileRunning {
    fn load<'a>(&'a self, id: &'a str) -> StoreFuture<'a, Option<SessionData>> {
        Box::pin(async move {
            let found = self.0.load(id).await?;
            self.0.delete(id).await?;
            Ok(found)
        })
    }
    fn create<'a>(&'a self, id: &'a str, data: &'a SessionData) -> StoreFuture<'a, ()> {
        self.0.create(id, data)
    }
    fn update<'a>(&'a self, id: &'a str, data: &'a SessionData) -> StoreFuture<'a, bool> {
        self.0.update(id, data)
    }
    fn delete<'a>(&'a self, id: &'a str) -> StoreFuture<'a, ()> {
        self.0.delete(id)
    }
    fn delete_subject<'a>(&'a self, subject: &'a str) -> StoreFuture<'a, u64> {
        self.0.delete_subject(subject)
    }
}

#[tokio::test]
async fn a_request_in_flight_cannot_resurrect_a_revoked_session() {
    let store = Arc::new(RevokedWhileRunning(MemoryStore::new(100)));
    let app = TestApp::new(hello::app().provide::<dyn SessionStore>(store.clone()));
    let login = app.request(req("POST", "/conta/login", &[], None, Some(json!({ "user": "ivo" })))).await;
    let session = login.cookie(SESSION).expect("sessão");
    let (secret, token) = (login.cookie(SECRET).expect("segredo"), login.cookie(XSRF).expect("token"));

    // A action grava (a sessão fica suja), mas a sessão já foi apagada: não volta.
    let cookies = [(SESSION, session.as_str()), (SECRET, secret.as_str())];
    let res = app.request(req("POST", "/conta/tema", &cookies, Some(&token), Some(json!({ "theme": "azul" })))).await;
    assert!(set_cookie_line(&res, SESSION).contains("Max-Age=0"));
    assert!(store.0.load(&sha256_hex(&session)).await.expect("load").is_none());
}

fn sha256_hex(token: &str) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Armazenamento que sempre falha.
#[derive(Debug)]
struct Broken;

impl SessionStore for Broken {
    fn load<'a>(&'a self, _id: &'a str) -> StoreFuture<'a, Option<SessionData>> {
        Box::pin(async { Err(SessionStoreError::new("fora do ar")) })
    }
    fn create<'a>(&'a self, _id: &'a str, _data: &'a SessionData) -> StoreFuture<'a, ()> {
        Box::pin(async { Err(SessionStoreError::new("fora do ar")) })
    }
    fn update<'a>(&'a self, _id: &'a str, _data: &'a SessionData) -> StoreFuture<'a, bool> {
        Box::pin(async { Err(SessionStoreError::new("fora do ar")) })
    }
    fn delete<'a>(&'a self, _id: &'a str) -> StoreFuture<'a, ()> {
        Box::pin(async { Err(SessionStoreError::new("fora do ar")) })
    }
    fn delete_subject<'a>(&'a self, _subject: &'a str) -> StoreFuture<'a, u64> {
        Box::pin(async { Err(SessionStoreError::new("fora do ar")) })
    }
}

#[tokio::test]
async fn a_failing_store_fails_closed_without_leaking_details() {
    let app = TestApp::new(hello::app().provide::<dyn SessionStore>(Arc::new(Broken)));
    let res = app.request(req("POST", "/conta/login", &[], None, Some(json!({ "user": "gil" })))).await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-AUTH-005"));
    assert!(!res.text().contains("fora do ar"), "o erro interno fica no log");
    assert!(res.cookie(SESSION).is_none());
    // Sem cookie de sessão, o armazenamento nem é consultado.
    app.get("/conta").await.assert_status(StatusCode::OK);
}

/// Sessões na tabela `rors_sessions` (`security.session.store = "database"`, ADR 0019).
async fn db_app() -> TestApp {
    use rors::record::DatabaseAdmin;
    let app = TestApp::new(hello::app().set("security.session.store", "database"));
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    app
}

async fn stored(app: &TestApp, token: &str) -> i64 {
    use rors::record::CtxDbExt as _;
    let hash = sha256_hex(token);
    rors::sql!("SELECT COUNT(*) FROM rors_sessions WHERE token_hash = {hash}")
        .fetch_scalar::<i64>(&app.ctx().db())
        .await
        .expect("consulta")
}

#[tokio::test]
async fn the_database_store_keeps_only_the_token_hash() {
    let app = db_app().await;
    let login = app.request(req("POST", "/conta/login", &[], None, Some(json!({ "user": "joana" })))).await;
    let login = login.assert_status(StatusCode::NO_CONTENT);
    let session = login.cookie(SESSION).expect("sessão");
    assert_eq!(stored(&app, &session).await, 1, "a linha é encontrada pelo SHA-256 do token");
    {
        use rors::record::CtxDbExt as _;
        let raw = rors::sql!("SELECT COUNT(*) FROM rors_sessions WHERE token_hash = {session}")
            .fetch_scalar::<i64>(&app.ctx().db())
            .await
            .expect("consulta");
        assert_eq!(raw, 0, "o token em si nunca chega ao banco");
    }
    let me = app.request(req("GET", "/conta", &[(SESSION, &session)], None, None)).await;
    assert_eq!(me.json::<Value>()["subject"], "joana");

    // Revogar apaga as linhas; o logout com aviso cria outra, anônima.
    let (secret, token) = (login.cookie(SECRET).expect("segredo"), login.cookie(XSRF).expect("token"));
    let cookies = [(SESSION, session.as_str()), (SECRET, secret.as_str())];
    let res = app.request(req("POST", "/conta/sair-de-todas", &cookies, Some(&token), None)).await;
    assert_eq!(res.assert_status(StatusCode::OK).json::<Value>()["revoked"], 1);
    assert_eq!(stored(&app, &session).await, 0);
}

#[tokio::test]
async fn the_database_store_requires_the_database() {
    let err = rors::App::builder()
        .root(env!("CARGO_MANIFEST_DIR"))
        .env("test")
        .set("security.session.store", "database")
        .build()
        .expect_err("sem `.database()` não sobe");
    assert!(err.to_string().contains("RORS-SEC-004") && err.to_string().contains(".database()"), "{err}");
}

/// Grava uma linha direto na tabela (sem passar pelo `create`, que dispara a limpeza).
async fn insert_row(app: &TestApp, token: &str, seen: i64) {
    use rors::record::CtxDbExt as _;
    let (hash, empty) = (sha256_hex(token), "{}");
    rors::sql!(
        "INSERT INTO rors_sessions (token_hash, subject, data, created_at, last_seen_at) VALUES ({hash}, NULL, {empty}, {seen}, {seen})"
    )
    .execute(&app.ctx().db())
    .await
    .expect("grava");
}

fn now() -> i64 {
    i64::try_from(std::time::UNIX_EPOCH.elapsed().expect("relógio").as_secs()).expect("cabe")
}

fn store(app: &TestApp) -> rors::auth::DbSessionStore {
    use rors::record::CtxDbExt as _;
    rors::auth::DbSessionStore::new(
        (*app.ctx().db()).clone(),
        std::time::Duration::from_secs(60),
        std::time::Duration::from_secs(3600),
    )
}

#[tokio::test]
async fn expired_rows_are_purged() {
    let app = db_app().await;
    let store = store(&app);
    insert_row(&app, "velha", 0).await;
    insert_row(&app, "nova", now()).await;
    assert_eq!(store.purge_expired().await.expect("apaga"), 1);
    assert!(store.load(&sha256_hex("velha")).await.expect("lê").is_none());
    assert!(store.load(&sha256_hex("nova")).await.expect("lê").is_some());
    let old = SessionData::default();
    assert!(!store.update(&sha256_hex("velha"), &old).await.expect("atualiza"), "não recria a apagada");
}

#[tokio::test]
async fn the_first_session_after_boot_purges_in_the_background() {
    let app = db_app().await;
    let store = store(&app);
    insert_row(&app, "velha", 0).await;
    let mut fresh = SessionData::default();
    fresh.created_at = now();
    fresh.last_seen_at = now();
    store.create("nova", &fresh).await.expect("grava");
    // Prazo folgado: a limpeza roda numa task, e com a suíte inteira em paralelo ela pode
    // demorar mais que 2 s para ganhar a vez. O caminho de sucesso volta na primeira leitura
    // que vê a linha apagada.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if stored(&app, "velha").await == 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("a primeira criação depois do boot deveria apagar as expiradas");
}

#[tokio::test]
async fn unreadable_session_data_fails_closed() {
    use rors::record::CtxDbExt as _;
    let app = db_app().await;
    let login = app.request(req("POST", "/conta/login", &[], None, Some(json!({ "user": "joana" })))).await;
    let session = login.cookie(SESSION).expect("sessão");
    let hash = sha256_hex(&session);
    rors::sql!("UPDATE rors_sessions SET data = 'x' WHERE token_hash = {hash}")
        .execute(&app.ctx().db())
        .await
        .expect("corrompe");
    let me = app.request(req("GET", "/conta", &[(SESSION, &session)], None, None)).await;
    assert_eq!(me.json::<Value>()["subject"], Value::Null, "dados ilegíveis não mantêm o login");
}

#[tokio::test]
async fn long_subjects_fit_the_sessions_table() {
    let app = db_app().await;
    let user = "u".repeat(256);
    let login = app.request(req("POST", "/conta/login", &[], None, Some(json!({ "user": user })))).await;
    let session = login.assert_status(StatusCode::NO_CONTENT).cookie(SESSION).expect("sessão");
    let me = app.request(req("GET", "/conta", &[(SESSION, &session)], None, None)).await;
    assert_eq!(me.json::<Value>()["subject"], user);
}

#[tokio::test]
async fn a_missing_sessions_table_answers_503_without_details() {
    let app = TestApp::new(hello::app().set("security.session.store", "database"));
    let res = app.request(req("POST", "/conta/login", &[], None, Some(json!({ "user": "joana" })))).await;
    let body = res.assert_status(StatusCode::SERVICE_UNAVAILABLE).json::<Value>();
    assert_eq!(body["code"], "RORS-AUTH-005");
    assert!(!body.to_string().contains("rors_sessions"), "sem detalhes internos: {body}");
}

/// A ordem da pilha (ADR 0056): a sessão fica por fora do `CatchPanic`, então o que a action
/// gravou antes de um pânico é persistido e o `500` leva o cookie.
#[tokio::test]
async fn a_session_written_before_a_panic_is_still_saved() {
    let app = TestApp::new(hello::app().routes(|r| {
        r.route(
            "/sessao-e-panico",
            rors::axum::routing::get(|session: rors::Session| async move {
                session.insert("visto", true).expect("grava na sessão");
                let explode = true;
                if explode {
                    panic!("explodiu depois de gravar");
                }
                "nunca"
            }),
        )
    }));
    let res = app.get("/sessao-e-panico").await.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-PANIC"));
    assert!(res.cookie(SESSION).is_some(), "o 500 leva o cookie da sessão gravada");
}

#[tokio::test]
async fn a_test_client_keeps_its_own_session_between_requests() {
    let app = app();
    let ana = app.client();
    let visitor = app.client();
    ana.post_json("/conta/login", &json!({ "user": "ana" })).await.assert_status(StatusCode::NO_CONTENT);
    assert!(ana.cookie(SESSION).is_some(), "o cookie da sessão fica guardado");
    let me: Value = ana.get("/conta").await.assert_status(StatusCode::OK).json();
    assert_eq!(me["subject"], "ana");
    let other: Value = visitor.get("/conta").await.json();
    assert!(other["subject"].is_null(), "cada cliente tem os próprios cookies: {other}");

    ana.post_json("/conta/logout", &json!({})).await.assert_status(StatusCode::NO_CONTENT);
    let me: Value = ana.get("/conta").await.json();
    assert!(me["subject"].is_null() && me["flash"] == "Você saiu.", "{me}");
}

/// Formulário HTML sem JavaScript (ADR 0109): o token vai no campo `_csrf_token`.
fn form_app() -> TestApp {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Contato {
        nome: String,
    }
    TestApp::new(hello::app().routes(|r| {
        r.route(
            "/formulario",
            rors::axum::routing::get(|csrf: rors::CsrfField| async move {
                rors::axum::response::Html(format!(
                    "<form method=\"post\" action=\"/formulario\">{}<input name=\"nome\"></form>",
                    csrf.hidden_input()
                ))
            })
            .post(|rors::axum::Form(c): rors::axum::Form<Contato>| async move { c.nome }),
        )
    }))
}

fn form(cookies: &[(&str, &str)], content_type: &str, body: impl Into<Body>) -> Request<Body> {
    let line: Vec<String> = cookies.iter().map(|(k, v)| format!("{k}={v}")).collect();
    Request::builder()
        .method("POST")
        .uri("/formulario")
        .header(header::COOKIE, line.join("; "))
        .header(header::CONTENT_TYPE, content_type)
        .body(body.into())
        .expect("requisição válida")
}

fn field(html: &str) -> String {
    let start = html.find("name=\"_csrf_token\" value=\"").expect("campo do token") + 26;
    html[start..].split('"').next().expect("valor").to_owned()
}

#[tokio::test]
async fn html_forms_send_the_csrf_token_in_a_hidden_field() {
    let app = form_app();
    let page = app.get("/formulario").await.assert_status(StatusCode::OK);
    let secret = page.cookie(SECRET).expect("a página cria o segredo do token do campo");
    let token = field(&page.text());
    const FORM: &str = "application/x-www-form-urlencoded";

    // o campo vale e não chega à action, que recusa campos desconhecidos
    let ok = app.request(form(&[(SECRET, &secret)], FORM, format!("nome=Ana&_csrf_token={token}"))).await;
    assert_eq!((ok.status, ok.text()), (StatusCode::OK, "Ana".to_owned()));
    let first = app
        .request(form(
            &[(SECRET, &secret)],
            "application/x-www-form-urlencoded; charset=UTF-8",
            format!("_csrf_token={token}&nome=Bia"),
        ))
        .await;
    assert_eq!(first.text(), "Bia");

    // com o segredo já no cookie, a página usa o mesmo segredo e não o grava de novo
    let again = app.request(req("GET", "/formulario", &[(SECRET, &secret)], None, None)).await;
    assert!(again.cookie(SECRET).is_none());
    let other = field(&again.text());
    assert_ne!(other, token, "a máscara muda a cada página");
    let ok = app.request(form(&[(SECRET, &secret)], FORM, format!("nome=Caio&_csrf_token={other}"))).await;
    assert_eq!(ok.text(), "Caio");

    // sem o campo, com outro valor ou fora de um formulário, o envio é recusado
    for body in ["nome=Ana".to_owned(), format!("nome=Ana&_csrf_token={}", "0".repeat(128))] {
        let res = app.request(form(&[(SECRET, &secret)], FORM, body)).await;
        assert_eq!(res.problem_code().as_deref(), Some("RORS-SEC-007"));
    }
    let json =
        app.request(form(&[(SECRET, &secret)], "application/json", format!("{{\"_csrf_token\":\"{token}\"}}"))).await;
    assert_eq!(json.problem_code().as_deref(), Some("RORS-SEC-007"));

    // um formulário grande demais para procurar o campo é `413`
    let huge = format!("nome={}&_csrf_token={token}", "a".repeat(2 * 1024 * 1024));
    let res = app.request(form(&[(SECRET, &secret)], FORM, huge)).await;
    assert_eq!((res.status, res.problem_code().as_deref()), (StatusCode::PAYLOAD_TOO_LARGE, Some("RORS-SEC-008")));
}

#[tokio::test]
async fn a_stalled_form_body_is_cut_by_the_request_timeout() {
    let app = TestApp::new(hello::app().set("web.timeout", "100ms"));
    let (secret, _) = csrf(&app).await;
    // O envio fica aberto (o remetente vive até o fim do teste) e nada chega.
    let (_sender, stalled) = http_body_util::channel::Channel::<rors::axum::body::Bytes>::new(1);
    let res = app.request(form(&[(SECRET, &secret)], "application/x-www-form-urlencoded", Body::new(stalled))).await;
    assert_eq!((res.status, res.problem_code().as_deref()), (StatusCode::SERVICE_UNAVAILABLE, Some("RORS-WEB-503")));
}
