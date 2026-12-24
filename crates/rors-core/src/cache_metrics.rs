//! Contadores do cache deste processo, para o `/metrics` (ADR 0480).
//!
//! O `rors-cache` registra cada leitura e gravação no serviço com [`record_read`] e
//! [`record_write`]; o `/metrics` lê [`snapshot`]. O único rótulo é o resultado, de uma lista
//! fixa: a chave nunca vira rótulo (ela pode ter o id de um usuário ou de um tenant).

use std::sync::atomic::{AtomicU64, Ordering};

/// O resultado de uma leitura do cache, o rótulo `result` de `rors_cache_reads_total`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Read {
    /// Havia um valor que não venceu.
    Hit,
    /// Não havia valor, ou ele tinha vencido.
    Miss,
    /// O serviço falhou (`RORS-CACHE-006`).
    Error,
    /// O serviço não respondeu em `cache.timeout`.
    Timeout,
}

/// O resultado de uma gravação no cache, o rótulo `result` de `rors_cache_writes_total`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Write {
    /// O valor foi guardado.
    Stored,
    /// O serviço falhou (`RORS-CACHE-006`).
    Error,
    /// O serviço não respondeu em `cache.timeout`.
    Timeout,
}

/// Os contadores em um instante.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub read_errors: u64,
    pub read_timeouts: u64,
    pub stored: u64,
    pub write_errors: u64,
    pub write_timeouts: u64,
}

impl CacheStats {
    /// Nenhuma leitura nem gravação: o app sem `.cache()`, ou que ainda não o usou.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);
static READ_ERRORS: AtomicU64 = AtomicU64::new(0);
static READ_TIMEOUTS: AtomicU64 = AtomicU64::new(0);
static STORED: AtomicU64 = AtomicU64::new(0);
static WRITE_ERRORS: AtomicU64 = AtomicU64::new(0);
static WRITE_TIMEOUTS: AtomicU64 = AtomicU64::new(0);

/// Registra uma leitura.
pub fn record_read(result: Read) {
    let counter = match result {
        Read::Hit => &HITS,
        Read::Miss => &MISSES,
        Read::Error => &READ_ERRORS,
        Read::Timeout => &READ_TIMEOUTS,
    };
    counter.fetch_add(1, Ordering::Relaxed);
}

/// Registra uma gravação.
pub fn record_write(result: Write) {
    let counter = match result {
        Write::Stored => &STORED,
        Write::Error => &WRITE_ERRORS,
        Write::Timeout => &WRITE_TIMEOUTS,
    };
    counter.fetch_add(1, Ordering::Relaxed);
}

/// Os contadores deste processo.
pub fn snapshot() -> CacheStats {
    CacheStats {
        hits: HITS.load(Ordering::Relaxed),
        misses: MISSES.load(Ordering::Relaxed),
        read_errors: READ_ERRORS.load(Ordering::Relaxed),
        read_timeouts: READ_TIMEOUTS.load(Ordering::Relaxed),
        stored: STORED.load(Ordering::Relaxed),
        write_errors: WRITE_ERRORS.load(Ordering::Relaxed),
        write_timeouts: WRITE_TIMEOUTS.load(Ordering::Relaxed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_result_has_its_own_counter() {
        // Os contadores são do processo: o teste compara a diferença.
        let before = snapshot();
        record_read(Read::Hit);
        record_read(Read::Hit);
        record_read(Read::Miss);
        record_read(Read::Error);
        record_read(Read::Timeout);
        record_write(Write::Stored);
        record_write(Write::Error);
        record_write(Write::Timeout);
        record_write(Write::Timeout);
        let after = snapshot();
        let delta = (
            after.hits - before.hits,
            after.misses - before.misses,
            after.read_errors - before.read_errors,
            after.read_timeouts - before.read_timeouts,
            after.stored - before.stored,
            after.write_errors - before.write_errors,
            after.write_timeouts - before.write_timeouts,
        );
        assert_eq!(delta, (2, 1, 1, 1, 1, 1, 2));
        assert!(!after.is_empty());
        assert!(CacheStats::default().is_empty());
    }
}
