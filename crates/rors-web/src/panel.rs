//! Painel de desenvolvimento em `/_rors` (ADR 0035): requisições recentes, rotas, filas de jobs
//! e migrations, em HTML para pessoas e em JSON para agentes.
//!
//! Só existe em `development` e `test` e só responde a conexões diretas do loopback.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, MatchedPath, Request};
use axum::http::{HeaderMap, HeaderName, Method, header};
use axum::response::{Html, IntoResponse, Response};
use rors_core::query_log::QuerySummary;
use rors_core::{
    CapturedMail, Ctx, DatabaseAdmin, FailedJob, JobsAdmin, MailOutbox, MailPreview, MigrationInfo, QueueStatus,
};
use serde::Serialize;

use crate::html::escape;
use crate::metrics::{PROXY_HEADERS, method_label, now_ms};
use crate::middleware::{Inner, Next};
use crate::{AppError, CspNonce, RouteInfo};

/// Caminho guardado no máximo com este número de bytes.
const MAX_PATH: usize = 256;

/// Jobs que falharam mostrados no painel.
const FAILED_SHOWN: u32 = 20;

/// E-mails capturados listados no painel e na API.
const MAILS_SHOWN: usize = 50;
/// Linhas de log mostradas na página (o JSON traz todas as guardadas).
const LOGS_SHOWN: usize = 100;

/// CSP do HTML de um e-mail: nada executa, estilos inline e imagens só de `data:` e `https:`,
/// e só o próprio painel o mostra num `<iframe>`.
const MAIL_HTML_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data: https:; \
     font-src data: https:; frame-ancestors 'self'; base-uri 'none'; form-action 'none'; sandbox";

/// Uma requisição recente.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct Entry {
    pub id: u64,
    /// Quando chegou, em ms desde a época Unix.
    pub at_ms: i64,
    pub method: &'static str,
    /// Só o caminho: a query string fica de fora (pode levar tokens).
    pub path: String,
    /// Modelo da rota (`/products/{id}`); `None` sem rota.
    pub route: Option<String>,
    pub status: u16,
    pub duration_ms: f64,
    pub request_id: Option<String>,
    /// Consultas ao banco feitas pela requisição, por SQL (ADR 0036).
    pub queries: QuerySummary,
    /// O tenant em que a action rodou, resolvido por `.tenant::<T>()` (ADR 0410).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant: Option<i64>,
}

/// As requisições recentes, em memória, das mais novas às mais antigas.
#[derive(Debug)]
pub(crate) struct Recorder {
    max: usize,
    /// Prefixo do painel: as requisições a ele não são guardadas.
    prefix: String,
    request_id_header: HeaderName,
    next_id: AtomicU64,
    entries: Mutex<VecDeque<Entry>>,
}

impl Recorder {
    pub(crate) fn new(max: usize, prefix: &str, request_id_header: HeaderName) -> Self {
        Self {
            max: max.max(1),
            prefix: prefix.to_owned(),
            request_id_header,
            next_id: AtomicU64::new(1),
            entries: Mutex::new(VecDeque::new()),
        }
    }

    fn is_panel(&self, path: &str) -> bool {
        path == self.prefix || path.strip_prefix(&self.prefix).is_some_and(|rest| rest.starts_with('/'))
    }

    fn push(&self, mut entry: Entry) {
        entry.id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if entries.len() >= self.max {
            entries.pop_back();
        }
        entries.push_front(entry);
    }

    pub(crate) fn snapshot(&self) -> Vec<Entry> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect()
    }

    /// As requisições de um tenant só, ou todas com `None` (ADR 0410).
    fn snapshot_of(&self, tenant: Option<i64>) -> Vec<Entry> {
        let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.iter().filter(|e| tenant.is_none() || e.tenant == tenant).cloned().collect()
    }

    /// Camada que guarda cada requisição (menos as do próprio painel).
    pub(crate) async fn track<S: Inner>(self: Arc<Self>, req: Request, next: Next<S>) -> Response {
        let path = req.uri().path();
        if self.is_panel(path) {
            return next.run(req).await;
        }
        let path = truncate(path, MAX_PATH);
        let method = method_label(req.method());
        let route = req.extensions().get::<MatchedPath>().map(|p| p.as_str().to_owned());
        let at_ms = now_ms();
        let started = Instant::now();
        let mut response = next.run(req).await;
        let queries = response.extensions_mut().remove::<QuerySummary>().unwrap_or_default();
        let tenant = response.extensions_mut().remove::<crate::tenant::RequestTenant>().map(|t| t.0);
        let request_id =
            response.headers().get(&self.request_id_header).and_then(|v| v.to_str().ok()).map(str::to_owned);
        self.push(Entry {
            id: 0,
            at_ms,
            method,
            path,
            route,
            status: response.status().as_u16(),
            // Em ms, com precisão de microssegundos.
            duration_ms: (started.elapsed().as_secs_f64() * 1_000_000.0).round() / 1000.0,
            request_id,
            queries,
            tenant,
        });
        response
    }
}

/// Corta `s` em até `max` bytes, sem partir um caractere.
fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    let mut out = s.get(..end).unwrap_or_default().to_owned();
    out.push('…');
    out
}

/// Só conexões diretas do loopback: sem o IP da conexão ou com cabeçalho de proxy, não.
fn allowed(headers: &HeaderMap, peer: Option<IpAddr>) -> bool {
    let proxied = PROXY_HEADERS.iter().any(|h| headers.contains_key(*h));
    !proxied && peer.is_some_and(|ip| ip.is_loopback() || ip.to_canonical().is_loopback())
}

/// O que cada caminho do painel mostra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    Page,
    Requests,
    Routes,
    Jobs,
    Migrations,
    /// Lista de e-mails capturados, ou um deles com `?id=`.
    Mail,
    /// O HTML de um e-mail (`?id=`), isolado por CSP para o `<iframe>`.
    MailHtml,
    ApiMail,
    /// As últimas linhas de log (ADR 0152).
    Logs,
    /// O plano de uma consulta gravada (`?request=<id>&query=<n>`, ADR 0171).
    Plan,
    /// O mesmo plano em JSON, para agentes (ADR 0172).
    ApiPlan,
    /// Uma requisição com as consultas e as linhas de log dela (`?request_id=`, ADR 0204).
    Trace,
    /// O mesmo trace em JSON.
    ApiTrace,
}

impl View {
    pub(crate) const ALL: [Self; 13] = [
        Self::Page,
        Self::Requests,
        Self::Routes,
        Self::Jobs,
        Self::Migrations,
        Self::Mail,
        Self::MailHtml,
        Self::ApiMail,
        Self::Logs,
        Self::Plan,
        Self::ApiPlan,
        Self::Trace,
        Self::ApiTrace,
    ];

    pub(crate) fn path(self, base: &str) -> String {
        match self {
            Self::Page => base.to_owned(),
            Self::Requests => format!("{base}/api/requests"),
            Self::Routes => format!("{base}/api/routes"),
            Self::Jobs => format!("{base}/api/jobs"),
            Self::Migrations => format!("{base}/api/migrations"),
            Self::Mail => format!("{base}/mail"),
            Self::MailHtml => format!("{base}/mail/html"),
            Self::ApiMail => format!("{base}/api/mail"),
            Self::Logs => format!("{base}/api/logs"),
            Self::Plan => format!("{base}/plan"),
            Self::ApiPlan => format!("{base}/api/plan"),
            Self::Trace => format!("{base}/trace"),
            Self::ApiTrace => format!("{base}/api/trace"),
        }
    }
}

