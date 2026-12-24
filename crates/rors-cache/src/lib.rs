//! Cache de valores da aplicação (ADR 0462): `.cache()` no `App::builder()` e `ctx.cache()`.
//!
//! Cada valor é guardado em JSON sob uma chave de texto, com um prazo. O `fetch` é a forma de
//! usar: devolve o valor guardado ou calcula, guarda e devolve.
//!
//! ```no_run
//! # use std::time::Duration;
//! # async fn resumo(cache: &rors_cache::Cache) -> Result<u64, rors_cache::CacheError> {
//! let total = cache
//!     .fetch("produtos:total", Duration::from_secs(60), || async {
//!         Ok::<_, rors_cache::CacheError>(42) // a consulta cara
//!     })
//!     .await?;
//! # Ok(total)
//! # }
//! ```
//!
//! O serviço `memory` guarda na memória do processo: cada instância tem o seu, e reiniciar
//! esvazia. O `null` não guarda nada, para desligar o cache sem mudar o código.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rors_core::{Config, Ctx, Services};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::time::Instant;

/// Maior chave aceita, em bytes.
pub const MAX_KEY_BYTES: usize = 250;

/// Maior prazo de um valor: um prazo maior vale este.
pub const MAX_TTL: Duration = Duration::from_secs(365 * 24 * 60 * 60);

/// Mais valores que `cache.max_entries` aceita.
const MAX_ENTRIES_LIMIT: usize = 10_000_000;

/// Maior valor que `cache.max_value_bytes` aceita: 64 MiB.
const MAX_VALUE_BYTES_LIMIT: usize = 64 * 1024 * 1024;

/// Erro do cache, com o código estável `RORS-CACHE-<NNN>`.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CacheError {
    /// `[cache]` inválida no boot (`RORS-CACHE-001`).
    #[error("[RORS-CACHE-001] {0}")]
    Config(String),
    /// Chave vazia, longa demais ou com caracteres de controle (`RORS-CACHE-002`).
    #[error("[RORS-CACHE-002] chave de cache inválida: {0}")]
    InvalidKey(String),
    /// Valor que não vira JSON, ou maior que `cache.max_value_bytes` (`RORS-CACHE-003`).
    #[error("[RORS-CACHE-003] o valor de `{key}` não pode ser guardado: {reason}")]
    Value { key: String, reason: String },
    /// O valor guardado não corresponde ao tipo pedido (`RORS-CACHE-004`).
    #[error("[RORS-CACHE-004] o valor guardado em `{key}` não é do tipo pedido; use uma chave por tipo")]
    Decode { key: String },
}

/// O cache da aplicação, montado de `[cache]` por `.cache()`.
pub struct Cache {
    store: Store,
    max_value_bytes: usize,
}

enum Store {
    Memory(Mutex<Memory>),
    Null,
}

impl fmt::Debug for Cache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let store = match self.store {
            Store::Memory(_) => "memory",
            Store::Null => "null",
        };
        f.debug_struct("Cache").field("store", &store).field("max_value_bytes", &self.max_value_bytes).finish()
    }
}

impl Cache {
    /// Monta o cache de `[cache]`.
    ///
    /// # Errors
    ///
    /// `RORS-CACHE-001`: `store` desconhecido ou limites fora da faixa.
    pub fn from_config(config: &Config) -> Result<Self, CacheError> {
        let section = &config.framework().cache;
        if !(1..=MAX_ENTRIES_LIMIT).contains(&section.max_entries) {
            return Err(CacheError::Config(format!(
                "`cache.max_entries = {}` precisa ficar entre 1 e {MAX_ENTRIES_LIMIT}",
                section.max_entries
            )));
        }
        if !(1..=MAX_VALUE_BYTES_LIMIT).contains(&section.max_value_bytes) {
            return Err(CacheError::Config(format!(
                "`cache.max_value_bytes = {}` precisa ficar entre 1 e {MAX_VALUE_BYTES_LIMIT} (64 MiB)",
                section.max_value_bytes
            )));
        }
        let store = match section.store.as_str() {
            "memory" => Store::Memory(Mutex::new(Memory::new(section.max_entries))),
            "null" => Store::Null,
            other => {
                return Err(CacheError::Config(format!(
                    "`cache.store = \"{other}\"` não existe; use `memory` ou `null`"
                )));
            }
        };
        Ok(Self { store, max_value_bytes: section.max_value_bytes })
    }

