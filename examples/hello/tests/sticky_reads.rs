//! *Sticky reads* (ADR 0207): com uma réplica, quem acabou de escrever lê do primário por
//! `database.sticky_reads`; os demais leem da réplica.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors::axum::body::Body;
use rors::axum::http::{Request, StatusCode};
use rors::record::DatabaseAdmin;
use rors::testing::{TestApp, TestResponse};
use serde_json::{Value, json};

const COOKIE: &str = "__Host-rors_primary";

async fn migrate(app: &TestApp) {
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
}

/// O app com o primário e a réplica em dois arquivos SQLite, os dois migrados. A "réplica" não
/// recebe o que se escreve no primário: é a réplica atrasada do pior caso.
async fn app(dir: &tempfile::TempDir, sticky: &str) -> TestApp {
    let url = |name: &str| format!("sqlite://{}?mode=rwc", dir.path().join(name).display());
    migrate(&TestApp::new(hello::app().set("database.url", url("replica.sqlite3")))).await;
    // `/contagem`: quantas categorias o `reader()` vê, em `GET` e em `POST` (uma escrita).
    let count = |ctx: rors::Ctx| async move {
        use rors::record::CtxDbExt as _;
        let n =
            rors::sql!("SELECT COUNT(*) FROM categories").fetch_scalar::<i64>(ctx.db().reader()).await.expect("conta");
        n.to_string()
    };
    let app = TestApp::new(
        hello::app()
            .routes(move |r| r.route("/contagem", rors::axum::routing::get(count).post(count)))
            .set("database.url", url("primary.sqlite3"))
            .set("database.reader_url", url("replica.sqlite3"))
            .set("database.sticky_reads", sticky),
    );
    migrate(&app).await;
    app
}

async fn create(app: &TestApp, name: &str) -> (i64, Option<String>) {
    let req = Request::post("/categories")
        .header("content-type", "application/json")
        .body(Body::from(json!({ "name": name }).to_string()))
        .expect("requisição");
    let res = app.request(req).await.assert_status(StatusCode::CREATED);
    let cookie = res.cookie(COOKIE);
    (res.json::<Value>().get("id").and_then(Value::as_i64).expect("id"), cookie)
}

async fn show(app: &TestApp, id: i64, cookie: Option<&str>) -> TestResponse {
    let mut req = Request::get(format!("/categories/{id}"));
    if let Some(value) = cookie {
        req = req.header("cookie", format!("{COOKIE}={value}"));
    }
    app.request(req.body(Body::empty()).expect("requisição")).await
}

#[tokio::test]
async fn the_writer_reads_its_write_from_the_primary_and_others_from_the_replica() {
    let dir = tempfile::tempdir().expect("diretório temporário");
    let app = app(&dir, "5s").await;
    let (id, cookie) = create(&app, "Cadernos").await;
    let cookie = cookie.expect("a escrita deixa o cookie");
    let set = cookie.parse::<u64>().expect("instante em segundos");
    let now = std::time::UNIX_EPOCH.elapsed().expect("relógio").as_secs();
    assert!(set > now && set <= now + 5, "até 5s adiante: {set} (agora {now})");

    show(&app, id, Some(&cookie)).await.assert_status(StatusCode::OK);
    // Sem o cookie (outro cliente), a leitura vai à réplica, que ainda não tem a categoria.
    show(&app, id, None).await.assert_status(StatusCode::NOT_FOUND);
    // Um cookie editado para muito adiante não prende as leituras ao primário.
    show(&app, id, Some("99999999999")).await.assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_write_request_reads_from_the_primary_while_it_runs() {
    let dir = tempfile::tempdir().expect("diretório temporário");
    let app = app(&dir, "5s").await;
    create(&app, "Mochilas").await;
    let counted =
        |method: &str| Request::builder().method(method).uri("/contagem").body(Body::empty()).expect("requisição");
    assert_eq!(app.request(counted("GET")).await.assert_status(StatusCode::OK).text(), "0", "réplica");
    assert_eq!(app.request(counted("POST")).await.assert_status(StatusCode::OK).text(), "1", "primário");
}

#[tokio::test]
async fn zero_turns_sticky_reads_off() {
    let dir = tempfile::tempdir().expect("diretório temporário");
    let app = app(&dir, "0s").await;
    let (id, cookie) = create(&app, "Lápis").await;
    assert_eq!(cookie, None, "desligado, sem cookie");
    let now = std::time::UNIX_EPOCH.elapsed().expect("relógio").as_secs();
    show(&app, id, Some(&(now + 1).to_string())).await.assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn without_a_replica_nothing_changes() {
    let app = TestApp::new(hello::app());
    migrate(&app).await;
    let (id, cookie) = create(&app, "Réguas").await;
    assert_eq!(cookie, None, "sem réplica, sem cookie");
    show(&app, id, None).await.assert_status(StatusCode::OK);
}