/// Estado do painel.
#[derive(Debug)]
pub(crate) struct Panel {
    pub(crate) recorder: Arc<Recorder>,
    routes: Vec<RouteInfo>,
    ctx: Ctx,
    timeout: Duration,
    base: String,
    app: String,
    env: String,
}

#[derive(Debug, Serialize)]
struct JobsView {
    /// `false` sem `.jobs()`.
    enabled: bool,
    /// O tenant de `?tenant=`, quando a seção mostra só os jobs dele (ADR 0401).
    #[serde(skip_serializing_if = "Option::is_none")]
    tenant: Option<i64>,
    queues: Vec<QueueStatus>,
    failed: Vec<FailedJob>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl JobsView {
    /// A seção sem filas nem falhas: jobs desligados ou uma leitura que falhou.
    fn empty(enabled: bool, tenant: Option<i64>, error: Option<String>) -> Self {
        Self { enabled, tenant, queues: Vec::new(), failed: Vec::new(), error }
    }
}

/// A resposta a um `?tenant=` que não é um inteiro positivo.
const TENANT_PARAM_ERROR: &str = "`?tenant=` espera o id do tenant, um inteiro positivo (`?tenant=7`)";

/// O que `?tenant=` pede nas seções de jobs (ADR 0401) e de requisições (ADR 0410).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TenantFilter {
    /// Sem parâmetro: os jobs de todos os tenants.
    All,
    /// Só os jobs gravados com o tenant.
    Only(i64),
    /// Um valor que não é um inteiro positivo.
    Invalid,
}

impl TenantFilter {
    fn parse(req: &Request) -> Self {
        let Some(query) = req.uri().query() else { return Self::All };
        match query.split('&').find_map(|pair| pair.strip_prefix("tenant=")) {
            None => Self::All,
            Some(value) => match value.parse::<i64>() {
                Ok(tenant) if tenant > 0 => Self::Only(tenant),
                _ => Self::Invalid,
            },
        }
    }

    fn tenant(self) -> Option<i64> {
        match self {
            Self::Only(tenant) => Some(tenant),
            Self::All | Self::Invalid => None,
        }
    }
}

#[derive(Debug, Serialize)]
struct MailView {
    /// `false` sem `.mailer()`.
    enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    transport: Option<&'static str>,
    mails: Vec<CapturedMail>,
    /// Os previews de `#[mail_preview]` (ADR 0145).
    previews: Vec<MailPreview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// O que `?id=` ou `?preview=` pede na página de e-mails.
#[derive(Debug, PartialEq, Eq)]
enum MailQuery {
    /// Sem parâmetro: a lista.
    List,
    /// Um e-mail capturado.
    Captured(String),
    /// Um preview pelo nome.
    Preview(String),
    /// Parâmetro com formato inválido.
    Invalid,
}

impl MailQuery {
    fn parse(req: &Request) -> Self {
        let Some(query) = req.uri().query() else { return Self::List };
        for pair in query.split('&') {
            if let Some(id) = pair.strip_prefix("id=") {
                return if CapturedMail::is_valid_id(id) { Self::Captured(id.to_owned()) } else { Self::Invalid };
            }
            if let Some(name) = pair.strip_prefix("preview=") {
                return if MailPreview::is_valid_name(name) { Self::Preview(name.to_owned()) } else { Self::Invalid };
            }
        }
        Self::List
    }

