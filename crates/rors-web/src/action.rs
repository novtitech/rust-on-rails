//! Registro de actions em tempo de link e montagem da tabela de rotas.
//!
//! A macro `#[action]` adiciona um [`ActionDef`] ao slice distribuído [`ACTIONS`]. No boot,
//! [`RouteTable::collect`] valida tudo (rotas duplicadas, nomes duplicados, sintaxe de path)
//! antes de montar o roteador.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use axum::Router;
use axum::routing::MethodRouter;
use rors_core::Ctx;
use serde::Serialize;

/// Roteador de método produzido por uma action.
pub type ActionRoute = MethodRouter<Ctx>;

/// Futuro de uma action com o tipo apagado: o mesmo que o `Handler` do Axum devolve para funções.
pub type ActionFuture = std::pin::Pin<Box<dyn std::future::Future<Output = axum::response::Response> + Send>>;

/// Uma action com o tipo apagado, gerada por `#[action]` (ADR 0060).
pub type ErasedAction = fn(axum::extract::Request, Ctx) -> ActionFuture;

/// Rota de uma action com o tipo apagado.
///
/// O maquinário genérico do Axum (`MethodRouter::on`, o encaixe do handler) é instanciado uma vez,
/// para o ponteiro de função, e não uma vez por action. O compilador agrupa essas instâncias por
/// onde o genérico foi definido: com uma por action, uma action nova invalidava o código gerado
/// para todas, e o reinício do `rors server` crescia com o número de actions (ADR 0060).
pub fn erased_route(method: HttpMethod, action: ErasedAction) -> ActionRoute {
    let handler =
        move |axum::extract::State(ctx): axum::extract::State<Ctx>, req: axum::extract::Request| action(req, ctx);
    axum::routing::on(method.filter(), handler)
}

/// Todas as actions registradas com `#[action]` nos crates linkados ao binário.
#[linkme::distributed_slice]
pub static ACTIONS: [ActionDef];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
}

impl HttpMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Head => "HEAD",
            HttpMethod::Post => "POST",
            HttpMethod::Put => "PUT",
            HttpMethod::Patch => "PATCH",
            HttpMethod::Delete => "DELETE",
            HttpMethod::Options => "OPTIONS",
        }
    }

    /// Queries não mudam estado; commands mudam (CQRS leve).
    const fn filter(self) -> axum::routing::MethodFilter {
        use axum::routing::MethodFilter;
        match self {
            HttpMethod::Get => MethodFilter::GET,
            HttpMethod::Head => MethodFilter::HEAD,
            HttpMethod::Post => MethodFilter::POST,
            HttpMethod::Put => MethodFilter::PUT,
            HttpMethod::Patch => MethodFilter::PATCH,
            HttpMethod::Delete => MethodFilter::DELETE,
            HttpMethod::Options => MethodFilter::OPTIONS,
        }
    }

    pub const fn kind(self) -> ActionKind {
        match self {
            HttpMethod::Get | HttpMethod::Head | HttpMethod::Options => ActionKind::Query,
            _ => ActionKind::Command,
        }
    }
}

impl fmt::Display for HttpMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionKind {
    Query,
    Command,
}

