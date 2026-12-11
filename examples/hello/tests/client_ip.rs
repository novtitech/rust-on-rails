//! O extrator `ClientIp` (ADR 0169): o IP da conexão, e o `X-Forwarded-For` só atrás de um
//! proxy declarado em `security.rate_limit.trusted_proxies`.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::net::SocketAddr;

use rors::axum::body::Body;
use rors::axum::extract::ConnectInfo;
use rors::axum::http::{Request, StatusCode};
use rors::testing::{TestApp, TestResponse};
use serde_json::Value;

async fn ask(app: &TestApp, peer: Option<&str>, forwarded: Option<&str>) -> TestResponse {
    let mut req = Request::get("/meu-ip");
    if let Some(xff) = forwarded {
        req = req.header("x-forwarded-for", xff);
    }
    let mut req = req.body(Body::empty()).expect("requisição");
    if let Some(peer) = peer {
        req.extensions_mut().insert(ConnectInfo(peer.parse::<SocketAddr>().expect("endereço")));
    }
    app.request(req).await
}

fn ip(res: &TestResponse) -> String {
    res.json::<Value>().get("ip").and_then(Value::as_str).expect("ip").to_owned()
}

#[tokio::test]
async fn without_trusted_proxies_the_forwarded_header_is_ignored() {
    let app = TestApp::new(hello::app());
    let res = ask(&app, Some("203.0.113.7:5000"), None).await.assert_status(StatusCode::OK);
    assert_eq!(ip(&res), "203.0.113.7");
    // O cliente escreve o que quiser no cabeçalho: sem proxy declarado, não vale.
    let res = ask(&app, Some("203.0.113.7:5000"), Some("1.2.3.4")).await;
    assert_eq!(ip(&res), "203.0.113.7");
    // IPv4 mapeado em IPv6 sai na forma curta.
    assert_eq!(ip(&ask(&app, Some("[::ffff:198.51.100.2]:80"), None).await), "198.51.100.2");
}

#[tokio::test]
async fn behind_a_trusted_proxy_the_first_untrusted_hop_from_the_right_wins() {
    let proxies = toml::Value::from(vec!["10.0.0.0/8"]);
    let app = TestApp::new(hello::app().set("security.rate_limit.trusted_proxies", proxies));
    // O cliente forjou `6.6.6.6`; o proxy acrescentou o IP real dele à direita.
    let res = ask(&app, Some("10.0.0.5:443"), Some("6.6.6.6, 198.51.100.9, 10.0.0.9")).await;
    assert_eq!(ip(&res), "198.51.100.9");
    // Uma conexão de fora dos proxies declarados não escolhe o próprio IP.
    assert_eq!(ip(&ask(&app, Some("192.0.2.1:443"), Some("1.2.3.4")).await), "192.0.2.1");
}

#[tokio::test]
async fn without_the_connection_address_it_is_a_500() {
    let app = TestApp::new(hello::app());
    let res = ask(&app, None, None).await.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-500"));
}

#[tokio::test]
async fn with_forwarded_chosen_only_the_rfc_7239_header_counts() {
    let proxies = toml::Value::from(vec!["10.0.0.0/8"]);
    let app = TestApp::new(
        hello::app()
            .set("security.rate_limit.trusted_proxies", proxies)
            .set("security.rate_limit.forwarded_header", "forwarded"),
    );
    let ask_forwarded = |forwarded: &'static str, xff: Option<&'static str>| {
        let mut req = Request::get("/meu-ip").header("forwarded", forwarded);
        if let Some(xff) = xff {
            req = req.header("x-forwarded-for", xff);
        }
        let mut req = req.body(Body::empty()).expect("requisição");
        req.extensions_mut().insert(ConnectInfo("10.0.0.5:443".parse::<SocketAddr>().expect("endereço")));
        app.request(req)
    };
    // O proxy acrescenta ao `Forwarded`; o `X-Forwarded-For` que o cliente forjou não vale.
    let res = ask_forwarded("for=6.6.6.6, for=\"[2001:db8::9]:5000\";proto=https", Some("1.2.3.4")).await;
    assert_eq!(ip(&res), "2001:db8::9");
    // Um `for=` oculto encerra a leitura no último proxy confiável.
    assert_eq!(ip(&ask_forwarded("for=198.51.100.9, for=_edge", None).await), "10.0.0.5");
}
