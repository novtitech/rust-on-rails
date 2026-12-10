//! Métricas da aplicação no `/metrics` (ADR 0212 e ADR 0213): contadores, gauges e
//! histogramas declarados como `static`.
//!
//! ```
//! use rors_core::app_metrics::{Counter, DURATION_BUCKETS, Gauge, Histogram};
//!
//! /// Pedidos feitos, por forma de pagamento.
//! static ORDERS_PLACED: Counter<1> = Counter::new("orders_placed_total", "Pedidos feitos.", ["payment_method"]);
//! /// Carrinhos abertos agora.
//! static OPEN_CARTS: Gauge<0> = Gauge::new("open_carts", "Carrinhos abertos.", []);
//! /// Duração do checkout.
//! static CHECKOUT: Histogram<0> =
//!     Histogram::new("checkout_duration_seconds", "Duração do checkout.", [], &DURATION_BUCKETS);
//!
//! ORDERS_PLACED.inc(["pix"]);
//! ORDERS_PLACED.add(["boleto"], 2);
//! assert_eq!(ORDERS_PLACED.get(["pix"]), 1);
//! OPEN_CARTS.inc([]);
//! OPEN_CARTS.dec([]);
//! OPEN_CARTS.set([], 12);
//! assert_eq!(OPEN_CARTS.get([]), 12);
//! CHECKOUT.observe([], 0.042);
//! assert_eq!(CHECKOUT.count([]), 1);
//! ```
//!
//! - O nome e os rótulos são conferidos na compilação: num `static`, uma declaração inválida
//!   não compila (`RORS-OBS-001`). O número de valores em `inc` é o de rótulos, pelo tipo.
//!   Só um contador termina em `_total`.
//!
//! ```compile_fail,E0080
//! use rors_core::app_metrics::Counter;
//!
//! // Sem o sufixo `_total`: não compila.
//! static PLACED: Counter<0> = Counter::new("orders_placed", "Pedidos feitos.", []);
//! ```
//!
//! ```compile_fail,E0080
//! use rors_core::app_metrics::Gauge;
//!
//! // Um gauge com `_total`: não compila (o sufixo é só de contador).
//! static OPEN: Gauge<0> = Gauge::new("open_carts_total", "Carrinhos abertos.", []);
//! ```
//!
//! ```compile_fail,E0080
//! use rors_core::app_metrics::Histogram;
//!
//! // Baldes fora de ordem: não compila.
//! static CHECKOUT: Histogram<0> = Histogram::new("checkout_seconds", "Checkout.", [], &[1.0, 0.5]);
//! ```
//! - A métrica entra no `/metrics` no primeiro uso, com o mesmo acesso das métricas do
//!   framework. Duas métricas com o mesmo nome: vale a primeira (`RORS-OBS-002`, no log).
//! - Cada métrica tem até [`MAX_SERIES`] combinações de valores; as demais, e os valores
//!   acima de [`MAX_LABEL_VALUE`] bytes, vão para a série com todos os rótulos em [`OTHER`]
//!   (`RORS-OBS-003`, no log, uma vez). Um valor vindo do usuário não cria séries sem fim.

mod rules;

use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use rules::{buckets_ok, ends_with_total, has_newline, labels_ok, reserved, snake_case};

/// Rótulos por métrica, no máximo.
pub const MAX_LABELS: usize = 5;

/// Combinações de valores por métrica, no máximo; as seguintes vão para [`OTHER`].
pub const MAX_SERIES: usize = 1000;

/// Tamanho máximo de um valor de rótulo, em bytes; um maior vai para [`OTHER`].
pub const MAX_LABEL_VALUE: usize = 128;

/// Baldes por histograma, no máximo.
pub const MAX_BUCKETS: usize = 20;

/// Valor de todos os rótulos da série que junta o que passou dos limites.
pub const OTHER: &str = "__other__";

/// Baldes de duração em segundos, de 5 ms a 10 s: os do OpenTelemetry para HTTP.
pub const DURATION_BUCKETS: [f64; 14] =
    [0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0];

/// Prefixos das métricas do framework, que uma métrica da aplicação não pode usar.
const RESERVED_PREFIXES: [&str; 6] = ["rors_", "http_", "db_", "tokio_", "process_", "jobs_"];

