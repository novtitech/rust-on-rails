//! Prefixos depreciados (ADR 0164): `Deprecation`, `Sunset` e `Link` em toda resposta do
//! prefixo, inclusive as de erro; fora dele, nada muda.

use rors::axum::http::StatusCode;
use rors::testing::TestApp;
use toml::Value;

fn deprecation(path: &str, since: &str, sunset: &str, link: &str) -> Value {
    let mut t = toml::Table::new();
    t.insert("path".into(), path.into());
    t.insert("since".into(), since.into());
    if !sunset.is_empty() {
        t.insert("sunset".into(), sunset.into());
    }
    if !link.is_empty() {
        t.insert("link".into(), link.into());
    }
    Value::Table(t)
}

#[tokio::test]
async fn responses_under_a_deprecated_prefix_announce_the_deprecation_and_the_sunset() {
    let app = TestApp::new(hello::app().set(
        "web.deprecations",
        vec![deprecation("/ola", "2026-12-01", "2027-06-30", "https://exemplo.com/migracao")],
    ));
    let response = app.get("/ola/Ana").await.assert_status(StatusCode::OK);
    assert_eq!(response.header("deprecation"), Some("@1796083200"), "RFC 9745: a data em segundos");
    assert_eq!(response.header("sunset"), Some("Wed, 30 Jun 2027 00:00:00 GMT"), "RFC 8594: data HTTP");
    assert_eq!(response.header("link"), Some("<https://exemplo.com/migracao>; rel=\"deprecation\""));
    assert!(response.header("x-content-type-options").is_some(), "os cabeçalhos de segurança continuam");

    // Também nas respostas de erro do prefixo: quem chama a rota errada também fica sabendo.
    let missing = app.get("/ola").await;
    assert_ne!(missing.status, StatusCode::OK);
    assert_eq!(missing.header("deprecation"), Some("@1796083200"));

    // Fora do prefixo, e num prefixo só parecido, nada.
    for path in ["/", "/olas"] {
        let other = app.get(path).await;
        assert_eq!(other.header("deprecation"), None, "{path}");
        assert_eq!(other.header("sunset"), None, "{path}");
    }
}

#[tokio::test]
async fn without_deprecations_no_response_carries_the_headers() {
    let app = TestApp::new(hello::app());
    let response = app.get("/ola/Ana").await.assert_status(StatusCode::OK);
    assert_eq!(response.header("deprecation"), None);
    assert_eq!(response.header("sunset"), None);
}

#[tokio::test]
async fn an_invalid_deprecation_stops_the_boot() {
    let err = hello::app()
        .set("web.deprecations", vec![deprecation("/ola", "2026-12-01", "2026-01-01", "")])
        .build()
        .unwrap_err()
        .to_string();
    assert!(err.contains("RORS-CFG-002") && err.contains("vem antes de `since`"), "{err}");
}

/// ADR 0328: o `rors routes` (e o `routes_list` do MCP, que lê o `--json`) avisa as rotas
/// depreciadas com as datas da regra.
#[tokio::test]
async fn the_routes_of_a_deprecated_prefix_carry_its_dates() {
    let app = hello::app()
        .set("web.deprecations", vec![deprecation("/ola", "2026-12-01", "2027-06-30", "")])
        .build()
        .expect("o app sobe");
    let infos = app.route_infos();
    let ola = infos.iter().find(|r| r.path == "/ola/{name}").expect("a rota de saudação");
    let dates = ola.deprecated.as_ref().map(|d| (d.since.as_str(), d.sunset.as_deref()));
    assert_eq!(dates, Some(("2026-12-01", Some("2027-06-30"))));
    // Fora do prefixo, só a rota com a própria depreciação no `#[action]` (ADR 0334).
    assert!(
        infos
            .iter()
            .filter(|r| !r.path.starts_with("/ola") && r.name != "home.greeting_legacy")
            .all(|r| r.deprecated.is_none())
    );
}

/// ADR 0334: `#[action(.., deprecated = "…", sunset = "…", deprecation_link = "…")]` deprecia
/// só esta rota, com os mesmos cabeçalhos de `[[web.deprecations]]`, também nos erros.
#[tokio::test]
async fn an_action_deprecated_in_its_attribute_announces_it_on_its_route_only() {
    let app = TestApp::new(hello::app());
    let response = app.get("/oi/Ana").await.assert_status(StatusCode::OK);
    assert_eq!(response.header("deprecation"), Some("@1793491200"), "2026-11-01");
    assert_eq!(response.header("sunset"), Some("Wed, 31 Mar 2027 00:00:00 GMT"));
    assert_eq!(response.header("link"), Some("<https://exemplo.com/migracao-oi>; rel=\"deprecation\""));
    let error = app.get(&format!("/oi/{}", "a".repeat(51))).await.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(error.header("deprecation"), Some("@1793491200"), "o erro da action também avisa");
    let current = app.get("/ola/Ana").await.assert_status(StatusCode::OK);
    assert_eq!(current.header("deprecation"), None, "a rota nova não é depreciada");

    let infos = hello::app().build().expect("o app sobe").route_infos();
    let legacy = infos.iter().find(|r| r.name == "home.greeting_legacy").expect("a rota antiga");
    let dates = legacy.deprecated.as_ref().map(|d| (d.since.as_str(), d.sunset.as_deref()));
    assert_eq!(dates, Some(("2026-11-01", Some("2027-03-31"))), "no `rors routes` e no painel");
}

/// A data da action vale sobre a do prefixo, e o `Link` sai uma vez só.
#[tokio::test]
async fn the_action_deprecation_wins_over_a_prefix_rule() {
    let app =
        TestApp::new(hello::app().set(
            "web.deprecations",
            vec![deprecation("/oi", "2026-12-15", "2027-12-31", "https://exemplo.com/prefixo")],
        ));
    let response = app.get("/oi/Ana").await.assert_status(StatusCode::OK);
    assert_eq!(response.header("deprecation"), Some("@1793491200"), "a da action, não a do prefixo");
    assert_eq!(response.header("sunset"), Some("Wed, 31 Mar 2027 00:00:00 GMT"));
    let links: Vec<_> = response.headers.get_all("link").iter().collect();
    assert_eq!(links.len(), 1, "{links:?}");
}
