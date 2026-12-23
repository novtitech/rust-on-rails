//! Contrato dos arquivos (ADR 0431): `.storage()` no boot, `ctx.storage()` e as recusas de
//! configuração que impedem a aplicação de subir.

use rors::prelude::*;
use rors::testing::TestApp;

/// A chave que a action de teste serve.
const REPORT: &str = "relatorios/mensal.csv";

/// Baixa `REPORT` do storage deixando o navegador revalidar a cópia (ADR 0435).
#[action(GET "/storage-test/report", name = "storage_test.report")]
pub async fn report(ctx: Ctx) -> Result<Download> {
    let key = StorageKey::new(REPORT).map_err(|e| AppError::internal(e.to_string()))?;
    Ok(ctx.storage().download(&key, "mensal.csv").await?.revalidate())
}

#[tokio::test]
async fn storage_boots_creates_the_root_and_round_trips_files() {
    let dir = tempfile::tempdir().expect("pasta temporária");
    let root = dir.path().join("arquivos");
    let app = TestApp::new(hello::app().storage().set("storage.root", root.to_string_lossy().as_ref()));
    assert!(root.is_dir(), "o boot cria `storage.root`");

    let storage = app.ctx().storage();
    let key = StorageKey::generate("relatorios").expect("prefixo válido");
    assert_eq!(storage.put(&key, "nome,total\nbia,3\n").await.expect("grava"), 17);
    assert!(root.join(key.as_str()).is_file(), "um arquivo por chave sob a raiz");
    assert_eq!(storage.get(&key).await.expect("lê").as_deref(), Some(&b"nome,total\nbia,3\n"[..]));
    assert!(storage.delete(&key).await.expect("apaga"));
    assert_eq!(storage.get(&key).await.expect("lê"), None);
}

#[tokio::test]
async fn an_invalid_storage_section_stops_the_boot() {
    let err = hello::app().storage().set("storage.service", "s3").env("test").build().expect_err("boot recusado");
    let text = err.to_string();
    assert!(text.contains("RORS-STOR-001") && text.contains("s3"), "{text}");

    let err = hello::app().storage().set("storage.root", "../fora").env("test").build().expect_err("raiz recusada");
    let text = err.to_string();
    assert!(text.contains("RORS-STOR-001") && text.contains("`..`"), "{text}");
}

#[tokio::test]
async fn the_memory_service_keeps_files_in_tests_without_touching_the_disk() {
    let dir = tempfile::tempdir().expect("pasta temporária");
    let root = dir.path().join("nao-usada");
    let app = TestApp::new(
        hello::app().storage().set("storage.service", "memory").set("storage.root", root.to_string_lossy().as_ref()),
    );
    let key = StorageKey::new("avatares/bia.png").expect("chave válida");
    app.ctx().storage().put(&key, vec![0x89, b'P', b'N', b'G']).await.expect("grava");
    assert!(app.ctx().storage().exists(&key).await.expect("consulta"));
    assert!(!root.exists(), "a memória não cria a pasta");
}

#[test]
fn keys_that_escape_the_root_are_refused_without_echoing_them() {
    for raw in ["../segredo", "/etc/passwd", "a/../../b", ".rors-tmp/x", "a\\b"] {
        let err = StorageKey::new(raw).expect_err("chave recusada").to_string();
        assert!(err.contains("RORS-STOR-002") && !err.contains(raw), "{raw}: {err}");
    }
}

#[tokio::test]
async fn a_request_body_streams_into_storage_within_the_limit() {
    use rors::axum::body::Body;

    let dir = tempfile::tempdir().expect("pasta temporária");
    let app = TestApp::new(
        hello::app()
            .storage()
            .set("storage.root", dir.path().to_string_lossy().as_ref())
            .set("storage.max_object_bytes", 17),
    );
    let storage = app.ctx().storage();
    let key = StorageKey::new("uploads/nota.txt").expect("chave válida");

    let body = Body::from("conteúdo enviado");
    assert_eq!(storage.put_stream(&key, body.into_data_stream()).await.expect("cabe no limite"), 17);

    let err = storage.put_stream(&key, Body::from("x".repeat(18)).into_data_stream()).await.expect_err("passa");
    assert!(err.to_string().contains("RORS-STOR-003"), "{err}");
    assert_eq!(storage.get(&key).await.expect("lê").as_deref(), Some("conteúdo enviado".as_bytes()));
}

#[tokio::test]
async fn download_streams_a_stored_file_as_an_attachment() {
    use rors::axum::http::{StatusCode, header};
    use rors::axum::response::IntoResponse as _;

    let dir = tempfile::tempdir().expect("pasta temporária");
    let app = TestApp::new(hello::app().storage().set("storage.root", dir.path().to_string_lossy().as_ref()));
    let storage = app.ctx().storage();
    let key = StorageKey::new("relatorios/vendas.csv").expect("chave válida");
    let csv = "mês,total\n".repeat(10_000);
    storage.put(&key, csv.clone()).await.expect("grava");

    let res = storage.download(&key, "vendas de março.csv").await.expect("existe").into_response();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CONTENT_LENGTH], csv.len().to_string().as_str());
    let disposition = res.headers()[header::CONTENT_DISPOSITION].to_str().expect("ASCII");
    assert!(disposition.contains("filename*=UTF-8''vendas%20de%20mar%C3%A7o.csv"), "{disposition}");
    assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
    let body = rors::axum::body::to_bytes(res.into_body(), usize::MAX).await.expect("corpo inteiro");
    assert_eq!(body, csv.as_bytes());

    let missing = StorageKey::new("relatorios/nao-existe.csv").expect("chave válida");
    let res = storage.download(&missing, "x.csv").await.expect_err("404").into_response();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

