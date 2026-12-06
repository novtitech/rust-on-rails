//! Contrato do `#[derive(Record)]` e do `#[derive(Changeset)]` (M2.2, ADR 0004) e do query
//! builder com colunas tipadas (M2.3, ADR 0005).
//!
//! Os mesmos cenários rodam no SQLite (sempre) e no PostgreSQL (quando
//! `RORS_TEST_POSTGRES_URL` está definida; o CI tem um job com o serviço). No PostgreSQL,
//! cada cenário roda num schema próprio e descartável.

#![expect(clippy::unwrap_used, clippy::panic, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::future::Future;
use std::time::Duration;

use rors::__private::MigrationDef;
use rors::config::DatabaseSection;
use rors::prelude::*;
use rors::record::{Date, Db, DbError, Dialect, Id, MAX_PAGE_SIZE, Migrator, Timestamp};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------------------------
// Records e changesets de teste
// ---------------------------------------------------------------------------------------------

#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(table = "authors", timestamps)]
pub struct Author {
    pub id: AuthorId,
    pub name: String,
    pub email: String,
    pub bio: Option<String>,
    pub age: Option<i32>,
    pub score: f64,
    pub active: bool,
    pub born_on: Option<Date>,
    pub avatar: Option<Vec<u8>>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

fn not_reserved(name: &str) -> Result<(), String> {
    if name.eq_ignore_ascii_case("admin") { Err("é um nome reservado".into()) } else { Ok(()) }
}

#[derive(Changeset, Debug, Clone, Deserialize)]
#[changeset(for = Author, prepare)]
#[serde(deny_unknown_fields)]
pub struct NewAuthor {
    #[validate(not_blank, length(max = 60), custom = not_reserved)]
    pub name: String,
    #[validate(email)]
    pub email: String,
    #[validate(length(min = 3, max = 500))]
    pub bio: Option<String>,
    #[validate(range(min = 0, max = 150))]
    pub age: Option<i32>,
    #[validate(range(min = 0.0, max = 10.0))]
    pub score: f64,
    pub active: bool,
    pub born_on: Option<Date>,
    pub avatar: Option<Vec<u8>>,
    /// Não é coluna: só existe na entrada.
    #[changeset(skip)]
    #[serde(default)]
    pub accept_terms: bool,
}

impl NewAuthor {
    fn prepare(&mut self) {
        self.name = self.name.trim().to_owned();
        self.email = self.email.trim().to_lowercase();
    }
}

/// Atualização parcial: outro changeset, com menos campos.
#[derive(Changeset, Debug)]
#[changeset(for = Author)]
pub struct Rename {
    #[validate(not_blank)]
    pub name: String,
}

#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(table = "posts")]
pub struct Post {
    pub id: PostId,
    pub author_id: AuthorId,
    pub title: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = Post)]
pub struct NewPost {
    pub author_id: AuthorId,
    #[validate(length(min = 1, max = 200))]
    pub title: String,
}

/// Atualização que não grava nada: só campos que não são colunas.
#[derive(Changeset, Debug)]
#[changeset(for = Post)]
pub struct Noop {
    #[changeset(skip)]
    pub note: String,
}

/// Atualização de um Record sem timestamps.
#[derive(Changeset, Debug)]
#[changeset(for = Post)]
pub struct Retitle {
    pub title: String,
}

/// Uma coluna opcional de cada tipo, para NULL tipado nos dois dialetos.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "samples")]
pub struct Sample {
    pub id: SampleId,
    pub flag: Option<bool>,
    pub small: Option<i32>,
    pub big: Option<i64>,
    pub ratio: Option<f64>,
    pub label: Option<String>,
    pub at: Option<Timestamp>,
    pub day: Option<Date>,
    pub author_id: Option<AuthorId>,
}

#[derive(Changeset, Debug, Clone)]
#[changeset(for = Sample)]
pub struct NewSample {
    pub flag: Option<bool>,
    pub small: Option<i32>,
    pub big: Option<i64>,
    pub ratio: Option<f64>,
    pub label: Option<String>,
    pub at: Option<Timestamp>,
    pub day: Option<Date>,
    pub author_id: Option<AuthorId>,
}

/// Lê `authors.name` como número: o tipo não corresponde ao da coluna. Segundo Record da
/// mesma tabela no módulo: as colunas tipadas vão para outro módulo.
#[derive(Record, Debug)]
#[record(table = "authors", columns = "wrong_authors")]
pub struct WrongAuthor {
    pub id: Id<WrongAuthor>,
    pub name: i64,
}

