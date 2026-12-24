//! Migrations de ponta a ponta. Os mesmos cenários rodam no SQLite (sempre) e no PostgreSQL
//! (quando `RORS_TEST_POSTGRES_URL` está definida; o CI tem um job com o serviço). No
//! PostgreSQL, cada cenário roda num schema próprio e descartável.

#![expect(clippy::unwrap_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::future::Future;
use std::path::Path;

use rors_core::admin::MigrationState;
use rors_core::config::DatabaseSection;
use rors_record::{Db, Dialect, Migration, MigrationDef, Migrator};

// ---------------------------------------------------------------------------------------------
// Migrations de teste
// ---------------------------------------------------------------------------------------------

fn create_categories(m: &mut Migration) {
    m.create_table("categories", |t| {
        t.string("name").unique();
    });
}

fn create_products(m: &mut Migration) {
    m.create_table("products", |t| {
        t.string("name");
        t.integer("price_cents").default(0);
        t.references("category_id", "categories").nullable();
        t.timestamps();
    });
    m.add_index("products", &["name"]);
}

fn add_sku(m: &mut Migration) {
    m.alter_table("products", |t| {
        t.string("sku").nullable();
    });
    m.rename_column("products", "price_cents", "price");
}

fn drop_legacy(m: &mut Migration) {
    m.create_table("legacy", |t| {
        t.text("payload");
    });
    m.drop_table("legacy");
}

fn broken(m: &mut Migration) {
    m.create_table("half_done", |t| {
        t.text("x");
    });
    m.sql("ISTO NÃO É SQL", "SELECT 1");
}

fn invalid_name(m: &mut Migration) {
    m.create_table("Invalid-Name", |t| {
        t.text("x");
    });
}

fn index_sku(m: &mut Migration) {
    m.add_unique_index_concurrently("products", &["sku"]);
}

const fn def(version: i64, name: &'static str, define: fn(&mut Migration)) -> MigrationDef {
    MigrationDef { version, name, file: file!(), define }
}

const BASE: [MigrationDef; 3] = [
    def(20261205100000, "create_categories", create_categories),
    def(20261205110000, "create_products", create_products),
    def(20261205120000, "add_sku", add_sku),
];

// ---------------------------------------------------------------------------------------------
// Bancos de teste
// ---------------------------------------------------------------------------------------------

/// Banco de teste e o que precisa viver enquanto ele é usado.
struct TestDb {
    db: Db,
    _guard: Option<tempfile::TempDir>,
    _schema: Option<DropSchema>,
}

/// Apaga o schema de teste ao sair, também quando o teste entra em pânico. Roda numa thread com
/// runtime próprio (o `Drop` não pode esperar), e sem isso cada execução deixava um schema no
/// banco de testes até esgotar a memória compartilhada do PostgreSQL.
struct DropSchema {
    base: String,
    schema: String,
}

impl Drop for DropSchema {
    fn drop(&mut self) {
        let (base, schema) = (self.base.clone(), self.schema.clone());
        let dropped = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
            rt.block_on(async {
                let section = DatabaseSection { url: base, ..Default::default() };
                let admin = Db::connect_lazy(&section, Path::new(".")).ok()?;
                // Um lock preso (transação esquecida por um teste) não pode travar a saída.
                let sql = format!("SET lock_timeout = '5s'; DROP SCHEMA IF EXISTS \"{schema}\" CASCADE");
                let done = sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(admin.as_postgres()?).await.ok();
                admin.close().await;
                done
            })
        })
        .join();
        // Falhar ao apagar não pode derrubar o teste (nem um pânico em andamento): só avisa.
        if !matches!(dropped, Ok(Some(_))) {
            eprintln!("aviso: o schema de teste `{}` não foi apagado", self.schema);
        }
    }
}

async fn sqlite() -> TestDb {
    let dir = tempfile::tempdir().unwrap();
    // URL relativa: testa também a resolução a partir da raiz do projeto e a criação do diretório.
    let section = DatabaseSection { url: "sqlite://db/test.sqlite3".into(), ..Default::default() };
    let db = Db::connect_lazy(&section, dir.path()).unwrap();
    TestDb { db, _guard: Some(dir), _schema: None }
}

