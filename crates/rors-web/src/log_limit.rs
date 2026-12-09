//! Limite de eventos de log por callsite (ADR 0198): cada `tracing::info!(..)` do código grava
//! no máximo `log.callsite_limit` eventos por segundo; o excedente é descartado antes de ser
//! formatado, e um resumo do que foi descartado sai uma vez por segundo.
//!
//! Com `log.debug_sample = N` (ADR 0200), só 1 de cada N eventos `debug` e `trace` de cada
//! callsite passa, antes do limite; a amostra é esperada e não entra no resumo.
//!
//! Cada callsite tem o próprio contador: uma fonte que entra em laço não cala as outras. O alvo
//! `rors.audit` (ADR 0136) nunca é descartado. O resumo sai de uma thread, porque um evento
//! emitido durante o despacho de outro é ignorado pelo `tracing`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

use tracing::callsite::Identifier;
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

/// Alvo que nunca é limitado: o log de auditoria.
const AUDIT_TARGET: &str = "rors.audit";
/// Alvo do resumo do que foi descartado.
pub(crate) const REPORT_TARGET: &str = "rors.log";
/// Mais callsites citados num resumo; os demais entram só no total.
const MAX_REPORTED: usize = 5;

/// O contador de um callsite.
#[derive(Debug)]
struct Slot {
    metadata: &'static Metadata<'static>,
    /// O segundo da janela (32 bits altos) e os eventos nela (32 bits baixos).
    window: AtomicU64,
    /// Descartados desde o último resumo.
    suppressed: AtomicU64,
    /// Eventos `debug` e `trace` vistos, para a amostra.
    verbose_seen: AtomicU64,
}

/// Os contadores por callsite e o limite.
#[derive(Debug)]
pub(crate) struct CallsiteLimit {
    per_second: u32,
    /// 1 de cada N eventos `debug` e `trace` passa; `1` guarda todos.
    debug_sample: u32,
    start: Instant,
    slots: RwLock<HashMap<Identifier, Arc<Slot>>>,
}

impl CallsiteLimit {
    pub(crate) fn new(per_second: u32) -> Self {
        Self { per_second, debug_sample: 1, start: Instant::now(), slots: RwLock::new(HashMap::new()) }
    }

    /// Guarda só 1 de cada `n` eventos `debug` e `trace` de cada callsite (`0` e `1` guardam todos).
    pub(crate) fn with_debug_sample(mut self, n: u32) -> Self {
        self.debug_sample = n.max(1);
        self
    }

    /// Se o evento passa, no segundo `now` contado do início.
    fn allow_at(&self, metadata: &'static Metadata<'static>, now: u32) -> bool {
        let sampled = self.debug_sample > 1 && matches!(*metadata.level(), Level::DEBUG | Level::TRACE);
        if metadata.target() == AUDIT_TARGET || (self.per_second == 0 && !sampled) {
            return true;
        }
        let slot = self.slot(metadata);
        if sampled && !slot.verbose_seen.fetch_add(1, Ordering::Relaxed).is_multiple_of(u64::from(self.debug_sample)) {
            return false;
        }
        if self.per_second == 0 {
            return true;
        }
        let now = u64::from(now);
        let mut current = slot.window.load(Ordering::Relaxed);
        loop {
            let (second, count) = (current >> 32, current & u64::from(u32::MAX));
            let next = if second != now {
                (now << 32) | 1
            } else if count < u64::from(self.per_second) {
                current + 1
            } else {
                slot.suppressed.fetch_add(1, Ordering::Relaxed);
                return false;
            };
            match slot.window.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return true,
                Err(seen) => current = seen,
            }
        }
    }

    fn slot(&self, metadata: &'static Metadata<'static>) -> Arc<Slot> {
        let id = metadata.callsite();
        // Um pânico com o lock não deixa o mapa incoerente: cada entrada é inserida inteira.
        if let Some(slot) = self.slots.read().unwrap_or_else(std::sync::PoisonError::into_inner).get(&id) {
            return Arc::clone(slot);
        }
        let mut slots = self.slots.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(slots.entry(id).or_insert_with(|| {
            Arc::new(Slot {
                metadata,
                window: AtomicU64::new(0),
                suppressed: AtomicU64::new(0),
                verbose_seen: AtomicU64::new(0),
            })
        }))
    }

    fn now(&self) -> u32 {
        // Um processo não vive 136 anos: o segundo cabe em 32 bits.
        u32::try_from(self.start.elapsed().as_secs()).unwrap_or(u32::MAX)
    }

    /// Zera os descartados e devolve o total e os callsites que mais descartaram.
    fn take_report(&self) -> Option<Report> {
        let slots = self.slots.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut counts: Vec<(u64, &'static Metadata<'static>)> = slots
            .values()
            .filter_map(|slot| {
                let n = slot.suppressed.swap(0, Ordering::Relaxed);
                (n > 0).then_some((n, slot.metadata))
            })
            .collect();
        if counts.is_empty() {
            return None;
        }
        let total = counts.iter().map(|(n, _)| n).sum();
        let callsites = counts.len();
        counts.sort_by_key(|a| std::cmp::Reverse(a.0));
        let top = counts
            .iter()
            .take(MAX_REPORTED)
            .map(|(n, m)| format!("{} {}:{} ({n})", m.target(), m.file().unwrap_or("?"), m.line().unwrap_or(0)))
            .collect::<Vec<_>>()
            .join(", ");
        Some(Report { total, callsites, top })
    }
}

