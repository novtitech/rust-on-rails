//! Métricas HTTP no formato texto do Prometheus (ADR 0028).
//!
//! Nomes e atributos seguem as convenções semânticas do OpenTelemetry, convertidos para o
//! Prometheus: `http.server.request.duration` vira `http_server_request_duration_seconds`.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, MatchedPath, Request};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rors_core::config::MetricsSection;
use rors_core::{Ctx, DatabaseAdmin, JobsAdmin, PoolStats, QueueStatus};
use subtle::ConstantTimeEq as _;

use crate::AppError;
use crate::middleware::{Inner, Next};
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

/// Método e rota modelo (`None` sem rota) de um contador.
type RouteKey = (&'static str, Option<Arc<str>>);

/// Registro das métricas do processo.
#[derive(Debug, Default)]
pub(crate) struct HttpMetrics {
    series: Mutex<HashMap<Key, Histogram>>,
    /// As rotas já vistas, para a série existente ser achada sem alocar (ADR 0062). Só guarda
    /// rotas registradas (`MatchedPath`), um conjunto finito.
    routes: Mutex<HashSet<Arc<str>>>,
    active: AtomicI64,
    /// N+1 detectados por método e rota (ADR 0084); rota `None` para requisição sem rota.
    n_plus_one: Mutex<HashMap<RouteKey, u64>>,
}

/// Método conhecido, ou `_OTHER` (convenção do OpenTelemetry contra cardinalidade).
pub(crate) fn method_label(method: &Method) -> &'static str {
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
        let route = route.map(|r| {
            let mut routes = self.routes.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(known) = routes.get(r) {
                Arc::clone(known)
            } else {
                let new: Arc<str> = Arc::from(r);
                routes.insert(Arc::clone(&new));
                new
            }
        });
        let mut series = self.series.lock().unwrap_or_else(PoisonError::into_inner);
        let mut key = Key { method, route, status };
        if !series.contains_key(&key) && series.len() >= MAX_SERIES {
            key.route = Some(Arc::from(OTHER_ROUTE));
        }
        series.entry(key).or_default().observe(seconds);
    }

    /// Conta `found` N+1 detectados numa requisição a `route` (ADR 0084).
    pub(crate) fn record_n_plus_one(&self, method: &'static str, route: Option<&str>, found: u64) {
        let route = route.map(|r| {
            self.routes.lock().unwrap_or_else(PoisonError::into_inner).get(r).cloned().unwrap_or_else(|| Arc::from(r))
        });
        let mut counts = self.n_plus_one.lock().unwrap_or_else(PoisonError::into_inner);
        let mut key = (method, route);
        if !counts.contains_key(&key) && counts.len() >= MAX_SERIES {
            key.1 = Some(Arc::from(OTHER_ROUTE));
        }
        let count = counts.entry(key).or_default();
        *count = count.saturating_add(found);
    }

    /// Camada que mede cada requisição.
    pub(crate) async fn track<S: Inner>(self: Arc<Self>, req: Request, next: Next<S>) -> Response {
        let method = method_label(req.method());
        // O `MatchedPath` guarda a rota num `Arc`: o clone não copia o texto.
        let route = req.extensions().get::<MatchedPath>().cloned();
        let started = Instant::now();
        self.active.fetch_add(1, Ordering::Relaxed);
        // Desconta mesmo se o future for cancelado (prazo, cliente que desconecta).
        let _active = ActiveGuard(&self.active);
        let response = next.run(req).await;
        self.record(
            method,
            route.as_ref().map(MatchedPath::as_str),
            response.status().as_u16(),
            started.elapsed().as_secs_f64(),
        );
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
            labels.push_str(&action_label(info, key.method, key.route.as_deref()));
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
        let _ = writeln!(out, "# HELP rors_db_n_plus_one_total Prováveis N+1 detectados nas requisições.");
        let _ = writeln!(out, "# TYPE rors_db_n_plus_one_total counter");
        let counts = self.n_plus_one.lock().unwrap_or_else(PoisonError::into_inner);
        let mut keys: Vec<_> = counts.keys().collect();
        keys.sort();
        for key in keys {
            let Some(count) = counts.get(key) else { continue };
            let mut labels = format!("http_request_method=\"{}\"", key.0);
            if let Some(route) = &key.1 {
                let _ = write!(labels, ",http_route=\"{}\"", escape(route));
            }
            labels.push_str(&action_label(info, key.0, key.1.as_deref()));
            let _ = writeln!(out, "rors_db_n_plus_one_total{{{labels}}} {count}");
        }
        drop(counts);
        let _ = writeln!(
            out,
            "# HELP rors_build_info Versão do framework, aplicação, ambiente, versão e commit da aplicação."
        );
        let _ = writeln!(out, "# TYPE rors_build_info gauge");
        // `service_version` só com `App::builder().version(..)` (ADR 0246), e `commit` só num
        // binário do `rors build` (ADR 0247).
        let service_version =
            info.version.as_deref().map(|v| format!(",service_version=\"{}\"", escape(v))).unwrap_or_default();
        let commit = commit_label(BUILD_COMMIT);
        let dirty = dirty_label(BUILD_COMMIT, BUILD_DIRTY);
        let _ = writeln!(
            out,
            "rors_build_info{{version=\"{}\",app=\"{}\",env=\"{}\"{service_version}{commit}{dirty}}} 1",
            escape(env!("CARGO_PKG_VERSION")),
            escape(&info.app),
            escape(&info.env)
        );
        let csp = crate::csp_report::counts();
        if !csp.is_empty() {
            let _ = writeln!(
                out,
                "# HELP rors_csp_violations_total Violações da CSP relatadas pelos navegadores, por diretiva."
            );
            let _ = writeln!(out, "# TYPE rors_csp_violations_total counter");
            for (directive, count) in csp {
                let _ = writeln!(out, "rors_csp_violations_total{{directive=\"{directive}\"}} {count}");
            }
        }
        out
    }
}

