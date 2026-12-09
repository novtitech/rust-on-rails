//! Métricas da aplicação no `/metrics` (ADR 0212): contadores declarados como `static`.
//!
//! ```
//! use rors_core::app_metrics::Counter;
//!
//! /// Pedidos feitos, por forma de pagamento.
//! static ORDERS_PLACED: Counter<1> = Counter::new("orders_placed_total", "Pedidos feitos.", ["payment_method"]);
//!
//! ORDERS_PLACED.inc(["pix"]);
//! ORDERS_PLACED.add(["boleto"], 2);
//! assert_eq!(ORDERS_PLACED.get(["pix"]), 1);
//! ```
//!
//! - O nome e os rótulos são conferidos na compilação: num `static`, uma declaração inválida
//!   não compila (`RORS-OBS-001`). O número de valores em `inc` é o de rótulos, pelo tipo.
//!
//! ```compile_fail,E0080
//! use rors_core::app_metrics::Counter;
//!
//! // Sem o sufixo `_total`: não compila.
//! static PLACED: Counter<0> = Counter::new("orders_placed", "Pedidos feitos.", []);
//! ```
//! - O contador entra no `/metrics` no primeiro uso, com o mesmo acesso das métricas do
//!   framework. Dois contadores com o mesmo nome: vale o primeiro (`RORS-OBS-002`, no log).
//! - Cada contador tem até [`MAX_SERIES`] combinações de valores; as demais, e os valores
//!   acima de [`MAX_LABEL_VALUE`] bytes, somam na série com todos os rótulos em [`OTHER`]
//!   (`RORS-OBS-003`, no log, uma vez). Um valor vindo do usuário não cria séries sem fim.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// Rótulos por contador, no máximo.
pub const MAX_LABELS: usize = 5;

/// Combinações de valores por contador, no máximo; as seguintes vão para [`OTHER`].
pub const MAX_SERIES: usize = 1000;

/// Tamanho máximo de um valor de rótulo, em bytes; um maior vai para [`OTHER`].
pub const MAX_LABEL_VALUE: usize = 128;

/// Valor de todos os rótulos da série que junta o que passou dos limites.
pub const OTHER: &str = "__other__";

/// Prefixos das métricas do framework, que um contador da aplicação não pode usar.
const RESERVED_PREFIXES: [&str; 6] = ["rors_", "http_", "db_", "tokio_", "process_", "jobs_"];

/// Um contador da aplicação com `N` rótulos, declarado como `static` (veja o módulo).
pub struct Counter<const N: usize> {
    name: &'static str,
    help: &'static str,
    labels: [&'static str; N],
    series: Mutex<Vec<(Vec<Box<str>>, u64)>>,
    registered: AtomicBool,
    capped: AtomicBool,
}

impl<const N: usize> std::fmt::Debug for Counter<N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Counter").field("name", &self.name).field("labels", &self.labels).finish_non_exhaustive()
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
        assert!(
            snake_case(name) && ends_with_total(name) && !reserved(name),
            "[RORS-OBS-001] nome de métrica inválido: use minúsculas, dígitos e `_`, até 100, terminado em `_total` \
             e fora dos prefixos do framework (rors_, http_, db_, tokio_, process_, jobs_)"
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

    /// Soma 1 na série dos valores `values` (na ordem dos rótulos).
    pub fn inc(&'static self, values: [&str; N]) {
        self.add(values, 1);
    }

    /// Soma `by` na série dos valores `values` (na ordem dos rótulos).
    pub fn add(&'static self, values: [&str; N], by: u64) {
        self.register();
        let mut series = self.series.lock().unwrap_or_else(PoisonError::into_inner);
        let fits = values.iter().all(|v| v.len() <= MAX_LABEL_VALUE);
        let found = fits.then(|| series.iter().position(|(key, _)| same(key, &values))).flatten();
        let index = match found {
            Some(index) => index,
            None if fits && series.len() < MAX_SERIES => {
                series.push((values.iter().map(|v| Box::from(*v)).collect(), 0));
                series.len().saturating_sub(1)
            }
            None => {
                if !self.capped.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        target: "rors.metrics",
                        metric = self.name,
                        "[RORS-OBS-003] a métrica passou de {MAX_SERIES} séries ou recebeu um valor acima de \
                         {MAX_LABEL_VALUE} bytes; o excedente soma em `{OTHER}`. Use valores de um conjunto fechado"
                    );
                }
                let other = [OTHER; N];
                match series.iter().position(|(key, _)| same(key, &other)) {
                    Some(index) => index,
                    None => {
                        series.push((other.iter().map(|v| Box::from(*v)).collect(), 0));
                        series.len().saturating_sub(1)
                    }
                }
            }
        };
        if let Some((_, count)) = series.get_mut(index) {
            *count = count.saturating_add(by);
        }
    }

    /// O valor atual da série `values` (0 se ainda não existe).
    pub fn get(&self, values: [&str; N]) -> u64 {
        let series = self.series.lock().unwrap_or_else(PoisonError::into_inner);
        series.iter().find(|(key, _)| same(key, &values)).map_or(0, |(_, count)| *count)
    }

    fn register(&'static self) {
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
                registry.push(self);
            }
        }
    }
}

