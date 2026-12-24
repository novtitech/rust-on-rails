//! Contrato do cache (ADR 0462): `.cache()` no boot, `ctx.cache()` nas actions e as recusas de
//! configuração que impedem a aplicação de subir; o serviço `database` (ADR 0463), compartilhado
//! entre as instâncias pela tabela `rors_cache`.

#![expect(clippy::expect_used, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rors::prelude::*;
use rors::record::DatabaseAdmin;
use rors::testing::TestApp;

/// Quantas vezes o cálculo "caro" rodou.
static COMPUTED: AtomicU64 = AtomicU64::new(0);

/// Um total calculado uma vez e servido do cache por um minuto.
#[action(GET "/cache-test/total", name = "cache_test.total")]
pub async fn total(ctx: Ctx) -> Result<String> {
    let total: u64 = ctx
        .cache()
        .fetch("cache-test:total", Duration::from_secs(60), || async {
            Ok::<_, AppError>(COMPUTED.fetch_add(1, Ordering::SeqCst) + 100)
        })
        .await?;
    Ok(total.to_string())
}

#[tokio::test]
async fn the_cache_serves_the_computed_value_to_the_next_requests() {
    let app = TestApp::new(hello::app().cache());
    let first = app.get("/cache-test/total").await.assert_status(rors::axum::http::StatusCode::OK).text();
    let second = app.get("/cache-test/total").await.text();
    assert_eq!(first, second, "o segundo vem do cache");
    assert_eq!(COMPUTED.load(Ordering::SeqCst), 1);

    let cache = app.ctx().cache();
    assert_eq!(cache.get::<u64>("cache-test:total").await.expect("lê"), Some(100));
    assert!(cache.delete("cache-test:total").await.expect("apaga"));
    assert_eq!(app.get("/cache-test/total").await.text(), "101", "sem o valor, calcula de novo");
}

/// Quantas vezes o cálculo lento rodou.
static SLOW: AtomicU64 = AtomicU64::new(0);

/// Um cálculo que demora, para as requisições simultâneas chegarem durante ele.
#[action(GET "/cache-test/slow", name = "cache_test.slow")]
pub async fn slow(ctx: Ctx) -> Result<String> {
    let total: u64 = ctx
        .cache()
        .fetch("cache-test:slow", Duration::from_secs(60), || async {
            let run = SLOW.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(200)).await;
            Ok::<_, AppError>(run + 500)
        })
        .await?;
    Ok(total.to_string())
}

#[tokio::test]
async fn simultaneous_requests_compute_the_cached_value_once() {
    let app = TestApp::new(hello::app().cache());
    let (a, b, c, d) = tokio::join!(
        app.get("/cache-test/slow"),
        app.get("/cache-test/slow"),
        app.get("/cache-test/slow"),
        app.get("/cache-test/slow"),
    );
    let bodies = [a.text(), b.text(), c.text(), d.text()];
    assert!(bodies.iter().all(|body| body == "500"), "{bodies:?}");
    assert_eq!(SLOW.load(Ordering::SeqCst), 1, "as outras esperaram o primeiro cálculo");
}

#[tokio::test]
async fn an_invalid_cache_section_stops_the_boot() {
    let err = hello::app().cache().set("cache.store", "redis").env("test").build().expect_err("boot recusado");
    let text = err.to_string();
    assert!(text.contains("RORS-CACHE-001") && text.contains("use `memory`, `database` ou `null`"), "{text}");
    let err = hello::app().cache().set("cache.max_entries", 0).env("test").build().expect_err("boot recusado");
    assert!(err.to_string().contains("cache.max_entries"), "{err}");
}

/// Uma instância do app no banco SQLite `url`, com o cache no banco e, se `migrate`, as
/// migrations aplicadas.
async fn instance(url: &str, migrate: bool) -> TestApp {
    instance_with(url, migrate, 10_000).await
}