    /// O parâmetro para os links da página (o `<iframe>` do HTML).
    fn param(&self) -> String {
        match self {
            Self::Captured(id) => format!("id={id}"),
            Self::Preview(name) => format!("preview={name}"),
            Self::List | Self::Invalid => String::new(),
        }
    }
}

#[derive(Debug, Serialize)]
struct MigrationsView {
    /// `false` sem banco.
    enabled: bool,
    migrations: Vec<MigrationInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl Panel {
    pub(crate) fn new(
        recorder: Arc<Recorder>,
        routes: Vec<RouteInfo>,
        ctx: Ctx,
        timeout: Duration,
        base: &str,
        app: &str,
    ) -> Self {
        let env = ctx.config().env().to_owned();
        Self { recorder, routes, ctx, timeout, base: base.to_owned(), app: app.to_owned(), env }
    }

    async fn jobs(&self, filter: TenantFilter) -> JobsView {
        let tenant = filter.tenant();
        let Some(admin) = self.ctx.try_get::<dyn JobsAdmin>() else {
            return JobsView::empty(false, tenant, None);
        };
        if filter == TenantFilter::Invalid {
            let error = TENANT_PARAM_ERROR;
            return JobsView::empty(true, None, Some(error.to_owned()));
        }
        let read = async {
            let read = match tenant {
                Some(t) => (admin.status_for_tenant(t).await?, admin.failed_for_tenant(t, FAILED_SHOWN).await?),
                None => (admin.status().await?, admin.failed(FAILED_SHOWN).await?),
            };
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(read)
        };
        match tokio::time::timeout(self.timeout, read).await {
            Ok(Ok((queues, failed))) => JobsView { enabled: true, tenant, queues, failed, error: None },
            Ok(Err(e)) => JobsView::empty(true, tenant, Some(e.to_string())),
            Err(_) => JobsView::empty(
                true,
                tenant,
                Some(format!("a consulta passou de {}", rors_core::HumanDuration(self.timeout))),
            ),
        }
    }

    async fn mails(&self) -> MailView {
        let Some(outbox) = self.ctx.try_get::<dyn MailOutbox>() else {
            return MailView { enabled: false, transport: None, mails: Vec::new(), previews: Vec::new(), error: None };
        };
        let transport = Some(outbox.transport());
        let previews = outbox.previews();
        match tokio::time::timeout(self.timeout, outbox.captured(MAILS_SHOWN)).await {
            Ok(Ok(mails)) => MailView { enabled: true, transport, mails, previews, error: None },
            Ok(Err(e)) => {
                MailView { enabled: true, transport, mails: Vec::new(), previews, error: Some(e.to_string()) }
            }
            Err(_) => MailView {
                enabled: true,
                transport,
                mails: Vec::new(),
                previews,
                error: Some(format!("a leitura passou de {}", rors_core::HumanDuration(self.timeout))),
            },
        }
    }

    async fn mail(&self, id: &str) -> Option<CapturedMail> {
        let outbox = self.ctx.try_get::<dyn MailOutbox>()?;
        tokio::time::timeout(self.timeout, outbox.captured_mail(id)).await.ok()?.ok()?
    }

    /// O e-mail que `query` pede: `None` se não existe; `Some(Err(..))` se o preview falhou.
    async fn requested(&self, query: &MailQuery) -> Option<Result<CapturedMail, String>> {
        match query {
            MailQuery::Captured(id) => self.mail(id).await.map(Ok),
            MailQuery::Preview(name) => self.ctx.try_get::<dyn MailOutbox>()?.preview(name),
            MailQuery::List | MailQuery::Invalid => None,
        }
    }

    async fn migrations(&self) -> MigrationsView {
        let Some(db) = self.ctx.try_get::<dyn DatabaseAdmin>() else {
            return MigrationsView { enabled: false, migrations: Vec::new(), error: None };
        };
        match tokio::time::timeout(self.timeout, db.status()).await {
            Ok(Ok(migrations)) => MigrationsView { enabled: true, migrations, error: None },
            Ok(Err(e)) => MigrationsView { enabled: true, migrations: Vec::new(), error: Some(e.to_string()) },
            Err(_) => MigrationsView {
                enabled: true,
                migrations: Vec::new(),
                error: Some(format!("a consulta passou de {}", rors_core::HumanDuration(self.timeout))),
            },
        }
    }

    /// O plano da consulta `query` da requisição `request`, ainda guardada (ADR 0171). Só o SQL
    /// que o próprio painel gravou chega ao `EXPLAIN`, nunca um texto vindo da requisição.
    async fn plan(&self, request: u64, query: usize) -> Option<(String, Result<String, String>)> {
        let sql = self
            .recorder
            .snapshot()
            .into_iter()
            .find(|e| e.id == request)
            .and_then(|e| e.queries.templates.into_iter().nth(query))
            .map(|t| t.sql)?;
        let Some(db) = self.ctx.try_get::<dyn DatabaseAdmin>() else {
            return Some((sql, Err("a aplicação não tem banco (`.database()`)".to_owned())));
        };
        let plan = match tokio::time::timeout(self.timeout, db.plan(sql.clone())).await {
            Ok(result) => result.map_err(|e| e.to_string()),
            Err(_) => Err(format!("o plano passou de {}", rors_core::HumanDuration(self.timeout))),
        };
        Some((sql, plan))
    }

    fn plan_page(&self, nonce: Option<&str>, sql: &str, plan: &Result<String, String>) -> String {
        let mut out = self.head(nonce, "Plano da consulta");
        let _ = write!(
            out,
            "<section><h2>Plano da consulta</h2><p class=\"hint\">Sem os valores dos parâmetros: o banco planeja para \
             valores genéricos, e nada é executado. <a href=\"{back}#requisicoes\">Voltar</a></p><pre><code>{sql}</code></pre>",
            back = escape(&View::Page.path(&self.base)),
            sql = escape(sql),
        );
        match plan {
            Ok(steps) => {
                let _ = write!(out, "<pre class=\"plan\">{}</pre>", escape(steps));
            }
            Err(error) => {
                let _ = write!(out, "<p class=\"error\">{}</p>", escape(error));
            }
        }
        out.push_str("</section></main></body></html>");
        out
    }

    fn trace_page(&self, nonce: Option<&str>, trace: &Trace) -> String {
        let mut out = self.head(nonce, "Trace da requisição");
        let _ = write!(
            out,
            "<section><h2>Requisição <code>{id}</code></h2><p class=\"hint\">A requisição, as consultas e as linhas de \
             log dela, na ordem em que aconteceram. JSON: <a href=\"{api}\"><code>{api}</code></a> \
             <a href=\"{back}#requisicoes\">Voltar</a></p>",
            id = escape(&trace.request_id),
            api = escape(&format!("{}?request_id={}", View::ApiTrace.path(&self.base), trace.request_id)),
            back = escape(&View::Page.path(&self.base)),
        );
        if trace.requests.is_empty() {
            out.push_str(
                "<p class=\"empty\">A requisição já saiu da lista do painel; só as linhas de log ficaram.</p>",
            );
        } else {
            out.push_str(
                "<table><thead><tr><th>Hora (UTC)</th><th>Método</th><th>Caminho</th><th>Rota</th>\
                 <th>Status</th><th>Duração</th><th>Consultas</th></tr></thead><tbody>",
            );
            for r in &trace.requests {
                let _ = write!(
                    out,
                    "<tr><td>{at}</td><td>{method}</td><td><code>{path}</code></td><td><code>{route}</code></td>\
                     <td class=\"s{class}\">{status}</td><td>{ms:.1} ms</td><td>{queries}</td></tr>",
                    at = clock(r.at_ms),
                    method = r.method,
                    path = escape(&r.path),
                    route = escape(r.route.as_deref().unwrap_or("—")),
                    class = r.status / 100,
                    status = r.status,
                    ms = r.duration_ms,
                    queries = queries_cell(&r.queries, &View::Plan.path(&self.base), r.id),
                );
            }
            out.push_str("</tbody></table>");
        }
        out.push_str("<h3>Logs</h3>");
        if trace.logs.is_empty() {
            out.push_str("<p class=\"empty\">Nenhuma linha de log desta requisição entre as guardadas.</p>");
        } else {
            out.push_str(
                "<table><thead><tr><th>Hora (UTC)</th><th>Nível</th><th>Alvo</th><th>Mensagem</th><th>Campos</th></tr></thead><tbody>",
            );
            for line in &trace.logs {
                let fields: Vec<String> =
                    line.fields.iter().map(|(k, v)| format!("{}={}", escape(k), escape(v))).collect();
                let _ = write!(
                    out,
                    "<tr><td>{at}</td><td class=\"l{level}\">{level}</td><td><code>{target}</code></td><td>{message}</td>\
                     <td><code>{fields}</code></td></tr>",
                    at = clock(line.at_ms),
                    level = line.level,
                    target = escape(&line.target),
                    message = escape(&line.message),
                    fields = fields.join(" "),
                );
            }
            out.push_str("</tbody></table>");
        }
        out.push_str("</section></main></body></html>");
        out
    }

    /// Responde a um caminho do painel: `404` fora do acesso permitido ou para métodos que não
    /// são `GET`/`HEAD` (não revela que o painel existe).
    pub(crate) async fn respond(self: Arc<Self>, view: View, req: Request) -> Response {
        let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(addr)| addr.ip());
        let readable = matches!(*req.method(), Method::GET | Method::HEAD);
        if !readable || !allowed(req.headers(), peer) {
            return AppError::not_found("Rota não encontrada.").into_response();
        }
        let mut response = match view {
            View::Page => {
                let nonce = req.extensions().get::<CspNonce>().map(|n| n.as_str().to_owned());
                let filter = TenantFilter::parse(&req);
                let (jobs, migrations) = tokio::join!(self.jobs(filter), self.migrations());
                Html(self.page(nonce.as_deref(), filter, &jobs, &migrations)).into_response()
            }
            View::Requests => axum::Json(match TenantFilter::parse(&req) {
                // Como na API de jobs: o erro no corpo, sem cair na lista de todos.
                TenantFilter::Invalid => serde_json::json!({
                    "max": self.recorder.max,
                    "requests": [],
                    "error": TENANT_PARAM_ERROR,
                }),
                TenantFilter::Only(tenant) => serde_json::json!({
                    "max": self.recorder.max,
                    "tenant": tenant,
                    "requests": self.recorder.snapshot_of(Some(tenant)),
                }),
                TenantFilter::All => serde_json::json!({
                    "max": self.recorder.max,
                    "requests": self.recorder.snapshot(),
                }),
            })
            .into_response(),
            View::Routes => axum::Json(serde_json::json!({ "routes": self.routes })).into_response(),
            View::Jobs => axum::Json(self.jobs(TenantFilter::parse(&req)).await).into_response(),
            View::Migrations => axum::Json(self.migrations().await).into_response(),
            View::ApiMail => axum::Json(self.mails().await).into_response(),
            View::Logs => axum::Json(match TenantFilter::parse(&req) {
                // Como nas requisições (ADR 0423): o erro no corpo, sem cair na lista de todos.
                TenantFilter::Invalid => serde_json::json!({
                    "max": crate::log_capture::MAX_LINES,
                    "logs": [],
                    "error": TENANT_PARAM_ERROR,
                }),
                TenantFilter::Only(tenant) => serde_json::json!({
                    "max": crate::log_capture::MAX_LINES,
                    "tenant": tenant,
                    "logs": crate::log_capture::snapshot_of(Some(tenant)),
                }),
                TenantFilter::All => serde_json::json!({
                    "max": crate::log_capture::MAX_LINES,
                    "logs": crate::log_capture::snapshot(),
                }),
            })
            .into_response(),
            View::Mail => {
                let nonce = req.extensions().get::<CspNonce>().map(|n| n.as_str().to_owned());
                let query = MailQuery::parse(&req);
                if query == MailQuery::List {
                    Html(self.mail_list_page(nonce.as_deref(), &self.mails().await)).into_response()
                } else {
                    match self.requested(&query).await {
                        Some(Ok(mail)) => Html(self.mail_page(nonce.as_deref(), &mail, &query)).into_response(),
                        Some(Err(error)) => {
                            let mut response = Html(self.preview_error_page(nonce.as_deref(), &error)).into_response();
                            *response.status_mut() = axum::http::StatusCode::INTERNAL_SERVER_ERROR;
                            response
                        }
                        None => AppError::not_found("E-mail não encontrado.").into_response(),
                    }
                }
            }
            View::Plan => {
                let nonce = req.extensions().get::<CspNonce>().map(|n| n.as_str().to_owned());
                match plan_query(&req) {
                    Some((request, query)) => match self.plan(request, query).await {
                        Some((sql, plan)) => {
                            let failed = plan.is_err();
                            let mut response = Html(self.plan_page(nonce.as_deref(), &sql, &plan)).into_response();
                            if failed {
                                *response.status_mut() = axum::http::StatusCode::INTERNAL_SERVER_ERROR;
                            }
                            response
                        }
                        None => AppError::not_found("Consulta não encontrada: a requisição já saiu do painel.")
                            .into_response(),
                    },
                    None => AppError::bad_request("Use `?request=<id>&query=<n>`, como nos links do painel.")
                        .into_response(),
                }
            }
            View::ApiPlan => {
                match plan_query(&req) {
                    Some((request, query)) => match self.plan(request, query).await {
                        Some((sql, plan)) => {
                            let (plan, error) = match plan {
                                Ok(steps) => (Some(steps), None),
                                Err(error) => (None, Some(error)),
                            };
                            axum::Json(serde_json::json!({
                                "request": request,
                                "query": query,
                                "sql": sql,
                                "plan": plan,
                                "error": error,
                            }))
                            .into_response()
                        }
                        None => AppError::not_found("Consulta não encontrada: a requisição já saiu do painel.")
                            .into_response(),
                    },
                    None => AppError::bad_request("Use `?request=<id>&query=<n>`, como nos links do painel.")
                        .into_response(),
                }
            }
            View::Trace | View::ApiTrace => {
                let Some(id) = trace_query(&req) else {
                    return AppError::bad_request(
                        "Use `?request_id=<id>`, com o id do cabeçalho `x-request-id` (até 128 letras, dígitos, `.`, `_`, `:` ou `-`).",
                    )
                    .into_response();
                };
                let trace = Trace::of(&id, self.recorder.snapshot(), crate::log_capture::snapshot());
                match trace {
                    None => AppError::not_found("Nada com este `request_id`: a requisição já saiu do painel.")
                        .into_response(),
                    Some(trace) if view == View::ApiTrace => axum::Json(trace).into_response(),
                    Some(trace) => {
                        let nonce = req.extensions().get::<CspNonce>().map(|n| n.as_str().to_owned());
                        Html(self.trace_page(nonce.as_deref(), &trace)).into_response()
                    }
                }
            }
            View::MailHtml => match self.requested(&MailQuery::parse(&req)).await {
                Some(Ok(CapturedMail { html: Some(html), .. })) => {
                    let mut response = Html(html).into_response();
                    response
                        .headers_mut()
                        .insert(header::CONTENT_SECURITY_POLICY, axum::http::HeaderValue::from_static(MAIL_HTML_CSP));
                    response
                }
                Some(Ok(_)) => AppError::not_found("E-mail sem HTML.").into_response(),
                Some(Err(_)) | None => AppError::not_found("E-mail não encontrado.").into_response(),
            },
        };
        // Dados do app e do banco: nunca em cache.
        response.headers_mut().insert(header::CACHE_CONTROL, axum::http::HeaderValue::from_static("no-store"));
        response
    }

