//! Contrato de ponta a ponta de `#[derive(Record)]` e `#[derive(Changeset)]` via HTTP: a fatia
//! `categories` grava no SQLite em memória do ambiente `test`.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use rors::axum::http::StatusCode;
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;
use serde_json::{Value, json};

/// Aplicação com o banco de teste já migrado.
async fn app() -> TestApp {
    let app = TestApp::new(hello::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a porta de administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    app
}

#[tokio::test]
async fn creates_and_shows_a_category() {
    let app = app().await;
    let res = app
        .post_json("/categories", &json!({ "name": "  Calçados Esportivos ", "description": "Tênis e chuteiras" }))
        .await
        .assert_status(StatusCode::CREATED);
    let created: Value = res.json();
    assert_eq!(created["name"], "Calçados Esportivos");
    assert_eq!(created["slug"], "calcados-esportivos");
    assert!(created["id"].is_i64(), "{created}");
    assert!(created["created_at"].is_string(), "{created}");

    let id = created["id"].as_i64().unwrap_or_default();
    assert_eq!(res.header("location"), Some(format!("/categories/{id}").as_str()), "`Created::at` (ADR 0170)");
    let shown: Value = app.get(&format!("/categories/{id}")).await.assert_status(StatusCode::OK).json();
    assert_eq!(shown, created);
}

#[tokio::test]
async fn missing_category_is_a_404_problem() {
    let res = app().await.get("/categories/999").await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-DB-012"));
    assert_eq!(res.header("content-type"), Some("application/problem+json"));
    let body: Value = res.json();
    assert!(!body.to_string().contains("categories"), "não expõe o nome da tabela: {body}");
}

#[tokio::test]
async fn invalid_input_is_a_422_with_field_errors() {
    let app = app().await;
    let res = app
        .post_json("/categories", &json!({ "name": " ", "description": "x".repeat(501) }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"));
    let body: Value = res.json();
    assert_eq!(body["errors"]["name"], json!(["não pode ficar em branco"]));
    assert_eq!(body["errors"]["description"], json!(["deve ter no máximo 500 caracteres"]));

    // só símbolos: o slug ficaria vazio
    let res =
        app.post_json("/categories", &json!({ "name": "!!!" })).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.json::<Value>()["errors"]["name"], json!(["precisa ter letras ou números"]));

    // campos desconhecidos são recusados (sem mass assignment)
    app.post_json("/categories", &json!({ "name": "Bonés", "slug": "outro" }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn duplicate_names_are_reported_on_the_field() {
    let app = app().await;
    app.post_json("/categories", &json!({ "name": "Bonés" })).await.assert_status(StatusCode::CREATED);
    let res =
        app.post_json("/categories", &json!({ "name": "Bonés" })).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = res.json();
    assert_eq!(body["errors"]["name"], json!(["já está em uso"]), "{body}");
}

#[tokio::test]
async fn lists_updates_and_deletes() {
    let app = app().await;
    for name in ["Camisetas", "Bonés", "Meias"] {
        app.post_json("/categories", &json!({ "name": name })).await.assert_status(StatusCode::CREATED);
    }
    // ordem alfabética: Bonés, Camisetas, Meias
    let res = app.get("/categories?page=2&per_page=2").await.assert_status(StatusCode::OK);
    assert_eq!(
        res.header("link"),
        Some(
            "</categories?per_page=2&page=1>; rel=\"first\", </categories?per_page=2&page=1>; rel=\"prev\", \
             </categories?per_page=2&page=2>; rel=\"last\""
        ),
        "a última página não tem `next` (ADR 0185)"
    );
    let page: Value = res.json();
    assert_eq!(
        (page["total"].as_u64(), page["total_pages"].as_u64(), page["page"].as_u64()),
        (Some(3), Some(2), Some(2))
    );
    let items = page["items"].as_array().expect("`items` é uma lista");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["name"], "Meias");

    let id = items[0]["id"].as_i64().unwrap_or_default();
    let updated: Value = app
        .put_json(&format!("/categories/{id}"), &json!({ "name": "Meias e Polainas" }))
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(
        (updated["name"].as_str(), updated["slug"].as_str()),
        (Some("Meias e Polainas"), Some("meias-e-polainas"))
    );

    app.delete(&format!("/categories/{id}")).await.assert_status(StatusCode::NO_CONTENT);
    app.delete(&format!("/categories/{id}")).await.assert_status(StatusCode::NOT_FOUND);
    let all: Value = app.get("/categories").await.json();
    assert_eq!(all["total"], 2);
}

#[tokio::test]
async fn searches_by_name_and_finds_by_slug() {
    let app = app().await;
    for name in ["Calçados Esportivos", "Calças", "Bonés"] {
        app.post_json("/categories", &json!({ "name": name })).await.assert_status(StatusCode::CREATED);
    }
    let found: Value = app.get("/categories?q=CAL").await.assert_status(StatusCode::OK).json();
    let names: Vec<&str> =
        found["items"].as_array().expect("lista").iter().filter_map(|c| c["name"].as_str()).collect();
    assert_eq!(names, ["Calçados Esportivos", "Calças"]);
    assert_eq!(found["total"], 2);

    // `%` não é curinga: nenhuma categoria tem esse texto
    let none: Value = app.get("/categories?q=%25").await.assert_status(StatusCode::OK).json();
    assert_eq!(none["total"], 0);
    let long = "a".repeat(101);
    let res = app.get(&format!("/categories?q={long}")).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-VAL-001"));

    let shown: Value = app.get("/categories/slug/calcados-esportivos").await.assert_status(StatusCode::OK).json();
    assert_eq!(shown["name"], "Calçados Esportivos");
    let res = app.get("/categories/slug/nao-existe").await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-DB-012"));
}

#[tokio::test]
async fn subcategories_navigate_load_and_filter_by_the_parent() {
    let app = app().await;
    let create = |body: Value| {
        let app = &app;
        async move {
            let created: Value = app.post_json("/categories", &body).await.assert_status(StatusCode::CREATED).json();
            created["id"].as_i64().unwrap_or_default()
        }
    };
    let roupas = create(json!({ "name": "Roupas" })).await;
    let camisetas = create(json!({ "name": "Camisetas", "parent_id": roupas })).await;
    create(json!({ "name": "Calças", "parent_id": roupas })).await;
    create(json!({ "name": "Regatas", "parent_id": camisetas })).await;
    create(json!({ "name": "Bonés" })).await;

    // filhas diretas, em ordem de nome e paginadas
    let names = |page: &Value| -> Vec<String> {
        page["items"].as_array().expect("lista").iter().filter_map(|c| c["name"].as_str().map(str::to_owned)).collect()
    };
    let children: Value = app.get(&format!("/categories/{roupas}/children")).await.assert_status(StatusCode::OK).json();
    assert_eq!((names(&children), &children["total"]), (vec!["Calças".to_owned(), "Camisetas".to_owned()], &json!(2)));
    assert_eq!(children["items"][1]["parent_id"], roupas);
    let second: Value = app.get(&format!("/categories/{roupas}/children?per_page=1&page=2")).await.json();
    assert_eq!((names(&second), &second["total_pages"]), (vec!["Camisetas".to_owned()], &json!(2)));
    let res = app.get("/categories/999/children").await.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-DB-012"));

    // a listagem traz a mãe de cada categoria, carregada com `with`
    let all: Value = app.get("/categories?per_page=10").await.assert_status(StatusCode::OK).json();
    let parents: Vec<(&str, Option<&str>)> = all["items"]
        .as_array()
        .expect("lista")
        .iter()
        .map(|c| (c["name"].as_str().unwrap_or_default(), c["parent"]["name"].as_str()))
        .collect();
    assert_eq!(
        parents,
        [
            ("Bonés", None),
            ("Calças", Some("Roupas")),
            ("Camisetas", Some("Roupas")),
            ("Regatas", Some("Camisetas")),
            ("Roupas", None)
        ]
    );

    // filtro pela associação: as filhas da categoria com o slug dado
    let page: Value = app.get("/categories?parent=roupas").await.assert_status(StatusCode::OK).json();
    assert_eq!(names(&page), ["Calças", "Camisetas"]);

    // a mãe precisa existir: a chave estrangeira recusa um id desconhecido (`409` no SQLite,
    // que não informa a coluna; o PostgreSQL informa, e a resposta seria `422` em `parent_id`)
    let res = app.post_json("/categories", &json!({ "name": "Órfã", "parent_id": 999 })).await;
    let res = res.assert_status(StatusCode::CONFLICT);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-DB-014"));
    let none: Value = app.get("/categories?parent=nao-existe").await.assert_status(StatusCode::OK).json();
    assert_eq!(none["total"], 0);

    // apagar a mãe solta as filhas (ON DELETE SET NULL)
    app.delete(&format!("/categories/{roupas}")).await.assert_status(StatusCode::NO_CONTENT);
    let shown: Value = app.get(&format!("/categories/{camisetas}")).await.json();
    assert_eq!(shown["parent_id"], Value::Null);
}

/// Concorrência otimista (ADR 0166): o `ETag` do `GET` vai no `If-Match` do `PUT`; uma versão
/// velha recebe `412` e nada muda.
#[tokio::test]
async fn if_match_with_a_stale_etag_is_refused_with_412() {
    use rors::axum::body::Body;
    use rors::axum::http::Request;

    let app = app().await;
    let created: Value = app.post_json("/categories", &json!({ "name": "Meias" })).await.json();
    let id = created["id"].as_i64().expect("id");
    let read = app.get(&format!("/categories/{id}")).await.assert_status(StatusCode::OK);
    let etag = read.header("etag").expect("ETag automático no GET").to_owned();

    let put = |if_match: &str, name: &str| {
        Request::put(format!("/categories/{id}"))
            .header("content-type", "application/json")
            .header("if-match", if_match)
            .body(Body::from(json!({ "name": name }).to_string()))
            .expect("requisição")
    };
    // A versão que o cliente leu: altera, e a resposta traz o `ETag` novo.
    let updated = app.request(put(&etag, "Meias Finas")).await.assert_status(StatusCode::OK);
    let new_etag = updated.header("etag").expect("ETag da nova versão").to_owned();
    assert_ne!(new_etag, etag);
    assert_eq!(app.get(&format!("/categories/{id}")).await.header("etag"), Some(new_etag.as_str()));

    // Outro cliente, ainda com a versão velha: 412, e o nome não muda.
    let stale = app.request(put(&etag, "Meias Grossas")).await.assert_status(StatusCode::PRECONDITION_FAILED);
    assert_eq!(stale.problem_code().as_deref(), Some("RORS-WEB-412"));
    let now: Value = app.get(&format!("/categories/{id}")).await.json();
    assert_eq!(now["name"], "Meias Finas");

    // Comparação forte: `W/` não casa; `*` casa com qualquer versão existente.
    app.request(put(&format!("W/{new_etag}"), "X")).await.assert_status(StatusCode::PRECONDITION_FAILED);
    app.request(put("*", "Meias Coloridas")).await.assert_status(StatusCode::OK);
    // Sem `If-Match`, a action continua aceitando (o `check` só confere o que vier).
    app.put_json(&format!("/categories/{id}"), &json!({ "name": "Meias" })).await.assert_status(StatusCode::OK);
}

#[tokio::test]
async fn fields_keeps_only_the_requested_fields_of_each_item() {
    let app = app().await;
    app.post_json("/categories", &json!({ "name": "Cintos" })).await.assert_status(StatusCode::CREATED);

    let page: Value = app.get("/categories?fields=name,slug").await.assert_status(StatusCode::OK).json();
    assert_eq!(page["items"], json!([{ "name": "Cintos", "slug": "cintos" }]));
    assert_eq!(page["total"], 1, "o resto da página fica");

    // Um campo que a resposta não tem: 400, com os disponíveis.
    let res = app.get("/categories?fields=name,senha").await.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-400"));
    let detail = res.json::<Value>()["detail"].as_str().unwrap_or_default().to_owned();
    assert!(detail.contains("`senha`") && detail.contains("slug"), "{detail}");
    app.get("/categories?fields=").await.assert_status(StatusCode::BAD_REQUEST);

    // Sem o parâmetro, tudo.
    let full: Value = app.get("/categories").await.json();
    assert!(full["items"][0]["id"].is_i64(), "{full}");
}

#[tokio::test]
async fn sort_orders_by_the_allowed_fields_only() {
    let app = app().await;
    for name in ["Bolsas", "Anéis", "Cintos"] {
        app.post_json("/categories", &json!({ "name": name })).await.assert_status(StatusCode::CREATED);
    }
    let names = |page: &Value| -> Vec<String> {
        page["items"].as_array().expect("items").iter().filter_map(|c| c["name"].as_str().map(str::to_owned)).collect()
    };
    let default: Value = app.get("/categories").await.assert_status(StatusCode::OK).json();
    assert_eq!(names(&default), ["Anéis", "Bolsas", "Cintos"], "padrão: pelo nome");
    let desc: Value = app.get("/categories?sort=-name").await.assert_status(StatusCode::OK).json();
    assert_eq!(names(&desc), ["Cintos", "Bolsas", "Anéis"]);
    let by_slug: Value = app.get("/categories?sort=-slug,name&fields=name").await.assert_status(StatusCode::OK).json();
    assert_eq!(names(&by_slug), ["Cintos", "Bolsas", "Anéis"], "com `fields` junto");

    // Fora da lista da action: 400, com os campos aceitos.
    let res = app.get("/categories?sort=description").await.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-400"));
    let detail = res.json::<Value>()["detail"].as_str().unwrap_or_default().to_owned();
    assert!(detail.contains("`description`") && detail.contains("`created_at`"), "{detail}");
    app.get("/categories?sort=name,name").await.assert_status(StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn filters_are_typed_and_limited_to_the_declared_fields() {
    let app = app().await;
    for name in ["Bolsas de Couro", "Anéis", "Cintos de Couro"] {
        app.post_json("/categories", &json!({ "name": name })).await.assert_status(StatusCode::CREATED);
    }
    let names = |page: &Value| -> Vec<String> {
        page["items"].as_array().expect("items").iter().filter_map(|c| c["name"].as_str().map(str::to_owned)).collect()
    };
    let couro: Value = app.get("/categories?filter[name][contains]=couro").await.assert_status(StatusCode::OK).json();
    assert_eq!(names(&couro), ["Bolsas de Couro", "Cintos de Couro"]);
    let one: Value = app.get("/categories?filter%5Bslug%5D=aneis").await.assert_status(StatusCode::OK).json();
    assert_eq!(names(&one), ["Anéis"], "colchetes codificados também valem");
    let both: Value = app
        .get("/categories?filter[name][contains]=couro&filter[slug]=cintos-de-couro&sort=-name")
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(names(&both), ["Cintos de Couro"]);
    let listed: Value =
        app.get("/categories?filter[slug][in]=cintos-de-couro,aneis").await.assert_status(StatusCode::OK).json();
    assert_eq!(names(&listed), ["Anéis", "Cintos de Couro"], "`in` com a lista (ADR 0186)");
    let res = app.get("/categories?filter[slug][in]=aneis,,x").await.assert_status(StatusCode::BAD_REQUEST);
    let detail = res.json::<Value>()["detail"].as_str().unwrap_or_default().to_owned();
    assert!(detail.contains("valor vazio"), "{detail}");

    // Fora do tipo `CategoryFilter`, ou com operador desconhecido: 400.
    let res = app.get("/categories?filter[description]=x").await.assert_status(StatusCode::BAD_REQUEST);
    let detail = res.json::<Value>()["detail"].as_str().unwrap_or_default().to_owned();
    assert!(detail.contains("description") && detail.contains("name_contains"), "{detail}");
    app.get("/categories?filter[name][like]=x").await.assert_status(StatusCode::BAD_REQUEST);
    let long = "x".repeat(101);
    app.get(&format!("/categories?filter[name][contains]={long}"))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

/// Os nomes de uma página do feed.
fn feed_names(page: &Value) -> Vec<String> {
    page["items"].as_array().expect("itens").iter().map(|c| c["name"].as_str().expect("nome").to_owned()).collect()
}

#[tokio::test]
async fn the_feed_walks_the_requested_order_and_binds_the_cursor_to_it() {
    let app = app().await;
    for name in ["Bolsas", "Acessórios", "Calçados"] {
        app.post_json("/categories", &json!({ "name": name })).await.assert_status(StatusCode::CREATED);
    }

    // `?sort=-name`, uma por página, seguindo o `next_cursor` (ADR 0193)
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let uri = match &cursor {
            Some(c) => format!("/categories/feed?sort=-name&limit=1&cursor={c}"),
            None => "/categories/feed?sort=-name&limit=1".to_owned(),
        };
        let page: Value = app.get(&uri).await.assert_status(StatusCode::OK).json();
        seen.extend(feed_names(&page));
        cursor = page["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(seen, ["Calçados", "Bolsas", "Acessórios"]);

    // sem `sort`, a ordem do `id`
    let page: Value = app.get("/categories/feed").await.assert_status(StatusCode::OK).json();
    assert_eq!(feed_names(&page), ["Bolsas", "Acessórios", "Calçados"]);

    // o cursor de uma ordem não vale em outra: 422, não uma página errada
    let first: Value = app.get("/categories/feed?sort=-name&limit=1").await.assert_status(StatusCode::OK).json();
    let cursor = first["next_cursor"].as_str().expect("há mais páginas");
    for other in ["name", "-created_at", "-id"] {
        let res = app
            .get(&format!("/categories/feed?sort={other}&cursor={cursor}"))
            .await
            .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(res.problem_code().as_deref(), Some("RORS-DB-026"), "{other}");
    }
    let res = app.get(&format!("/categories/feed?cursor={cursor}")).await;
    res.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn the_feed_refuses_bad_sorts_and_unknown_parameters() {
    let app = app().await;
    for (query, why) in [
        ("sort=slug", "não dá para ordenar por `slug`"),
        ("sort=name,id", "um campo só"),
        ("sort=name;id", "letras ASCII"),
        ("sort=name&sort=id", "duplicate field"),
        ("sorte=name", "unknown field"),
        ("filter[name]=x", "unknown field"),
        ("filter[slug]=a&filter[slug]=b", "duplicate field"),
        ("filter[created_at][gte]=ontem", "filter[created_at][gte]"),
    ] {
        let res = app.get(&format!("/categories/feed?{query}")).await.assert_status(StatusCode::BAD_REQUEST);
        assert_eq!(res.problem_code().as_deref(), Some("RORS-WEB-400"), "{query}");
        assert!(res.text().contains(why), "{query}: {}", res.text());
    }
}

#[tokio::test]
async fn the_feed_applies_the_filters_declared_in_the_query() {
    let app = app().await;
    for name in ["Bolsas", "Acessórios"] {
        app.post_json("/categories", &json!({ "name": name })).await.assert_status(StatusCode::CREATED);
    }
    let page: Value = app.get("/categories/feed?filter[slug]=bolsas").await.assert_status(StatusCode::OK).json();
    assert_eq!(feed_names(&page), ["Bolsas"]);
    let page: Value = app
        .get("/categories/feed?sort=-name&filter[created_at][gte]=2000-01-01T00:00:00Z")
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(feed_names(&page), ["Bolsas", "Acessórios"]);
    let page: Value = app
        .get("/categories/feed?filter[created_at][gte]=9999-01-01T00:00:00Z")
        .await
        .assert_status(StatusCode::OK)
        .json();
    assert_eq!(feed_names(&page), Vec::<String>::new());
}

/// ADR 0330: o `categories.show` põe o `Last-Modified` do `updated_at`, e quem manda
/// `If-Modified-Since` com essa data recebe `304` sem corpo, com ou sem o `ETag` automático.
#[tokio::test]
async fn a_category_not_modified_since_the_client_copy_answers_304() {
    use rors::axum::body::Body;
    use rors::axum::http::Request;

    for etag in [true, false] {
        let app = TestApp::new(hello::app().set("web.etag", etag));
        let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("porta de administração");
        admin.migrate().await.expect("migrations do exemplo aplicam");
        let created: Value =
            app.post_json("/categories", &json!({ "name": "Meias" })).await.assert_status(StatusCode::CREATED).json();
        let uri = format!("/categories/{}", created["id"]);
        let first = app.get(&uri).await.assert_status(StatusCode::OK);
        let modified = first.header("last-modified").expect("Last-Modified na resposta").to_owned();
        assert!(modified.ends_with(" GMT"), "data HTTP: {modified}");

        let since =
            |date: &str| Request::get(&uri).header("if-modified-since", date).body(Body::empty()).expect("requisição");
        let cached = app.request(since(&modified)).await.assert_status(StatusCode::NOT_MODIFIED);
        assert!(cached.text().is_empty(), "304 sem corpo");
        assert_eq!(cached.header("last-modified"), Some(modified.as_str()));
        assert_eq!(cached.header("etag"), first.header("etag"), "o ETag do 200, quando ligado (etag = {etag})");

        let stale = app.request(since("Thu, 01 Jan 1970 00:00:00 GMT")).await.assert_status(StatusCode::OK);
        assert_eq!(stale.text(), first.text(), "mudou depois da cópia do cliente");
        app.request(since("ontem")).await.assert_status(StatusCode::OK);
    }
}

/// ADR 0331: o `If-Unmodified-Since` do `PUT` recusa com `412` um recurso alterado depois da
/// data do cliente; com `If-Match`, vale só a etiqueta.
#[tokio::test]
async fn an_update_with_an_older_if_unmodified_since_is_refused_with_412() {
    use rors::axum::body::Body;
    use rors::axum::http::Request;

    let app = app().await;
    let created: Value =
        app.post_json("/categories", &json!({ "name": "Luvas" })).await.assert_status(StatusCode::CREATED).json();
    let uri = format!("/categories/{}", created["id"]);
    let put = |name: &str, headers: &[(&str, &str)]| {
        let mut req = Request::put(&uri).header("content-type", "application/json");
        for (header, value) in headers {
            req = req.header(*header, *value);
        }
        req.body(Body::from(json!({ "name": name }).to_string())).expect("requisição")
    };

    let refused = app.request(put("Luvas de lã", &[("if-unmodified-since", "Thu, 01 Jan 1970 00:00:00 GMT")])).await;
    let problem: Value = refused.assert_status(StatusCode::PRECONDITION_FAILED).json();
    assert_eq!(problem["code"], "RORS-WEB-412");
    let shown: Value = app.get(&uri).await.json();
    assert_eq!(shown["name"], "Luvas", "nada foi gravado");

    app.request(put("Luvas de lã", &[("if-unmodified-since", "Fri, 31 Dec 9999 23:59:59 GMT")]))
        .await
        .assert_status(StatusCode::OK);
    app.request(put("Luvas finas", &[("if-unmodified-since", "ontem")])).await.assert_status(StatusCode::OK);
    let both = [("if-match", "*"), ("if-unmodified-since", "Thu, 01 Jan 1970 00:00:00 GMT")];
    app.request(put("Luvas grossas", &both)).await.assert_status(StatusCode::OK);
}

/// O ator da auditoria vem da sessão (ADR 0352): quem está logado assina a mudança, sem
/// `audit::with_actor` na action; sem sessão, a linha fica sem ator.
#[tokio::test]
async fn an_audited_change_is_signed_by_whoever_is_logged_in() {
    use rors::axum::body::Body;
    use rors::axum::http::{Request, header};
    use rors::record::CtxDbExt as _;
    use rors::record::audit::{AuditAction, trail};

    let app = app().await;
    let login = app
        .request(
            Request::post("/conta/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "user": "ana" }).to_string()))
                .expect("requisição"),
        )
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let cookie = |name: &str| format!("{name}={}", login.cookie(name).expect("cookie do login"));
    let cookies = [cookie("__Host-rors_session"), cookie("__Host-rors_csrf")].join("; ");
    let token = login.cookie("XSRF-TOKEN").expect("token do CSRF");
    let signed: Value = app
        .request(
            Request::post("/categories")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, cookies)
                .header("x-xsrf-token", token)
                .body(Body::from(json!({ "name": "Assinada" }).to_string()))
                .expect("requisição"),
        )
        .await
        .assert_status(StatusCode::CREATED)
        .json();
    let anonymous: Value =
        app.post_json("/categories", &json!({ "name": "Anônima" })).await.assert_status(StatusCode::CREATED).json();

    let db = app.ctx().db();
    let id = |v: &Value| rors::record::Id::new(v["id"].as_i64().expect("id"));
    let lines = trail::<hello::features::categories::Category>(id(&signed), &db).await.expect("trilha");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines.first().map(|l| (l.action, l.actor.as_deref())), Some((AuditAction::Create, Some("ana"))));
    let lines = trail::<hello::features::categories::Category>(id(&anonymous), &db).await.expect("trilha");
    assert_eq!(lines.first().map(|l| l.actor.clone()), Some(None), "sem sessão não há ator");
}

/// Uma escrita auditada que falha desfaz a transação dela antes de devolver o erro. No SQLite em
/// memória (cache compartilhado), uma transação que ficou aberta segura a tabela, e a requisição
/// seguinte, em outra conexão, recebia `database table is locked` (`500`) de vez em quando.
#[tokio::test]
async fn a_failed_audited_write_frees_the_table_before_returning() {
    use hello::features::categories::{Category, CategoryForm};
    use rors::record::CtxDbExt as _;
    use rors::record::sqlx::{self, ConnectOptions as _};

    let app = app().await;
    let db = app.ctx().db();
    let pool = db.as_sqlite().expect("o ambiente `test` usa SQLite");
    // Outra conexão com o mesmo banco em memória, fora do pool.
    let mut other = pool.connect_options().connect().await.expect("segunda conexão");
    for round in 0..3000 {
        let orphan: CategoryForm = serde_json::from_value(json!({ "name": "Órfã", "parent_id": 999 })).expect("form");
        Category::create(orphan, &db).await.expect_err("a mãe não existe");
        let read = sqlx::query("SELECT count(*) FROM categories").execute(&mut other).await;
        assert!(read.is_ok(), "rodada {round}: a tabela continuou presa: {read:?}");
    }
}

/// `Db::transaction` confirma o que `work` gravou quando ele devolve `Ok` e desfaz quando
/// devolve `Err`, devolvendo o próprio erro de `work` (ADR 0451).
#[tokio::test]
async fn a_transaction_commits_on_ok_and_rolls_back_on_err() {
    use hello::features::categories::{Category, CategoryForm};
    use rors::prelude::AppError;
    use rors::record::CtxDbExt as _;

    let app = app().await;
    let db = app.ctx().db();
    let form = |name: &str| -> CategoryForm { serde_json::from_value(json!({ "name": name })).expect("form") };
    let count =
        async || rors::sql!("SELECT count(*) FROM categories").fetch_scalar::<i64>(&db).await.expect("contagem");

    let created = db
        .transaction(async |tx| {
            let first = Category::create(form("Livros"), &mut *tx).await?;
            Category::create(form("Revistas"), &mut *tx).await?;
            Ok::<_, AppError>(first)
        })
        .await
        .expect("confirmada");
    assert_eq!(created.name, "Livros");
    assert_eq!(count().await, 2);

    let refused = db
        .transaction(async |tx| {
            Category::create(form("Discos"), &mut *tx).await?;
            Err::<(), _>(AppError::bad_request("desistiu"))
        })
        .await
        .expect_err("o erro de `work` volta");
    assert!(refused.to_string().contains("desistiu"), "{refused}");
    assert_eq!(count().await, 2, "o que `work` gravou antes do erro foi desfeito");
}

/// Um erro dentro de `Db::transaction` desfaz a transação antes de voltar: outra conexão lê a
/// tabela logo em seguida, sem `database table is locked` no SQLite em memória (ADR 0451).
#[tokio::test]
async fn a_failed_transaction_frees_the_table_before_returning() {
    use hello::features::categories::{Category, CategoryForm};
    use rors::record::sqlx::{self, ConnectOptions as _};
    use rors::record::{CtxDbExt as _, DbError};

    let app = app().await;
    let db = app.ctx().db();
    let pool = db.as_sqlite().expect("o ambiente `test` usa SQLite");
    let mut other = pool.connect_options().connect().await.expect("segunda conexão");
    for round in 0..3000 {
        let result = db
            .transaction(async |tx| {
                let orphan: CategoryForm =
                    serde_json::from_value(json!({ "name": "Órfã", "parent_id": 999 })).expect("form");
                Category::create(orphan, &mut *tx).await?;
                Ok::<_, DbError>(())
            })
            .await;
        assert!(result.is_err(), "a mãe não existe");
        let read = sqlx::query("SELECT count(*) FROM categories").execute(&mut other).await;
        assert!(read.is_ok(), "rodada {round}: a tabela continuou presa: {read:?}");
    }
}