/// Como [`instance`], com `cache.max_entries`.
async fn instance_with(url: &str, migrate: bool, max_entries: i64) -> TestApp {
    let builder = hello::app().set("database.url", url).set("cache.store", "database");
    let app = TestApp::new(builder.set("cache.max_entries", max_entries).cache());
    if migrate {
        let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração");
        admin.migrate().await.expect("migrations do exemplo aplicam");
    }
    app
}

fn sqlite_url(dir: &tempfile::TempDir) -> String {
    format!("sqlite://{}?mode=rwc", dir.path().join("app.sqlite3").display())
}

const METRICS_TOKEN: &str = "token-de-teste-com-mais-de-32-caracteres";

/// O valor de uma série do `/metrics`, ou 0 se ela ainda não aparece.
async fn metric(app: &TestApp, series: &str) -> f64 {
    let req = rors::axum::http::Request::builder()
        .uri("/metrics")
        .header("authorization", format!("Bearer {METRICS_TOKEN}"))
        .body(rors::axum::body::Body::empty())
        .expect("requisição");
    let text = app.request(req).await.text();
    text.lines()
        .find_map(|line| line.strip_prefix(series).map(str::trim))
        .map_or(0.0, |value| value.parse().expect("número"))
}

async fn rows(app: &TestApp) -> i64 {
    rors::sql!("SELECT COUNT(*) FROM rors_cache").fetch_scalar::<i64>(&app.ctx().db()).await.expect("conta")
}

#[tokio::test]
async fn the_database_cache_is_shared_between_instances() {
    let dir = tempfile::tempdir().expect("diretório temporário");
    shared_between_instances(&sqlite_url(&dir)).await;
}

#[tokio::test]
async fn an_expired_database_value_is_gone_and_leaves_the_table_on_later_writes() {
    let dir = tempfile::tempdir().expect("diretório temporário");
    expired_values(&sqlite_url(&dir)).await;
}

/// O mesmo contrato no PostgreSQL, com `RORS_TEST_POSTGRES_URL` (um schema descartável).
#[tokio::test]
async fn the_database_cache_works_on_postgres() {
    let Some(base) = std::env::var("RORS_TEST_POSTGRES_URL").ok().filter(|u| !u.is_empty()) else {
        assert!(
            std::env::var_os("RORS_TEST_REQUIRE_POSTGRES").is_none(),
            "RORS_TEST_REQUIRE_POSTGRES está definida, mas RORS_TEST_POSTGRES_URL não"
        );
        return;
    };
    let schema = Schema::create(&base).await;
    shared_between_instances(&schema.url).await;
    let other = Schema::create(&base).await;
    expired_values(&other.url).await;
    let capped = Schema::create(&base).await;
    capped_by_max_entries(&capped.url).await;
}

#[tokio::test]
async fn the_database_cache_keeps_at_most_max_entries_after_a_purge() {
    let dir = tempfile::tempdir().expect("diretório temporário");
    capped_by_max_entries(&sqlite_url(&dir)).await;
}

async fn capped_by_max_entries(url: &str) {
    let app = instance_with(url, true, 3).await;
    let cache = app.ctx().cache();
    // Prazos crescentes: os que vencem por último são os três últimos.
    for n in 0..255_u64 {
        cache.put(&format!("chave:{n}"), &n, Duration::from_secs(60 + n)).await.expect("guarda");
    }
    assert_eq!(rows(&app).await, 255, "entre uma purga e outra, a tabela passa do limite");
    cache.put("chave:255", &255_u64, Duration::from_secs(60 + 255)).await.expect("guarda");
    assert_eq!(rows(&app).await, 3, "a 256ª gravação deixa só `cache.max_entries`");
    for n in 0..253 {
        assert_eq!(cache.get::<u64>(&format!("chave:{n}")).await.expect("lê"), None, "chave:{n}");
    }
    for n in 253..256_u64 {
        assert_eq!(cache.get::<u64>(&format!("chave:{n}")).await.expect("lê"), Some(n));
    }
}