/// O que é comum às métricas: nome, rótulos, séries com limite e o registro no `/metrics`.
struct Store<const N: usize, V> {
    name: &'static str,
    help: &'static str,
    labels: [&'static str; N],
    series: Mutex<Vec<(Vec<Box<str>>, V)>>,
    registered: AtomicBool,
    capped: AtomicBool,
}

impl<const N: usize, V: Default> Store<N, V> {
    /// Confere o que vale para todo tipo; o nome, cada tipo confere antes.
    const fn new(name: &'static str, help: &'static str, labels: [&'static str; N]) -> Self {
        assert!(
            snake_case(name) && !reserved(name),
            "[RORS-OBS-001] nome de métrica inválido: use minúsculas, dígitos e `_`, até 100, fora dos prefixos do \
             framework (rors_, http_, db_, tokio_, process_, jobs_)"
        );
        assert!(
            !help.is_empty() && help.len() <= 200 && !has_newline(help),
            "[RORS-OBS-001] descrição de métrica inválida: use uma frase de 1 a 200 bytes, sem quebra de linha"
        );
        assert!(N <= MAX_LABELS, "[RORS-OBS-001] uma métrica tem até 5 rótulos");
        assert!(labels_ok(&labels), "[RORS-OBS-001] rótulo inválido: use minúsculas, dígitos e `_`, sem repetir");
        Self {
            name,
            help,
            labels,
            series: Mutex::new(Vec::new()),
            registered: AtomicBool::new(false),
            capped: AtomicBool::new(false),
        }
    }

    /// Aplica `f` ao valor da série `values`, criando-a, ou ao de [`OTHER`] se passou dos limites.
    fn update(&self, values: [&str; N], f: impl FnOnce(&mut V)) {
        let mut series = self.series.lock().unwrap_or_else(PoisonError::into_inner);
        let fits = values.iter().all(|v| v.len() <= MAX_LABEL_VALUE);
        let found = fits.then(|| series.iter().position(|(key, _)| same(key, &values))).flatten();
        let index = match found {
            Some(index) => index,
            None if fits && series.len() < MAX_SERIES => push(&mut series, &values),
            None => {
                if !self.capped.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        target: "rors.metrics",
                        metric = self.name,
                        "[RORS-OBS-003] a métrica passou de {MAX_SERIES} séries ou recebeu um valor acima de \
                         {MAX_LABEL_VALUE} bytes; o excedente vai para `{OTHER}`. Use valores de um conjunto fechado"
                    );
                }
                let other = [OTHER; N];
                match series.iter().position(|(key, _)| same(key, &other)) {
                    Some(index) => index,
                    None => push(&mut series, &other),
                }
            }
        };
        if let Some((_, value)) = series.get_mut(index) {
            f(value);
        }
    }

    /// Lê o valor da série `values`, se ela existe.
    fn read<R>(&self, values: [&str; N], f: impl FnOnce(&V) -> R) -> Option<R> {
        let series = self.series.lock().unwrap_or_else(PoisonError::into_inner);
        series.iter().find(|(key, _)| same(key, &values)).map(|(_, value)| f(value))
    }

    /// As linhas `# HELP` e `# TYPE` e, para cada série em ordem, os rótulos já escritos.
    fn render(&self, kind: &str, out: &mut String, mut row: impl FnMut(&mut String, &str, &V)) {
        let series = self.series.lock().unwrap_or_else(PoisonError::into_inner);
        let mut rows: Vec<_> = series.iter().collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        // Escrever numa `String` não falha: os `Result` abaixo são sempre `Ok`.
        let _ = writeln!(out, "# HELP {} {}", self.name, self.help);
        let _ = writeln!(out, "# TYPE {} {kind}", self.name);
        for (values, value) in rows {
            let labels: Vec<String> =
                self.labels.iter().zip(values).map(|(label, value)| format!("{label}=\"{}\"", escape(value))).collect();
            row(out, &labels.join(","), value);
        }
    }
}

