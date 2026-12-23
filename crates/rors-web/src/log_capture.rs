//! Últimas linhas de log, guardadas em memória para o painel de desenvolvimento
//! (`<panel.path>/api/logs`) e para o `logs_tail` do MCP (ADR 0152).
//!
//! A camada fica sempre no subscriber de [`crate::init_tracing`], mas só guarda algo depois de
//! [`enable`], que o boot chama quando o painel está ligado (desenvolvimento). Desligada, custa
//! uma leitura atômica por evento. Vê só o que passa no filtro de `log.level`.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::registry::LookupSpan;

/// Mais linhas guardadas: as mais antigas saem primeiro.
pub(crate) const MAX_LINES: usize = 500;
/// Maior texto de uma mensagem ou campo, em caracteres.
const MAX_TEXT: usize = 2_048;
/// Mais campos por linha.
const MAX_FIELDS: usize = 32;

/// As linhas do processo, que o painel lê.
static GLOBAL: Buffer = Buffer::new();

/// Um buffer de linhas, ligado ou não.
#[derive(Debug)]
pub(crate) struct Buffer {
    enabled: AtomicBool,
    lines: Mutex<VecDeque<LogLine>>,
}

/// Uma linha de log capturada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LogLine {
    /// Milissegundos desde a época Unix.
    pub(crate) at_ms: i64,
    /// `ERROR`, `WARN`, `INFO`, `DEBUG` ou `TRACE`.
    pub(crate) level: &'static str,
    pub(crate) target: String,
    pub(crate) message: String,
    pub(crate) fields: BTreeMap<String, String>,
    /// O `request_id` do span `request` em que a linha foi emitida, se houver (ADR 0153).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) request_id: Option<String>,
    /// O tenant em cujo escopo a linha foi emitida (`with_tenant`), se houver (ADR 0423).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tenant: Option<i64>,
}

/// O `request_id` guardado nas extensões de um span `request`.
struct SpanRequestId(String);

/// Passa a guardar as linhas do processo (idempotente).
pub(crate) fn enable() {
    GLOBAL.enabled.store(true, Ordering::Relaxed);
}

/// As linhas do processo, da mais nova à mais antiga.
pub(crate) fn snapshot() -> Vec<LogLine> {
    GLOBAL.snapshot()
}

/// As linhas emitidas no escopo de um tenant, ou todas com `None` (ADR 0423).
pub(crate) fn snapshot_of(tenant: Option<i64>) -> Vec<LogLine> {
    GLOBAL.snapshot_of(tenant)
}

