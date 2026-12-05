//! Contrato do `#[derive(Record)]` e do `#[derive(Changeset)]` (M2.2, ADR 0004).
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

/// Lê `authors.name` como número: o tipo não corresponde ao da coluna.
#[derive(Record, Debug)]
#[record(table = "authors")]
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