    /// Cabeçalho comum das páginas do painel.
    fn head(&self, nonce: Option<&str>, title: &str) -> String {
        let nonce_attr = nonce.map(|n| format!(" nonce=\"{}\"", escape(n))).unwrap_or_default();
        format!(
            "<!doctype html>\n<html lang=\"pt-BR\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <title>{title} · {app}</title><style{nonce_attr}>{STYLE}</style></head><body>\
             <header><h1>{app} <small>{env} · rors {version}</small></h1><nav>\
             <a href=\"{base}\">Painel</a> <a href=\"{mail}\">E-mails</a></nav></header><main>",
            title = escape(title),
            app = escape(&self.app),
            env = escape(&self.env),
            version = env!("CARGO_PKG_VERSION"),
            base = escape(&self.base),
            mail = escape(&View::Mail.path(&self.base)),
        )
    }

    fn mail_list_page(&self, nonce: Option<&str>, view: &MailView) -> String {
        let mut out = self.head(nonce, "E-mails");
        let _ = write!(
            out,
            "<section><h2>E-mails capturados</h2><p class=\"hint\">Os {MAILS_SHOWN} mais recentes, entregues por \
             <code>mailer.delivery</code> = <code>file</code> ou <code>memory</code>; nenhum foi enviado de verdade. \
             JSON: <a href=\"{api}\"><code>{api}</code></a></p>",
            api = escape(&View::ApiMail.path(&self.base)),
        );
        if !view.enabled {
            out.push_str("<p class=\"empty\">E-mail não configurado (<code>.mailer()</code>).</p>");
        } else if let Some(error) = &view.error {
            let _ = write!(out, "<p class=\"error\">Falha ao ler os e-mails: {}</p>", escape(error));
        } else if view.transport == Some("smtp") {
            out.push_str("<p class=\"empty\">Com <code>mailer.delivery = \"smtp\"</code> os e-mails são enviados, não capturados.</p>");
        } else if view.mails.is_empty() {
            out.push_str("<p class=\"empty\">Nenhum e-mail capturado ainda.</p>");
        } else {
            out.push_str("<table><thead><tr><th>Hora (UTC)</th><th>Para</th><th>Assunto</th><th>Formato</th></tr></thead><tbody>");
            for m in &view.mails {
                let _ = write!(
                    out,
                    "<tr><td>{at}</td><td>{to}</td><td><a href=\"{link}?id={id}\">{subject}</a></td><td>{format}</td></tr>",
                    at = clock(m.at_ms),
                    to = escape(&m.to.join(", ")),
                    link = escape(&View::Mail.path(&self.base)),
                    id = escape(&m.id),
                    subject = escape(&m.subject),
                    format = if m.html.is_some() { "HTML e texto" } else { "texto" },
                );
            }
            out.push_str("</tbody></table>");
        }
        out.push_str("</section>");
        if view.enabled {
            self.previews_section(&mut out, &view.previews);
        }
        out.push_str("</main></body></html>\n");
        out
    }

