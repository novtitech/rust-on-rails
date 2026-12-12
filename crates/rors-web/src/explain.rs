//! `explain action <nome>`: a rota, o acesso e a pilha de middleware efetiva de uma action
//! (ADR 0054). A pilha é a registrada pelo boot, na ordem em que as camadas foram montadas.

use std::fmt;
use std::process::ExitCode;
use std::sync::Arc;

use axum::http::{HeaderName, Method};
use rors_core::Ctx;
use serde::Serialize;

use crate::action::{ActionDef, ActionKind, RouteInfo};
use crate::app::App;
use crate::policy::Authz;
use crate::rate_limit::RateLimiter;
use crate::security::{CsrfCheck, Security};
use crate::session::Sessions;

/// Uma camada da pilha padrão.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Layer {
    Panel,
    Queries,
    Metrics,
    RequestId,
    Trace,
    Concurrency,
    Security,
    RateLimit,
    Timeout,
    #[serde(rename = "etag")]
    ETag,
    Idempotency,
    Session,
    CatchPanic,
    Bridge,
}

/// A pilha montada no boot, de fora para dentro, e o que é preciso para descrevê-la.
pub(crate) struct Stack {
    /// De fora para dentro.
    layers: Vec<Layer>,
    ctx: Ctx,
    security: Arc<Security>,
    rate_limiter: Option<Arc<RateLimiter>>,
    sessions: Arc<Sessions>,
    request_id_header: String,
}

impl fmt::Debug for Stack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stack").field("layers", &self.layers).finish_non_exhaustive()
    }
}

impl Stack {
    /// A pilha de `apply_default_stack`, que sempre tem estas camadas (o limite, se ligado).
    pub(crate) fn new(
        ctx: &Ctx,
        security: Arc<Security>,
        rate_limiter: Option<Arc<RateLimiter>>,
        sessions: Arc<Sessions>,
        request_id_header: &HeaderName,
    ) -> Self {
        let mut layers = vec![Layer::RequestId, Layer::Trace, Layer::Security];
        if rate_limiter.is_some() {
            layers.push(Layer::RateLimit);
        }
        if ctx.config().framework().web.max_concurrent_requests > 0 {
            layers.push(Layer::Concurrency);
        }
        layers.push(Layer::Timeout);
        if ctx.config().framework().web.etag {
            layers.push(Layer::ETag);
        }
        if ctx.config().framework().web.idempotency.enabled {
            layers.push(Layer::Idempotency);
        }
        layers.extend([Layer::Session, Layer::CatchPanic, Layer::Bridge]);
        Self {
            layers,
            ctx: ctx.clone(),
            security,
            rate_limiter,
            sessions,
            request_id_header: request_id_header.as_str().to_owned(),
        }
    }

    /// Uma camada aplicada por fora de todas as anteriores.
    pub(crate) fn wrap(&mut self, layer: Layer) {
        self.layers.insert(0, layer);
    }