/// O que foi descartado desde o último resumo.
#[derive(Debug, PartialEq, Eq)]
struct Report {
    total: u64,
    callsites: usize,
    top: String,
}

fn emit(report: &Report) {
    tracing::warn!(
        target: REPORT_TARGET,
        suppressed = report.total,
        callsites = report.callsites,
        top = %report.top,
        "eventos de log descartados pelo limite por callsite (`log.callsite_limit`)"
    );
}

/// A camada que aplica o limite: o evento recusado não chega a nenhuma outra camada.
#[derive(Debug, Clone)]
pub(crate) struct LimitLayer(pub(crate) Arc<CallsiteLimit>);

impl<S: Subscriber> Layer<S> for LimitLayer {
    fn event_enabled(&self, event: &Event<'_>, _ctx: Context<'_, S>) -> bool {
        self.0.allow_at(event.metadata(), self.0.now())
    }
}

/// A thread do resumo, uma por processo.
static REPORTER: OnceLock<()> = OnceLock::new();

/// Começa o resumo periódico do limite (idempotente). Sem thread, os descartes só não são
/// resumidos: o limite continua valendo.
pub(crate) fn spawn_reporter(limit: Arc<CallsiteLimit>) {
    REPORTER.get_or_init(|| {
        let spawned = std::thread::Builder::new().name("rors-log-limit".into()).spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                if let Some(report) = limit.take_report() {
                    emit(&report);
                }
            }
        });
        // Sem thread (limite do sistema), o limite segue valendo; só o resumo deixa de sair.
        drop(spawned);
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tracing_subscriber::layer::SubscriberExt as _;

    use super::*;

    /// Guarda as mensagens que chegam depois do limite.
    #[derive(Clone, Default)]
    struct Seen(Arc<Mutex<Vec<String>>>);

    impl<S: Subscriber> Layer<S> for Seen {
        fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
            self.0.lock().unwrap().push(event.metadata().target().to_owned());
        }
    }

    fn run(limit: &Arc<CallsiteLimit>, f: impl FnOnce()) -> Vec<String> {
        let seen = Seen::default();
        let subscriber = tracing_subscriber::registry().with(LimitLayer(Arc::clone(limit))).with(seen.clone());
        tracing::subscriber::with_default(subscriber, f);
        seen.0.lock().unwrap().clone()
    }

    #[test]
    fn each_callsite_passes_up_to_the_limit_and_the_rest_is_counted() {
        let limit = Arc::new(CallsiteLimit::new(3));
        let seen = run(&limit, || {
            for _ in 0..10 {
                tracing::info!(target: "app.noisy", "laço");
            }
            // Outro callsite tem o próprio contador: a fonte barulhenta não o cala.
            tracing::info!(target: "app.quiet", "importante");
            // O log de auditoria nunca é descartado.
            for _ in 0..10 {
                tracing::info!(target: "rors.audit", event = "x", "auditoria");
            }
        });
        assert_eq!(seen.iter().filter(|t| *t == "app.noisy").count(), 3, "{seen:?}");
        assert_eq!(seen.iter().filter(|t| *t == "app.quiet").count(), 1);
        assert_eq!(seen.iter().filter(|t| *t == "rors.audit").count(), 10);

        let report = limit.take_report().expect("houve descarte");
        assert_eq!((report.total, report.callsites), (7, 1));
        assert!(report.top.starts_with("app.noisy ") && report.top.ends_with("(7)"), "{}", report.top);
        assert_eq!(limit.take_report(), None, "o resumo zera os contadores");
    }

    #[test]
    fn a_new_second_opens_a_new_window_and_zero_turns_it_off() {
        let limit = Arc::new(CallsiteLimit::new(2));
        run(&limit, || {
            tracing::info!(target: "app.tick", "x");
        });
        let metadata = limit.slots.read().unwrap().values().next().expect("um callsite").metadata;
        let window = |now| (0..5).filter(|_| limit.allow_at(metadata, now)).count();
        assert_eq!(window(10), 2);
        assert_eq!(window(10), 0, "a janela do mesmo segundo já se esgotou");
        assert_eq!(window(11), 2, "outro segundo, outra janela");

        let off = CallsiteLimit::new(0);
        assert_eq!((0..1000).filter(|_| off.allow_at(metadata, 1)).count(), 1000, "0 desliga");
    }

    #[test]
    fn debug_and_trace_keep_one_in_n_per_callsite_without_reporting() {
        let limit = Arc::new(CallsiteLimit::new(0).with_debug_sample(4));
        let seen = run(&limit, || {
            for _ in 0..10 {
                tracing::debug!(target: "app.verbose", "detalhe");
            }
            for _ in 0..8 {
                tracing::trace!(target: "app.trace", "mais detalhe");
            }
            // `info` e acima não são amostrados, nem a auditoria.
            for _ in 0..3 {
                tracing::info!(target: "app.info", "normal");
                tracing::debug!(target: "rors.audit", event = "x", "auditoria");
            }
        });
        let count = |target: &str| seen.iter().filter(|t| *t == target).count();
        assert_eq!(count("app.verbose"), 3, "o 1º, o 5º e o 9º: {seen:?}");
        assert_eq!(count("app.trace"), 2, "cada callsite com a própria contagem");
        assert_eq!((count("app.info"), count("rors.audit")), (3, 3));
        assert_eq!(limit.take_report(), None, "a amostra não é descarte");

        let all = Arc::new(CallsiteLimit::new(0).with_debug_sample(1));
        let seen = run(&all, || (0..5).for_each(|_| tracing::debug!(target: "app.verbose", "x")));
        assert_eq!(seen.len(), 5, "1 guarda todos");
    }

    #[test]
    fn the_sample_comes_before_the_limit() {
        let limit = Arc::new(CallsiteLimit::new(2).with_debug_sample(2));
        let seen = run(&limit, || (0..10).for_each(|_| tracing::debug!(target: "app.verbose", "x")));
        assert_eq!(seen.len(), 2, "5 na amostra, 2 dentro do limite");
        assert_eq!(limit.take_report().map(|r| r.total), Some(3), "só o limite conta como descarte");
    }

    #[test]
    fn the_report_is_a_warning_on_its_own_target() {
        let limit = Arc::new(CallsiteLimit::new(1));
        let seen = run(&limit, || {
            for _ in 0..3 {
                tracing::info!(target: "app.noisy", "laço");
            }
            let report = limit.take_report().expect("houve descarte");
            emit(&report);
        });
        assert_eq!(seen, ["app.noisy", REPORT_TARGET], "o resumo passa pelo limite do próprio callsite");
    }
}