/// Banco PostgreSQL num schema novo, ou `None` se `RORS_TEST_POSTGRES_URL` não estiver definida.
async fn postgres(scenario: &str) -> Option<TestDb> {
    let Some(base) = std::env::var("RORS_TEST_POSTGRES_URL").ok().filter(|u| !u.is_empty()) else {
        assert!(
            std::env::var_os("RORS_TEST_REQUIRE_POSTGRES").is_none(),
            "RORS_TEST_REQUIRE_POSTGRES está definida, mas RORS_TEST_POSTGRES_URL não"
        );
        return None;
    };
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let schema = format!("rors_t_{scenario}_{}_{nanos}", std::process::id());

    let admin = Db::connect_lazy(&DatabaseSection { url: base.clone(), ..Default::default() }, Path::new(".")).unwrap();
    let pool = admin.as_postgres().unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE SCHEMA \"{schema}\""))).execute(pool).await.unwrap();
    admin.close().await;

    let separator = if base.contains('?') { '&' } else { '?' };
    let url = format!("{base}{separator}options=-c%20search_path%3D{schema}");
    let db = Db::connect_lazy(&DatabaseSection { url, ..Default::default() }, Path::new(".")).unwrap();
    Some(TestDb { db, _guard: None, _schema: Some(DropSchema { base, schema }) })
}

/// Executa o cenário no SQLite e, se configurado, no PostgreSQL.
async fn both<F, Fut>(name: &str, scenario: F)
where
    F: Fn(Db) -> Fut,
    Fut: Future<Output = ()>,
{
    let lite = sqlite().await;
    scenario(lite.db.clone()).await;
    match postgres(name).await {
        Some(pg) => {
            scenario(pg.db.clone()).await;
            // Conexões devolvidas e transações desfeitas antes de o `DropSchema` apagar o schema.
            pg.db.close().await;
        }
        None => eprintln!("PostgreSQL pulado em `{name}`: defina RORS_TEST_POSTGRES_URL para rodar"),
    }
}

async fn table_exists(db: &Db, table: &str) -> bool {
    match db.dialect() {
        Dialect::Sqlite => {
            let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?")
                .bind(table)
                .fetch_one(db.as_sqlite().unwrap())
                .await
                .unwrap();
            n > 0
        }
        _ => {
            let n: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = current_schema() AND table_name = $1",
            )
            .bind(table)
            .fetch_one(db.as_postgres().unwrap())
            .await
            .unwrap();
            n > 0
        }
    }
}

async fn columns(db: &Db, table: &str) -> Vec<String> {
    match db.dialect() {
        Dialect::Sqlite => sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
            .bind(table)
            .fetch_all(db.as_sqlite().unwrap())
            .await
            .unwrap(),
        _ => sqlx::query_scalar(
            "SELECT column_name::text FROM information_schema.columns \
             WHERE table_schema = current_schema() AND table_name = $1 ORDER BY ordinal_position",
        )
        .bind(table)
        .fetch_all(db.as_postgres().unwrap())
        .await
        .unwrap(),
    }
}

fn states(status: &[rors_core::MigrationInfo]) -> Vec<(i64, MigrationState)> {
    status.iter().map(|m| (m.version, m.state)).collect()
}

// ---------------------------------------------------------------------------------------------
// Cenários
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn migrate_applies_pending_migrations_in_order_once() {
    both("migrate", |db| async move {
        // ordem de declaração embaralhada: a versão manda
        let migrator = Migrator::with_migrations(db.clone(), [BASE[2], BASE[0], BASE[1]]).unwrap();
        assert!(migrator.status().await.unwrap().iter().all(|m| m.state == MigrationState::Pending));

        let applied = migrator.migrate().await.unwrap();
        assert_eq!(
            applied.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["create_categories", "create_products", "add_sku"]
        );
        assert!(table_exists(&db, "products").await);
        assert_eq!(
            columns(&db, "products").await,
            ["id", "name", "price", "category_id", "created_at", "updated_at", "sku"]
        );

        let status = migrator.status().await.unwrap();
        assert!(status.iter().all(|m| m.state == MigrationState::Applied && m.applied_at.is_some()), "{status:?}");

        // idempotente
        assert!(migrator.migrate().await.unwrap().is_empty());
    })
    .await;
}

/// A chave do lock de migração do PostgreSQL (`PG_LOCK_KEY` do migrator): "rorsmig" em ASCII.
const PG_MIGRATION_LOCK: i64 = 0x0072_6f72_736d_6967;