    /// O que cada camada faz com a action `def`.
    fn describe(&self, def: &ActionDef) -> Vec<LayerReport> {
        let config = self.ctx.config();
        let fw = config.framework();
        let method = Method::from_bytes(def.method.as_str().as_bytes()).unwrap_or(Method::GET);
        self.layers
            .iter()
            .map(|&layer| {
                let detail = match layer {
                    Layer::Panel => format!("registra a requisição no painel {}", fw.panel.path),
                    Layer::Queries => {
                        let mode = fw.database.n_plus_one.resolve(config.env());
                        format!(
                            "conta as consultas da requisição; N+1 = `{}` a partir de {} repetições",
                            serde_json::to_value(mode)
                                .ok()
                                .and_then(|v| v.as_str().map(str::to_owned))
                                .unwrap_or_default(),
                            fw.database.n_plus_one_threshold
                        )
                    }
                    Layer::Metrics => format!("mede a duração e o status em {}", fw.metrics.path),
                    Layer::RequestId => {
                        format!("lê `{}` (ou gera um UUIDv7) e devolve na resposta", self.request_id_header)
                    }
                    Layer::Trace if fw.web.traceparent => {
                        "span `request` com método, path, request id e o `trace_id` do `traceparent` (`web.traceparent`)"
                            .to_owned()
                    }
                    Layer::Trace => "span `request` com método, path e request id; `traceparent` ignorado".to_owned(),
                    Layer::ETag if method == Method::GET => {
                        "`ETag` na resposta `200` (até 1 MiB) e `304` com `If-None-Match` (`web.etag`)".to_owned()
                    }
                    Layer::ETag => format!("`ETag` não se aplica a {}", def.method.as_str()),
                    Layer::Idempotency if matches!(method, Method::POST | Method::PATCH) => format!(
                        "com `Idempotency-Key`, a repetição recebe a resposta guardada por {} (`web.idempotency`)",
                        fw.web.idempotency.ttl
                    ),
                    Layer::Idempotency => format!("`Idempotency-Key` não se aplica a {}", def.method.as_str()),
                    Layer::Concurrency => format!(
                        "`503` com `Retry-After: 1` acima de {} requisições simultâneas (`web.max_concurrent_requests`)",
                        fw.web.max_concurrent_requests
                    ),
                    Layer::Security => {
                        let csrf = match self.security.csrf_for(&method, def.path) {
                            CsrfCheck::Disabled => "CSRF desligado (`security.csrf.enabled = false`)".to_owned(),
                            CsrfCheck::SafeMethod => format!("CSRF não se aplica a {}", def.method.as_str()),
                            CsrfCheck::Skipped(prefix) => {
                                format!("CSRF ignorado: `{prefix}` está em `security.csrf.skip`")
                            }
                            CsrfCheck::Checked => "CSRF conferido (`Sec-Fetch-Site`/`Origin`)".to_owned(),
                        };
                        let headers = match self.security.headers_on() {
                            (true, true) => "cabeçalhos de segurança e CSP com nonce",
                            (true, false) => "cabeçalhos de segurança, sem CSP",
                            (false, _) => "cabeçalhos de segurança desligados",
                        };
                        format!("{csrf}; {headers}")
                    }
                    Layer::RateLimit => {
                        let rules =
                            self.rate_limiter.as_ref().map(|l| l.rules_for(&method, def.path)).unwrap_or_default();
                        if rules.is_empty() {
                            "nenhuma regra de `security.rate_limit.rules` cobre esta rota".to_owned()
                        } else {
                            format!("regras: {} (`429 RORS-SEC-005` acima do limite)", rules.join(", "))
                        }
                    }
                    Layer::Timeout => match def.timeout {
                        Some(t) => format!("`503` depois de {} (`#[action(timeout)]`)", rors_core::HumanDuration(t)),
                        None => format!("`503` depois de {} (`web.timeout`)", fw.web.timeout),
                    },
                    Layer::Session => {
                        let (cookie, token) = self.sessions.describe();
                        let token = if token && !matches!(method, Method::GET | Method::HEAD | Method::OPTIONS) {
                            "; confere o token contra CSRF"
                        } else {
                            ""
                        };
                        format!(
                            "sessão no cookie `{cookie}` (`security.session.store = \"{}\"`){token}",
                            fw.security.session.store
                        )
                    }
                    Layer::CatchPanic => "um pânico vira `500 RORS-WEB-PANIC` sem derrubar o processo".to_owned(),
                    Layer::Bridge => "responde a `Page` (Inertia) com o HTML ou o JSON da página".to_owned(),
                };
                LayerReport { layer, detail }
            })
            .collect()
    }
}

#[derive(Debug, Serialize)]
struct LayerReport {
    layer: Layer,
    detail: String,
}

#[derive(Debug, Serialize)]
struct ActionReport {
    #[serde(flatten)]
    route: RouteInfo,
    /// De fora para dentro; a action vem depois da última.
    stack: Vec<LayerReport>,
}

/// A action com este nome (`products.create`) ou cujo handler termina com o caminho dado
/// (`catalog::create_product`).
fn find(app: &App, target: &str) -> Option<&'static ActionDef> {
    let actions = app.routes().actions();
    actions.iter().copied().find(|d| d.name == target).or_else(|| {
        let suffix = format!("::{target}");
        let mut found = actions.iter().copied().filter(|d| d.handler == target || d.handler.ends_with(&suffix));
        let first = found.next();
        // Um sufixo ambíguo não escolhe ao acaso.
        if found.next().is_some() { None } else { first }
    })
}

pub(crate) fn run_action(app: &App, target: &str, json: bool) -> ExitCode {
    let Some(def) = find(app, target) else {
        eprintln!(
            "✗ [RORS-AI-006] nenhuma action se chama `{target}`. Use o nome da rota (`products.create`) ou o \
             caminho do handler (`catalog::create_product`); `routes` lista todas"
        );
        return ExitCode::FAILURE;
    };
    let report = ActionReport { route: RouteInfo::from(def), stack: app.stack().describe(def) };
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
        return ExitCode::SUCCESS;
    }
    print!("{}", format_report(&report));
    ExitCode::SUCCESS
}