fn schema(m: &mut Migration) {
    m.create_table("authors", |t| {
        t.string("name");
        t.string("email").unique();
        t.text("bio").nullable();
        t.integer("age").nullable();
        t.float("score");
        t.boolean("active");
        t.date("born_on").nullable();
        t.binary("avatar").nullable();
        t.timestamps();
    });
    m.create_table("posts", |t| {
        t.references("author_id", "authors");
        t.string("title");
    });
    m.add_unique_index("posts", &["author_id", "title"]);
    m.create_table("samples", |t| {
        t.boolean("flag").nullable();
        t.integer("small").nullable();
        t.big_integer("big").nullable();
        t.float("ratio").nullable();
        t.text("label").nullable();
        t.timestamp("at").nullable();
        t.date("day").nullable();
        t.references("author_id", "authors").nullable();
    });
}

const SCHEMA: MigrationDef = MigrationDef { version: 20261205100000, name: "schema", file: file!(), define: schema };

fn ana() -> NewAuthor {
    NewAuthor {
        name: "  Ana Souza ".into(),
        email: "Ana@Exemplo.COM".into(),
        bio: None,
        age: Some(34),
        score: 7.5,
        active: true,
        born_on: Date::from_ymd(1991, 3, 14),
        avatar: Some(vec![0, 159, 146, 150, 255]),
        accept_terms: true,
    }
}

fn author(name: &str, email: &str) -> NewAuthor {
    NewAuthor { name: name.into(), email: email.into(), bio: None, avatar: None, born_on: None, age: None, ..ana() }
}

// ---------------------------------------------------------------------------------------------
// Bancos de teste
// ---------------------------------------------------------------------------------------------

struct TestDb {
    db: Db,
    _guard: Option<tempfile::TempDir>,
}

async fn sqlite() -> TestDb {
    let dir = tempfile::tempdir().unwrap();
    let section = DatabaseSection { url: "sqlite://test.sqlite3".into(), ..Default::default() };
    let db = Db::connect_lazy(&section, dir.path()).unwrap();
    TestDb { db, _guard: Some(dir) }
}

#[cfg(not(feature = "postgres"))]
async fn postgres(_scenario: &str) -> Option<TestDb> {
    assert!(
        std::env::var_os("RORS_TEST_REQUIRE_POSTGRES").is_none(),
        "RORS_TEST_REQUIRE_POSTGRES está definida, mas a feature `postgres` do `rors` está desligada"
    );
    None
}

#[cfg(feature = "postgres")]
async fn postgres(scenario: &str) -> Option<TestDb> {
    let Some(base) = std::env::var("RORS_TEST_POSTGRES_URL").ok().filter(|u| !u.is_empty()) else {
        assert!(
            std::env::var_os("RORS_TEST_REQUIRE_POSTGRES").is_none(),
            "RORS_TEST_REQUIRE_POSTGRES está definida, mas RORS_TEST_POSTGRES_URL não"
        );
        return None;
    };
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let schema = format!("rors_r_{scenario}_{}_{nanos}", std::process::id());

    let admin =
        Db::connect_lazy(&DatabaseSection { url: base.clone(), ..Default::default() }, std::path::Path::new("."))
            .unwrap();
    let pool = admin.as_postgres().unwrap();
    rors::record::sqlx::raw_sql(rors::record::sqlx::AssertSqlSafe(format!("CREATE SCHEMA \"{schema}\"")))
        .execute(pool)
        .await
        .unwrap();
    admin.close().await;

    let separator = if base.contains('?') { '&' } else { '?' };
    let url = format!("{base}{separator}options=-c%20search_path%3D{schema}");
    let db = Db::connect_lazy(&DatabaseSection { url, ..Default::default() }, std::path::Path::new(".")).unwrap();
    Some(TestDb { db, _guard: None })
}

/// Executa o cenário, já com o schema migrado, no SQLite e, se configurado, no PostgreSQL.
async fn both<F, Fut>(name: &str, scenario: F)
where
    F: Fn(Db) -> Fut,
    Fut: Future<Output = ()>,
{
    let mut dbs = vec![sqlite().await];
    match postgres(name).await {
        Some(pg) => dbs.push(pg),
        None => eprintln!("PostgreSQL pulado em `{name}`: defina RORS_TEST_POSTGRES_URL para rodar"),
    }
    for test_db in dbs {
        Migrator::with_migrations(test_db.db.clone(), [SCHEMA]).unwrap().migrate().await.unwrap();
        scenario(test_db.db.clone()).await;
    }
}

fn fields(err: &DbError) -> rors::FieldErrors {
    err.field_errors().cloned().unwrap_or_else(|| panic!("esperava erro de validação, veio: {err}"))
}