    /// Os previews de `#[mail_preview]`: renderizados ao abrir, sem enviar nada (ADR 0145).
    fn previews_section(&self, out: &mut String, previews: &[MailPreview]) {
        out.push_str(
            "<section><h2>Previews</h2><p class=\"hint\">Funções <code>#[mail_preview]</code> com dados fictícios; \
             abrir um preview só renderiza o e-mail, nada é enviado.</p>",
        );
        if previews.is_empty() {
            out.push_str(
                "<p class=\"empty\">Nenhum preview declarado. O <code>rors g mailer</code> gera um por e-mail.</p>",
            );
        } else {
            out.push_str("<table><thead><tr><th>Preview</th><th>Arquivo</th></tr></thead><tbody>");
            for p in previews {
                let _ = write!(
                    out,
                    "<tr><td><a href=\"{link}?preview={name}\">{name}</a></td><td><code>{file}:{line}</code></td></tr>",
                    link = escape(&View::Mail.path(&self.base)),
                    name = escape(&p.name),
                    file = escape(&p.file),
                    line = p.line,
                );
            }
            out.push_str("</tbody></table>");
        }
        out.push_str("</section>");
    }

    fn preview_error_page(&self, nonce: Option<&str>, error: &str) -> String {
        let mut out = self.head(nonce, "Preview com erro");
        let _ = writeln!(
            out,
            "<section><h2>Preview com erro</h2><p class=\"error\">A função do preview falhou: {}</p></section></main></body></html>",
            escape(error)
        );
        out
    }

    fn mail_page(&self, nonce: Option<&str>, mail: &CapturedMail, query: &MailQuery) -> String {
        let mut out = self.head(nonce, &mail.subject);
        let _ = write!(
            out,
            "<section><h2>{subject}</h2><table><tbody>\
             <tr><th>De</th><td>{from}</td></tr><tr><th>Para</th><td>{to}</td></tr>{reply}\
             <tr><th>Hora (UTC)</th><td>{at}</td></tr><tr><th>Id</th><td><code>{id}</code></td></tr></tbody></table>",
            subject = escape(&mail.subject),
            from = escape(&mail.from),
            to = escape(&mail.to.join(", ")),
            reply = mail
                .reply_to
                .as_deref()
                .map(|r| format!("<tr><th>Responder a</th><td>{}</td></tr>", escape(r)))
                .unwrap_or_default(),
            at = clock(mail.at_ms),
            id = escape(&mail.id),
        );
        if mail.html.is_some() {
            let _ = write!(
                out,
                "<h3>HTML</h3><iframe class=\"mail\" sandbox title=\"HTML do e-mail\" src=\"{src}?{param}\"></iframe>",
                src = escape(&View::MailHtml.path(&self.base)),
                param = escape(&query.param()),
            );
        }
        let _ = write!(out, "<h3>Texto</h3><pre class=\"mail\">{}</pre>", escape(&mail.text));
        out.push_str("</section></main></body></html>\n");
        out
    }

    fn page(&self, nonce: Option<&str>, filter: TenantFilter, jobs: &JobsView, migrations: &MigrationsView) -> String {
        // Um `?tenant=` inválido não mostra as de todos como se fossem do tenant pedido.
        let requests =
            if filter == TenantFilter::Invalid { Vec::new() } else { self.recorder.snapshot_of(filter.tenant()) };
        let mut out = String::with_capacity(16 * 1024);
        let nonce_attr = nonce.map(|n| format!(" nonce=\"{}\"", escape(n))).unwrap_or_default();
        let _ = write!(
            out,
            "<!doctype html>\n<html lang=\"pt-BR\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <title>{app} · painel rors</title><style{nonce_attr}>{STYLE}</style></head><body>\
             <header><h1>{app} <small>{env} · rors {version}</small></h1><nav>\
             <a href=\"#requisicoes\">Requisições ({nreq})</a> <a href=\"#rotas\">Rotas ({nroutes})</a> \
             <a href=\"#jobs\">Jobs</a> <a href=\"#migrations\">Migrations</a> <a href=\"#logs\">Logs</a> \
             <a href=\"{mail}\">E-mails</a></nav></header><main>",
            app = escape(&self.app),
            env = escape(&self.env),
            version = env!("CARGO_PKG_VERSION"),
            nreq = requests.len(),
            nroutes = self.routes.len(),
            mail = escape(&View::Mail.path(&self.base)),
        );

        self.requests_section(&mut out, filter, &requests);
        let _ = write!(
            out,
            "<section id=\"rotas\"><h2>Rotas</h2><p class=\"hint\">JSON: <a href=\"{api}\"><code>{api}</code></a></p>",
            api = escape(&View::Routes.path(&self.base)),
        );
        if self.routes.is_empty() {
            out.push_str("<p class=\"empty\">Nenhuma action registrada.</p>");
        } else {
            out.push_str(
                "<table><thead><tr><th>Nome</th><th>Método</th><th>Caminho</th><th>Handler</th><th>Arquivo</th></tr></thead><tbody>",
            );
            for r in &self.routes {
                let deprecated = match &r.deprecated {
                    Some(d) => match &d.sunset {
                        Some(sunset) => format!(
                            " <span class=\"warn\">depreciada desde {}, sai em {}</span>",
                            escape(&d.since),
                            escape(sunset)
                        ),
                        None => format!(" <span class=\"warn\">depreciada desde {}</span>", escape(&d.since)),
                    },
                    None => String::new(),
                };
                let _ = write!(
                    out,
                    "<tr><td><code>{name}</code></td><td>{method:?}</td><td><code>{path}</code>{deprecated}</td>\
                     <td><code>{handler}</code></td><td><code>{file}:{line}</code></td></tr>",
                    name = escape(r.name),
                    method = r.method,
                    path = escape(r.path),
                    handler = escape(r.handler),
                    file = escape(&r.file),
                    line = r.line,
                );
            }
            out.push_str("</tbody></table>");
        }
        out.push_str("</section>");

        self.jobs_section(&mut out, jobs);

        let _ = write!(
            out,
            "<section id=\"migrations\"><h2>Migrations</h2><p class=\"hint\">JSON: <a href=\"{api}\"><code>{api}</code></a></p>",
            api = escape(&View::Migrations.path(&self.base)),
        );
        if !migrations.enabled {
            out.push_str("<p class=\"empty\">Sem banco configurado.</p>");
        } else if let Some(error) = &migrations.error {
            let _ = write!(out, "<p class=\"error\">Falha ao ler as migrations: {}</p>", escape(error));
        } else if migrations.migrations.is_empty() {
            out.push_str("<p class=\"empty\">Nenhuma migration.</p>");
        } else {
            out.push_str(
                "<table><thead><tr><th>Versão</th><th>Nome</th><th>Estado</th><th>Aplicada em</th></tr></thead><tbody>",
            );
            for m in &migrations.migrations {
                let _ = write!(
                    out,
                    "<tr><td>{}</td><td><code>{}</code></td><td>{:?}</td><td>{}</td></tr>",
                    m.version,
                    escape(&m.name),
                    m.state,
                    escape(m.applied_at.as_deref().unwrap_or("—"))
                );
            }
            out.push_str("</tbody></table>");
        }
        out.push_str("</section>");
        self.logs_section(&mut out, filter);
        out.push_str("</main></body></html>\n");
        out
    }

