//! Os contadores do cache no `/metrics` (ADR 0480). Fica num binário de teste próprio: os
//! contadores são do processo, e outro teste em paralelo mudaria as contas.

#![expect(clippy::unwrap_used, reason = "teste")]

use std::time::Duration;

use rors_cache::Cache;
use rors_core::cache_metrics::{CacheStats, snapshot};
use rors_core::config::ConfigLoader;

const MINUTE: Duration = Duration::from_secs(60);

fn config(dir: &tempfile::TempDir, vars: Vec<(&str, &str)>) -> rors_core::Config {
    ConfigLoader::new(dir.path()).env("test").env_vars(vars).load().unwrap()
}

/// A diferença entre dois instantes, na ordem dos campos.
fn delta(before: CacheStats, after: CacheStats) -> [u64; 7] {
    [
        after.hits - before.hits,
        after.misses - before.misses,
        after.read_errors - before.read_errors,
        after.read_timeouts - before.read_timeouts,
        after.stored - before.stored,
        after.write_errors - before.write_errors,
        after.write_timeouts - before.write_timeouts,
    ]
}

#[tokio::test]
async fn reads_and_writes_are_counted_by_result() {
    let dir = tempfile::tempdir().unwrap();
    let memory = Cache::from_config(&config(&dir, vec![])).unwrap();
    let before = snapshot();
    memory.put("a", &1_u8, MINUTE).await.unwrap();
    assert_eq!(memory.get::<u8>("a").await.unwrap(), Some(1));
    assert_eq!(memory.get::<u8>("b").await.unwrap(), None);
    // Calcula (falta) e guarda; a segunda chamada acerta.
    assert_eq!(memory.fetch("c", MINUTE, || async { Ok::<_, rors_cache::CacheError>(3_u8) }).await.unwrap(), 3);
    assert_eq!(memory.fetch("c", MINUTE, || async { Ok::<_, rors_cache::CacheError>(4_u8) }).await.unwrap(), 3);
    // Um prazo zero não guarda nada, e não conta como gravação.
    memory.put("d", &1_u8, Duration::ZERO).await.unwrap();
    assert_eq!(delta(before, snapshot()), [2, 2, 0, 0, 2, 0, 0], "acertos, faltas e gravações do `memory`");

    let null = Cache::from_config(&config(&dir, vec![("RORS__CACHE__STORE", "null")])).unwrap();
    let before = snapshot();
    null.put("a", &1_u8, MINUTE).await.unwrap();
    assert_eq!(null.get::<u8>("a").await.unwrap(), None);
    assert_eq!(delta(before, snapshot()), [0, 1, 0, 0, 0, 0, 0], "o `null` não guarda: só faltas");

    database_failures(&dir).await;
}

/// O banco sem a tabela `rors_cache`: leituras e gravações falham e contam como erro.
#[cfg(feature = "sqlite")]
async fn database_failures(dir: &tempfile::TempDir) {
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("cache.sqlite3").display());
    let config = config(dir, vec![("RORS__DATABASE__URL", url.as_str()), ("RORS__CACHE__STORE", "database")]);
    let db = rors_record::Db::from_config(&config).unwrap();
    let cache = Cache::with_database(&config, db).unwrap();
    let before = snapshot();
    assert!(cache.get::<u8>("a").await.is_err());
    assert!(cache.put("a", &1_u8, MINUTE).await.is_err());
    assert!(cache.delete("a").await.is_err(), "o `delete` falha, mas não conta");
    assert_eq!(delta(before, snapshot()), [0, 0, 1, 0, 0, 1, 0], "um erro de leitura e um de gravação");
}

#[cfg(not(feature = "sqlite"))]
async fn database_failures(_dir: &tempfile::TempDir) {}