/// Metadados de uma action, gerados por `#[action]`.
#[derive(Debug)]
pub struct ActionDef {
    /// Nome da rota (`products.show`), usado por helpers de URL e pelo `rors routes`.
    pub name: &'static str,
    pub method: HttpMethod,
    pub path: &'static str,
    /// Caminho completo da função (`hello::features::catalog::actions::show_product`).
    pub handler: &'static str,
    pub file: &'static str,
    pub line: u32,
    /// Se o corpo aplica `authorize!(..)?`, se a action declarou `skip_authz` ou nenhum dos dois.
    pub authz: crate::policy::Authz,
    /// O motivo de `#[action(.., skip_authz = "motivo")]`.
    pub skip_authz: Option<&'static str>,
    /// `#[action(.., sensitive)]`: o `authorize!` registra também a decisão que permite (ADR 0383).
    pub sensitive: bool,
    /// Limite do corpo em bytes de `#[action(.., body_limit = "10MB")]` (ADR 0139); `None` usa
    /// o padrão de 2 MiB dos extratores.
    pub body_limit: Option<usize>,
    /// Prazo de `#[action(.., timeout = "60s")]` (ADR 0140); `None` usa `web.timeout`.
    pub timeout: Option<std::time::Duration>,
    /// Taxa de `#[action(.., rate_limit = "5/min")]` (ADR 0141): vira a regra `action.<nome>`,
    /// por IP, só nesta rota.
    pub rate_limit: Option<&'static str>,
    /// `false` com `#[action(.., compress = false)]` (ADR 0406): as respostas desta action saem
    /// sem gzip, mesmo com `web.compression` ligada.
    pub compress: bool,
    /// `Some` com `#[action(.., decompress = true|false)]` (ADR 0409): troca
    /// `web.request_decompression` só nesta action.
    pub decompress: Option<bool>,
    /// Depreciação de `#[action(.., deprecated = "AAAA-MM-DD")]` (ADR 0334), com as datas já
    /// conferidas pela macro; vale sobre a de um prefixo de `[[web.deprecations]]`.
    pub deprecated: Option<ActionDeprecation>,
    /// A fonte de `Webhook<S>` entre os argumentos (`WebhookSource::NAME`, ADR 0361): o boot
    /// recusa a action se `[webhooks.<nome>]` não estiver configurada.
    pub webhook: Option<&'static str>,
    /// Corpo, query, caminho e resposta lidos da assinatura, para o `openapi.json` (ADR 0075).
    pub api: rors_contract::openapi::Shape,
    pub route: fn() -> ActionRoute,
}

/// A depreciação declarada no `#[action]`: as datas `AAAA-MM-DD` (UTC) e a página de migração,
/// como na regra de `[[web.deprecations]]` (ADR 0334).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionDeprecation {
    /// Desde quando, no cabeçalho `Deprecation`.
    pub since: &'static str,
    /// Quando sai, no cabeçalho `Sunset`.
    pub sunset: Option<&'static str>,
    /// A página de migração, no `Link` com `rel="deprecation"`.
    pub link: Option<&'static str>,
}

impl ActionDeprecation {
    /// Os cabeçalhos, montados no boot. `None` só se a data não for válida, o que a macro já
    /// recusa na compilação.
    pub(crate) fn notice(&self) -> Option<crate::deprecation::Notice> {
        crate::deprecation::Notice::new(self.since, self.sunset.unwrap_or_default(), self.link.unwrap_or_default())
    }
}

impl ActionDef {
    pub fn kind(&self) -> ActionKind {
        self.method.kind()
    }

    fn location(&self) -> String {
        format!("{} ({}:{})", self.handler, self.file.replace('\\', "/"), self.line)
    }
}

/// Visão serializável de uma rota (`rors routes --json`, MCP).
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct RouteInfo {
    pub name: &'static str,
    pub method: HttpMethod,
    pub path: &'static str,
    pub kind: ActionKind,
    pub handler: &'static str,
    pub file: String,
    pub line: u32,
    pub authz: crate::policy::Authz,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_authz: Option<&'static str>,
    /// `true` quando a action declara `sensitive` (ADR 0384); ausente no JSON quando não.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sensitive: bool,
    /// Limite do corpo em bytes, quando a action declara `body_limit`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_limit: Option<usize>,
    /// Prazo em milissegundos, quando a action declara `timeout`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Taxa por IP, quando a action declara `rate_limit`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate_limit: Option<&'static str>,
    /// `false` quando a action declara `compress = false` (ADR 0406); ausente no JSON quando não.
    #[serde(skip_serializing_if = "is_true")]
    pub compress: bool,
    /// O `decompress` declarado pela action (ADR 0409); ausente no JSON quando não.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decompress: Option<bool>,
    /// A depreciação de `[[web.deprecations]]` que cobre o path (ADR 0328).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<RouteDeprecation>,
}