impl<const N: usize, V> Store<N, V> {
    /// Põe a métrica no `/metrics` no primeiro uso; um nome repetido fica de fora.
    fn register(&self, family: &'static dyn Family) {
        if !self.registered.swap(true, Ordering::AcqRel) {
            let mut registry = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
            if registry.iter().any(|m| m.name() == self.name) {
                tracing::warn!(
                    target: "rors.metrics",
                    metric = self.name,
                    "[RORS-OBS-002] duas métricas da aplicação com o mesmo nome; só a primeira usada aparece no \
                     `/metrics`. Dê nomes diferentes"
                );
            } else {
                registry.push(family);
            }
        }
    }
}

fn push<V: Default>(series: &mut Vec<(Vec<Box<str>>, V)>, values: &[&str]) -> usize {
    series.push((values.iter().map(|v| Box::from(*v)).collect(), V::default()));
    series.len().saturating_sub(1)
}

fn same(key: &[Box<str>], values: &[&str]) -> bool {
    key.len() == values.len() && key.iter().zip(values).all(|(k, v)| &**k == *v)
}

/// `nome{rótulos}` ou só `nome`, sem rótulos.
fn series_name(out: &mut String, name: &str, suffix: &str, labels: &str) {
    out.push_str(name);
    out.push_str(suffix);
    if !labels.is_empty() {
        out.push('{');
        out.push_str(labels);
        out.push('}');
    }
}

/// Um contador da aplicação com `N` rótulos, declarado como `static` (veja o módulo).
pub struct Counter<const N: usize>(Store<N, u64>);

impl<const N: usize> std::fmt::Debug for Counter<N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Counter").field("name", &self.0.name).field("labels", &self.0.labels).finish_non_exhaustive()
    }
}

impl<const N: usize> Counter<N> {
    /// Declara o contador `name` (minúsculas, dígitos e `_`, terminado em `_total`, fora dos
    /// prefixos do framework), com a descrição `help` e os nomes dos rótulos.
    ///
    /// # Panics
    ///
    /// Com nome, descrição ou rótulos inválidos (`RORS-OBS-001`). Num `static`, isso acontece
    /// na compilação, que é o uso esperado.
    #[must_use]
    pub const fn new(name: &'static str, help: &'static str, labels: [&'static str; N]) -> Self {
        assert!(ends_with_total(name), "[RORS-OBS-001] o nome de um contador termina em `_total`");
        Self(Store::new(name, help, labels))
    }

    /// Soma 1 na série dos valores `values` (na ordem dos rótulos).
    pub fn inc(&'static self, values: [&str; N]) {
        self.add(values, 1);
    }

    /// Soma `by` na série dos valores `values` (na ordem dos rótulos).
    pub fn add(&'static self, values: [&str; N], by: u64) {
        self.0.register(self);
        self.0.update(values, |count| *count = count.saturating_add(by));
    }

    /// O valor atual da série `values` (0 se ainda não existe).
    pub fn get(&self, values: [&str; N]) -> u64 {
        self.0.read(values, |count| *count).unwrap_or(0)
    }
}

/// Um valor que sobe e desce (fila, conexões, itens em estoque), com `N` rótulos, declarado
/// como `static` (veja o módulo).
pub struct Gauge<const N: usize>(Store<N, i64>);

impl<const N: usize> std::fmt::Debug for Gauge<N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gauge").field("name", &self.0.name).field("labels", &self.0.labels).finish_non_exhaustive()
    }
}

