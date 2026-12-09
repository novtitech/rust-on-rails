//! Redação dos campos sensíveis dos logs (ADR 0197): o valor de um campo cujo nome contém um
//! dos textos de `log.filter_fields` sai como `[FILTERED]`.
//!
//! No formato `pretty`, o [`RedactingFields`] troca o valor na hora de formatar os campos do
//! evento e dos spans. No `json`, o `tracing-subscriber` serializa os campos do evento sem
//! passar pelo formatador de campos, então o [`RedactingJson`] filtra a linha pronta: os
//! objetos `fields`, `span` e `spans`. A captura do painel ([`crate::log_capture`]) usa a mesma
//! lista.

use std::fmt;
use std::sync::{Arc, OnceLock};

use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::field::{MakeVisitor, VisitFmt, VisitOutput};
use tracing_subscriber::fmt::format::{DefaultVisitor, Writer};
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::registry::LookupSpan;

/// O texto no lugar do valor filtrado.
pub(crate) const FILTERED: &str = "[FILTERED]";

/// A lista do processo, fixada pelo primeiro [`crate::init_tracing`].
static GLOBAL: OnceLock<Redaction> = OnceLock::new();

/// Os nomes filtrados, em minúsculas.
#[derive(Debug, Clone)]
pub(crate) struct Redaction(Arc<[String]>);

impl Redaction {
    pub(crate) fn new<S: AsRef<str>>(names: &[S]) -> Self {
        Self(names.iter().map(|n| n.as_ref().to_ascii_lowercase()).filter(|n| !n.is_empty()).collect())
    }

    /// Se a lista está vazia (redação desligada).
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Se o campo `name` é filtrado: o nome contém um dos textos, sem diferenciar maiúsculas.
    pub(crate) fn hides(&self, name: &str) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let name = name.to_ascii_lowercase();
        self.0.iter().any(|needle| name.contains(needle.as_str()))
    }

    /// Fixa a lista do processo; a primeira vence, como o subscriber.
    pub(crate) fn install(self) -> &'static Self {
        GLOBAL.get_or_init(|| self)
    }

    /// A lista do processo, ou a padrão se nenhum boot a fixou: sem configuração, filtra.
    pub(crate) fn global() -> &'static Self {
        GLOBAL.get_or_init(|| Self::new(&rors_core::config::DEFAULT_FILTER_FIELDS))
    }
}

/// O formatador de campos do formato `pretty`: o padrão, com os valores filtrados.
#[derive(Debug, Clone)]
pub(crate) struct RedactingFields(pub(crate) Redaction);

impl<'w> MakeVisitor<Writer<'w>> for RedactingFields {
    type Visitor = RedactingVisitor<'w>;

    fn make_visitor(&self, target: Writer<'w>) -> Self::Visitor {
        RedactingVisitor { inner: DefaultVisitor::new(target, true), redaction: self.0.clone() }
    }
}

/// O [`DefaultVisitor`], com o valor dos campos filtrados trocado.
pub(crate) struct RedactingVisitor<'w> {
    inner: DefaultVisitor<'w>,
    redaction: Redaction,
}

impl RedactingVisitor<'_> {
    fn hidden(&mut self, field: &Field) -> bool {
        let hide = self.redaction.hides(field.name());
        if hide {
            self.inner.record_debug(field, &format_args!("{FILTERED}"));
        }
        hide
    }
}

impl Visit for RedactingVisitor<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        if !self.hidden(field) {
            self.inner.record_str(field, value);
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        if !self.hidden(field) {
            self.inner.record_i64(field, value);
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        if !self.hidden(field) {
            self.inner.record_u64(field, value);
        }
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        if !self.hidden(field) {
            self.inner.record_bool(field, value);
        }
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        if !self.hidden(field) {
            self.inner.record_error(field, value);
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if !self.hidden(field) {
            self.inner.record_debug(field, value);
        }
    }
}

impl VisitOutput<fmt::Result> for RedactingVisitor<'_> {
    fn finish(self) -> fmt::Result {
        self.inner.finish()
    }
}

impl VisitFmt for RedactingVisitor<'_> {
    fn writer(&mut self) -> &mut dyn fmt::Write {
        self.inner.writer()
    }
}

/// O formato `json`, com os campos filtrados na linha pronta.
#[derive(Debug, Clone)]
pub(crate) struct RedactingJson<F> {
    pub(crate) inner: F,
    pub(crate) redaction: Redaction,
}

impl<S, N, F> FormatEvent<S, N> for RedactingJson<F>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
    F: FormatEvent<S, N>,
{
    fn format_event(&self, ctx: &FmtContext<'_, S, N>, mut writer: Writer<'_>, event: &Event<'_>) -> fmt::Result {
        let mut line = String::new();
        self.inner.format_event(ctx, Writer::new(&mut line), event)?;
        writer.write_str(&redact_json_line(&line, &self.redaction))
    }
}