#[tokio::test]
async fn status_only_reads_and_does_not_wait_for_a_running_migration() {
    both("status_read_only", |db| async move {
        let migrator = Migrator::with_migrations(db.clone(), BASE).unwrap();
        assert!(migrator.status().await.unwrap().iter().all(|m| m.state == MigrationState::Pending));
        assert!(!table_exists(&db, "rors_schema_migrations").await, "o status não cria a tabela de controle");
        migrator.migrate().await.unwrap();

        // Outro processo no meio de uma migração segura o lock: o status (o `/ready`) não espera.
        let status = match db.dialect() {
            Dialect::Sqlite => {
                let mut holder = db.as_sqlite().unwrap().begin_with("BEGIN IMMEDIATE").await.unwrap();
                sqlx::query("INSERT INTO categories (name) VALUES ('x')").execute(&mut *holder).await.unwrap();
                let status = tokio::time::timeout(std::time::Duration::from_secs(2), migrator.status()).await;
                holder.rollback().await.unwrap();
                status
            }
            _ => {
                let mut holder = db.as_postgres().unwrap().begin().await.unwrap();
                sqlx::query("SELECT pg_advisory_xact_lock($1)")
                    .bind(PG_MIGRATION_LOCK)
                    .execute(&mut *holder)
                    .await
                    .unwrap();
                let status = tokio::time::timeout(std::time::Duration::from_secs(2), migrator.status()).await;
                holder.rollback().await.unwrap();
                status
            }
        };
        let status = status.expect("o status não espera o lock da migração").unwrap();
        assert!(status.iter().all(|m| m.state == MigrationState::Applied), "{status:?}");
    })
    .await;
}

#[tokio::test]
async fn rollback_undoes_the_latest_migrations() {
    both("rollback", |db| async move {
        let migrator = Migrator::with_migrations(db.clone(), BASE).unwrap();
        migrator.migrate().await.unwrap();

        let undone = migrator.rollback(1).await.unwrap();
        assert_eq!(undone.len(), 1);
        assert_eq!(
            columns(&db, "products").await,
            ["id", "name", "price_cents", "category_id", "created_at", "updated_at"]
        );

        migrator.rollback(5).await.unwrap();
        assert!(!table_exists(&db, "products").await);
        assert!(!table_exists(&db, "categories").await);
        assert!(migrator.status().await.unwrap().iter().all(|m| m.state == MigrationState::Pending));

        // e aplica de novo do zero
        assert_eq!(migrator.migrate().await.unwrap().len(), 3);
    })
    .await;
}

#[tokio::test]
async fn irreversible_migration_blocks_rollback_without_changes() {
    both("irreversible", |db| async move {
        let migrations = [BASE[0], def(20261205130000, "drop_legacy", drop_legacy)];
        let migrator = Migrator::with_migrations(db.clone(), migrations).unwrap();
        migrator.migrate().await.unwrap();

        let err = migrator.rollback(2).await.unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-006]") && err.contains("drop_table(\"legacy\")"), "{err}");
        // nada foi desfeito, nem a migration reversível
        assert!(table_exists(&db, "categories").await);
        assert!(migrator.status().await.unwrap().iter().all(|m| m.state == MigrationState::Applied));
    })
    .await;
}

async fn index_exists(db: &Db, index: &str) -> bool {
    let n: i64 = match db.dialect() {
        Dialect::Sqlite => sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?")
            .bind(index)
            .fetch_one(db.as_sqlite().unwrap())
            .await
            .unwrap(),
        _ => {
            sqlx::query_scalar("SELECT COUNT(*) FROM pg_indexes WHERE schemaname = current_schema() AND indexname = $1")
                .bind(index)
                .fetch_one(db.as_postgres().unwrap())
                .await
                .unwrap()
        }
    };
    n > 0
}

async fn run(db: &Db, sql: &str) {
    match db.dialect() {
        Dialect::Sqlite => sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(db.as_sqlite().unwrap()).await.map(drop),
        _ => sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(db.as_postgres().unwrap()).await.map(drop),
    }
    .unwrap();
}

#[tokio::test]
async fn a_concurrent_index_cleans_up_after_failure_and_rolls_back() {
    both("concurrent_index", |db| async move {
        let migrations = [BASE[0], BASE[1], BASE[2], def(20261205130000, "index_sku", index_sku)];
        let migrator = Migrator::with_migrations(db.clone(), migrations).unwrap();
        Migrator::with_migrations(db.clone(), BASE).unwrap().migrate().await.unwrap();
        run(&db, "INSERT INTO products (name, sku) VALUES ('a', 'X'), ('b', 'X')").await;

        // valores repetidos: falha, o índice inválido não fica e a migration segue pendente
        let err = migrator.migrate().await.unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-007]") && err.contains("index_sku"), "{err}");
        assert!(!index_exists(&db, "idx_products_sku").await, "sem índice inválido");
        assert_eq!(states(&migrator.status().await.unwrap()).last(), Some(&(20261205130000, MigrationState::Pending)));

        // corrigidos os dados, aplica, e o rollback apaga o índice
        run(&db, "UPDATE products SET sku = 'Y' WHERE name = 'b'").await;
        assert_eq!(migrator.migrate().await.unwrap().len(), 1);
        assert!(index_exists(&db, "idx_products_sku").await);
        assert!(migrator.migrate().await.unwrap().is_empty(), "idempotente");
        assert_eq!(migrator.rollback(1).await.unwrap().len(), 1);
        assert!(!index_exists(&db, "idx_products_sku").await);
        assert!(migrator.rollback(0).await.unwrap().is_empty());
    })
    .await;
}