// ---------------------------------------------------------------------------------------------
// Cenários
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn create_prepares_validates_and_returns_the_stored_row() {
    both("create", |db| async move {
        let before = Timestamp::now();
        let a = Author::create(ana(), &db).await.unwrap();
        assert!(a.id.get() > 0);
        assert_eq!(a.name, "Ana Souza", "prepare normaliza antes de gravar");
        assert_eq!(a.email, "ana@exemplo.com");
        assert_eq!((a.age, a.score, a.active), (Some(34), 7.5, true));
        assert_eq!(a.born_on, Date::from_ymd(1991, 3, 14));
        assert_eq!(a.avatar.as_deref(), Some(&[0, 159, 146, 150, 255][..]));
        assert_eq!(a.bio, None);
        assert!(a.created_at >= before.checked_sub(Duration::from_secs(1)).unwrap(), "{:?} < {before:?}", a.created_at);
        assert_eq!(a.created_at, a.updated_at);

        assert_eq!(Author::find(a.id, &db).await.unwrap(), a);
        assert_eq!(Author::count(&db).await.unwrap(), 1);
        assert_eq!(Author::all(&db).await.unwrap(), vec![a]);
    })
    .await;
}

#[tokio::test]
async fn missing_rows_are_not_found_errors_that_become_404() {
    both("missing", |db| async move {
        let err = Author::find(Id::new(999), &db).await.unwrap_err();
        assert!(matches!(err, DbError::NotFound { .. }), "{err}");
        let text = err.to_string();
        assert!(text.starts_with("[RORS-DB-012]") && text.contains("authors") && text.contains("999"), "{text}");

        let app = AppError::from(err);
        assert_eq!((app.status(), app.code()), (StatusCode::NOT_FOUND, "RORS-DB-012"));
    })
    .await;
}

#[tokio::test]
async fn invalid_changesets_are_rejected_before_touching_the_database() {
    both("invalid", |db| async move {
        let bad = NewAuthor {
            name: "   ".into(),
            email: "sem-arroba".into(),
            bio: Some("oi".into()),
            age: Some(200),
            score: -1.0,
            ..ana()
        };
        let err = Author::create(bad, &db).await.unwrap_err();
        let f = fields(&err);
        assert_eq!(f["name"], ["não pode ficar em branco"]);
        assert_eq!(f["email"], ["não é um e-mail válido"]);
        assert_eq!(f["bio"], ["deve ter entre 3 e 500 caracteres"]);
        assert_eq!(f["age"], ["deve estar entre 0 e 150"]);
        assert_eq!(f["score"], ["deve estar entre 0 e 10"]);
        assert!(err.to_string().starts_with("[RORS-VAL-001]"), "{err}");

        let reserved = Author::create(author("admin", "x@exemplo.com"), &db).await.unwrap_err();
        assert_eq!(fields(&reserved)["name"], ["é um nome reservado"]);

        let app = AppError::from(err);
        assert_eq!((app.status(), app.code()), (StatusCode::UNPROCESSABLE_ENTITY, "RORS-VAL-001"));
        assert_eq!(Author::count(&db).await.unwrap(), 0, "nada foi gravado");
    })
    .await;
}

#[tokio::test]
async fn validate_can_run_without_the_database() {
    assert!(ana().validate().is_ok());
    let err = author("", "a@b.co").validate().unwrap_err();
    assert_eq!(fields(&err).keys().collect::<Vec<_>>(), ["name"]);
}

#[tokio::test]
async fn unique_violations_become_field_errors() {
    both("unique", |db| async move {
        Author::create(author("Ana", "ana@exemplo.com"), &db).await.unwrap();
        let err = Author::create(author("Outra Ana", "ANA@exemplo.com"), &db).await.unwrap_err();
        assert_eq!(fields(&err)["email"], ["já está em uso"], "{err}");
        assert_eq!(AppError::from(err).status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(Author::count(&db).await.unwrap(), 1);
    })
    .await;
}

#[tokio::test]
async fn update_applies_only_the_changeset_fields_and_touches_updated_at() {
    both("update", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;

        let mut renamed = a.clone();
        renamed.update(Rename { name: "Ana Lima".into() }, &db).await.unwrap();
        assert_eq!(renamed.name, "Ana Lima");
        assert_eq!((renamed.id, &renamed.email, renamed.created_at), (a.id, &a.email, a.created_at));
        assert!(renamed.updated_at > a.updated_at, "{} <= {}", renamed.updated_at, a.updated_at);
        assert_eq!(Author::find(a.id, &db).await.unwrap(), renamed);

        // erro: o valor em memória não muda
        let before = renamed.clone();
        let err = renamed.update(Rename { name: " ".into() }, &db).await.unwrap_err();
        assert!(fields(&err).contains_key("name"));
        assert_eq!(renamed, before);
    })
    .await;
}

#[tokio::test]
async fn delete_removes_the_row_once() {
    both("delete", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        let id = a.id;
        a.clone().delete(&db).await.unwrap();
        assert!(matches!(Author::find(id, &db).await, Err(DbError::NotFound { .. })));
        assert!(matches!(a.clone().delete(&db).await, Err(DbError::NotFound { .. })));
        let mut a = a;
        assert!(matches!(a.update(Rename { name: "X".into() }, &db).await, Err(DbError::NotFound { .. })));
    })
    .await;
}

