//! Redação dos campos sensíveis dos logs (ADR 0197): o valor de um campo cujo nome contém um
//! dos textos de `log.filter_fields` sai como `[FILTERED]`.
//!
//! No formato `pretty`, o [`RedactingFields`] troca o valor na hora de formatar os campos do
//! evento e dos spans. No `json`, o `tracing-subscriber` serializa os campos do evento sem
//! passar pelo formatador de campos, então o [`RedactingJson`] filtra a linha pronta: os
//! objetos `fields`, `span` e `spans`. A captura do painel ([`crate::log_capture`]) usa a mesma
//! lista.
//!
//! No `json`, a mesma passada põe na raiz de cada linha os campos do processo ([`Stamp`]): a
//! versão do app e o commit do build (ADR 0283), com os nomes do `rors_build_info`, e o nome
//! do app, o ambiente e o papel (ADR 0285). O `trace_id` e o `request_id` do span mais interno
//! também sobem para a raiz (ADR 0286), e o tenant em cujo escopo o evento foi emitido entra
//! como `tenant` (ADR 0424).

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

/// Os campos do processo, postos na raiz de toda linha `json`:
/// - `service_version` e `commit` (ADR 0283), os mesmos do evento de início e do `rors_build_info`;
/// - `dirty: true` (ADR 0303) quando o binário veio de uma árvore com mudanças não commitadas, o
///   mesmo do rótulo `dirty` do `rors_build_info`;
/// - `service`, `env` e `role` (ADR 0285): `app.name`, o ambiente e o papel do processo.
///
/// Um valor ausente fica de fora.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stamp {
    pub(crate) service: Option<String>,
    pub(crate) env: Option<String>,
    pub(crate) role: Option<&'static str>,
    pub(crate) service_version: Option<String>,
    pub(crate) commit: Option<&'static str>,
    pub(crate) dirty: bool,
}

impl Stamp {
    /// Só o commit do binário do `rors build`: o [`crate::init_tracing`] não conhece o app.
    pub(crate) fn of_build() -> Self {
        Self { commit: crate::metrics::build_commit(), dirty: crate::metrics::build_dirty(), ..Self::default() }
    }

    /// Os campos de um processo do app: o nome em `app.name`, o ambiente, o papel (`serve`,
    /// `all`, `worker` ou `scheduler`), a versão de `App::builder().version(..)` e o commit.
    pub(crate) fn of_process(ctx: &rors_core::Ctx, role: &'static str, service_version: Option<&str>) -> Self {
        Self::of_config(ctx.config(), role, service_version)
    }

    /// Os mesmos campos de [`of_process`](Self::of_process), só da configuração: o log do
    /// processo liga antes do boot, para os avisos dele não se perderem.
    pub(crate) fn of_config(config: &rors_core::Config, role: &'static str, service_version: Option<&str>) -> Self {
        let name = &config.framework().app.name;
        Self {
            service: (!name.is_empty()).then(|| name.clone()),
            env: Some(config.env().to_owned()),
            role: Some(role),
            service_version: service_version.map(str::to_owned),
            ..Self::of_build()
        }
    }

    /// Põe os campos na raiz da linha; uma chave que o formatador já escreveu não é trocada.
    fn apply(&self, object: &mut serde_json::Map<String, serde_json::Value>) {
        let pairs = [
            ("service", self.service.as_deref()),
            ("env", self.env.as_deref()),
            ("role", self.role),
            ("service_version", self.service_version.as_deref()),
            ("commit", self.commit),
        ];
        for (key, value) in pairs {
            if let Some(value) = value {
                object.entry(key).or_insert_with(|| serde_json::Value::String(value.to_owned()));
            }
        }
        // Só a marca, nunca `false`: o binário limpo não ganha campo, como no `/metrics`.
        if self.dirty && self.commit.is_some() {
            object.entry("dirty").or_insert(serde_json::Value::Bool(true));
        }
    }
}

/// O formato `json`, com os campos filtrados e a [`Stamp`] na linha pronta.
#[derive(Debug, Clone)]
pub(crate) struct RedactingJson<F> {
    pub(crate) inner: F,
    pub(crate) redaction: Redaction,
    pub(crate) stamp: Stamp,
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
        // O evento é formatado na task que o emitiu: o escopo de tenant dela está visível aqui.
        let tenant = match rors_core::tenant::current() {
            rors_core::tenant::TenantScope::One(id) => Some(id),
            _ => None,
        };
        writer.write_str(&redact_json_line(&line, &self.redaction, &self.stamp, tenant))
    }
}

/// A linha JSON com os campos filtrados e a [`Stamp`] na raiz, mais o `tenant` do escopo, se
/// houver (ADR 0424). Uma linha que não é um objeto JSON (o formatador do `tracing-subscriber`
/// nunca produz isso) não sai: sairia sem filtro.
fn redact_json_line(line: &str, redaction: &Redaction, stamp: &Stamp, tenant: Option<i64>) -> String {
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
    stamp.apply(&mut object);
    lift_correlation(&mut object);
    if let Some(tenant) = tenant {
        // Como os campos de correlação: uma chave que a raiz já tem não é trocada.
        object.entry("tenant").or_insert(serde_json::Value::from(tenant));
    }
    let mut out = serde_json::Value::Object(object).to_string();
    out.push('\n');
    out
}

