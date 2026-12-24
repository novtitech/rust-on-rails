//! Contrato do nível 3 (`sql!`, ADR 0008): SQL livre verificado contra `db/schema.rs`, com os
//! valores sempre como parâmetros, no mesmo executor dos Records.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use hello::features::categories::{Category, CategoryForm};
use rors::axum::http::StatusCode;
use rors::prelude::*;
use rors::record::{DatabaseAdmin, Db, DbError};
use rors::testing::TestApp;
use serde_json::{Value, json};

/// `categories` vista pelo código de uma fase "switch" que deixou de ler `parent_id` (ADR 0370):
/// as consultas deste arquivo que ainda citam a coluna ganham aviso no `rors db lint`.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "categories", columns = "categories_switched", deprecated_column = "parent_id")]
pub struct CategorySwitched {
    pub id: CategorySwitchedId,
    pub name: String,
}

async fn app() -> TestApp {
    let app = TestApp::new(hello::app());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a porta de administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    app
}

fn db(app: &TestApp) -> Arc<Db> {
    app.ctx().try_get::<Db>().expect("banco configurado")
}

async fn category(app: &TestApp, name: &str, parent: Option<i64>) -> i64 {
    let res = app
        .post_json("/categories", &json!({ "name": name, "parent_id": parent }))
        .await
        .assert_status(StatusCode::CREATED);
    res.json::<Value>().get("id").and_then(Value::as_i64).expect("id")
}

#[derive(Row, Debug, PartialEq)]
struct NameAndParent {
    name: String,
    parent_id: Option<i64>,
}

#[tokio::test]
async fn stats_report_counts_children_with_join_and_group_by() {
    let app = app().await;
    let shoes = category(&app, "Calçados", None).await;
    category(&app, "Tênis", Some(shoes)).await;
    category(&app, "Botas", Some(shoes)).await;
    category(&app, "Livros", None).await;

    let all: Value = app.get("/categories/stats").await.assert_status(StatusCode::OK).json();
    assert_eq!(all[0], json!({ "name": "Calçados", "slug": "calcados", "children": 2 }));
    assert_eq!(all.as_array().map(Vec::len), Some(4));

    let some: Value = app.get("/categories/stats?min_children=1").await.assert_status(StatusCode::OK).json();
    assert_eq!(some, json!([{ "name": "Calçados", "slug": "calcados", "children": 2 }]));
}

#[tokio::test]
async fn values_are_parameters_never_sql() {
    let app = app().await;
    category(&app, "Livros", None).await;
    let db = db(&app);
    let hostile = "x' OR '1'='1";
    let found: Vec<NameAndParent> =
        sql!("SELECT name, parent_id FROM categories WHERE name = {hostile}").fetch_all(&db).await.expect("consulta");
    assert!(found.is_empty(), "o texto foi enviado como valor, não como SQL");

    let name = String::from("Livros");
    let found: Vec<NameAndParent> =
        sql!("SELECT name, parent_id FROM categories WHERE name = {name} AND name <> '{{literal}}'")
            .fetch_all(&db)
            .await
            .expect("consulta");
    assert_eq!(found, vec![NameAndParent { name: "Livros".into(), parent_id: None }]);
}

#[tokio::test]
async fn records_scalars_and_writes_share_the_executor() {
    let app = app().await;
    let db = db(&app);
    let id = category(&app, "Livros", None).await;

    // um Record também é FromRow
    let books: Category = sql!("SELECT * FROM categories WHERE id = {id}").fetch_one(&db).await.expect("Record");
    assert_eq!(books.name, "Livros");

    let total: i64 = sql!("SELECT COUNT(*) FROM categories").fetch_scalar(&db).await.expect("contagem");
    assert_eq!(total, 1);

    let mut tx = db.begin().await.expect("transação");
    let description = Some("Romances e contos".to_owned());
    let changed = sql!("UPDATE categories SET description = {description} WHERE id = {id}")
        .execute(&mut tx)
        .await
        .expect("update");
    assert_eq!(changed, 1);
    tx.rollback().await.expect("rollback");
    let current: Option<String> =
        sql!("SELECT description FROM categories WHERE id = {id}").fetch_scalar(&db).await.expect("descrição");
    assert_eq!(current, None, "o rollback desfez a escrita feita na transação");
}

#[tokio::test]
async fn errors_keep_their_codes() {
    let app = app().await;
    let db = db(&app);
    category(&app, "Livros", None).await;

    let missing = 999_i64;
    let err = sql!("SELECT * FROM categories WHERE id = {missing}").fetch_one::<Category>(&db).await.unwrap_err();
    assert!(matches!(err, DbError::NotFound { .. }), "{err}");
    assert!(err.to_string().starts_with("[RORS-DB-012]"), "{err}");

    let now = rors::record::Timestamp::now();
    let err = sql!(
        "INSERT INTO categories (name, slug, created_at, updated_at) VALUES ({\"Livros\"}, {\"livros\"}, {now}, {now})"
    )
    .execute(&db)
    .await
    .unwrap_err();
    assert!(err.to_string().starts_with("[RORS-DB-013]"), "unicidade vira 409: {err}");

    // a leitura confere o tipo de cada coluna, como nos Records
    #[derive(Row, Debug)]
    struct Wrong {
        #[expect(dead_code, reason = "só a leitura importa")]
        name: i64,
    }
    let err = sql!("SELECT name FROM categories").fetch_all::<Wrong>(&db).await.unwrap_err();
    assert!(err.to_string().starts_with("[RORS-DB-003]") && err.to_string().contains("Wrong.name"), "{err}");
}

