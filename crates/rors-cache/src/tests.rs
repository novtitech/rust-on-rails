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

/// ADR 0477: dentro de um escopo de tenant, a mesma chave guarda um valor por tenant, e um
/// tenant não lê, não calcula com nem apaga o valor de outro. Sem escopo, ou em
/// `across_tenants`, a chave é a da aplicação.
#[tokio::test]
async fn each_tenant_has_its_own_keys() {
    use rors_core::tenant::{across_tenants, with_tenant};
    let cache = cache(vec![]).unwrap();
    with_tenant(1_i64, cache.put("painel", &"do tenant 1", MINUTE)).await.unwrap();
    with_tenant(2_i64, cache.put("painel", &"do tenant 2", MINUTE)).await.unwrap();
    cache.put("painel", &"da aplicação", MINUTE).await.unwrap();

    assert_eq!(with_tenant(1_i64, cache.get::<String>("painel")).await.unwrap().as_deref(), Some("do tenant 1"));
    assert_eq!(with_tenant(2_i64, cache.get::<String>("painel")).await.unwrap().as_deref(), Some("do tenant 2"));
    assert_eq!(cache.get::<String>("painel").await.unwrap().as_deref(), Some("da aplicação"));
    assert_eq!(across_tenants(cache.get::<String>("painel")).await.unwrap().as_deref(), Some("da aplicação"));

    let computed = with_tenant(3_i64, cache.fetch("painel", MINUTE, || async { Ok::<_, CacheError>(3_u8) })).await;
    assert_eq!(computed.unwrap(), 3, "o tenant 3 calcula o dele, sem ler o de outro");

    assert!(with_tenant(1_i64, cache.delete("painel")).await.unwrap());
    assert_eq!(with_tenant(1_i64, cache.get::<String>("painel")).await.unwrap(), None);
    assert_eq!(with_tenant(2_i64, cache.get::<String>("painel")).await.unwrap().as_deref(), Some("do tenant 2"));

    // O prefixo é reservado: a chave global `tenant:2:painel` seria a `painel` do tenant 2.
    let err = cache.get::<String>("tenant:2:painel").await.unwrap_err().to_string();
    assert!(err.contains("RORS-CACHE-002") && err.contains("reservado"), "{err}");
    // O limite vale para a chave com o prefixo.
    let long = "x".repeat(MAX_KEY_BYTES - 5);
    assert!(cache.get::<u8>(&long).await.is_ok(), "sem escopo, a chave cabe");
    let err = with_tenant(7_i64, cache.get::<u8>(&long)).await.unwrap_err().to_string();
    assert!(err.contains("RORS-CACHE-002") && err.contains("tenant:7:"), "{err}");

    let shared = cache_shared();
    with_tenant(1_i64, shared.put("painel", &1_u8, MINUTE)).await.unwrap();
    assert_eq!(with_tenant(2_i64, shared.get::<u8>("painel")).await.unwrap(), Some(1), "desligado, a chave é uma só");
    assert!(shared.get::<u8>("tenant:2:painel").await.is_ok(), "desligado, o prefixo não é reservado");
}

fn cache_shared() -> Cache {
    cache(vec![("RORS__CACHE__SCOPE_BY_TENANT", "false")]).unwrap()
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
        (vec![("RORS__CACHE__TIMEOUT", "0s")], "`cache.timeout = \"0s\"` precisa ficar entre 1ms e 1m"),
        (vec![("RORS__CACHE__TIMEOUT", "61s")], "cache.timeout"),
    ] {
        let err = cache(vars).unwrap_err();
        assert!(err.contains("RORS-CACHE-001") && err.contains(expected), "{err}");
    }
    assert!(cache(vec![("RORS__CACHE__MAX_VALUE_BYTES", "67108864")]).is_ok());
    assert!(cache(vec![("RORS__CACHE__TIMEOUT", "1ms")]).is_ok());
    assert!(cache(vec![("RORS__CACHE__TIMEOUT", "1m")]).is_ok());
}