#[tokio::test]
async fn records_work_inside_transactions() {
    both("tx", |db| async move {
        let mut tx = db.begin().await.unwrap();
        let a = Author::create(ana(), &mut tx).await.unwrap();
        assert_eq!(Author::find(a.id, &mut tx).await.unwrap().name, "Ana Souza");
        tx.rollback().await.unwrap();
        assert!(matches!(Author::find(a.id, &db).await, Err(DbError::NotFound { .. })));

        let mut tx = db.begin().await.unwrap();
        let a = Author::create(ana(), &mut tx).await.unwrap();
        let p = Post::create(NewPost { author_id: a.id, title: "Olá".into() }, &mut tx).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(Post::find(p.id, &db).await.unwrap().author_id, a.id);
    })
    .await;
}

#[tokio::test]
async fn pages_are_ordered_by_id_and_bounded() {
    both("page", |db| async move {
        for i in 0..5 {
            Author::create(author(&format!("Autor {i}"), &format!("a{i}@exemplo.com")), &db).await.unwrap();
        }
        let names = |v: Vec<Author>| v.into_iter().map(|a| a.name).collect::<Vec<_>>();
        assert_eq!(names(Author::page(1, 2, &db).await.unwrap()), ["Autor 0", "Autor 1"]);
        assert_eq!(names(Author::page(3, 2, &db).await.unwrap()), ["Autor 4"]);
        assert!(Author::page(4, 2, &db).await.unwrap().is_empty());
        // página 0 é a primeira; tamanho 0 vira 1; acima do máximo é limitado
        assert_eq!(names(Author::page(0, 0, &db).await.unwrap()), ["Autor 0"]);
        assert_eq!(Author::page(1, u32::MAX, &db).await.unwrap().len(), 5);
        assert_eq!(MAX_PAGE_SIZE, 1000);
    })
    .await;
}

#[tokio::test]
async fn a_field_type_that_does_not_match_the_column_is_a_clear_error() {
    both("mismatch", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        let err = WrongAuthor::find(Id::new(a.id.get()), &db).await.unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-003]") && err.contains("authors.name"), "{err}");
    })
    .await;
}

#[tokio::test]
async fn every_field_type_round_trips_null_and_values() {
    both("nulls", |db| async move {
        let empty = NewSample {
            flag: None,
            small: None,
            big: None,
            ratio: None,
            label: None,
            at: None,
            day: None,
            author_id: None,
        };
        let none = Sample::create(empty, &db).await.unwrap();
        assert_eq!(Sample::find(none.id, &db).await.unwrap(), none);
        assert_eq!((none.flag, none.big, none.at, none.author_id), (None, None, None, None));

        let author = Author::create(ana(), &db).await.unwrap();
        let full = NewSample {
            flag: Some(false),
            small: Some(i32::MIN),
            big: Some(i64::MAX),
            ratio: Some(-0.125),
            label: Some("ção 🚀".into()),
            at: Some("1969-07-20T20:17:40.123456Z".parse().unwrap()),
            day: Date::from_ymd(1, 1, 1),
            author_id: Some(author.id),
        };
        let some = Sample::create(full.clone(), &db).await.unwrap();
        let found = Sample::find(some.id, &db).await.unwrap();
        assert_eq!(found, some);
        assert_eq!((found.flag, found.small, found.big, found.ratio), (full.flag, full.small, full.big, full.ratio));
        assert_eq!(
            (found.label, found.at, found.day, found.author_id),
            (full.label, full.at, full.day, full.author_id)
        );
    })
    .await;
}

#[tokio::test]
async fn composite_unique_violations_report_every_column() {
    both("composite", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        Post::create(NewPost { author_id: a.id, title: "Olá".into() }, &db).await.unwrap();
        let err = Post::create(NewPost { author_id: a.id, title: "Olá".into() }, &db).await.unwrap_err();
        assert_eq!(fields(&err).keys().collect::<Vec<_>>(), ["author_id", "title"], "{err}");

        // `Retitle` não grava `author_id`: nomear essa coluna exporia o schema, então é `409`
        let mut other = Post::create(NewPost { author_id: a.id, title: "Outro".into() }, &db).await.unwrap();
        let err = other.update(Retitle { title: "Olá".into() }, &db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-013]"), "{err}");
        assert_eq!(AppError::from(err).status(), StatusCode::CONFLICT);
    })
    .await;
}