/// A linha JSON com os campos filtrados. Uma linha que não é um objeto JSON (o formatador do
/// `tracing-subscriber` nunca produz isso) não sai: sairia sem filtro.
fn redact_json_line(line: &str, redaction: &Redaction) -> String {
    let Ok(serde_json::Value::Object(mut object)) = serde_json::from_str::<serde_json::Value>(line) else {
        return "{\"level\":\"ERROR\",\"fields\":{\"message\":\"linha de log descartada: o formato json não gerou um objeto\"}}\n".to_owned();
    };
    if let Some(serde_json::Value::Object(fields)) = object.get_mut("fields") {
        redact_object(fields, redaction);
    }
    if let Some(serde_json::Value::Object(span)) = object.get_mut("span") {
        redact_span(span, redaction);
    }
    if let Some(serde_json::Value::Array(spans)) = object.get_mut("spans") {
        for span in spans {
            if let serde_json::Value::Object(span) = span {
                redact_span(span, redaction);
            }
        }
    }
    let mut out = serde_json::Value::Object(object).to_string();
    out.push('\n');
    out
}

fn redact_object(object: &mut serde_json::Map<String, serde_json::Value>, redaction: &Redaction) {
    for (key, value) in object.iter_mut() {
        if redaction.hides(key) {
            *value = serde_json::Value::String(FILTERED.to_owned());
        }
    }
}

/// Os campos de um span, menos o `name`, que é o nome do span e não um campo.
fn redact_span(span: &mut serde_json::Map<String, serde_json::Value>, redaction: &Redaction) {
    for (key, value) in span.iter_mut() {
        if key != "name" && redaction.hides(key) {
            *value = serde_json::Value::String(FILTERED.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Mutex;

    use rors_core::config::DEFAULT_FILTER_FIELDS;
    use tracing_subscriber::fmt::MakeWriter;

    use super::*;

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Sink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Sink {
        type Writer = Self;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    impl Sink {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    fn emit() {
        let span = tracing::info_span!("request", request_id = "req-1", authorization = "Bearer abc123");
        span.in_scope(|| {
            tracing::info!(user_id = 7, password = "hunter2", Api_Key = 42, csrf_token = %"tok-9", "entrou");
        });
    }

    fn pretty(redaction: Redaction) -> String {
        let sink = Sink::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(sink.clone())
            .with_ansi(false)
            // Sem o horário: os dígitos dele podiam conter o segredo `42` e falhar o teste ao acaso.
            .without_time()
            .fmt_fields(RedactingFields(redaction))
            .compact()
            .finish();
        tracing::subscriber::with_default(subscriber, emit);
        sink.text()
    }

    fn json(redaction: Redaction) -> String {
        let sink = Sink::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(sink.clone())
            .json()
            .event_format(RedactingJson { inner: tracing_subscriber::fmt::format().json(), redaction })
            .finish();
        tracing::subscriber::with_default(subscriber, emit);
        sink.text()
    }

    #[test]
    fn names_match_by_substring_without_case() {
        let r = Redaction::new(&DEFAULT_FILTER_FIELDS);
        assert!(r.hides("password") && r.hides("new_Password") && r.hides("API_KEY") && r.hides("csrf_token"));
        assert!(!r.hides("user_id") && !r.hides("message") && !r.hides("path"));
        assert!(!Redaction::new::<&str>(&[]).hides("password"), "vazia desliga");
    }

    #[test]
    fn the_pretty_format_hides_the_event_and_span_fields() {
        let out = pretty(Redaction::new(&DEFAULT_FILTER_FIELDS));
        for secret in ["hunter2", "42", "tok-9", "abc123"] {
            assert!(!out.contains(secret), "{secret} vazou: {out}");
        }
        assert!(out.contains("password=[FILTERED]") && out.contains("Api_Key=[FILTERED]"), "{out}");
        assert!(out.contains("authorization=[FILTERED]"), "o campo do span: {out}");
        assert!(out.contains("user_id=7") && out.contains("request_id=\"req-1\"") && out.contains("entrou"), "{out}");
    }

    #[test]
    fn the_json_format_hides_the_event_and_span_fields() {
        let out = json(Redaction::new(&DEFAULT_FILTER_FIELDS));
        for secret in ["hunter2", "tok-9", "abc123"] {
            assert!(!out.contains(secret), "{secret} vazou: {out}");
        }
        let line: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(line["fields"]["password"], FILTERED);
        assert_eq!(line["fields"]["Api_Key"], FILTERED);
        assert_eq!(line["fields"]["user_id"], 7);
        assert_eq!(line["fields"]["message"], "entrou");
        assert_eq!(line["span"]["authorization"], FILTERED);
        assert_eq!(line["span"]["name"], "request");
        assert_eq!(line["spans"][0]["authorization"], FILTERED);
        assert_eq!(line["spans"][0]["request_id"], "req-1");
    }

    #[test]
    fn an_empty_list_shows_everything() {
        assert!(pretty(Redaction::new::<&str>(&[])).contains("hunter2"));
        assert!(json(Redaction::new::<&str>(&[])).contains("hunter2"));
    }

    #[test]
    fn a_line_that_is_not_a_json_object_is_dropped() {
        let out = redact_json_line("password=hunter2\n", &Redaction::new(&["password"]));
        assert!(!out.contains("hunter2") && out.contains("descartada"), "{out}");
    }
}