/// A regra de `[[web.deprecations]]` que cobre uma rota, com as datas como na configuração.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct RouteDeprecation {
    /// `AAAA-MM-DD` do cabeçalho `Deprecation`.
    pub since: String,
    /// `AAAA-MM-DD` do cabeçalho `Sunset`, quando a regra tem.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sunset: Option<String>,
}

impl From<&ActionDef> for RouteInfo {
    fn from(def: &ActionDef) -> Self {
        Self {
            name: def.name,
            method: def.method,
            path: def.path,
            kind: def.kind(),
            handler: def.handler,
            file: def.file.replace('\\', "/"),
            line: def.line,
            authz: def.authz,
            skip_authz: def.skip_authz,
            sensitive: def.sensitive,
            body_limit: def.body_limit,
            timeout_ms: def.timeout.map(|t| u64::try_from(t.as_millis()).unwrap_or(u64::MAX)),
            rate_limit: def.rate_limit,
            compress: def.compress,
            decompress: def.decompress,
            deprecated: def.deprecated.as_ref().and_then(ActionDeprecation::notice).map(|n| n.dates),
        }
    }
}

/// Para o `skip_serializing_if` de um campo que só aparece quando é `false`.
#[expect(clippy::trivially_copy_pass_by_ref, reason = "assinatura exigida pelo serde")]
fn is_true(value: &bool) -> bool {
    *value
}

/// Problema encontrado ao montar a tabela de rotas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteProblem {
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for RouteProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

/// Tabela de rotas validada.
#[derive(Debug)]
pub struct RouteTable {
    actions: Vec<&'static ActionDef>,
}

impl RouteTable {
    /// Coleta as actions de [`ACTIONS`] e valida.
    pub fn collect(reserved: &[(&str, &str)]) -> Result<Self, Vec<RouteProblem>> {
        Self::from_actions(ACTIONS.iter().collect(), reserved)
    }

    /// Valida um conjunto arbitrário de actions. `reserved` lista rotas do próprio framework
    /// (`("GET", "/up")`) que actions não podem ocupar.
    pub fn from_actions(
        mut actions: Vec<&'static ActionDef>,
        reserved: &[(&str, &str)],
    ) -> Result<Self, Vec<RouteProblem>> {
        actions.sort_by(|a, b| (a.path, a.method).cmp(&(b.path, b.method)));
        let mut problems = Vec::new();

        for def in &actions {
            if !def.path.starts_with('/') {
                problems.push(RouteProblem {
                    code: "RORS-WEB-001",
                    message: format!("o path `{}` de {} deve começar com `/`", def.path, def.location()),
                });
            }
            if def.path.split('/').any(|seg| seg.starts_with(':') || seg.starts_with('*')) {
                problems.push(RouteProblem {
                    code: "RORS-WEB-002",
                    message: format!(
                        "o path `{}` de {} usa a sintaxe antiga; use `{{param}}` ou `{{*resto}}`",
                        def.path,
                        def.location()
                    ),
                });
            }
            if let Some((m, p)) = reserved.iter().find(|(m, p)| *m == def.method.as_str() && *p == def.path) {
                problems.push(RouteProblem {
                    code: "RORS-WEB-003",
                    message: format!("{m} {p} é reservado pelo framework e não pode ser usado por {}", def.location()),
                });
            }
        }

        let mut by_route: HashMap<(HttpMethod, &str), &ActionDef> = HashMap::new();
        let mut by_name: HashMap<&str, &ActionDef> = HashMap::new();
        for def in &actions {
            if let Some(prev) = by_route.insert((def.method, def.path), def) {
                problems.push(RouteProblem {
                    code: "RORS-WEB-004",
                    message: format!(
                        "rota duplicada {} {}: {} e {}",
                        def.method,
                        def.path,
                        prev.location(),
                        def.location()
                    ),
                });
            }
            if let Some(prev) = by_name.insert(def.name, def) {
                problems.push(RouteProblem {
                    code: "RORS-WEB-005",
                    message: format!("nome de rota duplicado `{}`: {} e {}", def.name, prev.location(), def.location()),
                });
            }
        }

        if problems.is_empty() { Ok(Self { actions }) } else { Err(problems) }
    }

