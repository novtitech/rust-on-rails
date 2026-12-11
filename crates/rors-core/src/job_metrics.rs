//! Contadores dos jobs deste processo, para o `/metrics` (ADR 0112).
//!
//! O `rors-jobs` registra cada enfileiramento com [`enqueued`] e cada tentativa executada com
//! [`performed`]; o `/metrics` lê [`snapshot`]. Os rótulos são a fila e o nome do job, ambos
//! `&'static str` vindos do código compilado (`#[derive(Job)]`): a cardinalidade é a do número
//! de jobs do binário, e nenhum valor do payload entra. Um nome lido do banco que este binário
//! não conhece vai para [`OTHER`]. Registrar só aloca na primeira vez de cada série.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// Limites dos baldes do histograma de duração, em segundos: de 10 ms a 5 min, a faixa de um
/// job em segundo plano.
pub const BUCKETS: [f64; 10] = [0.01, 0.05, 0.1, 0.5, 1.0, 5.0, 10.0, 30.0, 60.0, 300.0];

/// Rótulo de fila e de job para um nome que este binário não registra.
pub const OTHER: &str = "__other__";

/// Os contadores de um job, em um instante.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct JobStats {
    pub queue: &'static str,
    pub job: &'static str,
    /// Jobs enfileirados por este processo (cópias evitadas por `unique_for` não contam).
    pub enqueued: u64,
    /// Tentativas que falharam (erro, pânico, prazo ou job desconhecido).
    pub failed: u64,
    /// Tentativas executadas em cada balde de [`BUCKETS`] (cumulativo, como no Prometheus).
    pub buckets: [u64; BUCKETS.len()],
    /// Tentativas executadas por este processo, com sucesso ou não.
    pub performed: u64,
    /// Tempo somado das tentativas, em segundos.
    pub sum_seconds: f64,
}

impl JobStats {
    const fn new(queue: &'static str, job: &'static str) -> Self {
        Self { queue, job, enqueued: 0, failed: 0, buckets: [0; BUCKETS.len()], performed: 0, sum_seconds: 0.0 }
    }
}

/// O resultado de uma tentativa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Failed,
}

static SERIES: Mutex<Vec<JobStats>> = Mutex::new(Vec::new());

fn with_series(queue: &'static str, job: &'static str, update: impl FnOnce(&mut JobStats)) {
    // Um pânico com a trava não deixa os contadores inválidos: cada atualização é completa.
    let mut series = SERIES.lock().unwrap_or_else(PoisonError::into_inner);
    let found = series.iter().position(|s| s.queue == queue && s.job == job);
    let index = found.unwrap_or_else(|| {
        series.push(JobStats::new(queue, job));
        series.len().saturating_sub(1)
    });
    if let Some(stats) = series.get_mut(index) {
        update(stats);
    }
}

/// Registra um job enfileirado.
pub fn enqueued(queue: &'static str, job: &'static str) {
    with_series(queue, job, |s| s.enqueued = s.enqueued.saturating_add(1));
}

/// Registra uma tentativa executada, que levou `elapsed`.
pub fn performed(queue: &'static str, job: &'static str, outcome: Outcome, elapsed: Duration) {
    let seconds = elapsed.as_secs_f64();
    with_series(queue, job, |s| {
        for (bucket, limit) in s.buckets.iter_mut().zip(BUCKETS) {
            if seconds <= limit {
                *bucket = bucket.saturating_add(1);
            }
        }
        s.performed = s.performed.saturating_add(1);
        s.sum_seconds += seconds;
        if outcome == Outcome::Failed {
            s.failed = s.failed.saturating_add(1);
        }
    });
}

/// Os jobs que este processo enfileirou ou executou, em ordem de fila e nome.
pub fn snapshot() -> Vec<JobStats> {
    let mut series = SERIES.lock().unwrap_or_else(PoisonError::into_inner).clone();
    series.sort_by(|a, b| (a.queue, a.job).cmp(&(b.queue, b.job)));
    series
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enqueues_and_attempts_are_counted_per_queue_and_job() {
        // Nomes só deste teste: os contadores são do processo.
        enqueued("metricas-teste", "a.Job");
        enqueued("metricas-teste", "a.Job");
        performed("metricas-teste", "a.Job", Outcome::Done, Duration::from_millis(20));
        performed("metricas-teste", "a.Job", Outcome::Failed, Duration::from_secs(2));
        enqueued("metricas-teste", "b.Job");
        let ours: Vec<_> = snapshot().into_iter().filter(|s| s.queue == "metricas-teste").collect();
        assert_eq!(ours.len(), 2);
        let a = ours.first().expect("a.Job");
        assert_eq!((a.job, a.enqueued, a.performed, a.failed), ("a.Job", 2, 2, 1));
        assert_eq!(a.buckets, [0, 1, 1, 1, 1, 2, 2, 2, 2, 2]);
        assert!((a.sum_seconds - 2.02).abs() < 1e-9, "{}", a.sum_seconds);
        let b = ours.get(1).expect("b.Job");
        assert_eq!((b.job, b.enqueued, b.performed, b.failed), ("b.Job", 1, 0, 0));
    }
}
