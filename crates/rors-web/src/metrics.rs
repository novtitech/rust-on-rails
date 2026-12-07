//! Métricas HTTP no formato texto do Prometheus (ADR 0028).
//!
//! Nomes e atributos seguem as convenções semânticas do OpenTelemetry, convertidos para o
//! Prometheus: `http.server.request.duration` vira `http_server_request_duration_seconds`.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use axum::extract::{ConnectInfo, MatchedPath, Request};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use rors_core::config::MetricsSection;
use subtle::ConstantTimeEq as _;

use crate::AppError;
use crate::rate_limit::Cidr;

/// Limites dos baldes do histograma de duração, em segundos (os recomendados pelo OpenTelemetry).
const BUCKETS: [f64; 14] = [0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0];

/// Séries no máximo; as rotas acima disso vão para `http_route="__other__"`.
const MAX_SERIES: usize = 10_000;

const OTHER_ROUTE: &str = "__other__";

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Key {
    method: &'static str,
    /// Modelo da rota (`/products/{id}`), nunca o caminho real; `None` sem rota (404).
    route: Option<Arc<str>>,
    status: u16,
}

#[derive(Debug, Default)]
struct Histogram {
    buckets: [u64; BUCKETS.len()],
    count: u64,
    sum: f64,
}

impl Histogram {
    fn observe(&mut self, seconds: f64) {
        for (bucket, limit) in self.buckets.iter_mut().zip(BUCKETS) {
            if seconds <= limit {
                *bucket = bucket.saturating_add(1);
            }
        }
        self.count = self.count.saturating_add(1);
        self.sum += seconds;
    }
}

/// Registro das métricas do processo.
#[derive(Debug, Default)]
pub(crate) struct HttpMetrics {
    series: Mutex<HashMap<Key, Histogram>>,
    active: AtomicI64,
}

/// Método conhecido, ou `_OTHER` (convenção do OpenTelemetry contra cardinalidade).
fn method_label(method: &Method) -> &'static str {
    match *method {
        Method::GET => "GET",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::PATCH => "PATCH",
        Method::DELETE => "DELETE",
        Method::HEAD => "HEAD",
        Method::OPTIONS => "OPTIONS",
        Method::CONNECT => "CONNECT",
        Method::TRACE => "TRACE",
        _ => "_OTHER",
    }
}

impl HttpMetrics {
    fn record(&self, method: &'static str, route: Option<&str>, status: u16, seconds: f64) {
        let mut series = self.series.lock().unwrap_or_else(PoisonError::into_inner);
        let mut key = Key { method, route: route.map(Arc::from), status };
        if !series.contains_key(&key) && series.len() >= MAX_SERIES {
            key.route = Some(Arc::from(OTHER_ROUTE));
        }
        series.entry(key).or_default().observe(seconds);
    }

    /// Camada que mede cada requisição.
    pub(crate) async fn track(self: Arc<Self>, req: Request, next: Next) -> Response {
        let method = method_label(req.method());
        let route = req.extensions().get::<MatchedPath>().map(|p| p.as_str().to_owned());
        let started = Instant::now();
        self.active.fetch_add(1, Ordering::Relaxed);
        // Desconta mesmo se o future for cancelado (prazo, cliente que desconecta).
        let _active = ActiveGuard(&self.active);
        let response = next.run(req).await;
        self.record(method, route.as_deref(), response.status().as_u16(), started.elapsed().as_secs_f64());
        response
    }

    /// Texto no formato de exposição do Prometheus 0.0.4.
    pub(crate) fn render(&self, info: &BuildInfo) -> String {
        let mut out = String::new();
        let series = self.series.lock().unwrap_or_else(PoisonError::into_inner);
        let mut keys: Vec<&Key> = series.keys().collect();
        keys.sort();
        let _ = writeln!(out, "# HELP http_server_request_duration_seconds Duração das requisições HTTP no servidor.");
        let _ = writeln!(out, "# TYPE http_server_request_duration_seconds histogram");
        for key in keys {
            let Some(h) = series.get(key) else { continue };
            let mut labels = format!("http_request_method=\"{}\"", key.method);
            if let Some(route) = &key.route {
                let _ = write!(labels, ",http_route=\"{}\"", escape(route));
            }
            let _ = write!(labels, ",http_response_status_code=\"{}\"", key.status);
            for (limit, count) in BUCKETS.iter().zip(h.buckets) {
                let _ = writeln!(out, "http_server_request_duration_seconds_bucket{{{labels},le=\"{limit}\"}} {count}");
            }
            let _ = writeln!(out, "http_server_request_duration_seconds_bucket{{{labels},le=\"+Inf\"}} {}", h.count);
            let _ = writeln!(out, "http_server_request_duration_seconds_sum{{{labels}}} {}", h.sum);
            let _ = writeln!(out, "http_server_request_duration_seconds_count{{{labels}}} {}", h.count);
        }
        drop(series);
        let _ = writeln!(out, "# HELP http_server_active_requests Requisições HTTP em andamento.");
        let _ = writeln!(out, "# TYPE http_server_active_requests gauge");
        let _ = writeln!(out, "http_server_active_requests {}", self.active.load(Ordering::Relaxed));
        let _ = writeln!(out, "# HELP rors_build_info Versão do framework, aplicação e ambiente.");
        let _ = writeln!(out, "# TYPE rors_build_info gauge");
        let _ = writeln!(
            out,
            "rors_build_info{{version=\"{}\",app=\"{}\",env=\"{}\"}} 1",
            escape(env!("CARGO_PKG_VERSION")),
            escape(&info.app),
            escape(&info.env)
        );
        out
    }
}