    pub fn actions(&self) -> &[&'static ActionDef] {
        &self.actions
    }

    pub fn infos(&self) -> Vec<RouteInfo> {
        self.actions.iter().map(|d| RouteInfo::from(*d)).collect()
    }

    pub fn find(&self, name: &str) -> Option<&'static ActionDef> {
        self.actions.iter().copied().find(|d| d.name == name)
    }

    /// Os prazos declarados por `#[action(.., timeout = "…")]`, por path modelo e método.
    pub(crate) fn timeouts(&self) -> crate::middleware::RouteTimeouts {
        let mut out = crate::middleware::RouteTimeouts::default();
        for def in &self.actions {
            if let Some(timeout) = def.timeout {
                out.insert(def.path, def.method.as_str(), timeout);
            }
        }
        out
    }

    /// Os limites de corpo declarados por `#[action(.., body_limit = "…")]`, por path modelo e
    /// método (ADR 0408).
    pub(crate) fn body_limits(&self) -> crate::middleware::RouteBodyLimits {
        let mut out = crate::middleware::RouteBodyLimits::default();
        for def in &self.actions {
            if let Some(limit) = def.body_limit {
                out.insert(def.path, def.method.as_str(), limit);
            }
        }
        out
    }

    /// O `decompress` declarado por `#[action(.., decompress = ..)]`, por path modelo e método
    /// (ADR 0409).
    pub(crate) fn decompressions(&self) -> crate::middleware::PerRoute<bool> {
        let mut out = crate::middleware::PerRoute::default();
        for def in &self.actions {
            if let Some(on) = def.decompress {
                out.insert(def.path, def.method.as_str(), on);
            }
        }
        out
    }

    /// Monta o roteador agrupando os métodos de cada path.
    pub fn router(&self) -> Router<Ctx> {
        let mut grouped: BTreeMap<&str, ActionRoute> = BTreeMap::new();
        for def in &self.actions {
            let mut route = (def.route)();
            // Só no método desta action: o limite não vaza para outras actions do mesmo path.
            if let Some(limit) = def.body_limit {
                route = route.layer(axum::extract::DefaultBodyLimit::max(limit));
            }
            // A marca vai na resposta, inclusive nas de erro da action, e a camada do prazo a lê
            // depois do `ETag` (ADR 0406).
            if !def.compress {
                route =
                    route.layer(axum::middleware::map_response(|mut response: axum::response::Response| async move {
                        response.extensions_mut().insert(crate::compression::Uncompressed);
                        response
                    }));
            }
            // Também só neste método, e nas respostas de erro da action (ADR 0334).
            if let Some(notice) = def.deprecated.as_ref().and_then(ActionDeprecation::notice) {
                route = route.layer(axum::middleware::map_response(move |mut response: axum::response::Response| {
                    let notice = notice.clone();
                    async move {
                        notice.apply(response.headers_mut());
                        response
                    }
                }));
            }
            let merged = match grouped.remove(def.path) {
                Some(existing) => existing.merge(route),
                None => route,
            };
            grouped.insert(def.path, merged);
        }
        grouped.into_iter().fold(Router::new(), |router, (path, route)| router.route(path, route))
    }
}