#[tokio::test]
async fn unchecked_sql_skips_the_schema_but_keeps_parameters() {
    let app = app().await;
    let db = db(&app);
    let n = 41_i64;
    let answer: i64 = sql!(unchecked: "SELECT {n} + 1 AS answer").fetch_scalar(&db).await.expect("escalar");
    assert_eq!(answer, 42);
}

#[test]
fn records_match_the_versioned_schema() {
    hello::schema::SCHEMA.check::<Category>().expect("Category corresponde a db/schema.rs");
    let table = hello::schema::SCHEMA.table("categories").expect("tabela no schema");
    let parent = table.column("parent_id").expect("coluna");
    assert!(parent.nullable);
    assert_eq!(parent.references.as_ref().map(|(t, c)| (t.as_ref(), c.as_ref())), Some(("categories", "id")));
    let _: CategoryForm; // o changeset continua sendo o caminho para gravar com validação
}

#[tokio::test]
async fn db_lint_warns_about_sql_queries_that_read_a_removed_column() {
    use rors::__private::MigrationDef;
    use rors::record::{Migration, Migrator};
    fn categories(m: &mut Migration) {
        m.create_table("categories", |t| {
            t.string("name");
            t.references("parent_id", "categories").nullable();
        });
    }
    fn drop_parent(m: &mut Migration) {
        m.drop_column("categories", "parent_id");
    }
    let app = TestApp::new(hello::app());
    let migrations = [
        MigrationDef { version: 20261209100000, name: "categories", file: file!(), define: categories },
        MigrationDef { version: 20261209110000, name: "drop_parent", file: file!(), define: drop_parent },
    ];
    let findings = Migrator::with_migrations((*db(&app)).clone(), migrations).expect("migrations válidas").lint();
    let sql: Vec<_> = findings.iter().filter(|f| f.rule == "sql_reads_removed_column").collect();
    // As consultas deste arquivo que leem `parent_id` de `categories`, com o arquivo e a linha.
    assert!(sql.iter().any(|f| f.message.contains("tests/sql.rs:")), "{sql:#?}");
    assert!(
        sql.iter().all(|f| f.migration == "20261209110000_drop_parent" && f.message.contains("`categories.parent_id`")),
        "{sql:#?}"
    );
    // Apagada, a coluna marcada deixa de ter o aviso da marca: o de cima já cobre.
    assert!(!findings.iter().any(|f| f.rule == "sql_reads_deprecated_column"), "{findings:#?}");
    // A coluna é marcada por `CategorySwitched`: apagá-la é o contract, e o aviso sai aceito (ADR 0412).
    let drop = findings.iter().find(|f| f.rule == "drop_column").expect("o achado do `drop_column`");
    let reason = drop.allowed.as_deref().expect("aceito pela marca");
    assert!(reason.contains("contract do expand/contract") && reason.contains("`CategorySwitched`"), "{reason}");
}

#[tokio::test]
async fn db_lint_warns_about_sql_queries_that_read_a_deprecated_column() {
    use rors::__private::MigrationDef;
    use rors::record::{LintSeverity, Migration, Migrator};
    fn categories(m: &mut Migration) {
        m.create_table("categories", |t| {
            t.string("name");
            t.references("parent_id", "categories").nullable();
        });
    }
    let app = TestApp::new(hello::app());
    let migrations = [MigrationDef { version: 20261209100000, name: "categories", file: file!(), define: categories }];
    let findings = Migrator::with_migrations((*db(&app)).clone(), migrations).expect("migrations válidas").lint();
    let sql: Vec<_> = findings.iter().filter(|f| f.rule == "sql_reads_deprecated_column").collect();
    // As consultas deste arquivo que citam `parent_id`, marcada por `CategorySwitched`.
    assert!(sql.iter().any(|f| f.message.contains("tests/sql.rs:")), "{findings:#?}");
    assert!(
        sql.iter().all(|f| f.severity == LintSeverity::Warning
            && f.migration == "20261209100000_categories"
            && f.message.contains("`categories.parent_id`")
            && f.message.contains("`CategorySwitched`")),
        "{sql:#?}"
    );
    // `parent_id` é anulável: a marca não quebra inserções.
    assert!(!findings.iter().any(|f| f.rule.starts_with("deprecated_column_")), "{findings:#?}");
}