struct ActiveGuard<'a>(&'a AtomicI64);

impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Valor de rótulo escapado (`\`, `"` e quebra de linha).
fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

/// Rótulos fixos de `rors_build_info`.
#[derive(Debug, Clone)]
pub(crate) struct BuildInfo {
    pub(crate) app: String,
    pub(crate) env: String,
}

/// Quem pode ler o endpoint.
#[derive(Debug)]
pub(crate) struct MetricsAccess {
    /// SHA-256 do token: a comparação em tempo constante não revela o tamanho.
    token_hash: Option<[u8; 32]>,
    networks: Vec<Cidr>,
    /// `security.rate_limit.trusted_proxies`: uma conexão deles é de proxy, nunca do cliente.
    proxies: Vec<Cidr>,
}

/// Cabeçalhos que indicam um proxy no caminho: a conexão não é mais o cliente.
const PROXY_HEADERS: [&str; 10] = [
    "x-forwarded-for",
    "forwarded",
    "x-real-ip",
    "via",
    "x-forwarded-host",
    "x-forwarded-proto",
    "cf-connecting-ip",
    "true-client-ip",
    "x-client-ip",
    "x-envoy-external-address",
];

fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes).into()
}

impl MetricsAccess {
    /// # Errors
    ///
    /// Rede que não é IP nem CIDR, ou que libera todos os endereços (`RORS-CFG-002`).
    pub(crate) fn from_config(cfg: &MetricsSection, trusted_proxies: &[String]) -> Result<Self, String> {
        let networks = cfg
            .allow_networks
            .iter()
            .map(|n| {
                let cidr = Cidr::parse(n).ok_or_else(|| {
                    format!("[RORS-CFG-002] `metrics.allow_networks`: `{n}` não é um IP nem um CIDR (`10.0.0.0/8`)")
                })?;
                if cidr.covers_everything() {
                    return Err(format!(
                        "[RORS-CFG-002] `metrics.allow_networks`: `{n}` liberaria as métricas para qualquer endereço; \
                         liste só a rede do Prometheus ou use `metrics.token`"
                    ));
                }
                Ok(cidr)
            })
            .collect::<Result<_, _>>()?;
        // Já validados pelo limite de requisições; um inválido aqui só deixa de contar.
        let proxies = trusted_proxies.iter().filter_map(|p| Cidr::parse(p)).collect();
        let token_hash = (!cfg.token.is_empty()).then(|| sha256(cfg.token.as_bytes()));
        Ok(Self { token_hash, networks, proxies })
    }

    fn allows(&self, headers: &HeaderMap, peer: Option<IpAddr>) -> bool {
        if let Some(expected) = &self.token_hash {
            let given = headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.split_once(' '))
                .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
                .map(|(_, token)| token.trim())
                .unwrap_or_default();
            if !given.is_empty() && bool::from(sha256(given.as_bytes()).ct_eq(expected)) {
                return true;
            }
        }
        let proxied = PROXY_HEADERS.iter().any(|h| headers.contains_key(*h));
        let Some(ip) = peer else { return false };
        !proxied && !self.proxies.iter().any(|p| p.contains(ip)) && self.networks.iter().any(|n| n.contains(ip))
    }
}