/// Formata a tabela de rotas para o terminal.
pub fn format_routes(infos: &[RouteInfo]) -> String {
    let w_name = infos.iter().map(|i| i.name.len()).max().unwrap_or(4).max(4);
    let w_path = infos.iter().map(|i| i.path.len()).max().unwrap_or(4).max(4);
    let mut out = format!("{:<w_name$}  {:<7}  {:<w_path$}  {:<7}  ACTION\n", "NOME", "MÉTODO", "PATH", "TIPO");
    for i in infos {
        let kind = match i.kind {
            ActionKind::Query => "query",
            ActionKind::Command => "command",
        };
        let notice = match &i.deprecated {
            Some(RouteDeprecation { since, sunset: Some(sunset) }) => {
                format!("  ⚠ depreciada desde {since}, sai em {sunset}")
            }
            Some(RouteDeprecation { since, sunset: None }) => format!("  ⚠ depreciada desde {since}"),
            None => String::new(),
        };
        out.push_str(&format!(
            "{:<w_name$}  {:<7}  {:<w_path$}  {:<7}  {}{notice}\n",
            i.name,
            i.method.as_str(),
            i.path,
            kind,
            i.handler
        ));
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_deprecated_route_shows_its_dates_in_the_table() {
        let info = |path, deprecated| RouteInfo { path, deprecated, ..crate::deprecation::tests::info("/") };
        let table = format_routes(&[
            info("/api/v1/x", Some(RouteDeprecation { since: "2026-01-01".into(), sunset: Some("2027-06-30".into()) })),
            info("/api/v2/x", Some(RouteDeprecation { since: "2026-12-01".into(), sunset: None })),
            info("/x", None),
        ]);
        let lines: Vec<&str> = table.lines().collect();
        assert!(
            lines.get(1).is_some_and(|l| l.ends_with("app::x::y  ⚠ depreciada desde 2026-01-01, sai em 2027-06-30"))
        );
        assert!(lines.get(2).is_some_and(|l| l.ends_with("app::x::y  ⚠ depreciada desde 2026-12-01")));
        assert!(lines.get(3).is_some_and(|l| l.ends_with("app::x::y")), "{table}");
    }

    fn noop() -> ActionRoute {
        axum::routing::get(|| async { "ok" })
    }

    fn erased_ok(_req: axum::extract::Request, _ctx: Ctx) -> ActionFuture {
        Box::pin(async { axum::response::IntoResponse::into_response("ok") })
    }

    async fn status(router: &Router, method: &str) -> axum::http::StatusCode {
        use tower::ServiceExt as _;
        let req = axum::http::Request::builder().method(method).uri("/x").body(axum::body::Body::empty()).unwrap();
        let Ok(res) = router.clone().oneshot(req).await;
        res.status()
    }

    /// ADR 0060: a rota com o tipo apagado respeita o método, com o `HEAD` automático do `GET`.
    #[tokio::test]
    async fn erased_routes_answer_only_their_method() {
        use axum::http::StatusCode;
        let ctx = Ctx::new(
            rors_core::ConfigLoader::new(std::env::temp_dir()).env("test").load().unwrap(),
            rors_core::Services::default(),
        );
        let get = Router::new().route("/x", erased_route(HttpMethod::Get, erased_ok)).with_state(ctx.clone());
        assert_eq!(status(&get, "GET").await, StatusCode::OK);
        assert_eq!(status(&get, "HEAD").await, StatusCode::OK);
        assert_eq!(status(&get, "POST").await, StatusCode::METHOD_NOT_ALLOWED);
        for (method, name) in [
            (HttpMethod::Post, "POST"),
            (HttpMethod::Put, "PUT"),
            (HttpMethod::Patch, "PATCH"),
            (HttpMethod::Delete, "DELETE"),
            (HttpMethod::Options, "OPTIONS"),
        ] {
            let router = Router::new().route("/x", erased_route(method, erased_ok)).with_state(ctx.clone());
            assert_eq!(status(&router, name).await, StatusCode::OK, "{name}");
            assert_eq!(status(&router, "GET").await, StatusCode::METHOD_NOT_ALLOWED, "{name}");
        }
    }

    fn leak(def: ActionDef) -> &'static ActionDef {
        Box::leak(Box::new(def))
    }

    fn def(name: &'static str, method: HttpMethod, path: &'static str) -> &'static ActionDef {
        def_with(name, method, path, None)
    }

    #[test]
    fn routes_json_shows_decompress_only_when_the_action_declares_it() {
        let unset = RouteInfo::from(def("imports.create", HttpMethod::Post, "/imports"));
        assert!(serde_json::to_value(&unset).expect("JSON").get("decompress").is_none(), "ausente sem declarar");
        let on = leak(ActionDef { decompress: Some(true), ..*def("imports.bulk", HttpMethod::Post, "/imports/bulk") });
        assert_eq!(serde_json::to_value(RouteInfo::from(on)).expect("JSON")["decompress"], true);
    }

    #[test]
    fn routes_json_shows_compress_only_when_the_action_turns_it_off() {
        let on = RouteInfo::from(def("reports.show", HttpMethod::Get, "/reports"));
        assert!(serde_json::to_value(&on).expect("JSON").get("compress").is_none(), "ausente quando comprime");
        let off = leak(ActionDef { compress: false, ..*def("reports.raw", HttpMethod::Get, "/reports/raw") });
        assert_eq!(serde_json::to_value(RouteInfo::from(off)).expect("JSON")["compress"], false);
    }

    /// Uma action de teste, com a depreciação do `#[action]` (ADR 0334).
    pub(crate) fn def_with(
        name: &'static str,
        method: HttpMethod,
        path: &'static str,
        deprecated: Option<ActionDeprecation>,
    ) -> &'static ActionDef {
        leak(ActionDef {
            name,
            method,
            path,
            handler: name,
            file: "test.rs",
            line: 1,
            authz: crate::policy::Authz::Unchecked,
            skip_authz: None,
            sensitive: false,
            body_limit: None,
            timeout: None,
            rate_limit: None,
            compress: true,
            decompress: None,
            deprecated,
            webhook: None,
            api: rors_contract::openapi::Shape::EMPTY,
            route: noop,
        })
    }

    #[test]
    fn an_action_deprecation_reaches_the_route_info_and_wins_over_the_prefix() {
        let deprecated = def_with(
            "velha",
            HttpMethod::Get,
            "/api/v1/velha",
            Some(ActionDeprecation { since: "2026-11-01", sunset: Some("2027-03-31"), link: None }),
        );
        let mut infos =
            vec![RouteInfo::from(deprecated), RouteInfo::from(def("nova", HttpMethod::Get, "/api/v1/nova"))];
        let rules = [rors_core::config::Deprecation {
            path: "/api/v1".into(),
            since: "2026-12-01".into(),
            sunset: String::new(),
            link: String::new(),
        }];
        crate::deprecation::Deprecations::from_config(&rules).mark(&mut infos);
        let dates = |i: &RouteInfo| i.deprecated.as_ref().map(|d| (d.since.clone(), d.sunset.clone()));
        assert_eq!(infos.first().and_then(dates), Some(("2026-11-01".to_owned(), Some("2027-03-31".to_owned()))));
        assert_eq!(infos.get(1).and_then(dates), Some(("2026-12-01".to_owned(), None)), "a outra fica com o prefixo");
    }

    #[test]
    fn valid_table() {
        let t = RouteTable::from_actions(vec![def("a", HttpMethod::Get, "/a"), def("b", HttpMethod::Post, "/a")], &[])
            .unwrap();
        assert_eq!(t.actions().len(), 2);
        assert!(t.find("b").is_some());
    }

    #[test]
    fn detects_duplicates_and_bad_paths() {
        let problems = RouteTable::from_actions(
            vec![
                def("a", HttpMethod::Get, "/a"),
                def("a", HttpMethod::Get, "/a"),
                def("c", HttpMethod::Get, "/items/:id"),
                def("d", HttpMethod::Get, "sem-barra"),
                def("e", HttpMethod::Get, "/up"),
            ],
            &[("GET", "/up")],
        )
        .unwrap_err();
        let codes: Vec<_> = problems.iter().map(|p| p.code).collect();
        assert!(codes.contains(&"RORS-WEB-001"));
        assert!(codes.contains(&"RORS-WEB-002"));
        assert!(codes.contains(&"RORS-WEB-003"));
        assert!(codes.contains(&"RORS-WEB-004"));
        assert!(codes.contains(&"RORS-WEB-005"));
    }

    #[test]
    fn method_kinds() {
        assert_eq!(HttpMethod::Get.kind(), ActionKind::Query);
        assert_eq!(HttpMethod::Delete.kind(), ActionKind::Command);
    }
}
