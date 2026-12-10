//! `rors generate monitoring --slo` (ADR 0219): SLOs como código. Lê `config/slo.toml` e gera as
//! regras do Prometheus com o erro de cada SLO em várias janelas, o error budget restante e os
//! alertas de burn rate em múltiplas janelas (SRE Workbook, cap. 5).

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rors_core::HumanDuration;
use serde::Deserialize;

/// O arquivo de SLOs do projeto.
pub const SLO_TOML: &str = "config/slo.toml";
/// As regras geradas.
pub const SLO_RULES: &str = "deploy/monitoring/prometheus/slo-rules.yml";
/// O `PrometheusRule` com as mesmas regras.
pub const SLO_PROMETHEUS_RULE: &str = "deploy/monitoring/kubernetes/slo-prometheus-rule.yaml";

/// SLOs no máximo: cada um gera nove regras de gravação e dois alertas.
const MAX_SLOS: usize = 50;
/// Rotas no máximo por SLO.
const MAX_ROUTES: usize = 50;
/// Tamanho máximo de uma rota.
const MAX_ROUTE: usize = 200;
/// Tamanho máximo do arquivo de SLOs.
const MAX_FILE: u64 = 256 * 1024;

/// Os limites do histograma `http_server_request_duration_seconds` (rors-web `metrics.rs`), em
/// milissegundos, e o valor do rótulo `le` como o `/metrics` o escreve.
const BUCKETS: [(u64, &str); 14] = [
    (5, "0.005"),
    (10, "0.01"),
    (25, "0.025"),
    (50, "0.05"),
    (75, "0.075"),
    (100, "0.1"),
    (250, "0.25"),
    (500, "0.5"),
    (750, "0.75"),
    (1_000, "1"),
    (2_500, "2.5"),
    (5_000, "5"),
    (7_500, "7.5"),
    (10_000, "10"),
];

const METHODS: [&str; 7] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

/// As janelas das regras de gravação.
const WINDOWS: [&str; 7] = ["5m", "30m", "1h", "2h", "6h", "1d", "3d"];