/// O endpoint: métricas para quem tem acesso, `404` para os demais (não revela que existe).
pub(crate) fn endpoint(
    metrics: Arc<HttpMetrics>,
    access: Arc<MetricsAccess>,
    info: BuildInfo,
) -> impl Fn(Request) -> std::future::Ready<Response> + Clone + Send + 'static {
    move |req: Request| {
        let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(addr)| addr.ip());
        // Só GET e HEAD; os demais métodos também recebem `404`, não `405`.
        let readable = matches!(*req.method(), axum::http::Method::GET | axum::http::Method::HEAD);
        let response = if readable && access.allows(req.headers(), peer) {
            let mut response = (StatusCode::OK, metrics.render(&info)).into_response();
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"));
            response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        } else {
            AppError::not_found("Rota não encontrada.").into_response()
        };
        std::future::ready(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access(token: &str) -> MetricsAccess {
        let mut cfg = MetricsSection::default();
        cfg.token = token.into();
        cfg.allow_networks = vec!["127.0.0.0/8".into()];
        MetricsAccess::from_config(&cfg, &["127.0.0.2".into()]).unwrap()
    }

    #[test]
    fn histogram_and_labels_render_in_prometheus_format() {
        let m = HttpMetrics::default();
        m.record("GET", Some("/products/{id}"), 200, 0.003);
        m.record("GET", Some("/products/{id}"), 200, 0.2);
        m.record("_OTHER", None, 404, 0.001);
        let text = m.render(&BuildInfo { app: "loja".into(), env: "test".into() });
        let labels = r#"http_request_method="GET",http_route="/products/{id}",http_response_status_code="200""#;
        assert!(
            text.contains(&format!("http_server_request_duration_seconds_bucket{{{labels},le=\"0.005\"}} 1")),
            "{text}"
        );
        assert!(text.contains(&format!("http_server_request_duration_seconds_bucket{{{labels},le=\"0.25\"}} 2")));
        assert!(text.contains(&format!("http_server_request_duration_seconds_count{{{labels}}} 2")));
        assert!(
            text.contains(r#"{http_request_method="_OTHER",http_response_status_code="404",le="+Inf"} 1"#),
            "{text}"
        );
        assert!(text.contains("http_server_active_requests 0"));
        assert!(text.contains(r#"rors_build_info{version=""#) && text.contains(r#"app="loja",env="test"} 1"#));
    }

    #[test]
    fn series_are_capped() {
        let m = HttpMetrics::default();
        for i in 0..MAX_SERIES + 5 {
            m.record("GET", Some(&format!("/r{i}")), 200, 0.01);
        }
        let series = m.series.lock().unwrap();
        assert_eq!(series.len(), MAX_SERIES + 1);
        let other = Key { method: "GET", route: Some(Arc::from(OTHER_ROUTE)), status: 200 };
        assert_eq!(series[&other].count, 5);
    }

    #[test]
    fn access_by_network_only_for_direct_connections_and_by_token_from_anywhere() {
        let local: IpAddr = "127.0.0.1".parse().unwrap();
        let remote: IpAddr = "203.0.113.9".parse().unwrap();
        let none = access("");
        assert!(none.allows(&HeaderMap::new(), Some(local)));
        assert!(!none.allows(&HeaderMap::new(), Some(remote)));
        assert!(!none.allows(&HeaderMap::new(), None), "sem IP da conexão: nega");
        let mut proxied = HeaderMap::new();
        proxied.insert("x-forwarded-for", HeaderValue::from_static("203.0.113.9"));
        assert!(!none.allows(&proxied, Some(local)), "proxy local repassando cliente externo");

        let proxy: IpAddr = "127.0.0.2".parse().unwrap();
        assert!(!none.allows(&HeaderMap::new(), Some(proxy)), "conexão de um proxy confiável");
        let mut via = HeaderMap::new();
        via.insert("via", HeaderValue::from_static("1.1 nginx"));
        assert!(!none.allows(&via, Some(local)));

        let token = "t".repeat(32);
        let with = access(&token);
        let mut auth = HeaderMap::new();
        auth.insert(header::AUTHORIZATION, HeaderValue::from_str(&format!("Bearer {token}")).unwrap());
        assert!(with.allows(&auth, Some(remote)));
        auth.insert(header::AUTHORIZATION, HeaderValue::from_str(&format!("bearer {token}")).unwrap());
        assert!(with.allows(&auth, Some(remote)), "esquema sem diferenciar maiúsculas");
        auth.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer errado"));
        assert!(!with.allows(&auth, Some(remote)));
        auth.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer "));
        assert!(!with.allows(&auth, Some(remote)));
    }

    #[test]
    fn networks_that_cover_everything_are_refused() {
        for everything in ["0.0.0.0/0", "::/0", "::ffff:0:0/96"] {
            let mut cfg = MetricsSection::default();
            cfg.allow_networks = vec![everything.into()];
            let err = MetricsAccess::from_config(&cfg, &[]).unwrap_err();
            assert!(err.contains("RORS-CFG-002") && err.contains("qualquer endereço"), "{everything}: {err}");
        }
    }

    #[test]
    fn methods_outside_the_standard_set_are_grouped() {
        assert_eq!(method_label(&Method::from_bytes(b"PROPFIND").unwrap()), "_OTHER");
        assert_eq!(method_label(&Method::GET), "GET");
    }
}