    /// O valor guardado em `key`, se existe e não venceu.
    ///
    /// # Errors
    ///
    /// `RORS-CACHE-002` para uma chave inválida; `RORS-CACHE-004` se o valor guardado não é
    /// do tipo `T`.
    pub async fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, CacheError> {
        check_key(key)?;
        let Some(bytes) = self.read(key) else { return Ok(None) };
        serde_json::from_slice(&bytes).map(Some).map_err(|_| CacheError::Decode { key: key.to_owned() })
    }

    /// Guarda `value` em `key` por `ttl` (até [`MAX_TTL`]), substituindo o que houver. Um prazo
    /// zero não guarda nada.
    ///
    /// # Errors
    ///
    /// `RORS-CACHE-002` para uma chave inválida; `RORS-CACHE-003` se o valor não vira JSON ou
    /// passa de `cache.max_value_bytes`. Nos dois, nada muda no cache.
    pub async fn put<T: Serialize + ?Sized>(&self, key: &str, value: &T, ttl: Duration) -> Result<(), CacheError> {
        check_key(key)?;
        let bytes = self.encode(key, value)?;
        self.write(key, bytes, ttl);
        Ok(())
    }

    /// O valor guardado em `key` ou, se não há (ou é de outro tipo), o de `compute`, que é
    /// guardado por `ttl` e devolvido. Um valor maior que `cache.max_value_bytes` é devolvido
    /// sem ser guardado, e um erro de `compute` não guarda nada.
    ///
    /// Duas chamadas ao mesmo tempo com a mesma chave vazia calculam as duas.
    ///
    /// # Errors
    ///
    /// O erro de `compute`, ou `RORS-CACHE-002` para uma chave inválida.
    pub async fn fetch<T, E, F, Fut>(&self, key: &str, ttl: Duration, compute: F) -> Result<T, E>
    where
        T: Serialize + DeserializeOwned,
        E: From<CacheError>,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, E>>,
    {
        check_key(key)?;
        // Um valor de outro tipo (o formato mudou num deploy) é tratado como ausente e trocado.
        if let Some(value) = self.read(key).and_then(|bytes| serde_json::from_slice(&bytes).ok()) {
            return Ok(value);
        }
        let value = compute().await?;
        if let Ok(bytes) = self.encode(key, &value) {
            self.write(key, bytes, ttl);
        }
        Ok(value)
    }

    /// Tira `key` do cache. Devolve se havia um valor que não tinha vencido.
    ///
    /// # Errors
    ///
    /// `RORS-CACHE-002` para uma chave inválida.
    pub async fn delete(&self, key: &str) -> Result<bool, CacheError> {
        check_key(key)?;
        Ok(match &self.store {
            Store::Memory(memory) => memory.lock().unwrap_or_else(PoisonError::into_inner).remove(key, Instant::now()),
            Store::Null => false,
        })
    }

    fn encode<T: Serialize + ?Sized>(&self, key: &str, value: &T) -> Result<Arc<[u8]>, CacheError> {
        let bytes = serde_json::to_vec(value)
            .map_err(|e| CacheError::Value { key: key.to_owned(), reason: format!("não vira JSON ({e})") })?;
        if bytes.len() > self.max_value_bytes {
            return Err(CacheError::Value {
                key: key.to_owned(),
                reason: format!("{} bytes passam de `cache.max_value_bytes` ({})", bytes.len(), self.max_value_bytes),
            });
        }
        Ok(bytes.into())
    }

    fn read(&self, key: &str) -> Option<Arc<[u8]>> {
        match &self.store {
            Store::Memory(memory) => memory.lock().unwrap_or_else(PoisonError::into_inner).get(key, Instant::now()),
            Store::Null => None,
        }
    }