/// `n` chamadas ao mesmo tempo do `fetch` de `key`, cada cálculo demorando um segundo; devolve
/// os resultados e quantas vezes o cálculo rodou. O primeiro cálculo falha se `first_fails`.
async fn concurrent_fetches(
    cache: &Arc<Cache>,
    key: &'static str,
    n: usize,
    first_fails: bool,
) -> (Vec<Result<u64, CacheError>>, u64) {
    let computed = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut set = tokio::task::JoinSet::new();
    for _ in 0..n {
        let (cache, computed) = (Arc::clone(cache), Arc::clone(&computed));
        set.spawn(async move {
            cache
                .fetch(key, MINUTE, || async {
                    let run = computed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    if first_fails && run == 0 {
                        return Err(CacheError::Config("o cálculo falhou".into()));
                    }
                    Ok(42)
                })
                .await
        });
    }
    let results = set.join_all().await;
    (results, computed.load(std::sync::atomic::Ordering::SeqCst))
}

#[tokio::test(start_paused = true)]
async fn concurrent_fetches_of_one_key_compute_once() {
    let cache = Arc::new(cache(vec![]).unwrap());
    let start = Instant::now();
    let (results, computed) = concurrent_fetches(&cache, "painel", 8, false).await;
    assert_eq!(computed, 1, "as outras sete esperaram pela primeira");
    assert!(results.iter().all(|r| matches!(r, Ok(42))), "{results:?}");
    assert_eq!(start.elapsed(), Duration::from_secs(1), "ninguém calculou depois da primeira");
    assert_eq!(cache.flights_in_progress(), 0, "a chave sai do mapa quando todas terminam");

    // Chaves diferentes não esperam umas pelas outras.
    let start = Instant::now();
    let (a, b) = tokio::join!(concurrent_fetches(&cache, "a", 2, false), concurrent_fetches(&cache, "b", 2, false));
    assert_eq!((a.1, b.1), (1, 1));
    assert_eq!(start.elapsed(), Duration::from_secs(1));
}

#[tokio::test(start_paused = true)]
async fn when_the_first_fetch_fails_the_others_compute_without_a_queue() {
    let cache = Arc::new(cache(vec![]).unwrap());
    let start = Instant::now();
    let (results, computed) = concurrent_fetches(&cache, "falha", 4, true).await;
    assert_eq!(results.iter().filter(|r| r.is_err()).count(), 1, "só a primeira falha: {results:?}");
    assert_eq!(computed, 4, "sem valor guardado, cada uma das outras calcula");
    assert_eq!(start.elapsed(), Duration::from_secs(2), "as outras calculam juntas, não uma depois da outra");
    assert_eq!(cache.flights_in_progress(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_first_fetch_releases_the_key() {
    let cache = Arc::new(cache(vec![]).unwrap());
    let first = {
        let cache = Arc::clone(&cache);
        tokio::spawn(async move {
            cache
                .fetch("cancelado", MINUTE, || async {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                    Ok::<_, CacheError>(1_u64)
                })
                .await
        })
    };
    tokio::task::yield_now().await;
    assert_eq!(cache.flights_in_progress(), 1, "a primeira está calculando");
    let waiting = {
        let cache = Arc::clone(&cache);
        tokio::spawn(async move { cache.fetch("cancelado", MINUTE, || async { Ok::<_, CacheError>(2_u64) }).await })
    };
    tokio::task::yield_now().await;
    first.abort();
    assert_eq!(waiting.await.unwrap().unwrap(), 2, "a que esperava calcula quando a primeira é cancelada");
    assert!(first.await.unwrap_err().is_cancelled());
    assert_eq!(cache.flights_in_progress(), 0);
}

#[tokio::test(start_paused = true)]
async fn single_flight_can_be_turned_off() {
    let cache = Arc::new(cache(vec![("RORS__CACHE__SINGLE_FLIGHT", "false")]).unwrap());
    let (_, computed) = concurrent_fetches(&cache, "painel", 4, false).await;
    assert_eq!(computed, 4, "desligado, toda chamada sem valor calcula");
    let null = Arc::new(cache_null());
    let start = Instant::now();
    let (_, computed) = concurrent_fetches(&null, "painel", 4, false).await;
    assert_eq!(computed, 4, "o `null` não guarda nada para as outras lerem");
    assert_eq!(start.elapsed(), Duration::from_secs(1), "no `null`, ninguém espera pela primeira");
    assert_eq!(null.flights_in_progress(), 0);
}

fn cache_null() -> Cache {
    cache(vec![("RORS__CACHE__STORE", "null")]).unwrap()
}