/// Baixa `REPORT` atendendo ao `Range` da requisição (ADR 0436).
#[action(GET "/storage-test/ranged", name = "storage_test.ranged")]
pub async fn ranged(ctx: Ctx, range: Option<ByteRange>) -> Result<Download> {
    let key = StorageKey::new(REPORT).map_err(|e| AppError::internal(e.to_string()))?;
    ctx.storage().download_range(&key, "mensal.csv", range.as_ref()).await
}

/// `GET uri` com os cabeçalhos dados.
#[expect(clippy::expect_used, reason = "auxiliar de teste: falhar cedo é a asserção")]
async fn get_with(app: &TestApp, uri: &str, headers: &[(&str, &str)]) -> rors::testing::TestResponse {
    let mut req = rors::axum::http::Request::get(uri);
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    app.request(req.body(rors::axum::body::Body::empty()).expect("requisição")).await
}

#[tokio::test]
async fn a_range_request_resumes_a_storage_download() {
    use rors::axum::http::StatusCode;

    let dir = tempfile::tempdir().expect("pasta temporária");
    let app = TestApp::new(hello::app().storage().set("storage.root", dir.path().to_string_lossy().as_ref()));
    let content = "0123456789abcdefghij";
    app.ctx().storage().put(&StorageKey::new(REPORT).expect("chave"), content).await.expect("grava");
    let modified = std::fs::metadata(dir.path().join(REPORT)).and_then(|m| m.modified()).expect("data");
    let modified = rors::LastModified::from_system_time(modified).expect("data HTTP").to_string();

    let res = app.get("/storage-test/ranged").await;
    assert_eq!((res.status, res.header("accept-ranges")), (StatusCode::OK, Some("bytes")));
    assert_eq!(res.text(), content);

    let res = get_with(&app, "/storage-test/ranged", &[("range", "bytes=5-9")]).await;
    assert_eq!(res.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(res.header("content-range"), Some("bytes 5-9/20"));
    assert_eq!(res.text(), "56789");

    let res = get_with(&app, "/storage-test/ranged", &[("range", "bytes=-3")]).await;
    assert_eq!((res.status, res.text().as_str()), (StatusCode::PARTIAL_CONTENT, "hij"));

    let res = get_with(&app, "/storage-test/ranged", &[("range", "bytes=20-")]).await;
    assert_eq!(res.status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(res.header("content-range"), Some("bytes */20"));

    let resume = [("range", "bytes=15-"), ("if-range", modified.as_str())];
    let res = get_with(&app, "/storage-test/ranged", &resume).await;
    assert_eq!((res.status, res.text().as_str()), (StatusCode::PARTIAL_CONTENT, "fghij"), "mesma data: retoma");

    let stale = [("range", "bytes=15-"), ("if-range", "Thu, 01 Jan 1970 00:00:00 GMT")];
    let res = get_with(&app, "/storage-test/ranged", &stale).await;
    assert_eq!((res.status, res.text().as_str()), (StatusCode::OK, content), "o arquivo mudou: vai inteiro");

    let res = get_with(&app, "/storage-test/ranged", &[("range", "bytes=0-1,5-6")]).await;
    assert_eq!((res.status, res.text().as_str()), (StatusCode::OK, content), "vários trechos: ignorado");
}

/// `GET uri` com `If-Modified-Since: date`.
#[expect(clippy::expect_used, reason = "auxiliar de teste: falhar cedo é a asserção")]
async fn since(app: &TestApp, uri: &str, date: &str) -> rors::testing::TestResponse {
    let req = rors::axum::http::Request::get(uri)
        .header("if-modified-since", date)
        .body(rors::axum::body::Body::empty())
        .expect("requisição");
    app.request(req).await
}

#[tokio::test]
async fn a_revalidated_storage_download_answers_304_until_the_file_changes() {
    use rors::axum::http::StatusCode;

    let dir = tempfile::tempdir().expect("pasta temporária");
    let app = TestApp::new(hello::app().storage().set("storage.root", dir.path().to_string_lossy().as_ref()));
    let key = StorageKey::new(REPORT).expect("chave válida");
    app.ctx().storage().put(&key, "mês,total\njan,3\n").await.expect("grava");
    let modified = std::fs::metadata(dir.path().join(REPORT)).and_then(|m| m.modified()).expect("data");
    let modified = rors::LastModified::from_system_time(modified).expect("data HTTP").to_string();

    let res = app.get("/storage-test/report").await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.header("last-modified"), Some(modified.as_str()));
    assert_eq!(res.header("cache-control"), Some("private, no-cache"));
    assert_eq!(res.text(), "mês,total\njan,3\n");

    let res = since(&app, "/storage-test/report", &modified).await;
    assert_eq!(res.status, StatusCode::NOT_MODIFIED);
    assert_eq!(res.text(), "");

    let res = since(&app, "/storage-test/report", "Thu, 01 Jan 1970 00:00:00 GMT").await;
    assert_eq!(res.status, StatusCode::OK, "o arquivo mudou depois dessa data");
}