    /// As últimas linhas de log (ADR 0152), da mais nova à mais antiga.
    /// A seção de requisições recentes: de todos os tenants ou de um só (`?tenant=`, ADR 0410).
    fn requests_section(&self, out: &mut String, filter: TenantFilter, requests: &[Entry]) {
        let base = escape(&self.base);
        let api = escape(&View::Requests.path(&self.base));
        match filter {
            TenantFilter::Only(tenant) => {
                let _ = write!(
                    out,
                    "<section id=\"requisicoes\"><h2>Requisições do tenant {tenant}</h2><p class=\"hint\">As \
                     recentes que rodaram no tenant {tenant}; <a href=\"{base}#requisicoes\">ver as de todos</a>. \
                     JSON: <a href=\"{api}?tenant={tenant}\"><code>{api}?tenant={tenant}</code></a></p>",
                );
            }
            TenantFilter::All | TenantFilter::Invalid => {
                let _ = write!(
                    out,
                    "<section id=\"requisicoes\"><h2>Requisições recentes</h2>\
                     <p class=\"hint\">As {max} mais recentes, da mais nova à mais antiga; o painel não entra. \
                     As de um tenant só: <code>?tenant=&lt;id&gt;</code>. JSON: <a href=\"{api}\"><code>{api}</code></a></p>",
                    max = self.recorder.max,
                );
            }
        }
        if filter == TenantFilter::Invalid {
            let _ = write!(out, "<p class=\"error\">{}</p></section>", escape(TENANT_PARAM_ERROR));
            return;
        }
        if requests.is_empty() {
            match filter.tenant() {
                Some(tenant) => {
                    let _ = write!(out, "<p class=\"empty\">Nenhuma requisição recente do tenant {tenant}.</p>");
                }
                None => out.push_str("<p class=\"empty\">Nenhuma requisição ainda.</p>"),
            }
            out.push_str("</section>");
            return;
        }
        // A coluna do tenant só aparece quando alguma requisição o tem, como nos jobs (ADR 0392).
        let tenants = requests.iter().any(|r| r.tenant.is_some());
        out.push_str(
            "<table><thead><tr><th>Hora (UTC)</th><th>Método</th><th>Caminho</th><th>Rota</th>\
             <th>Status</th><th>Duração</th><th>Consultas</th><th>Request id</th>",
        );
        if tenants {
            out.push_str("<th>Tenant</th>");
        }
        out.push_str("</tr></thead><tbody>");
        for r in requests {
            let _ = write!(
                out,
                "<tr><td>{at}</td><td>{method}</td><td><code>{path}</code></td><td><code>{route}</code></td>\
                 <td class=\"s{class}\">{status}</td><td>{ms:.1} ms</td><td>{queries}</td><td>{rid}</td>",
                at = clock(r.at_ms),
                method = r.method,
                path = escape(&r.path),
                route = escape(r.route.as_deref().unwrap_or("—")),
                class = r.status / 100,
                status = r.status,
                ms = r.duration_ms,
                queries = queries_cell(&r.queries, &View::Plan.path(&self.base), r.id),
                rid = request_id_cell(r.request_id.as_deref(), &View::Trace.path(&self.base)),
            );
            if tenants {
                match r.tenant {
                    Some(t) => {
                        let _ = write!(out, "<td><a href=\"{base}?tenant={t}#requisicoes\">{t}</a></td>");
                    }
                    None => out.push_str("<td>—</td>"),
                }
            }
            out.push_str("</tr>");
        }
        out.push_str("</tbody></table></section>");
    }

    /// A seção de jobs: as filas e os últimos que falharam, de todos os tenants ou de um só
    /// (`?tenant=`, ADR 0401).
    fn jobs_section(&self, out: &mut String, jobs: &JobsView) {
        let api = View::Jobs.path(&self.base);
        match jobs.tenant {
            Some(tenant) => {
                let _ = write!(
                    out,
                    "<section id=\"jobs\"><h2>Jobs do tenant {tenant}</h2><p class=\"hint\">Só os jobs gravados \
                     com o tenant {tenant}; <a href=\"{base}#jobs\">ver os de todos</a>. \
                     JSON: <a href=\"{api}?tenant={tenant}\"><code>{api}?tenant={tenant}</code></a></p>",
                    base = escape(&self.base),
                    api = escape(&api),
                );
            }
            None => {
                let _ = write!(
                    out,
                    "<section id=\"jobs\"><h2>Jobs</h2><p class=\"hint\">Os de um tenant só: <code>?tenant=&lt;id&gt;</code>. \
                     JSON: <a href=\"{api}\"><code>{api}</code></a></p>",
                    api = escape(&api),
                );
            }
        }
        if !jobs.enabled {
            out.push_str("<p class=\"empty\">Jobs não configurados (<code>.jobs()</code>).</p>");
        } else if let Some(error) = &jobs.error {
            let _ = write!(out, "<p class=\"error\">Falha ao ler as filas: {}</p>", escape(error));
        } else if jobs.queues.is_empty() {
            match jobs.tenant {
                Some(tenant) => {
                    let _ = write!(out, "<p class=\"empty\">Nenhum job do tenant {tenant} nas filas.</p>");
                }
                None => out.push_str("<p class=\"empty\">Nenhum job nas filas.</p>"),
            }
        } else {
            out.push_str(
                "<table><thead><tr><th>Fila</th><th>Prontos</th><th>Agendados</th><th>Rodando</th><th>Falharam</th></tr></thead><tbody>",
            );
            for q in &jobs.queues {
                let _ = write!(
                    out,
                    "<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    escape(&q.queue),
                    q.ready,
                    q.scheduled,
                    q.running,
                    q.failed
                );
            }
            out.push_str("</tbody></table>");
        }
        if !jobs.failed.is_empty() {
            // A coluna do tenant só aparece quando algum job o tem (ADR 0392).
            let tenants = jobs.failed.iter().any(|f| f.tenant.is_some());
            out.push_str("<h3>Últimos que falharam</h3><table><thead><tr><th>Id</th><th>Fila</th><th>Job</th>");
            if tenants {
                out.push_str("<th>Tenant</th>");
            }
            out.push_str("<th>Tentativas</th><th>Erro</th></tr></thead><tbody>");
            for f in &jobs.failed {
                let _ = write!(
                    out,
                    "<tr><td>{}</td><td><code>{}</code></td><td><code>{}</code></td>",
                    f.id,
                    escape(&f.queue),
                    escape(&f.name)
                );
                if tenants {
                    match f.tenant {
                        Some(t) => {
                            let _ = write!(out, "<td><a href=\"{}?tenant={t}#jobs\">{t}</a></td>", escape(&self.base));
                        }
                        None => out.push_str("<td></td>"),
                    }
                }
                let _ = write!(out, "<td>{}</td><td>{}</td></tr>", f.attempts, escape(&f.error));
            }
            let retry = jobs.tenant.map_or_else(|| "&lt;id&gt;".to_owned(), |t| format!("--tenant {t}"));
            let _ = write!(
                out,
                "</tbody></table><p class=\"hint\">Para tentar de novo: <code>jobs retry {retry}</code> no binário do app.</p>"
            );
        }
        out.push_str("</section>");
    }

