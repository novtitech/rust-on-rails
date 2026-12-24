use rors_core::config::ConfigLoader;

use super::*;

/// O cache de um projeto vazio, com as variáveis dadas (`RORS__CACHE__…`).
fn cache(vars: Vec<(&str, &str)>) -> Result<Cache, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let config = ConfigLoader::new(dir.path()).env("test").env_vars(vars).load().map_err(|e| e.to_string())?;
    Cache::from_config(&config).map_err(|e| e.to_string())
}

const MINUTE: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq, Serialize, serde::Deserialize)]
struct Summary {
    total: u64,
    names: Vec<String>,
}

#[tokio::test(start_paused = true)]
async fn values_round_trip_as_json_until_they_expire() {
    let cache = cache(vec![]).unwrap();
    let summary = Summary { total: 3, names: vec!["ana".into(), "bia".into()] };
    cache.put("resumo:1", &summary, MINUTE).await.unwrap();
    assert_eq!(cache.get::<Summary>("resumo:1").await.unwrap(), Some(summary));
    assert_eq!(cache.get::<Summary>("resumo:2").await.unwrap(), None);

    tokio::time::advance(MINUTE - Duration::from_millis(1)).await;
    assert!(cache.get::<Summary>("resumo:1").await.unwrap().is_some(), "ainda no prazo");
    tokio::time::advance(Duration::from_millis(1)).await;
    assert_eq!(cache.get::<Summary>("resumo:1").await.unwrap(), None, "venceu");
    cache.put("vencido", &1_u8, MINUTE).await.unwrap();
    tokio::time::advance(MINUTE).await;
    assert!(!cache.delete("vencido").await.unwrap(), "o vencido não conta como apagado");

    cache.put("contador", &7_u32, MINUTE).await.unwrap();
    assert!(cache.delete("contador").await.unwrap());
    assert_eq!(cache.get::<u32>("contador").await.unwrap(), None);
    // Um prazo zero não guarda nada.
    cache.put("efemero", &1_u32, Duration::ZERO).await.unwrap();
    assert_eq!(cache.get::<u32>("efemero").await.unwrap(), None);
}

#[tokio::test(start_paused = true)]
async fn fetch_computes_once_and_serves_the_stored_value_until_it_expires() {
    let cache = cache(vec![]).unwrap();
    let calls = std::sync::atomic::AtomicU32::new(0);
    let compute = || async {
        let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        Ok::<_, CacheError>(n * 10)
    };
    assert_eq!(cache.fetch("caro", MINUTE, compute).await.unwrap(), 10);
    assert_eq!(cache.fetch("caro", MINUTE, compute).await.unwrap(), 10, "o segundo vem do cache");
    tokio::time::advance(MINUTE).await;
    assert_eq!(cache.fetch("caro", MINUTE, compute).await.unwrap(), 20, "vencido, calcula de novo");

    // Um erro do cálculo não guarda nada e volta para quem chamou.
    let failed = cache.fetch("falha", MINUTE, || async { Err::<u32, _>(CacheError::Decode { key: "x".into() }) }).await;
    assert!(failed.is_err());
    assert_eq!(cache.get::<u32>("falha").await.unwrap(), None);

    // Um valor de outro tipo (o formato mudou num deploy) é calculado de novo e trocado.
    cache.put("formato", &"texto antigo", MINUTE).await.unwrap();
    let err = cache.get::<u32>("formato").await.unwrap_err().to_string();
    assert!(err.contains("RORS-CACHE-004") && err.contains("formato"), "{err}");
    assert_eq!(cache.fetch("formato", MINUTE, || async { Ok::<_, CacheError>(5_u32) }).await.unwrap(), 5);
    assert_eq!(cache.get::<u32>("formato").await.unwrap(), Some(5));
}