/// ADR 0339: no PostgreSQL, uma migration que espera um lock além de `with_lock_timeout`
/// desiste com `RORS-DB-040`, é desfeita e roda de novo quando a tabela fica livre. Sem o
/// prazo, o `ALTER TABLE` esperaria a transação da aplicação para sempre.
#[tokio::test]
async fn a_migration_waiting_for_a_lock_gives_up_after_the_lock_timeout() {
    let Some(pg) = postgres("lock_timeout").await else {
        eprintln!("PostgreSQL pulado em `lock_timeout`: defina RORS_TEST_POSTGRES_URL para rodar");
        return;
    };
    let db = pg.db.clone();
    Migrator::with_migrations(db.clone(), [BASE[0], BASE[1]]).unwrap().migrate().await.unwrap();
    let migrator =
        Migrator::with_migrations(db.clone(), BASE).unwrap().with_lock_timeout(std::time::Duration::from_millis(300));

    // Uma transação da aplicação lendo `products` segura o lock que o `ALTER TABLE` precisa.
    let mut holder = db.as_postgres().unwrap().begin().await.unwrap();
    sqlx::query("SELECT COUNT(*) FROM products").execute(&mut *holder).await.unwrap();
    let started = std::time::Instant::now();
    let result = migrator.migrate().await;
    let elapsed = started.elapsed();
    // Solta a tabela antes de conferir: uma asserção que falhe não deixa o lock preso, e o
    // schema de teste ainda é apagado.
    holder.rollback().await.unwrap();
    let err = result.unwrap_err().to_string();
    assert!(err.starts_with("[RORS-DB-040]") && err.contains("add_sku") && err.contains("300ms"), "{err}");
    assert!(elapsed < std::time::Duration::from_secs(5), "desistiu no prazo: {elapsed:?}");
    assert_eq!(states(&migrator.status().await.unwrap()).last(), Some(&(20261205120000, MigrationState::Pending)));
    assert!(!columns(&db, "products").await.contains(&"sku".to_owned()), "desfeita");

    // Livre a tabela, a mesma migration passa.
    assert_eq!(migrator.migrate().await.unwrap().len(), 1);
    assert!(columns(&db, "products").await.contains(&"sku".to_owned()));
    db.close().await;
}

fn create_reviews(m: &mut Migration) {
    m.create_table("reviews", |t| {
        t.references("product_id", "products").index();
        t.string("code").unique().index();
        t.integer("stars");
    });
}

fn add_review_author(m: &mut Migration) {
    m.alter_table("reviews", |t| {
        t.string("author").nullable().index();
    });
}

#[tokio::test]
async fn a_column_index_is_created_with_the_column_and_dropped_before_it_on_rollback() {
    both("column_index", |db| async move {
        let migrations = [
            def(20261205100000, "create_categories", create_categories),
            def(20261205110000, "create_products", create_products),
            def(20261205130000, "create_reviews", create_reviews),
            def(20261205140000, "add_review_author", add_review_author),
        ];
        let migrator = Migrator::with_migrations(db.clone(), migrations).unwrap();
        migrator.migrate().await.unwrap();
        assert!(index_exists(&db, "idx_reviews_product_id").await);
        assert!(index_exists(&db, "idx_reviews_author").await);
        assert!(!index_exists(&db, "idx_reviews_code").await, "a coluna `unique` já tem o próprio índice");

        // O SQLite não apaga uma coluna com índice: o rollback apaga o índice antes.
        migrator.rollback(1).await.unwrap();
        assert!(!index_exists(&db, "idx_reviews_author").await);
        assert_eq!(columns(&db, "reviews").await, ["id", "product_id", "code", "stars"]);
        migrator.rollback(1).await.unwrap();
        assert!(!table_exists(&db, "reviews").await);
        assert!(!index_exists(&db, "idx_reviews_product_id").await);
    })
    .await;
}