    /// A seção de logs: de todos os tenants ou de um só (`?tenant=`, ADR 0423).
    fn logs_section(&self, out: &mut String, filter: TenantFilter) {
        let base = escape(&self.base);
        let api = escape(&View::Logs.path(&self.base));
        match filter {
            TenantFilter::Only(tenant) => {
                let _ = write!(
                    out,
                    "<section id=\"logs\"><h2>Logs do tenant {tenant}</h2><p class=\"hint\">As {shown} mais \
                     recentes emitidas no tenant {tenant}; <a href=\"{base}#logs\">ver as de todos</a>. JSON: \
                     <a href=\"{api}?tenant={tenant}\"><code>{api}?tenant={tenant}</code></a></p>",
                    shown = LOGS_SHOWN,
                );
            }
            TenantFilter::All | TenantFilter::Invalid => {
                let _ = write!(
                    out,
                    "<section id=\"logs\"><h2>Logs</h2><p class=\"hint\">As {shown} mais recentes de até {max} \
                     guardadas, já filtradas por <code>log.level</code>. JSON: <a href=\"{api}\"><code>{api}</code></a></p>",
                    shown = LOGS_SHOWN,
                    max = crate::log_capture::MAX_LINES,
                );
            }
        }
        if filter == TenantFilter::Invalid {
            let _ = write!(out, "<p class=\"error\">{}</p></section>", escape(TENANT_PARAM_ERROR));
            return;
        }
        let lines = crate::log_capture::snapshot_of(filter.tenant());
        if lines.is_empty() {
            match filter.tenant() {
                Some(tenant) => {
                    let _ = write!(out, "<p class=\"empty\">Nenhuma linha de log do tenant {tenant}.</p></section>");
                }
                None => out.push_str("<p class=\"empty\">Nenhuma linha de log ainda.</p></section>"),
            }
            return;
        }
        // A coluna do tenant só aparece quando alguma linha o tem, como nas requisições.
        let tenants = lines.iter().take(LOGS_SHOWN).any(|l| l.tenant.is_some());
        out.push_str(
            "<table><thead><tr><th>Hora (UTC)</th><th>Nível</th><th>Alvo</th><th>Mensagem</th><th>Campos</th>",
        );
        if tenants {
            out.push_str("<th>Tenant</th>");
        }
        out.push_str("</tr></thead><tbody>");
        for line in lines.iter().take(LOGS_SHOWN) {
            let fields: Vec<String> = line.fields.iter().map(|(k, v)| format!("{}={}", escape(k), escape(v))).collect();
            let _ = write!(
                out,
                "<tr><td>{at}</td><td class=\"l{level}\">{level}</td><td><code>{target}</code></td><td>{message}</td>\
                 <td><code>{fields}</code></td>",
                at = clock(line.at_ms),
                level = line.level,
                target = escape(&line.target),
                message = escape(&line.message),
                fields = fields.join(" "),
            );
            if tenants {
                match line.tenant {
                    Some(t) => {
                        let _ = write!(out, "<td><a href=\"{base}?tenant={t}#logs\">{t}</a></td>");
                    }
                    None => out.push_str("<td>—</td>"),
                }
            }
            out.push_str("</tr>");
        }
        out.push_str("</tbody></table></section>");
    }
}

/// Célula das consultas: o total e, num `<details>`, cada SQL com as vezes e o tempo; N+1 em
/// destaque.
fn queries_cell(q: &QuerySummary, plan: &str, request: u64) -> String {
    if q.count == 0 {
        return "—".to_owned();
    }
    let n1 = q.n_plus_one().count();
    let flag = if n1 > 0 { " <strong class=\"n1\">N+1</strong>" } else { "" };
    let mut out = format!("<details><summary>{} · {:.1} ms{flag}</summary><ul>", q.count, q.total_ms);
    for (i, t) in q.templates.iter().enumerate() {
        let class = if t.n_plus_one { " class=\"n1\"" } else { "" };
        let _ = write!(
            out,
            "<li{class}><code>{}</code> × {} ({:.1} ms){} <a href=\"{}?request={request}&amp;query={i}\">plano</a></li>",
            escape(&t.sql),
            t.count,
            t.total_ms,
            if t.errors > 0 { format!(", {} com erro", t.errors) } else { String::new() },
            escape(plan),
        );
    }
    if q.untracked > 0 {
        let _ = write!(out, "<li>mais {} de outros SQL</li>", q.untracked);
    }
    out.push_str("</ul></details>");
    out
}

/// Uma requisição com o que ela fez (ADR 0204): as entradas do painel com o `request_id` e as
/// linhas de log dele, da mais antiga à mais nova.
#[derive(Debug, Serialize)]
struct Trace {
    request_id: String,
    /// Normalmente uma; mais de uma se o cliente repetiu o mesmo `x-request-id`.
    requests: Vec<Entry>,
    logs: Vec<crate::log_capture::LogLine>,
}

impl Trace {
    /// `None` se nada tem o `request_id` (a requisição e os logs já saíram da janela).
    fn of(id: &str, entries: Vec<Entry>, logs: Vec<crate::log_capture::LogLine>) -> Option<Self> {
        // As duas listas vêm da mais nova à mais antiga; o trace lê-se na ordem dos fatos.
        let mut requests: Vec<Entry> = entries.into_iter().filter(|e| e.request_id.as_deref() == Some(id)).collect();
        requests.reverse();
        let mut logs: Vec<_> = logs.into_iter().filter(|l| l.request_id.as_deref() == Some(id)).collect();
        logs.reverse();
        (!requests.is_empty() || !logs.is_empty()).then(|| Self { request_id: id.to_owned(), requests, logs })
    }
}

/// Um `request_id` que pode ir num link sem escapar: até 128 letras, dígitos, `.`, `_`, `:` ou
/// `-`. Os gerados pelo framework passam; um id do cliente fora disso fica sem link.
fn linkable_request_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b".:_-".contains(&b))
}

/// `?request_id=<id>` da página do trace.
fn trace_query(req: &Request) -> Option<String> {
    req.uri()
        .query()?
        .split('&')
        .find_map(|pair| pair.strip_prefix("request_id="))
        .filter(|id| linkable_request_id(id))
        .map(str::to_owned)
}

/// Célula do `request_id`: link para o trace quando o id é seguro para a URL.
fn request_id_cell(id: Option<&str>, trace: &str) -> String {
    match id {
        Some(id) if linkable_request_id(id) => {
            format!("<a href=\"{}?request_id={id}\"><code>{id}</code></a>", escape(trace), id = escape(id))
        }
        Some(id) => format!("<code>{}</code>", escape(id)),
        None => "<code>—</code>".to_owned(),
    }
}

/// `?request=<id>&query=<n>` da página do plano.
fn plan_query(req: &Request) -> Option<(u64, usize)> {
    let (mut request, mut query) = (None, None);
    for pair in req.uri().query()?.split('&') {
        match pair.split_once('=') {
            Some(("request", v)) => request = v.parse().ok(),
            Some(("query", v)) => query = v.parse().ok(),
            _ => {}
        }
    }
    Some((request?, query?))
}

