//! Resposta com o corpo gerado aos poucos (ADR 0363): uma action devolve `StreamBody`, e os
//! pedaços chegam na ordem, sem `Content-Length` nem `ETag`, mesmo depois do `web.timeout`; com
//! `.attachment(nome)`, o navegador o baixa como arquivo (ADR 0364).

use rors::axum::http::StatusCode;
use rors::prelude::*;
use rors::testing::TestApp;
use rors::{ChunkReceiver, StreamBody};

/// Um relatório em CSV, uma linha por vez, mais devagar que o `web.timeout` do teste.
#[action(GET "/relatorio.csv", name = "test.csv_report")]
pub async fn csv_report() -> Result<StreamBody<ChunkReceiver>> {
    let (sender, body) = StreamBody::channel(2);
    tokio::spawn(async move {
        for line in ["id,nome\n", "1,Ana\n", "2,Bia\n"] {
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            // `Err`: o cliente desconectou; não há a quem enviar.
            if sender.send(line).await.is_err() {
                return;
            }
        }
        sender.finish();
    });
    Ok(body.content_type("text/csv; charset=utf-8").attachment("relatório.csv"))
}

#[tokio::test]
async fn an_action_streams_its_body_in_order_past_the_request_timeout() {
    let app = TestApp::new(hello::app().set("web.timeout", "100ms"));
    let res = app.get("/relatorio.csv").await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    assert_eq!(res.text(), "id,nome\n1,Ana\n2,Bia\n", "180 ms de pedaços depois do prazo de 100 ms");
    assert_eq!(res.header("content-type"), Some("text/csv; charset=utf-8"));
    assert_eq!(res.header("cache-control"), Some("no-store"));
    assert_eq!(
        res.header("content-disposition"),
        Some("attachment; filename=\"relat_rio.csv\"; filename*=UTF-8''relat%C3%B3rio.csv"),
        "baixado como arquivo (ADR 0364)"
    );
    assert_eq!(res.header("content-length"), None, "o tamanho não é conhecido de antemão");
    assert_eq!(res.header("etag"), None, "o corpo em fluxo não é lido para calcular o `ETag`");
}