impl<const N: usize> Gauge<N> {
    /// Declara o gauge `name` (minúsculas, dígitos e `_`, sem terminar em `_total`, fora dos
    /// prefixos do framework), com a descrição `help` e os nomes dos rótulos.
    ///
    /// # Panics
    ///
    /// Com nome, descrição ou rótulos inválidos (`RORS-OBS-001`). Num `static`, isso acontece
    /// na compilação, que é o uso esperado.
    #[must_use]
    pub const fn new(name: &'static str, help: &'static str, labels: [&'static str; N]) -> Self {
        assert!(!ends_with_total(name), "[RORS-OBS-001] só o nome de um contador termina em `_total`");
        Self(Store::new(name, help, labels))
    }

    /// Troca o valor da série `values` por `value`.
    pub fn set(&'static self, values: [&str; N], value: i64) {
        self.0.register(self);
        self.0.update(values, |current| *current = value);
    }

    /// Soma `by` (que pode ser negativo) na série `values`, sem estourar.
    pub fn add(&'static self, values: [&str; N], by: i64) {
        self.0.register(self);
        self.0.update(values, |current| *current = current.saturating_add(by));
    }

    /// Soma 1 na série `values`.
    pub fn inc(&'static self, values: [&str; N]) {
        self.add(values, 1);
    }

    /// Tira 1 da série `values`.
    pub fn dec(&'static self, values: [&str; N]) {
        self.add(values, -1);
    }

    /// O valor atual da série `values` (0 se ainda não existe).
    pub fn get(&self, values: [&str; N]) -> i64 {
        self.0.read(values, |value| *value).unwrap_or(0)
    }
}

/// As contagens de um histograma: por balde (não acumuladas), a soma e o total.
#[derive(Default)]
struct Observations {
    buckets: Vec<u64>,
    sum: f64,
    count: u64,
}

/// A distribuição de um valor (duração, tamanho) em baldes fixos, com `N` rótulos,
/// declarada como `static` (veja o módulo).
pub struct Histogram<const N: usize> {
    store: Store<N, Observations>,
    limits: &'static [f64],
}

impl<const N: usize> std::fmt::Debug for Histogram<N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Histogram")
            .field("name", &self.store.name)
            .field("labels", &self.store.labels)
            .field("buckets", &self.limits)
            .finish_non_exhaustive()
    }
}

impl<const N: usize> Histogram<N> {
    /// Declara o histograma `name` (minúsculas, dígitos e `_`, sem terminar em `_total`, fora
    /// dos prefixos do framework), com a descrição `help`, os nomes dos rótulos e os limites
    /// dos baldes: de 1 a [`MAX_BUCKETS`], finitos e crescentes, como [`DURATION_BUCKETS`].
    ///
    /// # Panics
    ///
    /// Com nome, descrição, rótulos ou baldes inválidos (`RORS-OBS-001`). Num `static`, isso
    /// acontece na compilação, que é o uso esperado.
    #[must_use]
    pub const fn new(
        name: &'static str,
        help: &'static str,
        labels: [&'static str; N],
        buckets: &'static [f64],
    ) -> Self {
        assert!(!ends_with_total(name), "[RORS-OBS-001] só o nome de um contador termina em `_total`");
        assert!(
            buckets_ok(buckets),
            "[RORS-OBS-001] baldes de histograma inválidos: use de 1 a 20 limites finitos e crescentes"
        );
        Self { store: Store::new(name, help, labels), limits: buckets }
    }

    /// Registra `value` na série `values`. Um valor que não é finito (`NaN`, infinito) é
    /// ignorado: ele estragaria a soma da série para sempre.
    pub fn observe(&'static self, values: [&str; N], value: f64) {
        if !value.is_finite() {
            return;
        }
        self.store.register(self);
        let bucket = self.limits.iter().position(|limit| value <= *limit);
        self.store.update(values, |obs| {
            obs.buckets.resize(self.limits.len(), 0);
            if let Some(count) = bucket.and_then(|i| obs.buckets.get_mut(i)) {
                *count = count.saturating_add(1);
            }
            obs.sum += value;
            obs.count = obs.count.saturating_add(1);
        });
    }

    /// Quantos valores a série `values` recebeu (0 se ainda não existe).
    pub fn count(&self, values: [&str; N]) -> u64 {
        self.store.read(values, |obs| obs.count).unwrap_or(0)
    }

    /// A soma dos valores da série `values` (0 se ainda não existe).
    pub fn sum(&self, values: [&str; N]) -> f64 {
        self.store.read(values, |obs| obs.sum).unwrap_or(0.0)
    }
}

/// Uma métrica da aplicação, para o `/metrics`.
trait Family: Send + Sync {
    fn name(&self) -> &'static str;
    fn render(&self, out: &mut String);
}

impl<const N: usize> Family for Counter<N> {
    fn name(&self) -> &'static str {
        self.0.name
    }

    fn render(&self, out: &mut String) {
        let name = self.0.name;
        self.0.render("counter", out, |out, labels, count| {
            series_name(out, name, "", labels);
            let _ = writeln!(out, " {count}");
        });
    }
}