#[tokio::test]
async fn foreign_key_violations_are_client_errors() {
    both("fk", |db| async move {
        let err = Post::create(NewPost { author_id: Id::new(999), title: "Órfão".into() }, &db).await.unwrap_err();
        match db.dialect() {
            // O PostgreSQL diz a coluna; o SQLite, não.
            Dialect::Postgres => assert_eq!(fields(&err)["author_id"], ["não existe"], "{err}"),
            _ => assert!(err.to_string().starts_with("[RORS-DB-014]"), "{err}"),
        }
        assert!(AppError::from(err).status().is_client_error());

        let a = Author::create(ana(), &db).await.unwrap();
        Post::create(NewPost { author_id: a.id, title: "Olá".into() }, &db).await.unwrap();
        let err = a.delete(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-014]"), "{err}");
        let app = AppError::from(err);
        assert_eq!((app.status(), app.code()), (StatusCode::CONFLICT, "RORS-DB-014"));
    })
    .await;
}

#[tokio::test]
async fn updates_without_columns_or_timestamps() {
    both("partial", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        let p = Post::create(NewPost { author_id: a.id, title: "Olá".into() }, &db).await.unwrap();

        let mut same = p.clone();
        same.update(Noop { note: "nada".into() }, &db).await.unwrap();
        assert_eq!(same, p, "nada para gravar: relê a linha");
        let mut retitled = p.clone();
        retitled.update(Retitle { title: "Oi".into() }, &db).await.unwrap();
        assert_eq!((retitled.id, retitled.author_id, retitled.title.as_str()), (p.id, a.id, "Oi"));

        let mut gone = Post { id: Id::new(999), ..p };
        assert!(matches!(gone.update(Noop { note: String::new() }, &db).await, Err(DbError::NotFound { .. })));
    })
    .await;
}