/// `HH:MM:SS` em UTC.
fn clock(at_ms: i64) -> String {
    let secs = at_ms.div_euclid(1000).rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", secs / 3600, secs % 3600 / 60, secs % 60)
}

const STYLE: &str = "body{font:14px/1.45 system-ui,sans-serif;margin:0;color:#1d1d1f;background:#fafafa}\
header{background:#1d1d1f;color:#fff;padding:12px 24px}header h1{margin:0;font-size:18px}\
header small{color:#aaa;font-weight:normal}nav a{color:#9cf;margin-right:12px}\
main{padding:8px 24px}h2{font-size:16px;margin:24px 0 4px}h3{font-size:14px}\
table{border-collapse:collapse;width:100%;background:#fff}th,td{text-align:left;padding:4px 8px;border-bottom:1px solid #e5e5e5}\
th{background:#f0f0f0;font-weight:600}code{font:12px ui-monospace,monospace}\
.hint{color:#666;margin:0 0 8px}.empty{color:#666;font-style:italic}.error{color:#b00020}.warn{color:#8a5a00}\
details ul{margin:4px 0;padding-left:16px}.n1{color:#b00020}iframe.mail{width:100%;height:480px;border:1px solid #ddd;background:#fff}\
pre.mail{white-space:pre-wrap;background:#fff;border:1px solid #ddd;padding:8px}.s2{color:#137333}.s3{color:#1a73e8}.s4{color:#b06000}.s5{color:#b00020;font-weight:600}.lERROR{color:#b00020;font-weight:600}.lWARN{color:#b06000}";

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str) -> Entry {
        Entry {
            id: 0,
            at_ms: 0,
            method: "GET",
            path: path.into(),
            route: None,
            status: 200,
            duration_ms: 1.0,
            request_id: None,
            queries: QuerySummary::default(),
            tenant: None,
        }
    }

    #[test]
    fn recorder_keeps_the_newest_up_to_the_limit() {
        let rec = Recorder::new(2, "/_rors", HeaderName::from_static("x-request-id"));
        for p in ["/a", "/b", "/c"] {
            rec.push(entry(p));
        }
        let paths: Vec<_> = rec.snapshot().into_iter().map(|e| (e.id, e.path)).collect();
        assert_eq!(paths, vec![(3, "/c".to_owned()), (2, "/b".to_owned())]);
    }

    #[test]
    fn panel_paths_are_recognized_by_segment() {
        let rec = Recorder::new(1, "/_rors", HeaderName::from_static("x-request-id"));
        assert!(rec.is_panel("/_rors"));
        assert!(rec.is_panel("/_rors/api/requests"));
        assert!(!rec.is_panel("/_rorsx"));
        assert!(!rec.is_panel("/"));
    }

    #[test]
    fn only_direct_loopback_connections_are_allowed() {
        let empty = HeaderMap::new();
        assert!(allowed(&empty, Some("127.0.0.1".parse().unwrap())));
        assert!(allowed(&empty, Some("::1".parse().unwrap())));
        assert!(allowed(&empty, Some("::ffff:127.0.0.1".parse().unwrap())));
        assert!(!allowed(&empty, Some("10.0.0.5".parse().unwrap())));
        assert!(!allowed(&empty, None));
        let mut proxied = HeaderMap::new();
        proxied.insert("x-forwarded-for", "127.0.0.1".parse().unwrap());
        assert!(!allowed(&proxied, Some("127.0.0.1".parse().unwrap())));
    }

    #[test]
    fn long_paths_are_cut_on_a_char_boundary() {
        assert_eq!(truncate("/abc", 10), "/abc");
        let cut = truncate("/ação", 3);
        assert_eq!(cut, "/a…");
    }

    fn log(id: Option<&str>, message: &str) -> crate::log_capture::LogLine {
        crate::log_capture::LogLine {
            at_ms: 0,
            level: "INFO",
            target: "app".into(),
            message: message.into(),
            fields: std::collections::BTreeMap::new(),
            request_id: id.map(str::to_owned),
            tenant: None,
        }
    }

    #[test]
    fn a_trace_gathers_the_request_and_its_logs_in_order() {
        let with_id = |path: &str, id: &str| Entry { request_id: Some(id.into()), ..entry(path) };
        // Como o painel guarda: da mais nova à mais antiga.
        let entries = vec![with_id("/b", "req-b"), with_id("/a", "req-a")];
        let logs = vec![
            log(Some("req-a"), "fim"),
            log(Some("req-b"), "outra"),
            log(None, "fora"),
            log(Some("req-a"), "início"),
        ];
        let trace = Trace::of("req-a", entries.clone(), logs.clone()).unwrap();
        assert_eq!(trace.requests.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(), ["/a"]);
        assert_eq!(trace.logs.iter().map(|l| l.message.as_str()).collect::<Vec<_>>(), ["início", "fim"]);
        // A requisição saiu da lista, os logs não: o trace mostra o que sobrou.
        let only_logs = Trace::of("req-a", Vec::new(), logs.clone()).unwrap();
        assert!(only_logs.requests.is_empty() && only_logs.logs.len() == 2);
        assert!(Trace::of("req-z", entries, logs).is_none());
    }

    #[test]
    fn only_url_safe_request_ids_get_a_link() {
        for good in ["req-42", "0b3f6a52-7a1e-4c55-9f5e-3f8a1d2b9c10", "a.b:c_d"] {
            assert!(linkable_request_id(good), "{good}");
        }
        for bad in ["", "<script>", "a b", "a&b=c", "a\"b", &"x".repeat(129)] {
            assert!(!linkable_request_id(bad), "{bad}");
        }
        assert_eq!(
            request_id_cell(Some("req-42"), "/_rors/trace"),
            "<a href=\"/_rors/trace?request_id=req-42\"><code>req-42</code></a>"
        );
        assert_eq!(request_id_cell(Some("<b>"), "/_rors/trace"), "<code>&lt;b&gt;</code>", "sem link, escapado");
        assert_eq!(request_id_cell(None, "/_rors/trace"), "<code>—</code>");
    }

    #[test]
    fn clock_is_utc_time_of_day() {
        assert_eq!(clock(0), "00:00:00");
        assert_eq!(clock(((13 * 3600 + 5 * 60 + 9) * 1000) + 86_400_000), "13:05:09");
    }

    #[test]
    fn the_tenant_filter_takes_only_a_positive_id() {
        let filter = |uri: &str| {
            let req = Request::builder().uri(uri).body(axum::body::Body::empty());
            TenantFilter::parse(&req.unwrap_or_default())
        };
        assert_eq!(filter("/_rors"), TenantFilter::All);
        assert_eq!(filter("/_rors?x=1"), TenantFilter::All);
        assert_eq!(filter("/_rors?tenant=7"), TenantFilter::Only(7));
        assert_eq!(filter("/_rors?x=1&tenant=7"), TenantFilter::Only(7));
        for bad in ["0", "-3", "abc", "", "7%20", "9223372036854775808"] {
            assert_eq!(filter(&format!("/_rors?tenant={bad}")), TenantFilter::Invalid, "{bad:?}");
        }
    }
}