impl<const N: usize> Family for Gauge<N> {
    fn name(&self) -> &'static str {
        self.0.name
    }

    fn render(&self, out: &mut String) {
        let name = self.0.name;
        self.0.render("gauge", out, |out, labels, value| {
            series_name(out, name, "", labels);
            let _ = writeln!(out, " {value}");
        });
    }
}

impl<const N: usize> Family for Histogram<N> {
    fn name(&self) -> &'static str {
        self.store.name
    }

    fn render(&self, out: &mut String) {
        let name = self.store.name;
        self.store.render("histogram", out, |out, labels, obs| {
            let sep = if labels.is_empty() { "" } else { "," };
            let mut cumulative = 0_u64;
            for (limit, count) in self.limits.iter().zip(obs.buckets.iter().chain(std::iter::repeat(&0))) {
                cumulative = cumulative.saturating_add(*count);
                let _ = writeln!(out, "{name}_bucket{{{labels}{sep}le=\"{limit}\"}} {cumulative}");
            }
            let _ = writeln!(out, "{name}_bucket{{{labels}{sep}le=\"+Inf\"}} {}", obs.count);
            series_name(out, name, "_sum", labels);
            let _ = writeln!(out, " {}", obs.sum);
            series_name(out, name, "_count", labels);
            let _ = writeln!(out, " {}", obs.count);
        });
    }
}

static REGISTRY: Mutex<Vec<&'static dyn Family>> = Mutex::new(Vec::new());

/// As métricas da aplicação já usadas, no formato texto do Prometheus, em ordem de nome.
#[must_use]
pub fn render() -> String {
    let mut families: Vec<&'static dyn Family> = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner).clone();
    families.sort_by_key(|f| f.name());
    let mut out = String::new();
    for family in families {
        family.render(&mut out);
    }
    out
}