async fn shared_between_instances(url: &str) {
    let (first, second) = (instance(url, true).await, instance(url, false).await);
    let computed = AtomicU64::new(0);
    let compute = || async { Ok::<_, AppError>(computed.fetch_add(1, Ordering::SeqCst) + 7) };

    let minute = Duration::from_secs(60);
    assert_eq!(first.ctx().cache().fetch("compartilhado", minute, compute).await.expect("calcula"), 7);
    // A outra instância lê o valor guardado pela primeira, sem calcular.
    assert_eq!(second.ctx().cache().fetch("compartilhado", minute, compute).await.expect("lê"), 7);
    assert_eq!(computed.load(Ordering::SeqCst), 1);
    assert_eq!(rows(&first).await, 1);

    // Guardar de novo substitui a linha; apagar numa instância vale para a outra.
    second.ctx().cache().put("compartilhado", &8_u64, minute).await.expect("guarda");
    assert_eq!(first.ctx().cache().get::<u64>("compartilhado").await.expect("lê"), Some(8));
    assert_eq!(rows(&first).await, 1);
    assert!(second.ctx().cache().delete("compartilhado").await.expect("apaga"));
    assert_eq!(first.ctx().cache().get::<u64>("compartilhado").await.expect("lê"), None);
    assert!(!first.ctx().cache().delete("compartilhado").await.expect("apaga"), "já não havia valor");

    // O valor guardado é o JSON, e um tipo diferente é recusado no `get`.
    first.ctx().cache().put("lista", &vec!["a", "b"], minute).await.expect("guarda");
    let json: String = rors::sql!("SELECT value FROM rors_cache WHERE cache_key = 'lista'")
        .fetch_scalar(&first.ctx().db())
        .await
        .expect("lê a linha");
    assert_eq!(json, r#"["a","b"]"#);
    let err = second.ctx().cache().get::<u64>("lista").await.expect_err("tipo errado");
    assert!(err.to_string().contains("RORS-CACHE-004"), "{err}");
}

async fn expired_values(url: &str) {
    let app = instance(url, true).await;
    let cache = app.ctx().cache();
    // Um valor que venceu em 1970, como se gravado há muito por outra instância.
    rors::sql!("INSERT INTO rors_cache (cache_key, value, expires_at) VALUES ('velho', '1', 1)")
        .execute(&app.ctx().db())
        .await
        .expect("insere");
    assert_eq!(cache.get::<u64>("velho").await.expect("lê"), None, "vencido não é lido");
    assert!(!cache.delete("velho").await.expect("apaga"), "vencido não conta como apagado");

    rors::sql!("INSERT INTO rors_cache (cache_key, value, expires_at) VALUES ('velho', '1', 1)")
        .execute(&app.ctx().db())
        .await
        .expect("insere");
    let fresh = cache.fetch("velho", Duration::from_secs(60), || async { Ok::<_, AppError>(2_u64) }).await;
    assert_eq!(fresh.expect("recalcula"), 2, "vencido é calculado de novo e trocado");

    rors::sql!("INSERT INTO rors_cache (cache_key, value, expires_at) VALUES ('esquecido', '1', 1)")
        .execute(&app.ctx().db())
        .await
        .expect("insere");
    // A cada 256 gravações, os vencidos saem da tabela: o `fetch` acima foi a primeira.
    for n in 0..254 {
        cache.put(&format!("chave:{n}"), &n, Duration::from_secs(60)).await.expect("guarda");
    }
    let expired = || async {
        rors::sql!("SELECT COUNT(*) FROM rors_cache WHERE cache_key = 'esquecido'")
            .fetch_scalar::<i64>(&app.ctx().db())
            .await
            .expect("conta")
    };
    assert_eq!(expired().await, 1, "ainda não chegou a 256 gravações");
    cache.put("chave:254", &254, Duration::from_secs(60)).await.expect("guarda");
    assert_eq!(expired().await, 0, "a 256ª gravação tira os vencidos");
    assert_eq!(rows(&app).await, 256, "os válidos ficam: `velho` e as 255 chaves");
}

#[tokio::test]
async fn the_database_cache_without_its_table_fails_but_fetch_still_answers() {
    let dir = tempfile::tempdir().expect("diretório temporário");
    let app = instance(&sqlite_url(&dir), false).await;
    let cache = app.ctx().cache();
    let err = cache.get::<u64>("sem-tabela").await.expect_err("sem a tabela");
    assert!(err.to_string().contains("RORS-CACHE-006") && err.to_string().contains("ler"), "{err}");
    let err = cache.put("sem-tabela", &1_u64, Duration::from_secs(60)).await.expect_err("sem a tabela");
    assert!(err.to_string().contains("RORS-CACHE-006") && err.to_string().contains("guardar"), "{err}");
    assert!(std::error::Error::source(&err).is_some(), "o erro do banco fica como causa");

    // O `fetch` calcula e devolve: o cache fora do ar não derruba a página.
    let value = cache.fetch("sem-tabela", Duration::from_secs(60), || async { Ok::<_, AppError>(3_u64) }).await;
    assert_eq!(value.expect("calcula"), 3);
}

/// ADR 0479: com o banco travado, cada operação desiste em `cache.timeout`, e o `fetch`
/// responde com o valor calculado, sem esperar o `busy_timeout` do SQLite (5 s).
#[tokio::test]
async fn a_slow_database_cache_gives_up_after_cache_timeout() {
    let dir = tempfile::tempdir().expect("diretório temporário");
    let builder = hello::app()
        .set("database.url", sqlite_url(&dir).as_str())
        // No journal de reversão, a trava exclusiva segura também as leituras.
        .set("database.sqlite_journal_mode", "delete")
        .set("cache.store", "database")
        .set("cache.timeout", "200ms")
        .set("metrics.token", METRICS_TOKEN);
    let app = TestApp::new(builder.cache());
    let admin = app.ctx().try_get::<dyn DatabaseAdmin>().expect("`.database()` registra a administração");
    admin.migrate().await.expect("migrations do exemplo aplicam");
    let cache = app.ctx().cache();
    cache.put("lento", &1_u64, Duration::from_secs(60)).await.expect("guarda com o banco livre");

    let reads_before = metric(&app, r#"rors_cache_reads_total{result="timeout"}"#).await;
    let writes_before = metric(&app, r#"rors_cache_writes_total{result="timeout"}"#).await;
    let pool = app.ctx().db().as_sqlite().expect("o hello testa em SQLite").clone();
    let mut locker = pool.acquire().await.expect("conexão");
    rors::record::sqlx::raw_sql("BEGIN EXCLUSIVE").execute(&mut *locker).await.expect("trava o arquivo");

    let started = std::time::Instant::now();
    let err = cache.get::<u64>("lento").await.expect_err("o banco travado não responde");
    let text = err.to_string();
    assert!(text.contains("RORS-CACHE-006") && text.contains("não respondeu em 200ms (`cache.timeout`)"), "{text}");
    assert!(text.contains("ler"), "{text}");
    let err = cache.put("lento", &2_u64, Duration::from_secs(60)).await.expect_err("nem grava");
    assert!(err.to_string().contains("não respondeu em 200ms"), "{err}");
    let err = cache.delete("lento").await.expect_err("nem apaga");
    assert!(err.to_string().contains("não respondeu em 200ms"), "{err}");
    let value = cache.fetch("lento", Duration::from_secs(60), || async { Ok::<_, AppError>(5_u64) }).await;
    assert_eq!(value.expect("o `fetch` calcula"), 5);
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(3), "quatro operações em {elapsed:?}: cada uma desiste no prazo");

    rors::record::sqlx::raw_sql("ROLLBACK").execute(&mut *locker).await.expect("solta o arquivo");
    drop(locker);
    // ADR 0480: o `get` e a leitura do `fetch` estouram o prazo; o `put` também, e o `fetch` que
    // não leu não grava.
    let reads = metric(&app, r#"rors_cache_reads_total{result="timeout"}"#).await - reads_before;
    let writes = metric(&app, r#"rors_cache_writes_total{result="timeout"}"#).await - writes_before;
    assert!(reads >= 2.0 && writes >= 1.0, "prazos no `/metrics`: {reads} leituras, {writes} gravações");
    assert_eq!(cache.get::<u64>("lento").await.expect("lê com o banco livre"), Some(1), "nada mudou na trava");
}

#[tokio::test]
async fn the_database_cache_needs_the_database_before_it() {
    // `.cache()` registrado antes de `.database()`: o banco ainda não existe no boot do cache.
    let err = rors::App::builder().cache().database().set("cache.store", "database").env("test").build();
    let text = err.expect_err("boot recusado").to_string();
    assert!(text.contains("RORS-CACHE-001") && text.contains("chame `.database()` antes de `.cache()`"), "{text}");
}

/// Um schema novo no PostgreSQL de testes, apagado ao sair (também quando o teste entra em
/// pânico), para o teste não deixar tabelas no banco.
struct Schema {
    base: String,
    name: String,
    url: String,
}

impl Schema {
    async fn create(base: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("rors_cache_{}_{n}", std::process::id());
        let admin = admin_db(base);
        let sql = format!("DROP SCHEMA IF EXISTS \"{name}\" CASCADE; CREATE SCHEMA \"{name}\"");
        rors::record::sqlx::raw_sql(rors::record::sqlx::AssertSqlSafe(sql))
            .execute(admin.as_postgres().expect("RORS_TEST_POSTGRES_URL é do PostgreSQL"))
            .await
            .expect("cria o schema");
        admin.close().await;
        let separator = if base.contains('?') { '&' } else { '?' };
        let url = format!("{base}{separator}options=-c%20search_path%3D{name}");
        Self { base: base.to_owned(), name, url }
    }
}

fn admin_db(base: &str) -> rors::record::Db {
    let section = rors::config::DatabaseSection { url: base.to_owned(), ..Default::default() };
    rors::record::Db::connect_lazy(&section, std::path::Path::new(".")).expect("conecta ao PostgreSQL de testes")
}

impl Drop for Schema {
    fn drop(&mut self) {
        let (base, name) = (self.base.clone(), self.name.clone());
        // O `Drop` não pode esperar: apaga numa thread com runtime próprio.
        let dropped = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
            rt.block_on(async {
                let admin = admin_db(&base);
                let sql = format!("SET lock_timeout = '5s'; DROP SCHEMA IF EXISTS \"{name}\" CASCADE");
                let done = rors::record::sqlx::raw_sql(rors::record::sqlx::AssertSqlSafe(sql))
                    .execute(admin.as_postgres()?)
                    .await
                    .ok();
                admin.close().await;
                done
            })
        })
        .join();
        if !matches!(dropped, Ok(Some(_))) {
            eprintln!("aviso: o schema de teste `{}` não foi apagado", self.name);
        }
    }
}

#[tokio::test]
async fn a_fetch_whose_read_failed_does_not_write() {
    let dir = tempfile::tempdir().expect("diretório temporário");
    let app = instance(&sqlite_url(&dir), true).await;
    // Um valor que o banco não devolve como texto: a leitura falha, a gravação funcionaria.
    rors::sql!("INSERT INTO rors_cache (cache_key, value, expires_at) VALUES ('binario', X'00FF', 99999999999999)")
        .execute(&app.ctx().db())
        .await
        .expect("insere");
    let err = app.ctx().cache().get::<u64>("binario").await.expect_err("a leitura falha");
    assert!(err.to_string().contains("RORS-CACHE-006"), "{err}");

    let cache = app.ctx().cache();
    let value = cache.fetch("binario", Duration::from_secs(60), || async { Ok::<_, AppError>(4_u64) }).await;
    assert_eq!(value.expect("calcula"), 4);
    let kept = rors::sql!("SELECT COUNT(*) FROM rors_cache WHERE cache_key = 'binario' AND value = '4'")
        .fetch_scalar::<i64>(&app.ctx().db())
        .await
        .expect("conta");
    assert_eq!(kept, 0, "o `fetch` que não leu não grava");
}