#[tokio::test]
async fn shared_pools_and_extreme_inputs() {
    both("extremes", |db| async move {
        let shared = std::sync::Arc::new(db.clone());
        let a = Author::create(ana(), &shared).await.unwrap();
        assert_eq!(Author::find(a.id, &shared).await.unwrap(), a);

        assert!(Author::page(u32::MAX, MAX_PAGE_SIZE, &db).await.unwrap().is_empty());
        for id in [0, -1, i64::MIN, i64::MAX] {
            assert!(matches!(Author::find(Id::new(id), &db).await, Err(DbError::NotFound { .. })), "{id}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_failed_write_inside_a_transaction_is_still_a_field_error() {
    both("txfail", |db| async move {
        let mut tx = db.begin().await.unwrap();
        Author::create(author("Ana", "ana@exemplo.com"), &mut tx).await.unwrap();
        let err = Author::create(author("Ana 2", "ana@exemplo.com"), &mut tx).await.unwrap_err();
        assert_eq!(fields(&err)["email"], ["já está em uso"]);
        tx.rollback().await.unwrap();
        assert_eq!(Author::count(&db).await.unwrap(), 0);
    })
    .await;
}

#[test]
fn ids_are_typed_and_serialize_as_numbers() {
    let id: AuthorId = Id::new(42);
    assert_eq!(id.get(), 42);
    assert_eq!(id.to_string(), "42");
    assert_eq!(rors::serde_json::to_string(&id).unwrap(), "42");
    let back: PostId = rors::serde_json::from_str("7").unwrap();
    assert_eq!(back, Id::new(7));
    assert_eq!("15".parse::<AuthorId>().unwrap().get(), 15);
    assert!("x".parse::<AuthorId>().is_err());
}

#[test]
fn record_metadata_comes_from_the_struct() {
    use rors::record::Record as _;
    assert_eq!(Author::TABLE, "authors");
    assert_eq!(
        Author::COLUMNS,
        ["id", "name", "email", "bio", "age", "score", "active", "born_on", "avatar", "created_at", "updated_at"]
    );
    assert_eq!(Post::TABLE, "posts");
}

// ---------------------------------------------------------------------------------------------
// Query builder (M2.3, ADR 0005)
// ---------------------------------------------------------------------------------------------

/// Ana (34, 7.5, ativa), Bia (sem idade, 9.0, inativa), Caio (20, 5.0, ativo) e "100%_real".
async fn people(db: &Db) -> Vec<Author> {
    let mut out = Vec::new();
    for (name, email, age, score, active) in [
        ("Ana Souza", "ana@exemplo.com", Some(34), 7.5, true),
        ("Bia Lima", "bia@exemplo.com", None, 9.0, false),
        ("Caio Souza", "caio@exemplo.com", Some(20), 5.0, true),
        ("100%_real", "real@exemplo.com", Some(40), 1.0, false),
    ] {
        let form = NewAuthor { age, score, active, ..author(name, email) };
        out.push(Author::create(form, db).await.unwrap());
    }
    out
}

fn names(authors: &[Author]) -> Vec<&str> {
    authors.iter().map(|a| a.name.as_str()).collect()
}

#[tokio::test]
async fn queries_filter_with_typed_columns() {
    both("filter", |db| async move {
        people(&db).await;
        let run = |q: QueryOf<Author>| {
            let db = db.clone();
            async move { q.all(&db).await.unwrap() }
        };

        assert_eq!(names(&run(Author::query().filter(authors::age.gt(30))).await), ["Ana Souza", "100%_real"]);
        assert_eq!(names(&run(Author::query().filter(authors::age.is_null())).await), ["Bia Lima"]);
        assert_eq!(
            names(&run(Author::query().filter(authors::age.is_not_null()).filter(authors::active.eq(true))).await),
            ["Ana Souza", "Caio Souza"]
        );
        let either = authors::score.ge(9.0).or(authors::name.eq("Caio Souza"));
        assert_eq!(names(&run(Author::query().filter(either)).await), ["Bia Lima", "Caio Souza"]);
        assert_eq!(
            names(&run(Author::query().filter(authors::active.eq(true).not())).await),
            ["Bia Lima", "100%_real"]
        );
        assert_eq!(
            names(&run(Author::query().filter(authors::score.between(5.0, 7.5))).await),
            ["Ana Souza", "Caio Souza"]
        );
        assert_eq!(
            names(&run(Author::query().filter(authors::age.lt(25).and(authors::score.le(5.0)))).await),
            ["Caio Souza"]
        );
        assert_eq!(names(&run(Author::query().filter(authors::email.ne("ana@exemplo.com"))).await).len(), 3);

        let emails = ["bia@exemplo.com".to_owned(), "caio@exemplo.com".to_owned()];
        assert_eq!(
            names(&run(Author::query().filter(authors::email.eq_any(emails))).await),
            ["Bia Lima", "Caio Souza"]
        );
        assert!(run(Author::query().filter(authors::email.eq_any(Vec::<String>::new()))).await.is_empty());
        let none = Author::query().filter(authors::email.eq_any(Vec::<String>::new()).not());
        assert_eq!(run(none).await.len(), 4, "NOT de lista vazia é verdadeiro");
    })
    .await;
}

#[tokio::test]
async fn text_search_treats_wildcards_literally_and_has_a_case_insensitive_variant() {
    both("text", |db| async move {
        people(&db).await;
        let found = |q: QueryOf<Author>| {
            let db = db.clone();
            async move { names(&q.all(&db).await.unwrap()).into_iter().map(str::to_owned).collect::<Vec<_>>() }
        };
        assert_eq!(found(Author::query().filter(authors::name.contains("Souza"))).await, ["Ana Souza", "Caio Souza"]);
        assert_eq!(found(Author::query().filter(authors::name.contains("souza"))).await, Vec::<String>::new());
        assert_eq!(found(Author::query().filter(authors::name.icontains("SOUZA"))).await, ["Ana Souza", "Caio Souza"]);
        assert_eq!(found(Author::query().filter(authors::name.starts_with("Caio"))).await, ["Caio Souza"]);
        assert_eq!(found(Author::query().filter(authors::name.starts_with("Souza"))).await, Vec::<String>::new());
        // `%` e `_` não são curingas
        assert_eq!(found(Author::query().filter(authors::name.contains("%_"))).await, ["100%_real"]);
        assert_eq!(found(Author::query().filter(authors::name.contains("_"))).await, ["100%_real"]);
        // coluna opcional: `Option<String>` aceita `&str` e ignora NULL
        assert!(found(Author::query().filter(authors::bio.contains("x"))).await.is_empty());
    })
    .await;
}

#[tokio::test]
async fn queries_order_limit_count_and_check_existence() {
    both("order", |db| async move {
        people(&db).await;
        let desc = Author::query().order(authors::name.desc()).all(&db).await.unwrap();
        assert_eq!(names(&desc), ["Caio Souza", "Bia Lima", "Ana Souza", "100%_real"]);
        let page = Author::query().order(authors::name.asc()).limit(2).offset(1).all(&db).await.unwrap();
        assert_eq!(names(&page), ["Ana Souza", "Bia Lima"]);
        // empate em `active`: o `id` desempata, então a ordem é estável
        let tied = Author::query().order(authors::active.desc()).all(&db).await.unwrap();
        assert_eq!(names(&tied), ["Ana Souza", "Caio Souza", "Bia Lima", "100%_real"]);

        let souzas = Author::query().filter(authors::name.contains("Souza"));
        assert_eq!(souzas.clone().count(&db).await.unwrap(), 2);
        assert!(souzas.clone().exists(&db).await.unwrap());
        assert_eq!(souzas.first(&db).await.unwrap().map(|a| a.name), Some("Ana Souza".into()));
        let nobody = Author::query().filter(authors::name.eq("Zé"));
        assert!(!nobody.clone().exists(&db).await.unwrap());
        assert_eq!(nobody.clone().count(&db).await.unwrap(), 0);
        assert_eq!(nobody.first(&db).await.unwrap(), None);
        assert_eq!(Author::query().count(&db).await.unwrap(), Author::count(&db).await.unwrap());
    })
    .await;
}

#[tokio::test]
async fn find_by_is_a_404_when_nothing_matches() {
    both("find_by", |db| async move {
        let all = people(&db).await;
        let bia = Author::find_by(authors::email.eq("bia@exemplo.com"), &db).await.unwrap();
        assert_eq!(bia, all[1]);

        let err = Author::find_by(authors::email.eq("ze@exemplo.com"), &db).await.unwrap_err();
        assert!(matches!(err, DbError::NotFound { id: None, .. }), "{err}");
        let app = AppError::from(err);
        assert_eq!((app.status(), app.code()), (StatusCode::NOT_FOUND, "RORS-DB-012"));
    })
    .await;
}

#[tokio::test]
async fn paginate_counts_the_total_and_bounds_the_page() {
    both("paginate", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        for n in 1..=5 {
            Post::create(NewPost { author_id: a.id, title: format!("Post {n}") }, &db).await.unwrap();
        }
        let page = Post::query().order(posts::title.desc()).paginate(2, 2, &db).await.unwrap();
        assert_eq!(page.items.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Post 3", "Post 2"]);
        assert_eq!((page.page, page.per_page, page.total, page.total_pages), (2, 2, 5, 3));
        assert!(page.has_next() && page.has_prev());

        let json = rors::serde_json::to_value(&page).unwrap();
        let keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["items", "page", "per_page", "total", "total_pages"]);

        // página 0 e tamanho 0 viram 1; tamanho enorme vira MAX_PAGE_SIZE; além do fim, vazio
        let first = Post::query().paginate(0, 0, &db).await.unwrap();
        assert_eq!((first.page, first.per_page, first.items.len(), first.total_pages), (1, 1, 1, 5));
        assert!(!first.has_prev());
        let beyond = Post::query().paginate(u32::MAX, u32::MAX, &db).await.unwrap();
        assert_eq!((beyond.per_page, beyond.total, beyond.items.len()), (MAX_PAGE_SIZE, 5, 0));
        assert!(!beyond.has_next());

        let filtered = Post::query().filter(posts::title.eq("Nada")).paginate(1, 10, &db).await.unwrap();
        assert_eq!((filtered.total, filtered.total_pages, filtered.items.len()), (0, 0, 0));

        // o mesmo executor serve às duas consultas, inclusive uma transação
        let mut tx = db.begin().await.unwrap();
        Post::create(NewPost { author_id: a.id, title: "Post 6".into() }, &mut tx).await.unwrap();
        let in_tx = Post::query().paginate(1, 10, &mut tx).await.unwrap();
        assert_eq!((in_tx.total, in_tx.items.len()), (6, 6));
        tx.rollback().await.unwrap();

        let titles = page.map(|p| p.title);
        assert_eq!((titles.items, titles.total), (vec!["Post 3".to_owned(), "Post 2".to_owned()], 5));
    })
    .await;
}

#[tokio::test]
async fn delete_all_removes_only_the_matching_rows() {
    both("delete_all", |db| async move {
        let all = people(&db).await;
        Post::create(NewPost { author_id: all[0].id, title: "Olá".into() }, &db).await.unwrap();

        let removed = Author::query().filter(authors::active.eq(false)).delete_all(&db).await.unwrap();
        assert_eq!(removed, 2);
        assert_eq!(names(&Author::all(&db).await.unwrap()), ["Ana Souza", "Caio Souza"]);
        assert_eq!(Author::query().filter(authors::name.eq("Zé")).delete_all(&db).await.unwrap(), 0);

        // sem filtro (ex.: um filtro opcional que não veio): recusado, nada é apagado
        let err = Author::query().delete_all(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-016]"), "{err}");
        // apagar tudo é explícito; Ana ainda tem um post: conflito, e nada é apagado
        let err = Author::query().delete_all_rows(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-014]"), "{err}");
        assert_eq!(Author::count(&db).await.unwrap(), 2);
        Post::query().delete_all_rows(&db).await.unwrap();
        assert_eq!(Author::query().delete_all_rows(&db).await.unwrap(), 2);
    })
    .await;
}

#[tokio::test]
async fn optional_and_typed_columns_accept_their_inner_values() {
    both("typed", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        let now = Timestamp::now();
        let day = Date::from_ymd(2026, 12, 5).unwrap();
        let full = NewSample {
            flag: Some(true),
            small: Some(1),
            big: Some(2),
            ratio: Some(0.5),
            label: Some("rótulo".into()),
            at: Some(now),
            day: Some(day),
            author_id: Some(a.id),
        };
        let s = Sample::create(full, &db).await.unwrap();
        let empty = NewSample {
            flag: None,
            small: None,
            big: None,
            ratio: None,
            label: None,
            at: None,
            day: None,
            author_id: None,
        };
        let e = Sample::create(empty, &db).await.unwrap();

        let q = Sample::query()
            .filter(samples::flag.eq(true))
            .filter(samples::small.eq(1))
            .filter(samples::big.ge(2))
            .filter(samples::ratio.lt(1.0))
            .filter(samples::label.eq("rótulo"))
            .filter(samples::at.le(now))
            .filter(samples::day.eq(day))
            .filter(samples::author_id.eq(a.id));
        assert_eq!(q.all(&db).await.unwrap(), vec![s.clone()]);
        assert_eq!(Sample::query().filter(samples::id.eq(e.id)).first(&db).await.unwrap(), Some(e.clone()));
        assert_eq!(Sample::query().filter(samples::author_id.is_null()).all(&db).await.unwrap(), vec![e.clone()]);
        let ids = Sample::query().filter(samples::id.eq_any([s.id])).all(&db).await.unwrap();
        assert_eq!(ids, vec![s.clone()]);
        // referências também servem: `eq(&valor)` e `eq_any(&lista)`
        let wanted = vec![s.id, e.id];
        assert_eq!(Sample::query().filter(samples::id.eq_any(&wanted)).count(&db).await.unwrap(), 2);
        #[expect(
            clippy::needless_borrows_for_generic_args,
            reason = "o teste cobre justamente o operando por referência"
        )]
        let by_ref = Sample::query().filter(samples::small.eq(&1));
        assert_eq!(by_ref.first(&db).await.unwrap(), Some(s));
    })
    .await;
}