#[tokio::test(start_paused = true)]
async fn a_full_memory_store_drops_the_expired_and_then_the_soonest_to_expire() {
    let cache = cache(vec![("RORS__CACHE__MAX_ENTRIES", "3")]).unwrap();
    cache.put("curto", &1_u8, MINUTE).await.unwrap();
    cache.put("medio", &2_u8, 2 * MINUTE).await.unwrap();
    cache.put("longo", &3_u8, 3 * MINUTE).await.unwrap();
    cache.put("novo", &4_u8, 10 * MINUTE).await.unwrap();
    assert_eq!(cache.get::<u8>("curto").await.unwrap(), None, "o que venceria antes saiu");
    for key in ["medio", "longo", "novo"] {
        assert!(cache.get::<u8>(key).await.unwrap().is_some(), "{key}");
    }
    // Trocar um valor não conta como mais um.
    cache.put("novo", &5_u8, 10 * MINUTE).await.unwrap();
    assert!(cache.get::<u8>("medio").await.unwrap().is_some());
    // Vencidos saem antes dos válidos.
    tokio::time::advance(2 * MINUTE).await;
    cache.put("outro", &6_u8, MINUTE).await.unwrap();
    for (key, kept) in [("medio", false), ("longo", true), ("novo", true), ("outro", true)] {
        assert_eq!(cache.get::<u8>(key).await.unwrap().is_some(), kept, "{key}");
    }
}

#[tokio::test]
async fn keys_and_values_are_checked_at_the_border() {
    let cache = cache(vec![("RORS__CACHE__MAX_VALUE_BYTES", "16")]).unwrap();
    for bad in ["", "linha\nquebrada", &"x".repeat(MAX_KEY_BYTES + 1)] {
        let err = cache.get::<u8>(bad).await.unwrap_err().to_string();
        assert!(err.contains("RORS-CACHE-002"), "{bad:?}: {err}");
        assert!(cache.put(bad, &1_u8, MINUTE).await.is_err());
        assert!(cache.delete(bad).await.is_err());
        let fetched = cache.fetch(bad, MINUTE, || async { Ok::<_, CacheError>(1_u8) }).await;
        assert!(fetched.is_err(), "{bad:?}");
    }
    assert!(cache.get::<u8>(&"x".repeat(MAX_KEY_BYTES)).await.is_ok(), "250 bytes cabem");

    let big = "x".repeat(32);
    let err = cache.put("grande", &big, MINUTE).await.unwrap_err().to_string();
    assert!(err.contains("RORS-CACHE-003") && err.contains("cache.max_value_bytes"), "{err}");
    // O `fetch` devolve o valor grande sem guardá-lo.
    let fetched = cache.fetch("grande", MINUTE, || async { Ok::<_, CacheError>(big.clone()) }).await.unwrap();
    assert_eq!(fetched, big);
    assert_eq!(cache.get::<String>("grande").await.unwrap(), None);
    let err = cache.put("mapa", &std::collections::HashMap::from([((1, 2), 3)]), MINUTE).await.unwrap_err();
    assert!(err.to_string().contains("não vira JSON"), "{err}");
}

#[tokio::test]
async fn the_null_store_keeps_nothing_and_fetch_always_computes() {
    let cache = cache(vec![("RORS__CACHE__STORE", "null")]).unwrap();
    cache.put("a", &1_u8, MINUTE).await.unwrap();
    assert_eq!(cache.get::<u8>("a").await.unwrap(), None);
    assert!(!cache.delete("a").await.unwrap());
    let n = std::sync::atomic::AtomicU8::new(0);
    for expected in 1..=2 {
        let got = cache
            .fetch("a", MINUTE, || async {
                Ok::<_, CacheError>(n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1)
            })
            .await
            .unwrap();
        assert_eq!(got, expected);
    }
    assert!(format!("{cache:?}").contains("null"));
}

#[test]
fn an_invalid_cache_section_stops_the_boot() {
    for (vars, expected) in [
        (vec![("RORS__CACHE__STORE", "redis")], "use `memory`, `database` ou `null`"),
        (vec![("RORS__CACHE__STORE", "database")], "chame `.database()` antes de `.cache()`"),
        (vec![("RORS__CACHE__MAX_ENTRIES", "0")], "cache.max_entries = 0"),
        (vec![("RORS__CACHE__MAX_ENTRIES", "10000001")], "cache.max_entries"),
        (vec![("RORS__CACHE__MAX_VALUE_BYTES", "0")], "cache.max_value_bytes = 0"),
        (vec![("RORS__CACHE__MAX_VALUE_BYTES", "67108865")], "64 MiB"),
    ] {
        let err = cache(vars).unwrap_err();
        assert!(err.contains("RORS-CACHE-001") && err.contains(expected), "{err}");
    }
    assert!(cache(vec![("RORS__CACHE__MAX_VALUE_BYTES", "67108864")]).is_ok());
}