/// Os campos de correlação que sobem do span para a raiz da linha.
const CORRELATION: [&str; 2] = ["trace_id", "request_id"];

/// Põe na raiz o `trace_id` e o `request_id` do span mais interno que os tem (ADR 0286), já
/// depois da redação. O `-` do span `request` (sem `traceparent` ou sem id) não sobe, e uma
/// chave que a raiz já tem não é trocada. Os spans continuam com os campos.
fn lift_correlation(object: &mut serde_json::Map<String, serde_json::Value>) {
    for key in CORRELATION {
        if object.contains_key(key) {
            continue;
        }
        let from_spans = object.get("spans").and_then(serde_json::Value::as_array).and_then(|spans| {
            spans.iter().rev().find_map(|span| span.get(key).filter(|value| value.as_str() != Some("-")))
        });
        let from_span =
            || object.get("span").and_then(|span| span.get(key)).filter(|value| value.as_str() != Some("-"));
        if let Some(value) = from_spans.or_else(from_span).cloned() {
            object.insert(key.to_owned(), value);
        }
    }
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
        json_with(redaction, Stamp::default(), emit)
    }

    fn json_with(redaction: Redaction, stamp: Stamp, events: impl FnOnce()) -> String {
        let sink = Sink::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(sink.clone())
            .json()
            .event_format(RedactingJson { inner: tracing_subscriber::fmt::format().json(), redaction, stamp })
            .finish();
        tracing::subscriber::with_default(subscriber, events);
        sink.text()
    }

    fn lines(out: &str) -> Vec<serde_json::Value> {
        out.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn every_json_line_carries_the_version_and_the_commit_at_the_root() {
        let stamp = Stamp {
            service: Some("ecommerce".into()),
            env: Some("production".into()),
            role: Some("worker"),
            service_version: Some("1.4.2".into()),
            commit: Some("81bcb940f4ea"),
            dirty: false,
        };
        let out = json_with(Redaction::new::<&str>(&[]), stamp, || {
            tracing::info!("primeiro");
            tracing::warn!(pedido = 9, "segundo");
        });
        let lines = lines(&out);
        assert_eq!(lines.len(), 2, "{out}");
        for line in &lines {
            assert_eq!(line["service"], "ecommerce", "{out}");
            assert_eq!(line["env"], "production", "{out}");
            assert_eq!(line["role"], "worker", "{out}");
            assert_eq!(line["service_version"], "1.4.2", "{out}");
            assert_eq!(line["commit"], "81bcb940f4ea", "{out}");
        }
        assert_eq!(lines[1]["fields"]["pedido"], 9, "os campos do evento seguem em `fields`: {out}");
    }

    #[test]
    fn a_dirty_build_marks_every_json_line_and_a_clean_one_does_not() {
        let stamp = Stamp { commit: Some("81bcb940f4ea"), dirty: true, ..Stamp::default() };
        let out = json_with(Redaction::new::<&str>(&[]), stamp, || {
            tracing::info!("primeiro");
            tracing::info!(dirty = "do evento", "segundo");
        });
        let lines = lines(&out);
        assert_eq!(lines.len(), 2, "{out}");
        for line in &lines {
            assert_eq!(line["dirty"], serde_json::Value::Bool(true), "{out}");
        }
        assert_eq!(lines[1]["fields"]["dirty"], "do evento", "o campo do evento fica em `fields`: {out}");
        // O build limpo não ganha campo, nem `false`.
        let clean =
            json_with(Redaction::new::<&str>(&[]), Stamp { commit: Some("81bcb940f4ea"), ..Stamp::default() }, || {
                tracing::info!("x");
            });
        assert!(lines_of(&clean).get("dirty").is_none(), "{clean}");
        // Sem commit, não há de que o binário se afaste: sem marca, como no `/metrics`.
        let orphan = json_with(Redaction::new::<&str>(&[]), Stamp { dirty: true, ..Stamp::default() }, || {
            tracing::info!("x");
        });
        assert!(lines_of(&orphan).get("dirty").is_none(), "{orphan}");
    }

    fn lines_of(out: &str) -> serde_json::Value {
        lines(out).into_iter().next().expect("uma linha")
    }

    #[test]
    fn a_missing_version_or_commit_is_left_out_and_an_event_field_is_kept() {
        let stamp = Stamp { commit: Some("81bcb940f4ea"), ..Stamp::default() };
        let out = json_with(Redaction::new(&DEFAULT_FILTER_FIELDS), stamp, || {
            tracing::info!(commit = "do evento", password = "hunter2", "entrou");
        });
        let line = &lines(&out)[0];
        for key in ["service", "env", "role", "service_version"] {
            assert!(line.get(key).is_none(), "{key}: {out}");
        }
        assert_eq!(line["commit"], "81bcb940f4ea");
        assert_eq!(line["fields"]["commit"], "do evento");
        assert_eq!(line["fields"]["password"], FILTERED, "a redação continua: {out}");
        let none = json_with(Redaction::new::<&str>(&[]), Stamp::default(), || tracing::info!("x"));
        let line = &lines(&none)[0];
        assert!(line.get("service_version").is_none() && line.get("commit").is_none(), "{none}");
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
        // A mensagem diz qual valor vazou pela posição, sem repetir o valor nem a saída.
        for (i, filtered) in ["hunter2", "42", "tok-9", "abc123"].into_iter().enumerate() {
            assert!(!out.contains(filtered), "o valor filtrado nº {i} vazou no formato pretty");
        }
        assert!(out.contains("password=[FILTERED]") && out.contains("Api_Key=[FILTERED]"), "{out}");
        assert!(out.contains("authorization=[FILTERED]"), "o campo do span: {out}");
        assert!(out.contains("user_id=7") && out.contains("request_id=\"req-1\"") && out.contains("entrou"), "{out}");
    }

    #[test]
    fn the_json_format_hides_the_event_and_span_fields() {
        let out = json(Redaction::new(&DEFAULT_FILTER_FIELDS));
        for (i, filtered) in ["hunter2", "tok-9", "abc123"].into_iter().enumerate() {
            assert!(!out.contains(filtered), "o valor filtrado nº {i} vazou no formato JSON");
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
    fn the_tenant_of_the_scope_goes_to_the_root_of_the_json_line() {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let out = json_with(Redaction::new(&DEFAULT_FILTER_FIELDS), Stamp::default(), || {
            runtime.block_on(async {
                rors_core::tenant::with_tenant(7_i64, async { tracing::info!("no tenant") }).await;
                rors_core::tenant::across_tenants(async { tracing::info!("em todos") }).await;
                rors_core::tenant::with_tenant(8_i64, async { tracing::info!(tenant = "campo", "com campo") }).await;
            });
            tracing::info!("fora de escopo");
        });
        let lines = lines(&out);
        assert_eq!(lines[0]["tenant"], 7, "{out}");
        assert!(lines[1].get("tenant").is_none(), "`across_tenants` não é um tenant: {out}");
        assert_eq!(lines[2]["tenant"], 8, "o campo do evento fica em `fields`: {out}");
        assert_eq!(lines[2]["fields"]["tenant"], "campo");
        assert!(lines[3].get("tenant").is_none(), "{out}");
        // Uma raiz que já tem a chave não é trocada.
        let kept =
            redact_json_line("{\"tenant\":\"x\"}", &Redaction::new(&DEFAULT_FILTER_FIELDS), &Stamp::default(), Some(9));
        assert!(kept.contains("\"tenant\":\"x\""), "{kept}");
    }

    #[test]
    fn the_trace_and_request_ids_of_the_innermost_span_go_to_the_root() {
        let out = json_with(Redaction::new(&DEFAULT_FILTER_FIELDS), Stamp::default(), || {
            let request =
                tracing::info_span!("request", request_id = "req-1", trace_id = "4bf92f3577b34da6a3ce929d0e0e4736");
            request.in_scope(|| {
                tracing::info!("na requisição");
                tracing::info_span!("job", request_id = "req-2").in_scope(|| tracing::info!("no span de dentro"));
            });
            tracing::info_span!("request", request_id = "req-3", trace_id = "-")
                .in_scope(|| tracing::info!("sem trace"));
            tracing::info!("fora de span");
        });
        let lines = lines(&out);
        assert_eq!(lines[0]["trace_id"], "4bf92f3577b34da6a3ce929d0e0e4736", "{out}");
        assert_eq!(lines[0]["request_id"], "req-1", "{out}");
        assert_eq!(lines[0]["span"]["trace_id"], "4bf92f3577b34da6a3ce929d0e0e4736", "o span continua com o campo");
        assert_eq!(lines[1]["request_id"], "req-2", "o span mais interno vence: {out}");
        assert_eq!(lines[1]["trace_id"], "4bf92f3577b34da6a3ce929d0e0e4736", "o de fora completa: {out}");
        assert!(lines[2].get("trace_id").is_none(), "o `-` não sobe: {out}");
        assert_eq!(lines[2]["request_id"], "req-3");
        assert!(lines[3].get("trace_id").is_none() && lines[3].get("request_id").is_none(), "{out}");
    }

    #[test]
    fn an_empty_list_shows_everything() {
        assert!(pretty(Redaction::new::<&str>(&[])).contains("hunter2"));
        assert!(json(Redaction::new::<&str>(&[])).contains("hunter2"));
    }

    #[test]
    fn a_line_that_is_not_a_json_object_is_dropped() {
        let out = redact_json_line("password=hunter2\n", &Redaction::new(&["password"]), &Stamp::default(), None);
        assert!(!out.contains("hunter2") && out.contains("descartada"), "{out}");
    }
}