#[tokio::test]
async fn huge_in_lists_are_errors_not_panics() {
    both("huge_in", |db| async move {
        let ids: Vec<AuthorId> = (1..=70_000).map(Id::new).collect();
        let result = Author::query().filter(authors::id.eq_any(ids)).all(&db).await;
        let err = result.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-015]"), "{err}");
    })
    .await;
}

#[test]
fn columns_know_their_names() {
    assert_eq!(authors::email.name(), "email");
    assert_eq!(posts::author_id.name(), "author_id");
    let debug = format!("{:?}", authors::name.eq("Ana"));
    assert!(!debug.contains("Ana"), "o Debug de uma expressão não mostra valores: {debug}");
}

#[tokio::test]
async fn timestamps_compare_chronologically_in_both_dialects() {
    both("ts_order", |db| async move {
        // Sem precisão fixa, o SQLite compara texto: "…:00Z" > "…:00.5Z" (`Z` > `.`).
        let whole: Timestamp = "2026-12-05T12:00:00Z".parse().unwrap();
        let half = whole.checked_add(Duration::from_millis(500)).unwrap();
        let next = whole.checked_add(Duration::from_secs(1)).unwrap();
        let mut ids = Vec::new();
        for at in [whole, half, next] {
            let form = NewSample {
                flag: None,
                small: None,
                big: None,
                ratio: None,
                label: None,
                at: Some(at),
                day: None,
                author_id: None,
            };
            ids.push(Sample::create(form, &db).await.unwrap().id);
        }
        let after = Sample::query().filter(samples::at.gt(whole)).all(&db).await.unwrap();
        assert_eq!(after.iter().map(|s| s.id).collect::<Vec<_>>(), ids[1..]);
        let latest = Sample::query().order(samples::at.desc()).first(&db).await.unwrap().unwrap();
        assert_eq!(latest.at, Some(next));
        assert_eq!(Sample::find(ids[1], &db).await.unwrap().at, Some(half), "ida e volta sem perder precisão");
    })
    .await;
}