    fn write(&self, key: &str, bytes: Arc<[u8]>, ttl: Duration) {
        if ttl.is_zero() {
            return;
        }
        if let Store::Memory(memory) = &self.store {
            let now = Instant::now();
            let expires = now.checked_add(ttl.min(MAX_TTL)).unwrap_or(now);
            memory.lock().unwrap_or_else(PoisonError::into_inner).insert(key, bytes, now, expires);
        }
    }
}

/// Confere a chave: de 1 a [`MAX_KEY_BYTES`] bytes, sem caracteres de controle.
fn check_key(key: &str) -> Result<(), CacheError> {
    if key.is_empty() {
        return Err(CacheError::InvalidKey("vazia".to_owned()));
    }
    if key.len() > MAX_KEY_BYTES {
        return Err(CacheError::InvalidKey(format!("{} bytes passam de {MAX_KEY_BYTES}", key.len())));
    }
    if key.chars().any(char::is_control) {
        return Err(CacheError::InvalidKey("tem caracteres de controle".to_owned()));
    }
    Ok(())
}

/// Os valores do serviço `memory`, com um índice por vencimento: cheio, sai primeiro o que
/// venceria antes.
struct Memory {
    entries: HashMap<String, Entry>,
    by_expiry: BTreeSet<(Instant, u64, String)>,
    max_entries: usize,
    next_seq: u64,
}

struct Entry {
    bytes: Arc<[u8]>,
    expires: Instant,
    seq: u64,
}

impl Memory {
    fn new(max_entries: usize) -> Self {
        Self { entries: HashMap::new(), by_expiry: BTreeSet::new(), max_entries, next_seq: 0 }
    }

    fn get(&mut self, key: &str, now: Instant) -> Option<Arc<[u8]>> {
        let entry = self.entries.get(key)?;
        if entry.expires > now {
            return Some(Arc::clone(&entry.bytes));
        }
        self.remove(key, now);
        None
    }

    fn insert(&mut self, key: &str, bytes: Arc<[u8]>, now: Instant, expires: Instant) {
        self.remove(key, now);
        self.purge_expired(now);
        while self.entries.len() >= self.max_entries {
            let Some((_, _, soonest)) = self.by_expiry.pop_first() else { break };
            self.entries.remove(&soonest);
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.by_expiry.insert((expires, seq, key.to_owned()));
        self.entries.insert(key.to_owned(), Entry { bytes, expires, seq });
    }

    /// Tira `key`; devolve se o valor ainda não tinha vencido.
    fn remove(&mut self, key: &str, now: Instant) -> bool {
        let Some(entry) = self.entries.remove(key) else { return false };
        self.by_expiry.remove(&(entry.expires, entry.seq, key.to_owned()));
        entry.expires > now
    }

    fn purge_expired(&mut self, now: Instant) {
        while let Some((expires, _, _)) = self.by_expiry.first() {
            if *expires > now {
                break;
            }
            if let Some((_, _, key)) = self.by_expiry.pop_first() {
                self.entries.remove(&key);
            }
        }
    }
}

/// O que `.cache()` registra no boot: o [`Cache`] de `[cache]`.
///
/// # Errors
///
/// `RORS-CACHE-001` para uma `[cache]` inválida: a aplicação não sobe.
pub fn install(config: &Config, services: &mut Services) -> Result<(), CacheError> {
    services.insert(Arc::new(Cache::from_config(config)?));
    Ok(())
}

/// Acesso ao cache a partir do contexto: `ctx.cache()`.
pub trait CtxCacheExt {
    /// O [`Cache`] registrado por `.cache()` no boot.
    ///
    /// # Panics
    ///
    /// Se a aplicação não chamou `.cache()` em `App::builder()` (`RORS-CACHE-005`).
    fn cache(&self) -> Arc<Cache>;
}

impl CtxCacheExt for Ctx {
    #[expect(clippy::panic, reason = "contrato documentado em # Panics, como `Ctx::get`")]
    fn cache(&self) -> Arc<Cache> {
        self.try_get::<Cache>().unwrap_or_else(|| panic!("{MISSING}"))
    }
}

const MISSING: &str = "[RORS-CACHE-005] `ctx.cache()` sem o cache: chame `.cache()` em `App::builder()`";

#[cfg(test)]
mod tests;
