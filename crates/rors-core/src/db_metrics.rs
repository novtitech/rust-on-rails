//! Duração das operações no banco, para o `db.client.operation.duration` do `/metrics`
//! (ADR 0111), e espera por conexão do pool, para o `db.client.connection.wait_time` (ADR 0240).
//!
//! A camada de dados registra cada execução com [`record`]; o `/metrics` lê [`snapshot`]. Os
//! contadores são atômicos e estáticos: registrar não aloca nem trava. Os valores são do
//! processo (todos os bancos dele), como as demais métricas de um processo no Prometheus.
//! O rótulo é só a operação, lida da primeira palavra do SQL: nenhum valor nem tabela entra,
//! e a cardinalidade é fixa.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Limites dos baldes, em segundos: os recomendados pelo OpenTelemetry para
/// `db.client.operation.duration`.
pub const BUCKETS: [f64; 9] = [0.001, 0.005, 0.01, 0.05, 0.1, 0.5, 1.0, 5.0, 10.0];

/// A operação de uma consulta, pelo primeiro comando do SQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Select,
    Insert,
    Update,
    Delete,
    /// `WITH`, DDL, `BEGIN` e o resto.
    Other,
}

impl Operation {
    const ALL: [Operation; 5] =
        [Operation::Select, Operation::Insert, Operation::Update, Operation::Delete, Operation::Other];

    /// A operação de `sql`, pelo primeiro comando (sem diferenciar maiúsculas).
    pub fn of(sql: &str) -> Self {
        let word = sql.trim_start().split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or_default();
        let is = |name: &str| word.eq_ignore_ascii_case(name);
        if is("select") {
            Self::Select
        } else if is("insert") {
            Self::Insert
        } else if is("update") {
            Self::Update
        } else if is("delete") {
            Self::Delete
        } else {
            Self::Other
        }
    }

    /// O valor do atributo `db.operation.name`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Select => "SELECT",
            Self::Insert => "INSERT",
            Self::Update => "UPDATE",
            Self::Delete => "DELETE",
            Self::Other => "OTHER",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Select => 0,
            Self::Insert => 1,
            Self::Update => 2,
            Self::Delete => 3,
            Self::Other => 4,
        }
    }
}

struct Series {
    buckets: [AtomicU64; BUCKETS.len()],
    count: AtomicU64,
    sum_micros: AtomicU64,
}

impl Series {
    const fn new() -> Self {
        Self {
            buckets: [const { AtomicU64::new(0) }; BUCKETS.len()],
            count: AtomicU64::new(0),
            sum_micros: AtomicU64::new(0),
        }
    }

    fn observe(&self, elapsed: Duration) {
        let seconds = elapsed.as_secs_f64();
        for (bucket, limit) in self.buckets.iter().zip(BUCKETS) {
            if seconds <= limit {
                bucket.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.count.fetch_add(1, Ordering::Relaxed);
        self.sum_micros.fetch_add(u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    /// Os baldes e a soma (em segundos).
    fn read(&self) -> ([u64; BUCKETS.len()], f64) {
        (
            std::array::from_fn(|i| self.buckets.get(i).map_or(0, |b| b.load(Ordering::Relaxed))),
            Duration::from_micros(self.sum_micros.load(Ordering::Relaxed)).as_secs_f64(),
        )
    }
}

static SERIES: [Series; 5] = [const { Series::new() }; 5];

/// Registra uma execução de `operation` que levou `elapsed`.
pub fn record(operation: Operation, elapsed: Duration) {
    if let Some(series) = SERIES.get(operation.index()) {
        series.observe(elapsed);
    }
}

static WAIT: Series = Series::new();

/// Registra uma espera de `elapsed` por uma conexão do pool (`db.client.connection.wait_time`).
pub fn record_wait(elapsed: Duration) {
    WAIT.observe(elapsed);
}

/// O histograma da espera por conexão, ou `None` se nenhuma conexão foi pedida ao pool.
pub fn wait_snapshot() -> Option<WaitStats> {
    let count = WAIT.count.load(Ordering::Relaxed);
    (count > 0).then(|| {
        let (buckets, sum_seconds) = WAIT.read();
        WaitStats { buckets, count, sum_seconds }
    })
}

/// O histograma da espera por conexão do pool, em um instante.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct WaitStats {
    /// Esperas em cada balde de [`BUCKETS`] (cumulativo, como no Prometheus).
    pub buckets: [u64; BUCKETS.len()],
    pub count: u64,
    /// Tempo somado, em segundos.
    pub sum_seconds: f64,
}

/// O histograma de uma operação, em um instante.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct OperationStats {
    pub operation: Operation,
    /// Execuções em cada balde de [`BUCKETS`] (cumulativo, como no Prometheus).
    pub buckets: [u64; BUCKETS.len()],
    pub count: u64,
    /// Tempo somado, em segundos.
    pub sum_seconds: f64,
}

/// As operações que já rodaram neste processo, na ordem `SELECT`, `INSERT`, `UPDATE`,
/// `DELETE` e `OTHER`.
pub fn snapshot() -> Vec<OperationStats> {
    Operation::ALL
        .into_iter()
        .filter_map(|operation| {
            let series = SERIES.get(operation.index())?;
            let count = series.count.load(Ordering::Relaxed);
            (count > 0).then(|| {
                let (buckets, sum_seconds) = series.read();
                OperationStats { operation, buckets, count, sum_seconds }
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_operation_comes_from_the_first_command() {
        assert_eq!(Operation::of("SELECT \"id\" FROM \"posts\""), Operation::Select);
        assert_eq!(Operation::of("  select 1"), Operation::Select);
        assert_eq!(Operation::of("INSERT INTO x"), Operation::Insert);
        assert_eq!(Operation::of("update x set"), Operation::Update);
        assert_eq!(Operation::of("DELETE FROM x"), Operation::Delete);
        assert_eq!(Operation::of("WITH t AS (SELECT 1) SELECT * FROM t"), Operation::Other);
        assert_eq!(Operation::of("SELECTED"), Operation::Other);
        assert_eq!(Operation::of(""), Operation::Other);
    }

    #[test]
    fn recording_fills_the_cumulative_buckets_count_and_sum() {
        // Só `DELETE`, que nenhum outro teste deste crate registra.
        record(Operation::Delete, Duration::from_micros(3_000));
        record(Operation::Delete, Duration::from_millis(200));
        let stats = snapshot().into_iter().find(|s| s.operation == Operation::Delete).expect("registrado");
        assert_eq!(stats.count, 2);
        assert_eq!(stats.buckets, [0, 1, 1, 1, 1, 2, 2, 2, 2]);
        assert!((stats.sum_seconds - 0.203).abs() < 1e-9, "{}", stats.sum_seconds);
    }

    #[test]
    fn the_wait_has_its_own_histogram() {
        // Nenhum outro teste deste crate pede conexão ao pool.
        assert_eq!(wait_snapshot(), None);
        record_wait(Duration::from_micros(500));
        record_wait(Duration::from_secs(2));
        let stats = wait_snapshot().expect("registrado");
        assert_eq!(stats.count, 2);
        assert_eq!(stats.buckets, [1, 1, 1, 1, 1, 1, 1, 2, 2]);
        assert!((stats.sum_seconds - 2.0005).abs() < 1e-9, "{}", stats.sum_seconds);
    }
}