/// SQL à mão, no dialeto do banco de teste.
async fn raw(db: &Db, sql: &'static str) {
    use rors::record::sqlx::raw_sql;
    if let Some(pool) = db.as_sqlite() {
        raw_sql(sql).execute(pool).await.unwrap();
        return;
    }
    #[cfg(feature = "postgres")]
    if let Some(pool) = db.as_postgres() {
        raw_sql(sql).execute(pool).await.unwrap();
        return;
    }
    panic!("dialeto sem suporte neste teste");
}

#[tokio::test]
async fn rows_filled_by_the_column_default_compare_like_framework_rows() {
    both("ts_default", |db| async move {
        // `created_at` vem do DEFAULT da coluna (`t.timestamps()`), não do framework
        let before = Timestamp::now().checked_sub(Duration::from_secs(60)).unwrap();
        raw(&db, "INSERT INTO authors (name, email, score, active) VALUES ('Raw', 'raw@exemplo.com', 1.0, TRUE)").await;
        let raw_row = Author::find_by(authors::email.eq("raw@exemplo.com"), &db).await.unwrap();
        assert!(raw_row.created_at > before, "{:?}", raw_row.created_at);
        assert_eq!(Author::query().filter(authors::created_at.gt(before)).count(&db).await.unwrap(), 1);
        assert_eq!(Author::query().filter(authors::created_at.lt(before)).count(&db).await.unwrap(), 0);
    })
    .await;
}