impl Buffer {
    pub(crate) const fn new() -> Self {
        Self { enabled: AtomicBool::new(false), lines: Mutex::new(VecDeque::new()) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<LogLine>> {
        // Um pânico com o lock só deixa uma linha a menos: o buffer continua coerente.
        self.lines.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn snapshot(&self) -> Vec<LogLine> {
        self.snapshot_of(None)
    }

    fn snapshot_of(&self, tenant: Option<i64>) -> Vec<LogLine> {
        self.lock().iter().rev().filter(|l| tenant.is_none() || l.tenant == tenant).cloned().collect()
    }

    fn push(&self, line: LogLine) {
        let mut lines = self.lock();
        if lines.len() >= MAX_LINES {
            lines.pop_front();
        }
        lines.push_back(line);
    }
}

fn truncated(text: &str) -> String {
    match text.char_indices().nth(MAX_TEXT) {
        Some((end, _)) => format!("{}…", text.get(..end).unwrap_or(text)),
        None => text.to_owned(),
    }
}

/// A camada de `tracing` que guarda as linhas num [`Buffer`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Capture(&'static Buffer);

impl Capture {
    /// A camada do buffer do processo.
    pub(crate) fn global() -> Self {
        Self(&GLOBAL)
    }
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Capture {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        if !self.0.enabled.load(Ordering::Relaxed) || attrs.metadata().name() != "request" {
            return;
        }
        let mut visitor = Fields::new(crate::log_redaction::Redaction::global());
        attrs.record(&mut visitor);
        if let (Some(request_id), Some(span)) = (visitor.fields.remove("request_id"), ctx.span(id))
            && request_id != "-"
        {
            span.extensions_mut().insert(SpanRequestId(request_id));
        }
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        if !self.0.enabled.load(Ordering::Relaxed) {
            return;
        }
        let request_id = ctx.event_scope(event).and_then(|scope| {
            scope.from_root().find_map(|span| span.extensions().get::<SpanRequestId>().map(|r| r.0.clone()))
        });
        let mut visitor = Fields::new(crate::log_redaction::Redaction::global());
        event.record(&mut visitor);
        let meta = event.metadata();
        let at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        self.0.push(LogLine {
            at_ms,
            level: meta.level().as_str(),
            target: truncated(meta.target()),
            message: visitor.message,
            fields: visitor.fields,
            request_id,
            // O evento roda na task que o emitiu: o escopo de tenant da action é visível aqui.
            tenant: match rors_core::tenant::current() {
                rors_core::tenant::TenantScope::One(id) => Some(id),
                _ => None,
            },
        });
    }
}

struct Fields {
    message: String,
    fields: BTreeMap<String, String>,
    /// Os campos de `log.filter_fields` guardam `[FILTERED]` (ADR 0197).
    redaction: &'static crate::log_redaction::Redaction,
}

impl Fields {
    fn new(redaction: &'static crate::log_redaction::Redaction) -> Self {
        Self { message: String::new(), fields: BTreeMap::new(), redaction }
    }

    fn put(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = truncated(value);
        } else if self.fields.len() < MAX_FIELDS {
            let value = if self.redaction.hides(field.name()) {
                crate::log_redaction::FILTERED.to_owned()
            } else {
                truncated(value)
            };
            self.fields.insert(field.name().to_owned(), value);
        }
    }
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, value);
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.put(field, &format!("{value:?}"));
    }
}

#[cfg(test)]
mod tests {
    use tracing_subscriber::layer::SubscriberExt as _;

    use super::*;

    #[test]
    fn captures_only_after_enable_with_fields_truncation_and_a_bound() {
        static BUFFER: Buffer = Buffer::new();
        let snapshot = || BUFFER.snapshot();
        let subscriber = tracing_subscriber::registry().with(Capture(&BUFFER));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!("ignorada");
            assert!(snapshot().is_empty(), "desligada, não guarda nada");

            BUFFER.enabled.store(true, Ordering::Relaxed);
            let long = "x".repeat(MAX_TEXT + 10);
            tracing::warn!(user_id = 7, path = "/a", password = "hunter2", "pedido {}", 1);
            tracing::info!(detail = %long, "{long}");
            let lines = snapshot();
            let (newest, warn) = (&lines[0], &lines[1]);
            assert_eq!((warn.level, warn.message.as_str()), ("WARN", "pedido 1"));
            assert_eq!(warn.fields.get("user_id").map(String::as_str), Some("7"));
            assert_eq!(warn.fields.get("path").map(String::as_str), Some("/a"));
            // A lista padrão de `log.filter_fields` (ADR 0197): o painel não mostra o valor.
            assert_eq!(warn.fields.get("password").map(String::as_str), Some("[FILTERED]"));
            assert_eq!(newest.message.chars().count(), MAX_TEXT + 1, "cortada com reticências");
            assert!(newest.message.ends_with('…'));

            let span = tracing::info_span!("request", method = "GET", request_id = "req-42");
            span.in_scope(|| {
                let inner = tracing::info_span!("db");
                inner.in_scope(|| tracing::info!("dentro da requisição"));
            });
            tracing::info_span!("request", request_id = "-").in_scope(|| tracing::info!("sem id"));
            let lines = snapshot();
            assert_eq!(lines[0].request_id, None, "o id `-` não conta");
            assert_eq!(lines[1].request_id.as_deref(), Some("req-42"), "também num span filho");
            assert_eq!(lines[2].request_id, None);

            for i in 0..MAX_LINES + 5 {
                tracing::debug!(i, "volume");
            }
            let lines = snapshot();
            assert_eq!(lines.len(), MAX_LINES, "as mais antigas saem");
            assert_eq!(lines[0].fields.get("i").map(String::as_str), Some(&*(MAX_LINES + 4).to_string()));
        });
    }
}