#[tokio::test]
async fn failing_migration_is_rolled_back_and_not_recorded() {
    both("failing", |db| async move {
        let migrations = [BASE[0], def(20261205130000, "broken", broken)];
        let migrator = Migrator::with_migrations(db.clone(), migrations).unwrap();

        let err = migrator.migrate().await.unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-007]") && err.contains("20261205130000_broken"), "{err}");
        // a anterior ficou; a que falhou foi desfeita por inteiro (inclusive o CREATE TABLE)
        assert!(table_exists(&db, "categories").await);
        assert!(!table_exists(&db, "half_done").await);
        let status = migrator.status().await.unwrap();
        assert_eq!(
            states(&status),
            [(20261205100000, MigrationState::Applied), (20261205130000, MigrationState::Pending)]
        );
    })
    .await;
}

#[tokio::test]
async fn invalid_definition_is_rejected_before_touching_the_database() {
    both("invalid", |db| async move {
        let migrations = [BASE[0], def(20261205130000, "invalid_name", invalid_name)];
        let migrator = Migrator::with_migrations(db.clone(), migrations).unwrap();
        let err = migrator.migrate().await.unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-009]") && err.contains("Invalid-Name"), "{err}");
        assert!(!table_exists(&db, "categories").await, "nada do lote deveria ter sido aplicado");
    })
    .await;
}

#[tokio::test]
async fn applied_migrations_missing_from_code_block_migrate_and_rollback() {
    both("missing", |db| async move {
        Migrator::with_migrations(db.clone(), BASE).unwrap().migrate().await.unwrap();

        let older = Migrator::with_migrations(db.clone(), [BASE[0], BASE[1]]).unwrap();
        let status = older.status().await.unwrap();
        assert_eq!(
            status.last().map(|m| (m.version, m.state)),
            Some((20261205120000, MigrationState::MissingFromCode))
        );

        let err = older.migrate().await.unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-008]") && err.contains("20261205120000"), "{err}");
        let err = older.rollback(1).await.unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-008]"), "{err}");
    })
    .await;
}

#[tokio::test]
async fn transaction_is_rolled_back_when_dropped() {
    both("tx", |db| async move {
        Migrator::with_migrations(db.clone(), [BASE[0]]).unwrap().migrate().await.unwrap();
        let count = |db: Db| async move {
            match db.dialect() {
                Dialect::Sqlite => sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM categories")
                    .fetch_one(db.as_sqlite().unwrap())
                    .await
                    .unwrap(),
                _ => sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM categories")
                    .fetch_one(db.as_postgres().unwrap())
                    .await
                    .unwrap(),
            }
        };

        for commit in [false, true] {
            let mut tx = db.begin().await.unwrap();
            match db.dialect() {
                Dialect::Sqlite => {
                    sqlx::query("INSERT INTO categories (name) VALUES (?)")
                        .bind(format!("c{commit}"))
                        .execute(&mut **tx.as_sqlite().unwrap())
                        .await
                        .unwrap();
                }
                _ => {
                    sqlx::query("INSERT INTO categories (name) VALUES ($1)")
                        .bind(format!("c{commit}"))
                        .execute(&mut **tx.as_postgres().unwrap())
                        .await
                        .unwrap();
                }
            }
            if commit {
                tx.commit().await.unwrap();
            } else {
                drop(tx);
            }
        }
        assert_eq!(count(db.clone()).await, 1);
    })
    .await;
}

#[tokio::test]
async fn ping_reports_unreachable_database_without_the_password() {
    let lite = sqlite().await;
    lite.db.ping().await.unwrap();

    // porta 1: conexão recusada rapidamente
    let section = DatabaseSection {
        url: "postgres://app:s3nh4@127.0.0.1:1/loja".into(),
        pool: rors_core::PoolSection { acquire_timeout: rors_core::HumanDuration::from_secs(2), ..Default::default() },
        ..Default::default()
    };
    let db = Db::connect_lazy(&section, Path::new(".")).unwrap();
    assert_eq!(format!("{db:?}"), "Db { dialect: Postgres, url: \"postgres://app:****@127.0.0.1:1/loja\" }");
    let err = db.ping().await.unwrap_err().to_string();
    assert!(err.starts_with("[RORS-DB-003]") && !err.contains("s3nh4"), "{err}");
}

#[test]
fn duplicate_versions_are_rejected() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let lite = sqlite().await;
        let dup = def(20261205100000, "other", create_products);
        let err = Migrator::with_migrations(lite.db.clone(), [BASE[0], dup]).unwrap_err().to_string();
        assert!(
            err.starts_with("[RORS-DB-004]") && err.contains("create_categories") && err.contains("other"),
            "{err}"
        );

        let bad = def(20261340100000, "x", create_products);
        let err = Migrator::with_migrations(lite.db.clone(), [bad]).unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-005]"), "{err}");
    });
}