/// Os pares de janelas do SRE Workbook: (longa, curta, fração do budget gasta na longa, severidade).
/// O fator de burn rate é `fração × janela do SLO / janela longa`: 14,4 e 6 para 30 dias.
const TIERS: [(&str, &str, u64, Tier); 4] = [
    ("1h", "5m", 2, Tier::Fast),
    ("6h", "30m", 5, Tier::Fast),
    ("1d", "2h", 10, Tier::Slow),
    ("3d", "6h", 10, Tier::Slow),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tier {
    Fast,
    Slow,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    slo: Vec<RawSlo>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSlo {
    name: String,
    #[serde(default, rename = "match")]
    matcher: RawMatch,
    objective: Option<f64>,
    latency: Option<RawLatency>,
    window: Option<HumanDuration>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMatch {
    #[serde(default)]
    routes: Vec<String>,
    method: Option<String>,
    /// A fatia, pelo rótulo `rors_slice` do `/metrics` (ADR 0252).
    slice: Option<String>,
    /// `query` ou `command`, pelos métodos de cada tipo.
    kind: Option<String>,
    /// O nome da action (`products.show`, como em `rors routes`), pelo rótulo `rors_action`.
    action: Option<String>,
}

/// O tipo da action pelos métodos (rors-web `HttpMethod::kind`).
const QUERY_METHODS: &str = "GET|HEAD|OPTIONS";
const COMMAND_METHODS: &str = "POST|PUT|PATCH|DELETE";

/// Tamanho máximo do nome de uma fatia ou action em `match`.
const MAX_IDENT: usize = 128;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLatency {
    threshold: HumanDuration,
    objective: f64,
}

/// Um SLO conferido.
#[derive(Debug, PartialEq)]
pub struct Slo {
    name: String,
    routes: Vec<String>,
    method: Option<&'static str>,
    /// Os métodos de `match.kind` (`GET|HEAD|OPTIONS` ou `POST|PUT|PATCH|DELETE`).
    kind: Option<&'static str>,
    slice: Option<String>,
    action: Option<String>,
    sli: Sli,
    /// Objetivo como fração (0,999).
    objective: f64,
    days: u64,
}

#[derive(Debug, PartialEq)]
enum Sli {
    /// Requisições sem `5xx`.
    Availability,
    /// Requisições abaixo do limite, pelo `le` do histograma.
    Latency { le: &'static str },
}

/// Lê e confere `config/slo.toml`.
///
/// # Errors
///
/// Arquivo ausente, grande demais, TOML inválido ou SLO que não passa nas conferências.
pub fn load(root: &Path) -> Result<Vec<Slo>> {
    let path = root.join(SLO_TOML);
    let meta = std::fs::symlink_metadata(&path).map_err(|_| {
        anyhow::anyhow!(
            "{SLO_TOML} não encontrado: declare os SLOs, por exemplo\n\n\
             [[slo]]\nname = \"api-disponibilidade\"\nobjective = 99.9\nwindow = \"30d\"\n\n\
             e veja docs/10 §10.8"
        )
    })?;
    if !meta.is_file() {
        bail!("{SLO_TOML} precisa ser um arquivo comum (sem link simbólico)");
    }
    if meta.len() > MAX_FILE {
        bail!("{SLO_TOML} tem mais de {} KiB", MAX_FILE / 1024);
    }
    let text = std::fs::read_to_string(&path).with_context(|| format!("lendo {SLO_TOML}"))?;
    parse(&text)
}

fn parse(text: &str) -> Result<Vec<Slo>> {
    let file: File = toml::from_str(text).with_context(|| format!("{SLO_TOML} inválido"))?;
    if file.slo.is_empty() {
        bail!("{SLO_TOML} não declara nenhum `[[slo]]`");
    }
    if file.slo.len() > MAX_SLOS {
        bail!("{SLO_TOML} declara mais de {MAX_SLOS} SLOs");
    }
    let mut names = BTreeSet::new();
    let mut out = Vec::with_capacity(file.slo.len());
    for raw in file.slo {
        let slo = check(raw)?;
        if !names.insert(slo.name.clone()) {
            bail!("o SLO `{}` aparece duas vezes em {SLO_TOML}", slo.name);
        }
        out.push(slo);
    }
    Ok(out)
}

fn check(raw: RawSlo) -> Result<Slo> {
    let name = raw.name;
    let valid_name = !name.is_empty()
        && name.len() <= 63
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-');
    if !valid_name {
        bail!("nome de SLO inválido `{name}`: use minúsculas, dígitos e `-`, até 63");
    }
    let m = raw.matcher;
    if let Some(slice) = &m.slice {
        let ok = (1..=MAX_IDENT).contains(&slice.len())
            && slice.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            && !slice.starts_with(|c: char| c.is_ascii_digit());
        if !ok {
            bail!(
                "SLO `{name}`: fatia inválida `{slice}`: use o nome do módulo em `src/features/` (minúsculas, \
                 dígitos e `_`)"
            );
        }
    }
    if let Some(action) = &m.action {
        let ok = (1..=MAX_IDENT).contains(&action.len())
            && action.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
        if !ok {
            bail!(
                "SLO `{name}`: action inválida `{action}`: use o nome da coluna NOME de `rors routes`, como \
                 `products.show`"
            );
        }
    }
    let kind = match m.kind.as_deref() {
        None => None,
        Some("query") => Some(QUERY_METHODS),
        Some("command") => Some(COMMAND_METHODS),
        Some(other) => bail!("SLO `{name}`: tipo `{other}` inválido; use `query` ou `command`"),
    };
    if kind.is_some() && m.method.is_some() {
        bail!("SLO `{name}`: `match.kind` e `match.method` escolhem os métodos; use um dos dois");
    }
    if m.routes.len() > MAX_ROUTES {
        bail!("SLO `{name}`: mais de {MAX_ROUTES} rotas");
    }
    for route in &m.routes {
        check_route(&name, route)?;
    }
    let method = match m.method.as_deref() {
        None => None,
        Some(method) => Some(METHODS.into_iter().find(|known| *known == method).ok_or_else(|| {
            anyhow::anyhow!("SLO `{name}`: método `{method}` inválido; use um de {}", METHODS.join(", "))
        })?),
    };
    let (sli, percent) = match (raw.objective, raw.latency) {
        (Some(objective), None) => (Sli::Availability, objective),
        (None, Some(latency)) => {
            (Sli::Latency { le: bucket(&name, latency.threshold.as_duration())? }, latency.objective)
        }
        _ => bail!(
            "SLO `{name}`: declare `objective` (disponibilidade) ou `latency = {{ threshold, objective }}`, um dos dois"
        ),
    };
    if !(percent.is_finite() && percent > 0.0 && percent < 100.0) {
        bail!("SLO `{name}`: o objetivo é uma porcentagem entre 0 e 100, sem incluir 100 (ex.: 99.9)");
    }
    let window = raw.window.map_or(Duration::from_secs(30 * 86_400), |w| w.as_duration());
    let days = window.as_secs() / 86_400;
    if !window.as_secs().is_multiple_of(86_400) || !(7..=90).contains(&days) {
        bail!("SLO `{name}`: a janela é um número inteiro de dias entre 7d e 90d (ex.: \"30d\")");
    }
    let slo = Slo {
        name,
        routes: m.routes,
        method,
        kind,
        slice: m.slice,
        action: m.action,
        sli,
        objective: percent / 100.0,
        days,
    };
    if slo.tiers().is_empty() {
        bail!(
            "SLO `{}`: com o objetivo de {percent}% nenhum alerta de burn rate pode disparar (o erro passaria de \
             100%); use um objetivo mais alto ou uma janela maior",
            slo.name
        );
    }
    Ok(slo)
}

fn check_route(name: &str, route: &str) -> Result<()> {
    let ok = route.starts_with('/')
        && route.len() <= MAX_ROUTE
        && route.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_-.{}:*".contains(&b));
    if !ok {
        bail!(
            "SLO `{name}`: rota inválida `{route}`: comece com `/` e use só letras, dígitos e `/_-.{{}}:*`, até \
             {MAX_ROUTE} (a rota modelo de `rors routes`, como `/orders/{{id}}`)"
        );
    }
    Ok(())
}

/// O `le` do histograma para o limite de latência, que precisa ser um dos limites publicados.
fn bucket(name: &str, threshold: Duration) -> Result<&'static str> {
    let ms = threshold.as_millis();
    BUCKETS.iter().find(|(limit, _)| u128::from(*limit) == ms).map(|(_, le)| *le).ok_or_else(|| {
        let allowed: Vec<String> = BUCKETS.iter().map(|(ms, _)| format!("{ms}ms")).collect();
        anyhow::anyhow!(
            "SLO `{name}`: o limite de latência precisa ser um dos limites do histograma do /metrics: {}",
            allowed.join(", ")
        )
    })
}

impl Slo {
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) const fn days(&self) -> u64 {
        self.days
    }

    fn budget(&self) -> f64 {
        1.0 - self.objective
    }

    /// O limite da fração de erros em 5 minutos na análise do canary (ADR 0237): o do alerta de
    /// burn rate rápido (janelas de 1 h e 5 min), ou `1` quando o SLO não tem esse alerta.
    pub(super) fn canary_limit(&self) -> String {
        self.tiers()
            .iter()
            .find(|(long, short, ..)| (*long, *short) == ("1h", "5m"))
            .map_or_else(|| "1".to_owned(), |(_, _, factor, _)| num(factor * self.budget()))
    }

    /// O budget como aparece nas regras (`0.001`).
    pub(super) fn budget_text(&self) -> String {
        num(self.budget())
    }

    /// Os pares de janelas que podem disparar: fator ≥ 1 e limite de erro abaixo de 100%.
    fn tiers(&self) -> Vec<(&'static str, &'static str, f64, Tier)> {
        let hours = |w: &str| match w {
            "1h" => 1,
            "6h" => 6,
            "1d" => 24,
            _ => 72,
        };
        TIERS
            .iter()
            .filter_map(|&(long, short, percent, tier)| {
                let factor = percent_f64(percent * self.days * 24) / percent_f64(100 * hours(long));
                (factor >= 1.0 && factor * self.budget() < 1.0).then_some((long, short, factor, tier))
            })
            .collect()
    }

    /// O seletor das requisições do SLO.
    fn selector(&self, app: &str, extra: &str) -> String {
        let mut labels = format!("job=\"{app}\"");
        match self.routes.as_slice() {
            [] => {}
            [route] => {
                let _ = write!(labels, ",http_route=\"{route}\""); // escrever numa String não falha
            }
            routes => {
                let any: Vec<String> = routes.iter().map(|r| regex_escape(r)).collect();
                let _ = write!(labels, ",http_route=~\"{}\"", any.join("|")); // idem
            }
        }
        if let Some(method) = self.method {
            let _ = write!(labels, ",http_request_method=\"{method}\""); // idem
        }
        if let Some(methods) = self.kind {
            let _ = write!(labels, ",http_request_method=~\"{methods}\""); // idem
        }
        // Os dois só com letras, dígitos, `_`, `.` e `-` (conferidos em `check`): nada a escapar.
        if let Some(slice) = &self.slice {
            let _ = write!(labels, ",rors_slice=\"{slice}\""); // idem
        }
        if let Some(action) = &self.action {
            let _ = write!(labels, ",rors_action=\"{action}\""); // idem
        }
        if !extra.is_empty() {
            labels.push(',');
            labels.push_str(extra);
        }
        labels
    }

    /// A fração de requisições ruins na janela.
    fn error_ratio(&self, app: &str, window: &str) -> String {
        let total =
            format!("sum(rate(http_server_request_duration_seconds_count{{{}}}[{window}]))", self.selector(app, ""));
        match self.sli {
            Sli::Availability => format!(
                "sum(rate(http_server_request_duration_seconds_count{{{}}}[{window}]))\n/\n{total}",
                self.selector(app, "http_response_status_code=~\"5..\"")
            ),
            Sli::Latency { le } => format!(
                "1 - (\n  sum(rate(http_server_request_duration_seconds_bucket{{{}}}[{window}]))\n  /\n  {total}\n)",
                self.selector(app, &format!("le=\"{le}\""))
            ),
        }
    }
}

/// `f64` de um inteiro pequeno (dias, horas, porcentagens), sem perda.
fn percent_f64(n: u64) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Escapa os metacaracteres de regex (RE2) de uma rota; a barra invertida é dobrada porque a
/// regex fica dentro de uma string da PromQL.
fn regex_escape(route: &str) -> String {
    let mut out = String::with_capacity(route.len());
    for c in route.chars() {
        if ".{}*".contains(c) {
            out.push_str("\\\\");
        }
        out.push(c);
    }
    out
}

/// Formata um número sem expoente e sem zeros à direita.
fn num(value: f64) -> String {
    let text = format!("{value:.9}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn indent(text: &str, spaces: usize) -> String {
    let pad = " ".repeat(spaces);
    text.lines().map(|line| format!("{pad}{line}\n")).collect()
}

/// Os grupos de regras dos SLOs.
pub fn groups(app: &str, slos: &[Slo]) -> String {
    let mut out = String::from("groups:\n");
    for slo in slos {
        let name = &slo.name;
        // As regras somam as séries e perdem o `job`: ele volta como rótulo fixo, para que dois
        // apps no mesmo Prometheus com SLOs de mesmo nome não se misturem.
        let sel = format!("job=\"{app}\",slo=\"{name}\"");
        let _ = write!(out, "  - name: {app}.slo.{name}\n    rules:\n"); // escrever numa String não falha
        let mut windows: Vec<String> = WINDOWS.iter().map(|w| (*w).to_owned()).collect();
        windows.push(format!("{}d", slo.days));
        for window in &windows {
            let _ = write!(
                out,
                "      - record: slo:sli_error:ratio_rate{window}\n        labels:\n          job: {app}\n          slo: {name}\n        expr: |\n{}",
                indent(&slo.error_ratio(app, window), 10)
            );
        }
        let _ = write!(
            out,
            "      # Fração do error budget que resta na janela de {days} dias (negativa: estourou).\n      \
             - record: slo:error_budget:remaining\n        labels:\n          job: {app}\n          slo: {name}\n        expr: |\n          \
             1 - slo:sli_error:ratio_rate{days}d{{{sel}}} / {budget}\n",
            days = slo.days,
            budget = slo.budget_text(),
        );
        for tier in [Tier::Fast, Tier::Slow] {
            let pairs: Vec<String> = slo
                .tiers()
                .into_iter()
                .filter(|t| t.3 == tier)
                .map(|(long, short, factor, _)| {
                    let limit = num(factor * slo.budget());
                    format!(
                        "(\n  slo:sli_error:ratio_rate{long}{{{sel}}} > {limit}\n  and\n  \
                         slo:sli_error:ratio_rate{short}{{{sel}}} > {limit}\n)"
                    )
                })
                .collect();
            if pairs.is_empty() {
                continue;
            }
            let (alert, severity, what) = match tier {
                Tier::Fast => ("RorsSloBurnRateFast", "critical", "o error budget acaba em horas"),
                Tier::Slow => ("RorsSloBurnRateSlow", "warning", "o error budget acaba antes do fim da janela"),
            };
            let _ = write!(
                out,
                "      - alert: {alert}\n        expr: |\n{expr}        labels:\n          severity: {severity}\n          \
                 slo: {name}\n        annotations:\n          summary: \"{app}: SLO {name} queimando o error budget ({what})\"\n          \
                 description: \"Veja slo:sli_error:ratio_rate* e slo:error_budget:remaining com slo={name}; o SLO está em {SLO_TOML}.\"\n",
                expr = indent(&pairs.join("\nor\n"), 10),
            );
        }
    }
    out
}

/// O cabeçalho de `slo-rules.yml`.
pub fn header(app: &str) -> String {
    format!(
        "# SLOs de `{app}` como regras do Prometheus (geradas de {SLO_TOML} por `rors generate monitoring --slo`,\n\
         # ADR 0219). Não edite à mão: mude {SLO_TOML}, apague este arquivo,\n\
         # ../kubernetes/slo-prometheus-rule.yaml e ../../grafana/dashboards/slo.json e gere de novo.\n\
         # Alertas de burn rate em múltiplas janelas (SRE Workbook): RorsSloBurnRateFast (critical) e\n\
         # RorsSloBurnRateSlow (warning).\n\
         # Confira com: promtool check rules {SLO_RULES}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"
[[slo]]
name = "checkout-disponibilidade"
match = { routes = ["/orders", "/orders/{id}"], method = "POST" }
objective = 99.9
window = "30d"

[[slo]]
name = "catalogo-latencia"
match = { routes = ["/products"] }
latency = { threshold = "250ms", objective = 99.0 }
"#;

    fn err(text: &str) -> String {
        format!("{:#}", parse(text).unwrap_err())
    }

    #[test]
    fn the_example_parses_into_availability_and_latency_slos() {
        let slos = parse(EXAMPLE).unwrap();
        assert_eq!(slos.len(), 2);
        assert_eq!(slos[0].sli, Sli::Availability);
        assert_eq!(slos[0].method, Some("POST"));
        assert_eq!(slos[1].sli, Sli::Latency { le: "0.25" });
        assert_eq!(slos[1].days, 30, "30 dias por padrão");
    }

    #[test]
    fn the_burn_rate_factors_follow_the_sre_workbook() {
        let slos = parse(EXAMPLE).unwrap();
        let factors: Vec<String> = slos[0].tiers().iter().map(|t| num(t.2)).collect();
        assert_eq!(factors, ["14.4", "6", "3", "1"]);
        let rules = groups("loja", &slos);
        // 14,4 × 0,001 e 6 × 0,001 no alerta rápido.
        assert!(
            rules.contains("slo:sli_error:ratio_rate1h{job=\"loja\",slo=\"checkout-disponibilidade\"} > 0.0144\n"),
            "{rules}"
        );
        assert!(
            rules.contains("slo:sli_error:ratio_rate30m{job=\"loja\",slo=\"checkout-disponibilidade\"} > 0.006\n"),
            "{rules}"
        );
        // Numa janela de 7 dias, os pares lentos não chegariam a fator 1.
        let week = parse("[[slo]]\nname = \"a\"\nobjective = 99.9\nwindow = \"7d\"\n").unwrap();
        let tiers: Vec<&str> = week[0].tiers().iter().map(|t| t.0).collect();
        assert_eq!(tiers, ["1h", "6h"]);
    }

    #[test]
    fn a_slo_selects_by_slice_kind_and_action_labels() {
        let text = r#"
[[slo]]
name = "pedidos-disponibilidade"
match = { slice = "orders", kind = "command" }
objective = 99.9

[[slo]]
name = "catalogo-latencia"
match = { action = "products.index" }
latency = { threshold = "250ms", objective = 99.0 }

[[slo]]
name = "consultas"
match = { kind = "query" }
objective = 99.0
"#;
        let rules = groups("loja", &parse(text).unwrap());
        assert!(
            rules.contains(
                "http_server_request_duration_seconds_count{job=\"loja\",http_request_method=~\"POST|PUT|PATCH|DELETE\",\
                 rors_slice=\"orders\",http_response_status_code=~\"5..\"}[1h]"
            ),
            "{rules}"
        );
        assert!(
            rules.contains(
                "http_server_request_duration_seconds_bucket{job=\"loja\",rors_action=\"products.index\",le=\"0.25\"}[5m]"
            ),
            "{rules}"
        );
        assert!(
            rules.contains(
                "http_server_request_duration_seconds_count{job=\"loja\",http_request_method=~\"GET|HEAD|OPTIONS\"}[1h]"
            ),
            "{rules}"
        );
    }

    #[test]
    fn the_rules_select_the_routes_of_the_app_and_count_the_bad_requests() {
        let rules = groups("loja", &parse(EXAMPLE).unwrap());
        assert!(
            rules.contains(
                "http_server_request_duration_seconds_count{job=\"loja\",http_route=~\"/orders|/orders/\\\\{id\\\\}\",\
                 http_request_method=\"POST\",http_response_status_code=~\"5..\"}[1h]"
            ),
            "{rules}"
        );
        assert!(
            rules.contains(
                "http_server_request_duration_seconds_bucket{job=\"loja\",http_route=\"/products\",le=\"0.25\"}[5m]"
            ),
            "{rules}"
        );
        assert!(rules.contains("- record: slo:sli_error:ratio_rate30d\n"), "{rules}");
        assert!(
            rules.contains("1 - slo:sli_error:ratio_rate30d{job=\"loja\",slo=\"catalogo-latencia\"} / 0.01\n"),
            "{rules}"
        );
        assert_eq!(rules.matches("- alert: RorsSloBurnRateFast\n").count(), 2);
        assert_eq!(rules.matches("- alert: RorsSloBurnRateSlow\n").count(), 2);
        assert!(!rules.lines().any(|l| l.ends_with(' ') || l.contains('\t')), "{rules}");
    }

    #[test]
    fn every_latency_bucket_is_one_the_metrics_endpoint_publishes() {
        // Os mesmos limites de `BUCKETS` em rors-web/src/metrics.rs, escritos como o `/metrics` os escreve.
        let published = [0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0];
        for ((ms, le), limit) in BUCKETS.iter().zip(published) {
            assert_eq!(*le, format!("{limit}"));
            assert_eq!(percent_f64(*ms) / 1000.0, limit);
        }
    }

    #[test]
    fn bad_slos_are_refused_with_a_message_that_says_how_to_fix() {
        let cases = [
            ("", "nenhum `[[slo]]`"),
            ("[[slo]]\nname = \"A\"\nobjective = 99.0\n", "nome de SLO inválido"),
            ("[[slo]]\nname = \"a\"\nobjective = 100.0\n", "entre 0 e 100"),
            ("[[slo]]\nname = \"a\"\nobjective = nan\n", "entre 0 e 100"),
            ("[[slo]]\nname = \"a\"\n", "um dos dois"),
            (
                "[[slo]]\nname = \"a\"\nobjective = 99.0\nlatency = { threshold = \"1s\", objective = 99.0 }\n",
                "um dos dois",
            ),
            ("[[slo]]\nname = \"a\"\nlatency = { threshold = \"200ms\", objective = 99.0 }\n", "250ms"),
            ("[[slo]]\nname = \"a\"\nobjective = 99.0\nwindow = \"36h\"\n", "inteiro de dias"),
            ("[[slo]]\nname = \"a\"\nobjective = 99.0\nwindow = \"365d\"\n", "entre 7d e 90d"),
            ("[[slo]]\nname = \"a\"\nobjective = 20.0\nwindow = \"7d\"\n", "nenhum alerta"),
            ("[[slo]]\nname = \"a\"\nobjective = 99.0\nmatch = { slice = \"Orders\" }\n", "fatia inválida"),
            ("[[slo]]\nname = \"a\"\nobjective = 99.0\nmatch = { slice = \"a\\\"}\" }\n", "fatia inválida"),
            ("[[slo]]\nname = \"a\"\nobjective = 99.0\nmatch = { action = \"x\\\"}\" }\n", "action inválida"),
            ("[[slo]]\nname = \"a\"\nobjective = 99.0\nmatch = { action = \"\" }\n", "action inválida"),
            ("[[slo]]\nname = \"a\"\nobjective = 99.0\nmatch = { kind = \"read\" }\n", "tipo `read` inválido"),
            (
                "[[slo]]\nname = \"a\"\nobjective = 99.0\nmatch = { kind = \"query\", method = \"GET\" }\n",
                "use um dos dois",
            ),
            ("[[slo]]\nname = \"a\"\nobjective = 99.0\nmatch = { routes = [\"orders\"] }\n", "rota inválida"),
            ("[[slo]]\nname = \"a\"\nobjective = 99.0\nmatch = { routes = [\"/a\\\"}\"] }\n", "rota inválida"),
            ("[[slo]]\nname = \"a\"\nobjective = 99.0\nmatch = { method = \"get\" }\n", "método `get` inválido"),
            ("[[slo]]\nname = \"a\"\nobjective = 99.0\nextra = 1\n", "inválido"),
            ("[[slo]]\nname = \"a\"\nobjective = 99.0\n[[slo]]\nname = \"a\"\nobjective = 99.0\n", "duas vezes"),
        ];
        for (text, expected) in cases {
            let message = err(text);
            assert!(message.contains(expected), "{text:?}: {message}");
        }
        let many: String = (0..=MAX_SLOS).map(|i| format!("[[slo]]\nname = \"s{i}\"\nobjective = 99.0\n")).collect();
        assert!(err(&many).contains("mais de 50"));
    }

    #[test]
    fn a_missing_or_linked_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(format!("{:#}", load(dir.path()).unwrap_err()).contains("[[slo]]"));
        std::fs::create_dir(dir.path().join("config")).unwrap();
        let outside = dir.path().join("fora.toml");
        std::fs::write(&outside, "[[slo]]\nname = \"a\"\nobjective = 99.0\n").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, dir.path().join(SLO_TOML)).unwrap();
            assert!(load(dir.path()).unwrap_err().to_string().contains("link simbólico"));
        }
    }

    #[test]
    fn every_slo_series_carries_the_job_of_the_app() {
        // Regressão: as regras somam as séries e perdiam o `job`, e SLOs de mesmo nome em dois
        // apps do mesmo Prometheus se misturavam.
        let rules = groups("loja", &parse(EXAMPLE).unwrap());
        let records = rules.matches("      - record: ").count();
        assert_eq!(records, 18);
        assert_eq!(rules.matches("        labels:\n          job: loja\n          slo: ").count(), records, "{rules}");
        let mut uses = 0;
        for (i, _) in rules.match_indices("slo:sli_error:ratio_rate") {
            let rest = &rules[i..];
            let line = rest.lines().next().unwrap();
            if line.contains('{') {
                assert!(line.contains("{job=\"loja\",slo=\""), "{line}");
                uses += 1;
            }
        }
        assert_eq!(uses, 2 + 2 * 8, "o budget restante e os dois lados dos quatro pares, nos dois SLOs");
    }
}