struct ActiveGuard<'a>(&'a AtomicI64);

impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// O commit do build, posto pelo `rors build` na compilação (ADR 0247).
const BUILD_COMMIT: Option<&str> = option_env!("RORS_BUILD_COMMIT");

/// O commit do build, se for um SHA do git: o mesmo do rótulo `commit` e do log de início do
/// servidor (ADR 0250).
pub(crate) fn build_commit() -> Option<&'static str> {
    valid_commit(BUILD_COMMIT)
}

/// Só um SHA do git (7 a 64 dígitos hexadecimais minúsculos). Um valor posto à mão que não
/// seja um commit fica de fora, em vez de entrar como rótulo ou campo de log.
fn valid_commit(commit: Option<&str>) -> Option<&str> {
    commit
        .filter(|c| (7..=64).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// A marca de mudanças não commitadas no build, posta pelo `rors build` (ADR 0299).
const BUILD_DIRTY: Option<&str> = option_env!("RORS_BUILD_DIRTY");

/// O binário veio de uma árvore com mudanças não commitadas (ADR 0299): o mesmo do rótulo
/// `dirty` de `rors_build_info` e do campo `dirty` dos logs `json` (ADR 0303).
pub(crate) fn build_dirty() -> bool {
    is_dirty(BUILD_COMMIT, BUILD_DIRTY)
}

/// Só com um commit válido e a marca `1`: sem commit, não há de que o binário se afaste.
fn is_dirty(commit: Option<&str>, dirty: Option<&str>) -> bool {
    valid_commit(commit).is_some() && dirty == Some("1")
}

/// O rótulo `dirty="true"` de `rors_build_info`. O binário não veio exatamente daquele commit,
/// e o rótulo avisa quem olha o `/metrics`.
fn dirty_label(commit: Option<&str>, dirty: Option<&str>) -> &'static str {
    if is_dirty(commit, dirty) { ",dirty=\"true\"" } else { "" }
}

/// O rótulo `commit` de `rors_build_info`, vazio sem um commit válido.
fn commit_label(commit: Option<&str>) -> String {
    valid_commit(commit).map(|c| format!(",commit=\"{c}\"")).unwrap_or_default()
}

/// Valor de rótulo escapado (`\`, `"` e quebra de linha).
fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

/// Rótulos fixos de `rors_build_info` e a action de cada rota.
#[derive(Debug, Clone)]
pub(crate) struct BuildInfo {
    pub(crate) app: String,
    pub(crate) env: String,
    /// A versão do app, de `App::builder().version(..)`.
    pub(crate) version: Option<String>,
    /// A action e a fatia de cada método e rota modelo, da tabela de rotas (ADR 0252).
    pub(crate) actions: Arc<ActionLabels>,
}

/// Método e rota modelo de uma action → seu nome e, se fica em `features::<fatia>::`, a fatia.
pub(crate) type ActionLabels = HashMap<(&'static str, &'static str), (&'static str, Option<&'static str>)>;

/// A action e a fatia de cada rota da tabela (ADR 0252).
pub(crate) fn action_labels(actions: &[&'static crate::action::ActionDef]) -> ActionLabels {
    actions.iter().map(|def| ((def.method.as_str(), def.path), (def.name, slice_of(def.handler)))).collect()
}

/// A fatia de um handler: o módulo logo depois de `features`, se houver algo depois dele
/// (`loja::features::catalog::actions::show` → `catalog`).
fn slice_of(handler: &'static str) -> Option<&'static str> {
    let segments: Vec<&'static str> = handler.split("::").collect();
    let at = segments.iter().position(|s| *s == "features")?;
    segments.get(at.checked_add(2)?)?;
    segments.get(at.checked_add(1)?).copied()
}

/// `,rors_action="…"` e, com fatia, `,rors_slice="…"`; vazio para rota sem action (404).
fn action_label(info: &BuildInfo, method: &str, route: Option<&str>) -> String {
    let Some((action, slice)) = route.and_then(|route| info.actions.get(&(method, route))) else {
        return String::new();
    };
    let mut labels = format!(",rors_action=\"{}\"", escape(action));
    if let Some(slice) = slice {
        let _ = write!(labels, ",rors_slice=\"{}\"", escape(slice)); // escrever numa String não falha
    }
    labels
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
pub(crate) const PROXY_HEADERS: [&str; 10] = [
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

/// Filas acima deste número ficam de fora das métricas (cardinalidade limitada).
const MAX_QUEUES: usize = 100;

/// Métricas lidas na hora do scrape, de qualquer processo: filas de jobs (pelo banco, então
/// contam também os workers em outros processos) e o pool de conexões deste processo.
pub(crate) async fn collect(ctx: &Ctx, timeout: Duration) -> String {
    // O pool é lido antes da consulta dos jobs, que ocuparia uma conexão.
    let pool = ctx.try_get::<dyn DatabaseAdmin>().map(|db| db.pool_stats());
    let jobs = match ctx.try_get::<dyn JobsAdmin>() {
        None => None,
        Some(admin) => Some(match tokio::time::timeout(timeout, admin.status()).await {
            Ok(Ok(queues)) => Ok(queues),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err(format!("passou de {timeout:?}")),
        }),
    };
    if let Some(Err(error)) = &jobs {
        // O motivo vai só para o log; a resposta diz apenas que a coleta falhou.
        tracing::warn!(target: "rors.metrics", collector = "jobs", %error, "coleta de métricas falhou");
    }
    let mut out = render_collected(
        jobs.as_ref().map(|r| r.as_ref().map(Vec::as_slice).map_err(|_| ())),
        pool.flatten(),
        now_ms(),
    );
    if jobs.is_some() {
        render_job_counters(&mut out, &rors_core::job_metrics::snapshot());
        let (events, subscribers) = rors_core::event_metrics::snapshot();
        render_event_counters(&mut out, &events, &subscribers);
        render_webhook_counters(&mut out, &rors_core::webhook_metrics::snapshot());
    }
    render_cache_counters(&mut out, &rors_core::cache_metrics::snapshot());
    out
}

/// Os contadores do cache deste processo (ADR 0480): leituras e gravações por resultado. Ficam
/// de fora até a primeira leitura ou gravação.
fn render_cache_counters(out: &mut String, stats: &rors_core::cache_metrics::CacheStats) {
    if stats.is_empty() {
        return;
    }
    let _ = writeln!(out, "# HELP rors_cache_reads_total Leituras do cache deste processo, por resultado.");
    let _ = writeln!(out, "# TYPE rors_cache_reads_total counter");
    for (result, count) in
        [("hit", stats.hits), ("miss", stats.misses), ("error", stats.read_errors), ("timeout", stats.read_timeouts)]
    {
        let _ = writeln!(out, "rors_cache_reads_total{{result=\"{result}\"}} {count}");
    }
    let _ = writeln!(out, "# HELP rors_cache_writes_total Gravações do cache deste processo, por resultado.");
    let _ = writeln!(out, "# TYPE rors_cache_writes_total counter");
    for (result, count) in [("stored", stats.stored), ("error", stats.write_errors), ("timeout", stats.write_timeouts)]
    {
        let _ = writeln!(out, "rors_cache_writes_total{{result=\"{result}\"}} {count}");
    }
}

/// Os contadores de jobs deste processo (ADR 0112): enfileirados, falhas e duração das
/// tentativas, por fila e job. Um job só aparece depois do primeiro enfileiramento ou execução.
fn render_job_counters(out: &mut String, jobs: &[rors_core::job_metrics::JobStats]) {
    if jobs.is_empty() {
        return;
    }
    let label = |s: &rors_core::job_metrics::JobStats| format!("queue=\"{}\",job=\"{}\"", s.queue, s.job);
    let _ = writeln!(out, "# HELP rors_jobs_enqueued_total Jobs enfileirados por este processo.");
    let _ = writeln!(out, "# TYPE rors_jobs_enqueued_total counter");
    for s in jobs {
        let _ = writeln!(out, "rors_jobs_enqueued_total{{{}}} {}", label(s), s.enqueued);
    }
    let _ = writeln!(out, "# HELP rors_jobs_failed_total Tentativas de job que falharam neste processo.");
    let _ = writeln!(out, "# TYPE rors_jobs_failed_total counter");
    for s in jobs {
        let _ = writeln!(out, "rors_jobs_failed_total{{{}}} {}", label(s), s.failed);
    }
    let name = "rors_jobs_duration_seconds";
    let _ = writeln!(out, "# HELP {name} Duração das tentativas de job executadas por este processo.");
    let _ = writeln!(out, "# TYPE {name} histogram");
    for s in jobs {
        let labels = label(s);
        for (limit, count) in rors_core::job_metrics::BUCKETS.iter().zip(s.buckets) {
            let _ = writeln!(out, "{name}_bucket{{{labels},le=\"{limit}\"}} {count}");
        }
        let _ = writeln!(out, "{name}_bucket{{{labels},le=\"+Inf\"}} {}", s.performed);
        let _ = writeln!(out, "{name}_sum{{{labels}}} {}", s.sum_seconds);
        let _ = writeln!(out, "{name}_count{{{labels}}} {}", s.performed);
    }
}

/// Os contadores dos eventos de domínio deste processo (ADR 0356): publicações por evento e
/// entregas por evento e assinante. Um evento só aparece depois da primeira publicação.
fn render_event_counters(
    out: &mut String,
    events: &[rors_core::event_metrics::EventStats],
    subscribers: &[rors_core::event_metrics::SubscriberStats],
) {
    if !events.is_empty() {
        let _ = writeln!(out, "# HELP rors_events_emitted_total Eventos de domínio publicados por este processo.");
        let _ = writeln!(out, "# TYPE rors_events_emitted_total counter");
        for s in events {
            let _ = writeln!(out, "rors_events_emitted_total{{event=\"{}\"}} {}", escape(s.event), s.emitted);
        }
    }
    if subscribers.is_empty() {
        return;
    }
    let label = |s: &rors_core::event_metrics::SubscriberStats| {
        format!("event=\"{}\",subscriber=\"{}\"", escape(s.event), escape(s.subscriber))
    };
    let _ = writeln!(
        out,
        "# HELP rors_events_delivered_total Entregas de eventos concluídas pelos assinantes neste processo."
    );
    let _ = writeln!(out, "# TYPE rors_events_delivered_total counter");
    for s in subscribers {
        let _ = writeln!(out, "rors_events_delivered_total{{{}}} {}", label(s), s.delivered);
    }
    let _ =
        writeln!(out, "# HELP rors_events_failed_total Tentativas de entrega de eventos que falharam neste processo.");
    let _ = writeln!(out, "# TYPE rors_events_failed_total counter");
    for s in subscribers {
        let _ = writeln!(out, "rors_events_failed_total{{{}}} {}", label(s), s.failed);
    }
}

/// Os contadores dos webhooks enviados deste processo (ADR 0427): entregas por destino e falhas
/// por destino e motivo. Um destino só aparece depois da primeira tentativa.
fn render_webhook_counters(out: &mut String, series: &[rors_core::webhook_metrics::WebhookStats]) {
    if series.is_empty() {
        return;
    }
    let _ = writeln!(out, "# HELP rors_webhooks_delivered_total Webhooks enviados com resposta 2xx por este processo.");
    let _ = writeln!(out, "# TYPE rors_webhooks_delivered_total counter");
    for s in series.iter().filter(|s| s.failure.is_none()) {
        let _ =
            writeln!(out, "rors_webhooks_delivered_total{{destination=\"{}\"}} {}", escape(&s.destination), s.count);
    }
    let _ =
        writeln!(out, "# HELP rors_webhooks_failed_total Tentativas de envio de webhook que falharam neste processo.");
    let _ = writeln!(out, "# TYPE rors_webhooks_failed_total counter");
    for s in series {
        if let Some(failure) = s.failure {
            let destination = escape(&s.destination);
            let _ = writeln!(
                out,
                "rors_webhooks_failed_total{{destination=\"{destination}\",reason=\"{}\"}} {}",
                failure.as_str(),
                s.count
            );
        }
    }
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Texto das métricas coletadas: `None` quando o recurso não existe no app (sem `.jobs()` ou
/// sem banco), `Err` quando a coleta falhou.
fn render_collected(jobs: Option<Result<&[QueueStatus], ()>>, pool: Option<PoolStats>, now_ms: i64) -> String {
    let mut out = String::new();
    if let Some(jobs) = jobs {
        let ok = jobs.is_ok();
        if let Ok(queues) = jobs {
            let queues = queues.get(..MAX_QUEUES).unwrap_or(queues);
            let _ = writeln!(out, "# HELP rors_jobs_queue_depth Jobs por fila e estado.");
            let _ = writeln!(out, "# TYPE rors_jobs_queue_depth gauge");
            for q in queues {
                let name = escape(&q.queue);
                for (state, value) in
                    [("ready", q.ready), ("scheduled", q.scheduled), ("running", q.running), ("failed", q.failed)]
                {
                    let _ = writeln!(out, "rors_jobs_queue_depth{{queue=\"{name}\",state=\"{state}\"}} {value}");
                }
            }
            let _ = writeln!(
                out,
                "# HELP rors_jobs_queue_latency_seconds Espera do job pronto mais antigo da fila (0 sem jobs prontos)."
            );
            let _ = writeln!(out, "# TYPE rors_jobs_queue_latency_seconds gauge");
            for q in queues {
                let waited_ms = q.oldest_ready_at_ms.map_or(0, |at| now_ms.saturating_sub(at).max(0));
                let seconds = Duration::from_millis(u64::try_from(waited_ms).unwrap_or(0)).as_secs_f64();
                let _ = writeln!(out, "rors_jobs_queue_latency_seconds{{queue=\"{}\"}} {seconds}", escape(&q.queue));
            }
        }
        let _ = writeln!(out, "# HELP rors_metrics_collector_success Se a coleta na hora do scrape funcionou.");
        let _ = writeln!(out, "# TYPE rors_metrics_collector_success gauge");
        let _ = writeln!(out, "rors_metrics_collector_success{{collector=\"jobs\"}} {}", u8::from(ok));
    }
    if let Some(pool) = pool {
        let _ = writeln!(out, "# HELP db_client_connection_count Conexões do pool do banco por estado.");
        let _ = writeln!(out, "# TYPE db_client_connection_count gauge");
        let _ = writeln!(out, "db_client_connection_count{{db_client_connection_state=\"idle\"}} {}", pool.idle);
        let _ = writeln!(out, "db_client_connection_count{{db_client_connection_state=\"used\"}} {}", pool.used());
        let _ = writeln!(out, "# HELP db_client_connection_max Máximo de conexões do pool.");
        let _ = writeln!(out, "# TYPE db_client_connection_max gauge");
        let _ = writeln!(out, "db_client_connection_max {}", pool.max);
        render_wait(&mut out, rors_core::db_metrics::wait_snapshot());
        render_operations(&mut out, &rors_core::db_metrics::snapshot());
    }
    out
}

/// `db_client_connection_wait_time_seconds`: a espera por uma conexão do pool (ADR 0240).
fn render_wait(out: &mut String, wait: Option<rors_core::db_metrics::WaitStats>) {
    let Some(wait) = wait else { return };
    let name = "db_client_connection_wait_time_seconds";
    let _ = writeln!(out, "# HELP {name} Espera por uma conexão do pool do banco, neste processo.");
    let _ = writeln!(out, "# TYPE {name} histogram");
    for (limit, count) in rors_core::db_metrics::BUCKETS.iter().zip(wait.buckets) {
        let _ = writeln!(out, "{name}_bucket{{le=\"{limit}\"}} {count}");
    }
    let _ = writeln!(out, "{name}_bucket{{le=\"+Inf\"}} {}", wait.count);
    let _ = writeln!(out, "{name}_sum {}", wait.sum_seconds);
    let _ = writeln!(out, "{name}_count {}", wait.count);
}

/// `db_client_operation_duration_seconds` por operação (ADR 0111).
fn render_operations(out: &mut String, operations: &[rors_core::db_metrics::OperationStats]) {
    let name = "db_client_operation_duration_seconds";
    let _ = writeln!(out, "# HELP {name} Duração das operações no banco, por operação, neste processo.");
    let _ = writeln!(out, "# TYPE {name} histogram");
    for op in operations {
        let labels = format!("db_operation_name=\"{}\"", op.operation.name());
        for (limit, count) in rors_core::db_metrics::BUCKETS.iter().zip(op.buckets) {
            let _ = writeln!(out, "{name}_bucket{{{labels},le=\"{limit}\"}} {count}");
        }
        let _ = writeln!(out, "{name}_bucket{{{labels},le=\"+Inf\"}} {}", op.count);
        let _ = writeln!(out, "{name}_sum{{{labels}}} {}", op.sum_seconds);
        let _ = writeln!(out, "{name}_count{{{labels}}} {}", op.count);
    }
}

/// O endpoint: métricas para quem tem acesso, `404` para os demais (não revela que existe).
pub(crate) fn endpoint(
    metrics: Arc<HttpMetrics>,
    access: Arc<MetricsAccess>,
    info: BuildInfo,
    ctx: Ctx,
    timeout: Duration,
) -> impl Fn(Request) -> std::pin::Pin<Box<dyn std::future::Future<Output = Response> + Send>> + Clone + Send + 'static
{
    move |req: Request| {
        let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(addr)| addr.ip());
        // Só GET e HEAD; os demais métodos também recebem `404`, não `405`.
        let readable = matches!(*req.method(), axum::http::Method::GET | axum::http::Method::HEAD);
        let allowed = readable && access.allows(req.headers(), peer);
        let (metrics, info, ctx) = (Arc::clone(&metrics), info.clone(), ctx.clone());
        Box::pin(async move {
            if !allowed {
                return AppError::not_found("Rota não encontrada.").into_response();
            }
            // A coleta no banco só acontece para quem tem acesso: um anônimo não gera consultas.
            let body = metrics.render(&info)
                + &crate::runtime_metrics::render().await
                + &collect(&ctx, timeout).await
                + &rors_core::app_metrics::render();
            let mut response = (StatusCode::OK, body).into_response();
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"));
            response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        })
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
    fn cache_counters_render_by_result_and_stay_out_until_used() {
        let mut out = String::new();
        render_cache_counters(&mut out, &rors_core::cache_metrics::CacheStats::default());
        assert_eq!(out, "", "sem leituras nem gravações, nada");

        let mut stats = rors_core::cache_metrics::CacheStats::default();
        (stats.hits, stats.misses, stats.read_errors, stats.read_timeouts) = (5, 3, 2, 1);
        (stats.stored, stats.write_errors, stats.write_timeouts) = (4, 6, 7);
        render_cache_counters(&mut out, &stats);
        for line in [
            "# TYPE rors_cache_reads_total counter",
            r#"rors_cache_reads_total{result="hit"} 5"#,
            r#"rors_cache_reads_total{result="miss"} 3"#,
            r#"rors_cache_reads_total{result="error"} 2"#,
            r#"rors_cache_reads_total{result="timeout"} 1"#,
            "# TYPE rors_cache_writes_total counter",
            r#"rors_cache_writes_total{result="stored"} 4"#,
            r#"rors_cache_writes_total{result="error"} 6"#,
            r#"rors_cache_writes_total{result="timeout"} 7"#,
        ] {
            assert!(out.lines().any(|l| l == line), "falta `{line}`:\n{out}");
        }
    }

    #[test]
    fn histogram_and_labels_render_in_prometheus_format() {
        let m = HttpMetrics::default();
        m.record("GET", Some("/products/{id}"), 200, 0.003);
        m.record("GET", Some("/products/{id}"), 200, 0.2);
        m.record("_OTHER", None, 404, 0.001);
        let text =
            m.render(&BuildInfo { app: "loja".into(), env: "test".into(), version: None, actions: Arc::default() });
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
    fn the_action_and_slice_label_the_route_series_and_the_n_plus_one_counter() {
        let m = HttpMetrics::default();
        m.record("GET", Some("/products/{id}"), 200, 0.003);
        m.record("POST", Some("/products/{id}"), 405, 0.001);
        m.record_n_plus_one("GET", Some("/products/{id}"), 2);
        let actions = HashMap::from([(("GET", "/products/{id}"), ("products.show", Some("catalog")))]);
        let info = BuildInfo { app: "loja".into(), env: "test".into(), version: None, actions: Arc::new(actions) };
        let text = m.render(&info);
        let action = r#"rors_action="products.show",rors_slice="catalog""#;
        assert!(
            text.contains(&format!(
                r#"http_server_request_duration_seconds_count{{http_request_method="GET",http_route="/products/{{id}}",http_response_status_code="200",{action}}} 1"#
            )),
            "{text}"
        );
        assert!(
            text.contains(r#"http_server_request_duration_seconds_count{http_request_method="POST",http_route="/products/{id}",http_response_status_code="405"} 1"#),
            "outro método na mesma rota não é a action: {text}"
        );
        assert!(
            text.contains(&format!(
                r#"rors_db_n_plus_one_total{{http_request_method="GET",http_route="/products/{{id}}",{action}}} 2"#
            )),
            "{text}"
        );
    }

    #[test]
    fn the_slice_is_the_module_right_after_features() {
        assert_eq!(slice_of("loja::features::catalog::actions::show"), Some("catalog"));
        assert_eq!(slice_of("loja::features::home::index"), Some("home"));
        assert_eq!(slice_of("loja::features::index"), None, "função direto em features: sem fatia");
        assert_eq!(slice_of("loja::web::health"), None);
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
    fn the_dirty_label_needs_a_valid_commit_and_the_mark() {
        let sha = "0123abcd";
        assert_eq!(dirty_label(Some(sha), Some("1")), ",dirty=\"true\"");
        for (commit, dirty) in [
            (Some(sha), None),
            (Some(sha), Some("0")),
            (Some(sha), Some("true")),
            (Some(sha), Some("")),
            (None, Some("1")),
            (Some("main"), Some("1")),
        ] {
            assert_eq!(dirty_label(commit, dirty), "", "{commit:?} {dirty:?}");
        }
    }

    #[test]
    fn the_commit_label_takes_only_a_git_sha() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(commit_label(Some(sha)), format!(",commit=\"{sha}\""));
        assert_eq!(commit_label(Some("abc1234")), ",commit=\"abc1234\"");
        for bad in ["", "abc123", "ABC1234", "abc1234\"} 1", "main", &"a".repeat(65)] {
            assert_eq!(commit_label(Some(bad)), "", "{bad:?}");
        }
        assert_eq!(commit_label(None), "");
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
    fn collected_metrics_render_jobs_queues_latency_and_pool() {
        let queues = [
            QueueStatus::new("default", 2, 1, 1, 3).with_oldest_ready_at_ms(Some(10_000)),
            QueueStatus::new("mail\"ers", 0, 0, 0, 0),
        ];
        let text = render_collected(Some(Ok(&queues)), Some(PoolStats::new(4, 3, 10)), 12_500);
        for line in [
            "rors_jobs_queue_depth{queue=\"default\",state=\"ready\"} 2",
            "rors_jobs_queue_depth{queue=\"default\",state=\"scheduled\"} 1",
            "rors_jobs_queue_depth{queue=\"default\",state=\"running\"} 1",
            "rors_jobs_queue_depth{queue=\"default\",state=\"failed\"} 3",
            "rors_jobs_queue_latency_seconds{queue=\"default\"} 2.5",
            "rors_jobs_queue_latency_seconds{queue=\"mail\\\"ers\"} 0",
            "rors_metrics_collector_success{collector=\"jobs\"} 1",
            "db_client_connection_count{db_client_connection_state=\"idle\"} 3",
            "db_client_connection_count{db_client_connection_state=\"used\"} 1",
            "db_client_connection_max 10",
        ] {
            assert!(text.lines().any(|l| l == line), "falta `{line}` em:\n{text}");
        }
    }

    #[test]
    fn a_failed_collection_is_a_zero_gauge_without_the_reason() {
        let text = render_collected(Some(Err(())), None, 0);
        assert!(text.contains("rors_metrics_collector_success{collector=\"jobs\"} 0"));
        assert!(!text.contains("rors_jobs_queue_depth{"));
        assert!(render_collected(None, None, 0).is_empty(), "sem jobs e sem banco, nada");
    }

    #[test]
    fn queues_are_capped() {
        let queues: Vec<QueueStatus> = (0..150).map(|i| QueueStatus::new(format!("q{i}"), 0, 0, 0, 0)).collect();
        let text = render_collected(Some(Ok(&queues)), None, 0);
        assert_eq!(text.lines().filter(|l| l.starts_with("rors_jobs_queue_latency_seconds{")).count(), MAX_QUEUES);
    }

    #[test]
    fn methods_outside_the_standard_set_are_grouped() {
        assert_eq!(method_label(&Method::from_bytes(b"PROPFIND").unwrap()), "_OTHER");
        assert_eq!(method_label(&Method::GET), "GET");
    }
}