fn same(key: &[Box<str>], values: &[&str]) -> bool {
    key.len() == values.len() && key.iter().zip(values).all(|(k, v)| &**k == *v)
}

/// Uma métrica da aplicação, para o `/metrics`.
trait Family: Send + Sync {
    fn name(&self) -> &'static str;
    fn render(&self, out: &mut String);
}

impl<const N: usize> Family for Counter<N> {
    fn name(&self) -> &'static str {
        self.name
    }

    fn render(&self, out: &mut String) {
        let series = self.series.lock().unwrap_or_else(PoisonError::into_inner);
        let mut rows: Vec<_> = series.iter().collect();
        rows.sort();
        // Escrever numa `String` não falha: os `Result` abaixo são sempre `Ok`.
        let _ = writeln!(out, "# HELP {} {}", self.name, self.help);
        let _ = writeln!(out, "# TYPE {} counter", self.name);
        for (values, count) in rows {
            let labels: Vec<String> =
                self.labels.iter().zip(values).map(|(label, value)| format!("{label}=\"{}\"", escape(value))).collect();
            if labels.is_empty() {
                let _ = writeln!(out, "{} {count}", self.name);
            } else {
                let _ = writeln!(out, "{}{{{}}} {count}", self.name, labels.join(","));
            }
        }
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

const fn snake_case(name: &str) -> bool {
    let mut rest = name.as_bytes();
    if rest.is_empty() || rest.len() > 100 {
        return false;
    }
    let mut first = true;
    while let [c, tail @ ..] = rest {
        let ok = c.is_ascii_lowercase() || *c == b'_' || (!first && c.is_ascii_digit());
        if !ok {
            return false;
        }
        first = false;
        rest = tail;
    }
    true
}

const fn ends_with_total(name: &str) -> bool {
    matches!(name.as_bytes(), [_, .., b'_', b't', b'o', b't', b'a', b'l'])
}

const fn starts_with(text: &[u8], prefix: &[u8]) -> bool {
    let (mut text, mut prefix) = (text, prefix);
    loop {
        match (text, prefix) {
            (_, []) => return true,
            ([a, text_tail @ ..], [b, prefix_tail @ ..]) if *a == *b => {
                text = text_tail;
                prefix = prefix_tail;
            }
            _ => return false,
        }
    }
}

const fn reserved(name: &str) -> bool {
    let mut prefixes: &[&str] = &RESERVED_PREFIXES;
    while let [prefix, tail @ ..] = prefixes {
        if starts_with(name.as_bytes(), prefix.as_bytes()) {
            return true;
        }
        prefixes = tail;
    }
    false
}

const fn has_newline(text: &str) -> bool {
    let mut rest = text.as_bytes();
    while let [c, tail @ ..] = rest {
        if *c == b'\n' || *c == b'\r' {
            return true;
        }
        rest = tail;
    }
    false
}

const fn equal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && starts_with(a, b)
}

const fn labels_ok(labels: &[&str]) -> bool {
    let mut rest = labels;
    while let [label, tail @ ..] = rest {
        if !snake_case(label) || label.len() > 64 || starts_with(label.as_bytes(), b"__") {
            return false;
        }
        let mut others = tail;
        while let [other, others_tail @ ..] = others {
            if equal(label.as_bytes(), other.as_bytes()) {
                return false;
            }
            others = others_tail;
        }
        rest = tail;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    static SIGNUPS: Counter<0> = Counter::new("app_signups_total", "Cadastros.", []);
    static ORDERS: Counter<2> = Counter::new("app_orders_total", "Pedidos \"feitos\".", ["method", "plan"]);
    static CAPPED: Counter<1> = Counter::new("app_capped_total", "Limite de séries.", ["key"]);
    static TWIN: Counter<0> = Counter::new("app_signups_total", "Repetido.", []);
    static LONG: Counter<1> = Counter::new("app_long_total", "Valores longos.", ["key"]);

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
        assert_eq!(CAPPED.series.lock().unwrap().len(), MAX_SERIES + 1, "só uma série a mais");
    }

    #[test]
    fn a_long_value_goes_to_other_even_below_the_series_limit() {
        LONG.inc([&"x".repeat(MAX_LABEL_VALUE + 1)]);
        LONG.inc([&"y".repeat(MAX_LABEL_VALUE)]);
        assert_eq!(LONG.get([OTHER]), 1);
        assert_eq!(LONG.get([&"y".repeat(MAX_LABEL_VALUE)]), 1, "no limite ainda vale");
    }

    #[test]
    fn declarations_are_checked() {
        assert!(snake_case("orders_placed_total") && ends_with_total("orders_placed_total"));
        assert!(!ends_with_total("_total") && !ends_with_total("orders") && !ends_with_total("orders_totals"));
        assert!(!snake_case("Orders_total") && !snake_case("9_total") && !snake_case("a-b_total") && !snake_case(""));
        assert!(reserved("rors_x_total") && reserved("http_x_total") && !reserved("shop_x_total"));
        assert!(has_newline("a\nb") && !has_newline("ab"));
        assert!(labels_ok(&["method", "plan"]));
        assert!(!labels_ok(&["method", "method"]) && !labels_ok(&["__name"]) && !labels_ok(&["Method"]));
    }
}