fn format_report(report: &ActionReport) -> String {
    let r = &report.route;
    let kind = match r.kind {
        ActionKind::Query => "query",
        ActionKind::Command => "command",
    };
    let access = match (r.authz, r.skip_authz) {
        (Authz::Authorized, _) => "`authorize!(..)?` no corpo".to_owned(),
        (Authz::Skipped, Some(reason)) => format!("`skip_authz`: {reason}"),
        (Authz::Scoped, _) if r.kind == ActionKind::Query => "`Load` pelo escopo da policy".to_owned(),
        (Authz::Unchecked, _) if r.kind == ActionKind::Query => "leitura sem `authorize!` (permitida)".to_owned(),
        _ => "⚠ command sem `authorize!(..)?` nem `skip_authz` (RORS-SEC-020; `check authz`)".to_owned(),
    };
    let mut out = format!(
        "{} · {} {} · {kind}\n  handler  {}\n  código   {}:{}\n  acesso   {access}\n  pilha (de fora para dentro):\n",
        r.name,
        r.method.as_str(),
        r.path,
        r.handler,
        r.file,
        r.line
    );
    let width = report.stack.iter().map(|l| layer_name(l.layer).len()).max().unwrap_or(0);
    for (i, layer) in report.stack.iter().enumerate() {
        out.push_str(&format!("    {:>2}. {:<width$}  {}\n", i + 1, layer_name(layer.layer), layer.detail));
    }
    out.push_str(&format!("    {:>2}. {:<width$}  {}\n", report.stack.len() + 1, "action", r.handler));
    out
}

fn layer_name(layer: Layer) -> &'static str {
    match layer {
        Layer::Panel => "panel",
        Layer::Queries => "queries",
        Layer::Metrics => "metrics",
        Layer::RequestId => "request_id",
        Layer::Trace => "trace",
        Layer::Concurrency => "concurrency",
        Layer::Security => "security",
        Layer::RateLimit => "rate_limit",
        Layer::Timeout => "timeout",
        Layer::ETag => "etag",
        Layer::Idempotency => "idempotency",
        Layer::Session => "session",
        Layer::CatchPanic => "catch_panic",
        Layer::Bridge => "bridge",
    }
}

#[derive(Debug, Serialize)]
struct ModelReport {
    #[serde(flatten)]
    record: rors_core::admin::RecordInfo,
    /// Linhas da tabela em `db/schema.rs` (tipos e restrições do banco), quando o arquivo existe.
    #[serde(skip_serializing_if = "Option::is_none")]
    schema: Option<Vec<String>>,
}

/// As linhas de `table { ... }` em `db/schema.rs`, sem o recuo.
fn schema_block(schema: &str, table: &str) -> Option<Vec<String>> {
    let header = format!("{table} {{");
    let mut lines = schema.lines().map(str::trim).skip_while(|l| *l != header);
    lines.next()?;
    Some(lines.take_while(|l| *l != "}").map(str::to_owned).collect())
}

pub(crate) fn run_model(app: &App, target: &str, json: bool) -> ExitCode {
    let records = app.ctx().try_get::<dyn rors_core::admin::DatabaseAdmin>().map(|a| a.records()).unwrap_or_default();
    let Some(record) = records.iter().find(|r| r.name == target || r.table == target).cloned() else {
        let known: Vec<&str> = records.iter().map(|r| r.name.as_str()).collect();
        let known = if known.is_empty() { "nenhum".to_owned() } else { known.join(", ") };
        eprintln!(
            "✗ [RORS-AI-006] nenhum Record se chama `{target}` (nome do struct ou da tabela). Records desta aplicação: {known}"
        );
        return ExitCode::FAILURE;
    };
    let schema = std::fs::read_to_string(app.ctx().config().root().join("db").join("schema.rs"))
        .ok()
        .and_then(|text| schema_block(&text, &record.table));
    let report = ModelReport { record, schema };
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    } else {
        print!("{}", format_model(&report));
    }
    ExitCode::SUCCESS
}

fn format_model(report: &ModelReport) -> String {
    let r = &report.record;
    let mut out = format!("{} · tabela `{}`\n  código   {}:{}\n", r.name, r.table, r.file, r.line);
    if r.timestamps {
        out.push_str("  timestamps  `created_at` e `updated_at` preenchidos pelo framework\n");
    }
    out.push_str("  colunas:\n");
    let width = r.columns.iter().map(|c| c.name.len()).max().unwrap_or(0);
    for c in &r.columns {
        out.push_str(&format!("    {:<width$}  {}\n", c.name, c.rust_type));
    }
    if let Some(schema) = &report.schema {
        out.push_str("  no banco (db/schema.rs):\n");
        for line in schema {
            out.push_str(&format!("    {line}\n"));
        }
    }
    if !r.associations.is_empty() {
        out.push_str("  associações:\n");
        for a in &r.associations {
            out.push_str(&format!("    {} {} → {} (chave `{}`)\n", a.kind, a.name, a.target, a.foreign_key));
        }
    }
    out.push_str("  SQL (create e update gravam as colunas do changeset; aqui, todas):\n");
    for q in &r.queries {
        out.push_str(&format!("    {:<6}  {}\n", q.operation, q.sql));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_block_reads_one_table() {
        let schema = "rors::schema! {\n    a {\n        id -> BigInt [primary_key],\n    }\n\n    ab {\n        x -> Text,\n    }\n}\n";
        assert_eq!(schema_block(schema, "a").unwrap(), ["id -> BigInt [primary_key],"]);
        assert_eq!(schema_block(schema, "ab").unwrap(), ["x -> Text,"]);
        assert!(schema_block(schema, "b").is_none());
    }
}