/// Valor de rótulo no formato do Prometheus: `\`, `"` e a quebra de linha escapados.
fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    static SIGNUPS: Counter<0> = Counter::new("app_signups_total", "Cadastros.", []);
    static ORDERS: Counter<2> = Counter::new("app_orders_total", "Pedidos \"feitos\".", ["method", "plan"]);
    static CAPPED: Counter<1> = Counter::new("app_capped_total", "Limite de séries.", ["key"]);
    static TWIN: Counter<0> = Counter::new("app_signups_total", "Repetido.", []);
    static LONG: Counter<1> = Counter::new("app_long_total", "Valores longos.", ["key"]);
    static QUEUE: Gauge<1> = Gauge::new("app_queue_size", "Itens na fila.", ["queue"]);
    static GAUGE_CAPPED: Gauge<1> = Gauge::new("app_gauge_capped", "Limite de séries.", ["key"]);
    static LATENCY: Histogram<1> = Histogram::new("app_latency_seconds", "Latência.", ["route"], &[0.125, 0.5, 1.0]);
    static PLAIN: Histogram<0> = Histogram::new("app_plain_bytes", "Tamanhos.", [], &[10.0]);

    #[test]
    fn counters_render_in_prometheus_format_once_used() {
        assert!(!render().contains("app_orders_total"), "sem uso, fora do `/metrics`");
        SIGNUPS.inc([]);
        ORDERS.inc(["pix", "pro"]);
        ORDERS.add(["pix", "pro"], 2);
        ORDERS.inc(["boleto \"x\"\n", "free"]);
        let text = render();
        assert!(
            text.contains("# HELP app_orders_total Pedidos \"feitos\".\n# TYPE app_orders_total counter\n"),
            "{text}"
        );
        assert!(text.contains("app_orders_total{method=\"pix\",plan=\"pro\"} 3\n"), "{text}");
        assert!(text.contains("app_orders_total{method=\"boleto \\\"x\\\"\\n\",plan=\"free\"} 1\n"), "{text}");
        assert!(text.contains("app_signups_total 1\n"), "{text}");
        assert!(text.find("app_orders_total").unwrap() < text.find("app_signups_total").unwrap(), "em ordem de nome");
        assert_eq!(ORDERS.get(["pix", "pro"]), 3);

        // O segundo contador com o mesmo nome conta, mas não aparece duas vezes.
        TWIN.inc([]);
        assert_eq!(render().matches("# TYPE app_signups_total counter").count(), 1);
    }

    #[test]
    fn series_beyond_the_limit_and_long_values_go_to_other() {
        for i in 0..MAX_SERIES + 10 {
            CAPPED.inc([&format!("k{i}")]);
        }
        CAPPED.inc([&"x".repeat(MAX_LABEL_VALUE + 1)]);
        assert_eq!(CAPPED.get(["k0"]), 1);
        assert_eq!(CAPPED.get([&format!("k{MAX_SERIES}")]), 0);
        assert_eq!(CAPPED.get([OTHER]), 11);
        assert_eq!(CAPPED.0.series.lock().unwrap().len(), MAX_SERIES + 1, "só uma série a mais");
    }

    #[test]
    fn a_long_value_goes_to_other_even_below_the_series_limit() {
        LONG.inc([&"x".repeat(MAX_LABEL_VALUE + 1)]);
        LONG.inc([&"y".repeat(MAX_LABEL_VALUE)]);
        assert_eq!(LONG.get([OTHER]), 1);
        assert_eq!(LONG.get([&"y".repeat(MAX_LABEL_VALUE)]), 1, "no limite ainda vale");
    }

    #[test]
    fn gauges_go_up_down_and_are_set() {
        QUEUE.inc(["mail"]);
        QUEUE.inc(["mail"]);
        QUEUE.dec(["mail"]);
        QUEUE.add(["audit"], -3);
        assert_eq!((QUEUE.get(["mail"]), QUEUE.get(["audit"])), (1, -3));
        QUEUE.set(["mail"], 40);
        QUEUE.add(["mail"], i64::MAX);
        assert_eq!(QUEUE.get(["mail"]), i64::MAX, "satura em vez de estourar");
        let text = render();
        assert!(text.contains("# HELP app_queue_size Itens na fila.\n# TYPE app_queue_size gauge\n"), "{text}");
        assert!(text.contains("app_queue_size{queue=\"audit\"} -3\n"), "{text}");
    }

    #[test]
    fn gauge_series_beyond_the_limit_go_to_other() {
        for i in 0..MAX_SERIES + 3 {
            GAUGE_CAPPED.set([&format!("k{i}")], 5);
        }
        assert_eq!(GAUGE_CAPPED.get([OTHER]), 5, "o último valor do excedente");
        assert_eq!(GAUGE_CAPPED.0.series.lock().unwrap().len(), MAX_SERIES + 1);
    }

    #[test]
    fn histograms_render_cumulative_buckets_sum_and_count() {
        for value in [0.0625, 0.125, 0.25, 2.0] {
            LATENCY.observe(["/a"], value);
        }
        LATENCY.observe(["/a"], f64::NAN);
        LATENCY.observe(["/a"], f64::INFINITY);
        assert_eq!(LATENCY.count(["/a"]), 4, "NaN e infinito ficam de fora");
        assert!((LATENCY.sum(["/a"]) - 2.4375).abs() < 1e-9);
        let text = render();
        assert!(text.contains("# TYPE app_latency_seconds histogram\n"), "{text}");
        for line in [
            "app_latency_seconds_bucket{route=\"/a\",le=\"0.125\"} 2\n",
            "app_latency_seconds_bucket{route=\"/a\",le=\"0.5\"} 3\n",
            "app_latency_seconds_bucket{route=\"/a\",le=\"1\"} 3\n",
            "app_latency_seconds_bucket{route=\"/a\",le=\"+Inf\"} 4\n",
            "app_latency_seconds_count{route=\"/a\"} 4\n",
        ] {
            assert!(text.contains(line), "{line}: {text}");
        }
        assert!(text.contains("app_latency_seconds_sum{route=\"/a\"} 2.4375\n"), "{text}");

        PLAIN.observe([], 3.0);
        let text = render();
        assert!(
            text.contains("app_plain_bytes_bucket{le=\"10\"} 1\napp_plain_bytes_bucket{le=\"+Inf\"} 1\n"),
            "{text}"
        );
        assert!(text.contains("app_plain_bytes_sum 3\napp_plain_bytes_count 1\n"), "{text}");
    }

    #[test]
    fn names_are_checked_by_kind() {
        assert!(ends_with_total("orders_placed_total") && !ends_with_total("open_carts"));
        assert!(buckets_ok(&DURATION_BUCKETS));
    }
}
