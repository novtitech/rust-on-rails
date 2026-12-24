//! Composição da aplicação (`App::builder()`), boot validado e servidor HTTP.

use std::any::type_name;
use std::fmt;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use axum::Router;
use axum::http::HeaderName;
use axum::routing::get;
use rors_core::admin::{DatabaseAdmin, LintSeverity, MigrationLint, MigrationState};
use rors_core::config::{Config, ConfigError, ConfigLoader, LogFormat, LogSection};
use rors_core::{Ctx, Services};
use serde::de::DeserializeOwned;
use toml::Value;

use crate::action::{RouteInfo, RouteProblem, RouteTable, format_routes};
use crate::bridge::{ASSETS_PREFIX, Bridge, SharedProps, csp_with_dev_server, dev_origin};
use crate::error::AppError;
use crate::middleware::{DefaultStack, apply_default_stack};
use crate::rate_limit::{LimiterEnv, RateLimiter};
use crate::security::{Security, reasons_from_versioned_sources};
use crate::session::{SessionStore, Sessions};

type BootHook = Box<dyn FnOnce(&Config, &mut Services) -> Result<(), BootError> + Send>;

/// Erro devolvido por um gancho de [`AppBuilder::on_boot`].
pub type BootHookError = Box<dyn std::error::Error + Send + Sync + 'static>;
type RoutesHook = Box<dyn FnOnce(Router<Ctx>) -> Router<Ctx> + Send>;
/// Serviço exigido: nome legível + verificação de presença no registro.
type Requirement = (&'static str, fn(&Services) -> bool);

/// Erro de boot: a aplicação não sobe com configuração, serviços ou rotas inválidos.
#[derive(Debug)]
#[non_exhaustive]
pub enum BootError {
    Config(ConfigError),
    MissingServices(Vec<&'static str>),
    Routes(Vec<RouteProblem>),
    InvalidHeader(String),
    /// `[security]` inválido ou proteção desligada em produção sem motivo (`RORS-SEC-003`/`004`).
    Security(String),
    /// `[frontend]` inválido ou manifest do Vite ausente (`RORS-VIEW-001`/`002`).
    Frontend(String),
    /// `[server.tls]` com certificado ou chave inválidos, ou sem a feature `tls`
    /// (`RORS-TLS-001`/`002`).
    Tls(String),
    /// Um gancho de [`AppBuilder::on_boot`] falhou; a mensagem traz o código do erro.
    Hook(BootHookError),
    /// A versão de [`AppBuilder::version`] é vazia, longa demais ou tem caracteres fora do
    /// permitido (`RORS-CORE-003`).
    Version(String),
}

impl fmt::Display for BootError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BootError::Config(e) => write!(f, "{e}"),
            BootError::MissingServices(names) => {
                writeln!(f, "[RORS-CORE-002] serviços exigidos e não registrados:")?;
                for n in names {
                    writeln!(f, "  - {n} (registre com `.provide::<{n}>(...)`)")?;
                }
                Ok(())
            }
            BootError::Routes(problems) => {
                writeln!(f, "tabela de rotas inválida:")?;
                for p in problems {
                    writeln!(f, "  - {p}")?;
                }
                Ok(())
            }
            BootError::InvalidHeader(h) => write!(f, "[RORS-CFG-004] web.request_id_header inválido: `{h}`"),
            BootError::Security(e) | BootError::Frontend(e) | BootError::Tls(e) => write!(f, "{e}"),
            BootError::Hook(e) => write!(f, "{e}"),
            BootError::Version(v) => write!(
                f,
                // Recortada: a versão aparece para o desenvolvedor corrigir, não inteira.
                "[RORS-CORE-003] versão do app inválida: `{}`; use até {MAX_VERSION} caracteres entre letras, dígitos, `.`, `-`, `+` e `_` (ex.: `.version(env!(\"CARGO_PKG_VERSION\"))`)",
                v.chars().take(MAX_VERSION + 16).collect::<String>()
            ),
        }
    }
}

impl std::error::Error for BootError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            BootError::Config(e) => Some(e),
            BootError::Hook(e) => e.source(),
            _ => None,
        }
    }
}

impl From<ConfigError> for BootError {
    fn from(e: ConfigError) -> Self {
        BootError::Config(e)
    }
}

/// O caminho dos relatórios da CSP (ADR 0119), se a CSP e o relatório estão ligados: põe o
/// `report-uri` na política e isenta o caminho do CSRF, porque o navegador envia o relatório
/// com os cookies e sem token.
fn csp_report_route(cfg: &mut rors_core::config::SecuritySection) -> Result<Option<String>, BootError> {
    let path = cfg.headers.csp_report_path.trim().to_owned();
    if path.is_empty() || !cfg.headers.enabled || cfg.headers.csp.trim().is_empty() {
        return Ok(None);
    }
    let valid = path.starts_with('/')
        && path.len() > 1
        && path.chars().all(|c| c.is_ascii_alphanumeric() || "/-_.".contains(c))
        && !path.contains("..");
    if !valid {
        return Err(BootError::Security(format!(
            "[RORS-SEC-004] `security.headers.csp_report_path`: `{path}` precisa ser um caminho como `/_rors/csp-report` (letras, dígitos, `/`, `-`, `_` e `.`)"
        )));
    }
    if !cfg.headers.csp.contains("report-uri") {
        cfg.headers.csp = format!("{}; report-uri {path}", cfg.headers.csp.trim().trim_end_matches(';').trim_end());
    }
    cfg.csrf
        .skip
        .push(rors_core::config::CsrfSkip::new(&path, "relatórios de violação da CSP, enviados pelo navegador"));
    Ok(Some(path))
}

/// Construtor da aplicação.
#[must_use]
pub struct AppBuilder {
    root: Option<PathBuf>,
    env: Option<String>,
    env_vars: Option<Vec<(String, String)>>,
    overrides: Vec<(String, Value)>,
    services: Services,
    required: Vec<Requirement>,
    hooks: Vec<BootHook>,
    routes: Vec<RoutesHook>,
    version: Option<String>,
    shared: Option<SharedProps>,
    tenant: Option<crate::tenant::TenantResolver>,
}

/// Tamanho máximo da versão do app: vira rótulo do `/metrics`.
const MAX_VERSION: usize = 64;

/// A versão do app vira rótulo do `/metrics` (`service_version`): curta e sem caracteres que
/// precisem de escape.
fn valid_version(version: &str) -> bool {
    (1..=MAX_VERSION).contains(&version.len())
        && version.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+' | b'_'))
}

impl fmt::Debug for AppBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppBuilder")
            .field("root", &self.root)
            .field("env", &self.env)
            .field("version", &self.version)
            .field("shared", &self.shared)
            .field("tenant", &self.tenant)
            .field("services", &self.services)
            .finish_non_exhaustive()
    }
}

fn has<T: ?Sized + Send + Sync + 'static>(s: &Services) -> bool {
    s.contains::<T>()
}

impl AppBuilder {
    fn new() -> Self {
        Self {
            root: None,
            env: None,
            env_vars: None,
            overrides: Vec::new(),
            services: Services::default(),
            required: Vec::new(),
            hooks: Vec::new(),
            routes: Vec::new(),
            version: None,
            shared: None,
            tenant: None,
        }
    }

    /// Props compartilhadas: `S` é extraído da requisição e entra em `props.shared` de toda
    /// [`Page`](crate::Page) (ADR 0260), onde o `useShared<S>()` do `@rors/react` o lê.
    ///
    /// `S` é um extrator do Axum (`FromRequestParts<Ctx>`) que serializa para um objeto JSON:
    /// usuário atual, flash, locale. Ele roda depois da action e só quando a resposta é uma
    /// página; a rejeição dele vira a resposta (um `401`, por exemplo). Uma página com a prop
    /// `shared` dá `RORS-VIEW-005`. Chamar de novo troca o tipo anterior.
    ///
    /// As props vão para o navegador: nunca coloque nelas dados que o usuário não pode ver.
    ///
    /// ```
    /// use axum::extract::FromRequestParts;
    /// use axum::http::request::Parts;
    ///
    /// #[derive(serde::Serialize)]
    /// struct Compartilhadas {
    ///     ambiente: String,
    /// }
    ///
    /// impl FromRequestParts<rors_core::Ctx> for Compartilhadas {
    ///     type Rejection = std::convert::Infallible;
    ///
    ///     async fn from_request_parts(_: &mut Parts, ctx: &rors_core::Ctx) -> Result<Self, Self::Rejection> {
    ///         Ok(Self { ambiente: ctx.env().to_owned() })
    ///     }
    /// }
    ///
    /// let builder = rors_web::App::builder().shared_props::<Compartilhadas>();
    /// # drop(builder);
    /// ```
    pub fn shared_props<S>(mut self) -> Self
    where
        S: axum::extract::FromRequestParts<Ctx> + serde::Serialize + Send + 'static,
    {
        self.shared = Some(SharedProps::of::<S>());
        self
    }

    /// O tenant de cada requisição (ADR 0389): `T` o descobre (subdomínio, cabeçalho, usuário
    /// da sessão), e a action roda no escopo de `rors::record::tenant::with_tenant`, que filtra
    /// os Records com `#[record(tenant = "..")]`.
    ///
    /// ```ignore
    /// rors::App::builder().root(rors::project_root!()).tenant::<AccountTenant>()
    /// ```
    ///
    /// Sem `tenant`, nenhuma requisição tem escopo, e o app abre o escopo à mão.
    pub fn tenant<T: crate::ResolveTenant>(mut self) -> Self {
        self.tenant = Some(crate::tenant::TenantResolver::of::<T>());
        self
    }

    /// A versão do app, publicada no `/metrics` como o rótulo `service_version` de
    /// `rors_build_info` (ADR 0246); os dashboards gerados anotam os deploys quando ela muda.
    ///
    /// ```ignore
    /// rors::App::builder().root(rors::project_root!()).version(env!("CARGO_PKG_VERSION"))
    /// ```
    ///
    /// Até 64 caracteres entre letras, dígitos, `.`, `-`, `+` e `_`; outra coisa impede o boot
    /// (`RORS-CORE-003`).
    pub fn version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    /// Raiz do projeto (onde ficam `rors.toml` e `config/`). Se o diretório não existir
    /// (ex.: binário em produção), usa `RORS_ROOT` ou o diretório atual.
    pub fn root(mut self, root: impl Into<PathBuf>) -> Self {
        self.root = Some(root.into());
        self
    }

    pub fn env(mut self, env: impl Into<String>) -> Self {
        self.env = Some(env.into());
        self
    }

    /// Usa estas variáveis em vez das do processo (útil em testes).
    pub fn env_vars<I, K, V>(mut self, vars: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        self.env_vars = Some(vars.into_iter().map(|(k, v)| (k.into(), v.into())).collect());
        self
    }

    /// Define uma chave de configuração com precedência máxima.
    pub fn set(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.overrides.push((key.into(), value.into()));
        self
    }

    /// Registra um serviço (tipo concreto ou trait object): `provide::<dyn Gateway>(Arc::new(Stripe))`.
    /// Registrar de novo o mesmo tipo substitui a implementação anterior.
    pub fn provide<T: ?Sized + Send + Sync + 'static>(mut self, service: Arc<T>) -> Self {
        self.services.insert::<T>(service);
        self
    }

    /// Exige que o serviço `T` esteja registrado: sem ele, a aplicação não sobe.
    pub fn require<T: ?Sized + Send + Sync + 'static>(mut self) -> Self {
        self.required.push((type_name::<T>(), has::<T>));
        self
    }

    /// Lê `[settings]` como `T`, valida no boot e registra como serviço (`ctx.get::<T>()`).
    pub fn settings<T: DeserializeOwned + Send + Sync + 'static>(mut self) -> Self {
        self.hooks.push(Box::new(|config, services| {
            let value: T = config.settings()?;
            services.insert(Arc::new(value));
            Ok(())
        }));
        self.required.push((type_name::<T>(), has::<T>));
        self
    }

    /// Executa `hook` no boot, com a configuração carregada, para registrar serviços que
    /// dependem dela (ex.: `.database()`). Um erro impede a aplicação de subir.
    ///
    /// Os ganchos rodam na ordem em que foram declarados, antes da checagem de `require`.
    pub fn on_boot<F, E>(mut self, hook: F) -> Self
    where
        F: FnOnce(&Config, &mut Services) -> Result<(), E> + Send + 'static,
        E: Into<BootHookError>,
    {
        self.hooks.push(Box::new(|config, services| hook(config, services).map_err(|e| BootError::Hook(e.into()))));
        self
    }

    /// Registra os seeds da aplicação: a função que grava os dados iniciais em `db seed`,
    /// `db setup` e `db reset` (ADR 0053).
    ///
    /// A função recebe o [`Ctx`] já montado (`ctx.db()`) e deve ser idempotente: rodar duas
    /// vezes não duplica dados. Registrar de novo substitui a anterior.
    ///
    /// ```ignore
    /// pub async fn run(ctx: rors::Ctx) -> Result<(), rors::SeedError> { /* ... */ Ok(()) }
    /// App::builder().database().seeds(run)
    /// ```
    pub fn seeds<F, Fut, E>(mut self, seed: F) -> Self
    where
        F: Fn(Ctx) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<(), E>> + Send + 'static,
        E: Into<crate::seeds::SeedError>,
    {
        self.services.insert(Arc::new(crate::seeds::Seeds::new(seed)));
        self
    }

    /// Escape hatch: rotas Axum adicionais, fora da convenção `#[action]`.
    pub fn routes(mut self, f: impl FnOnce(Router<Ctx>) -> Router<Ctx> + Send + 'static) -> Self {
        self.routes.push(Box::new(f));
        self
    }

    fn resolve_root(&self) -> PathBuf {
        if let Some(root) = &self.root
            && root.is_dir()
        {
            return root.clone();
        }
        if let Some(root) = std::env::var_os("RORS_ROOT") {
            return PathBuf::from(root);
        }
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }

    /// Só a configuração, nas mesmas camadas do `build`, sem os ganchos de boot. Não consome
    /// o builder: o `build` que vem depois lê as mesmas camadas.
    pub(crate) fn load_config(&self) -> Result<Config, rors_core::ConfigError> {
        let mut loader = ConfigLoader::new(self.resolve_root());
        if let Some(env) = &self.env {
            loader = loader.env(env.clone());
        }
        if let Some(vars) = &self.env_vars {
            loader = loader.env_vars(vars.clone());
        }
        for (k, v) in &self.overrides {
            loader = loader.set(k.clone(), v.clone());
        }
        loader.load()
    }

    /// Carrega a configuração, valida serviços e rotas e monta o roteador.
    pub fn build(mut self) -> Result<App, BootError> {
        let config = self.load_config()?;
        if let Some(version) = self.version.as_deref().filter(|v| !valid_version(v)) {
            return Err(BootError::Version(version.to_owned()));
        }
        let tls = crate::tls::from_config(&config.framework().server.tls, config.root()).map_err(BootError::Tls)?;
        // Proteções validadas antes dos ganchos: falha sem abrir conexões.
        let mut security_cfg = config.framework().security.clone();
        let frontend = &config.framework().frontend;
        let bridge = Bridge::from_config(frontend, config.root(), config.env(), &config.framework().app.name)
            .map_err(|e| BootError::Frontend(e.to_string()))?;
        if frontend.is_react()
            && let Some(origin) = dev_origin(&frontend.dev_server)
        {
            // O servidor de desenvolvimento do Vite (só em ambientes locais) serve imagens,
            // fontes e o WebSocket do HMR de outra origem.
            security_cfg.headers.csp = csp_with_dev_server(&security_cfg.headers.csp, &origin);
        }
        let csp_report = csp_report_route(&mut security_cfg)?;
        for warning in reasons_from_versioned_sources(&mut security_cfg, &config) {
            tracing::warn!(code = "RORS-SEC-003", "{warning}");
        }
        let security = Security::from_config(&security_cfg, config.env())
            .map_err(|e| BootError::Security(e.to_string()))?
            .with_deprecations(crate::deprecation::Deprecations::from_config(&config.framework().web.deprecations));
        let mut rate_limiter = RateLimiter::from_config(
            &security_cfg.rate_limit,
            LimiterEnv {
                exempt_paths: vec![
                    config.framework().web.health_path.clone(),
                    config.framework().web.ready_path.clone(),
                ],
                warn_missing_peer: config.env() != "test",
            },
        )
        .map_err(|e| BootError::Security(e.to_string()))?;
        Security::audit_insecure(&security_cfg, config.env());
        Security::audit_outgoing_webhooks(&config.framework().outgoing_webhooks, config.env());

        let mut services = std::mem::take(&mut self.services);
        for hook in self.hooks.drain(..) {
            hook(&config, &mut services)?;
        }
        install_webhook_deliveries(&config.framework().web.webhook_deliveries, &mut services)?;
        let missing: Vec<_> =
            self.required.iter().filter(|(_, check)| !check(&services)).map(|(name, _)| *name).collect();
        if !missing.is_empty() {
            return Err(BootError::MissingServices(missing));
        }
        // Sessões: o armazenamento registrado (`dyn SessionStore`) ou o em memória.
        let sessions = Sessions::from_config(
            &security_cfg.session,
            &security_cfg.csrf,
            &security_cfg.allow_insecure.csrf,
            config.env(),
            services.get::<dyn SessionStore>(),
        )
        .map_err(|e| BootError::Security(e.to_string()))?
        // A sessão fica por fora do `Timeout`: a leitura do formulário tem o mesmo prazo.
        .with_body_timeout(config.framework().web.timeout.as_duration());
        let idempotency_store = shared_idempotency(&config.framework().web.idempotency, &services)?;

        let web = config.framework().web.clone();
        let header = HeaderName::try_from(web.request_id_header.as_str())
            .map_err(|_| BootError::InvalidHeader(web.request_id_header.clone()))?;
        // Clonado: o `Config` vai para o `Ctx` antes de as rotas serem montadas.
        let metrics_cfg = config.framework().metrics.clone();
        let mut reserved = vec![("GET", web.health_path.as_str()), ("GET", web.ready_path.as_str())];
        if metrics_cfg.enabled {
            reserved.push(("GET", metrics_cfg.path.as_str()));
        }
        let panel_cfg = config.framework().panel.clone();
        let panel_on = panel_cfg.active_in(config.env());
        let panel_paths: Vec<String> = if panel_on {
            crate::panel::View::ALL.iter().map(|v| v.path(&panel_cfg.path)).collect()
        } else {
            Vec::new()
        };
        reserved.extend(panel_paths.iter().map(|p| ("GET", p.as_str())));
        // O OpenAPI (ADR 0075) só ocupa o caminho quando há actions em `/api`.
        let serve_openapi = web.openapi_served_in(config.env())
            && crate::action::ACTIONS.iter().any(|d| crate::contracts::is_api_path(d.path));
        if serve_openapi {
            reserved.push(("GET", web.openapi_path.as_str()));
            if !web.openapi_docs_path.is_empty() {
                reserved.push(("GET", web.openapi_docs_path.as_str()));
            }
        }
        if let Some(path) = &csp_report {
            reserved.push(("POST", path.as_str()));
        }
        let table = RouteTable::collect(&reserved).map_err(BootError::Routes)?;
        if let Some(limiter) = &mut rate_limiter {
            limiter.resolve_actions(table.actions()).map_err(|e| BootError::Security(e.to_string()))?;
            limiter.require_tenant_resolver(self.tenant.is_some()).map_err(|e| BootError::Security(e.to_string()))?;
        }
        let exposed = crate::security::csrf_exemption_problems(&security_cfg.csrf, table.actions());
        if !exposed.is_empty() {
            return Err(BootError::Routes(exposed));
        }
        let unconfigured = crate::webhook::unconfigured_sources(&config.framework().webhooks, table.actions());
        if !unconfigured.is_empty() {
            return Err(BootError::Routes(unconfigured));
        }
        let openapi = if serve_openapi {
            let deprecations = crate::deprecation::Deprecations::from_config(&config.framework().web.deprecations);
            crate::contracts::openapi_document(table.actions(), &config.framework().app.name, &deprecations).map_err(
                |e| BootError::Routes(vec![RouteProblem { code: "RORS-CONTRACT-001", message: e.to_string() }]),
            )?
        } else {
            None
        };
        let metrics = if metrics_cfg.enabled {
            let access =
                crate::metrics::MetricsAccess::from_config(&metrics_cfg, &security_cfg.rate_limit.trusted_proxies)
                    .map_err(BootError::Security)?;
            let info = crate::metrics::BuildInfo {
                app: config.framework().app.name.clone(),
                env: config.env().to_owned(),
                version: self.version.clone(),
                actions: Arc::new(crate::metrics::action_labels(table.actions())),
            };
            crate::runtime_metrics::mark_start();
            Some((Arc::new(crate::metrics::HttpMetrics::default()), Arc::new(access), info))
        } else {
            None
        };

        let app_name = config.framework().app.name.clone();
        let ctx = Ctx::new(config, services);
        let mut router = table.router();
        if let Some(doc) = openapi {
            // A página do documento (ADR 0195): o corpo é montado uma vez; o nonce, por requisição.
            if !web.openapi_docs_path.is_empty() {
                let body = crate::openapi_docs::render_body(&doc, &web.openapi_path)
                    .map_err(|e| BootError::Routes(vec![RouteProblem { code: "RORS-CONTRACT-001", message: e }]))?;
                let (body, title): (Arc<str>, Arc<str>) = (body.into(), app_name.into());
                router = router.route(
                    &web.openapi_docs_path,
                    get(move |req: axum::extract::Request| {
                        let (body, title) = (Arc::clone(&body), Arc::clone(&title));
                        async move {
                            let nonce = req.extensions().get::<crate::CspNonce>().map(|n| n.as_str().to_owned());
                            axum::response::Html(crate::openapi_docs::page(&title, &body, nonce.as_deref()))
                        }
                    }),
                );
            }
            let doc = axum::body::Bytes::from(doc);
            router = router.route(
                &web.openapi_path,
                get(move || {
                    let doc = doc.clone();
                    async move { ([(axum::http::header::CONTENT_TYPE, "application/json")], doc) }
                }),
            );
        }
        for hook in self.routes.drain(..) {
            router = hook(router);
        }
        if let Some(dir) = bridge.served_dir() {
            router = router.nest_service(ASSETS_PREFIX, crate::bridge::assets_service(&dir));
        }
        if let Some((registry, access, info)) = &metrics {
            let endpoint = crate::metrics::endpoint(
                Arc::clone(registry),
                Arc::clone(access),
                info.clone(),
                ctx.clone(),
                web.ready_timeout.as_duration(),
            );
            router = router.route(&metrics_cfg.path, axum::routing::any(endpoint));
        }
        let recorder = if panel_on {
            crate::log_capture::enable();
            let recorder =
                Arc::new(crate::panel::Recorder::new(panel_cfg.max_requests, &panel_cfg.path, header.clone()));
            // As rotas como o `rors routes` as mostra, com a depreciação (ADR 0329).
            let mut routes = table.infos();
            crate::deprecation::Deprecations::from_config(&web.deprecations).mark(&mut routes);
            let panel = Arc::new(crate::panel::Panel::new(
                Arc::clone(&recorder),
                routes,
                ctx.clone(),
                web.ready_timeout.as_duration(),
                &panel_cfg.path,
                &ctx.config().framework().app.name,
            ));
            for view in crate::panel::View::ALL {
                let panel = Arc::clone(&panel);
                router = router.route(
                    &view.path(&panel_cfg.path),
                    axum::routing::any(move |req: axum::extract::Request| Arc::clone(&panel).respond(view, req)),
                );
            }
            Some(recorder)
        } else {
            None
        };
        if let Some(path) = &csp_report {
            router = router.route(path, axum::routing::post(crate::csp_report::receive));
        }
        let readiness = Arc::new(crate::ready::Readiness::new(web.ready_timeout.as_duration()));
        {
            let (readiness, ctx) = (Arc::clone(&readiness), ctx.clone());
            router = router.route(
                &web.ready_path,
                get(move || {
                    let (readiness, ctx) = (Arc::clone(&readiness), ctx.clone());
                    async move { readiness.respond(&ctx).await }
                }),
            );
        }
        let router = router
            .route(&web.health_path, get(|| async { "ok" }))
            .fallback(|| async { AppError::not_found("Rota não encontrada.") })
            .with_state(ctx.clone());
        let rate_limiter = rate_limiter.map(Arc::new);
        let tenant = self.tenant.clone().map(|resolver| resolver.layer(&ctx, recorder.is_some(), rate_limiter.clone()));
        let (security, sessions) =
            (Arc::new(security), Arc::new(sessions.with_tenant(tenant).with_limiter(rate_limiter.clone())));
        let mut stack = crate::explain::Stack::new(
            &ctx,
            Arc::clone(&security),
            rate_limiter.clone(),
            Arc::clone(&sessions),
            &header,
        );
        // As camadas opcionais ficam por fora da pilha padrão, nesta ordem (de dentro para fora).
        if metrics.is_some() {
            stack.wrap(crate::explain::Layer::Metrics);
        }
        let n_plus_one = ctx.config().framework().database.n_plus_one.resolve(ctx.config().env());
        // O painel mostra as consultas mesmo com o detector desligado.
        let queries = (recorder.is_some() || n_plus_one != rors_core::NPlusOneMode::Off).then(|| {
            stack.wrap(crate::explain::Layer::Queries);
            Arc::new(crate::queries::QueryTracking::new(
                n_plus_one,
                ctx.config().framework().database.n_plus_one_threshold,
                metrics.as_ref().map(|(registry, _, _)| Arc::clone(registry)),
            ))
        });
        if recorder.is_some() {
            stack.wrap(crate::explain::Layer::Panel);
        }
        let router = apply_default_stack(
            router,
            DefaultStack {
                concurrency: (web.max_concurrent_requests > 0)
                    .then(|| (web.max_concurrent_requests, web.health_path.clone())),
                timeout: web.timeout.as_duration(),
                etag: web.etag,
                compression: web.compression,
                decompression: crate::decompression::Decompression::new(
                    web.request_decompression,
                    table.decompressions(),
                    table.body_limits(),
                )
                .map(Arc::new),
                idempotency: crate::idempotency::Idempotency::from_config(
                    &web.idempotency,
                    &ctx.config().framework().security.session.cookie_name,
                    idempotency_store,
                    // A reserva de uma execução dura o maior prazo das rotas, com folga: depois
                    // dele, a requisição já foi cortada (ADR 0202).
                    table.timeouts().max().unwrap_or_default().max(web.timeout.as_duration())
                        + std::time::Duration::from_secs(30),
                ),
                route_timeouts: table.timeouts(),
                request_id_header: header,
                traceparent: web.traceparent,
                security,
                rate_limiter,
                bridge: Arc::new(bridge.with_shared(self.shared.take(), &ctx)),
                sessions,
                sticky_reads: {
                    let db = &ctx.config().framework().database;
                    let window = db.sticky_reads.as_duration();
                    (!db.reader_url.is_empty() && !window.is_zero())
                        .then(|| Arc::new(crate::sticky_reads::StickyReads::new(window)))
                },
                metrics: metrics.map(|(registry, _, _)| registry),
                queries,
                panel: recorder,
            },
        );

        Ok(App {
            ctx,
            router,
            table,
            tls,
            readiness,
            stack: Arc::new(stack),
            version: self.version,
            tenant_resolver: self.tenant.as_ref().map(crate::tenant::TenantResolver::type_name),
        })
    }
}

/// Aplicação pronta para servir ou testar.
#[derive(Debug)]
pub struct App {
    ctx: Ctx,
    router: Router,
    table: RouteTable,
    /// `[server.tls]` carregado no boot.
    tls: Option<crate::tls::Tls>,
    /// Readiness: passa a `503` quando o desligamento começa.
    readiness: Arc<crate::ready::Readiness>,
    /// Pilha de middleware montada, para `explain action`.
    stack: Arc<crate::explain::Stack>,
    /// A versão de [`AppBuilder::version`], para o log de início.
    version: Option<String>,
    /// O tipo de [`AppBuilder::tenant`], para o `check tenant` (ADR 0391).
    tenant_resolver: Option<&'static str>,
}

impl App {
    pub fn builder() -> AppBuilder {
        AppBuilder::new()
    }

    pub fn ctx(&self) -> &Ctx {
        &self.ctx
    }

    /// A versão de [`AppBuilder::version`], se o app a informou.
    pub(crate) fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    /// Pilha de middleware montada no boot (`explain action`).
    pub(crate) fn stack(&self) -> &crate::explain::Stack {
        &self.stack
    }

    pub fn routes(&self) -> &RouteTable {
        &self.table
    }

    /// As rotas como o `rors routes` as mostra: as de um prefixo de `[[web.deprecations]]`
    /// trazem as datas da regra que vale (ADR 0328).
    pub fn route_infos(&self) -> Vec<RouteInfo> {
        let mut infos = self.table.infos();
        crate::deprecation::Deprecations::from_config(&self.ctx.config().framework().web.deprecations).mark(&mut infos);
        infos
    }

    /// Roteador completo (com estado e middleware), útil para testes e embutir em outro servidor.
    ///
    /// Ao servir por conta própria, use
    /// `router.into_make_service_with_connect_info::<std::net::SocketAddr>()`: sem o IP da
    /// conexão, o limite de requisições (`security.rate_limit`) trata todos os clientes como um só.
    pub fn router(&self) -> Router {
        self.router.clone()
    }

    /// Sobe o servidor HTTP e encerra graciosamente com Ctrl+C / SIGTERM. Com
    /// `jobs.worker_in_server`, roda também um worker de jobs no mesmo processo.
    ///
    /// # Errors
    ///
    /// Falha ao abrir a porta, ou `RORS-JOB-003` com `jobs.worker_in_server` sem `.jobs()`.
    pub async fn serve(self) -> std::io::Result<()> {
        let jobs = if self.ctx.config().framework().jobs.worker_in_server {
            match self.ctx.try_get::<dyn rors_core::JobsAdmin>() {
                Some(admin) => Some(admin),
                None => return Err(std::io::Error::other(crate::jobs::MISSING_IN_SERVER)),
            }
        } else {
            None
        };
        self.serve_with(jobs, "serve").await
    }

    /// O papel `all` (ADR 0190): o servidor com o worker de jobs no mesmo processo sempre que
    /// a aplicação tem `.jobs()`, qualquer que seja `jobs.worker_in_server`.
    async fn serve_all(self) -> std::io::Result<()> {
        let jobs = self.ctx.try_get::<dyn rors_core::JobsAdmin>();
        self.serve_with(jobs, "all").await
    }

    /// `role` é o papel nos campos de toda linha de log `json` (ADR 0285).
    async fn serve_with(self, jobs: Option<Arc<dyn rors_core::JobsAdmin>>, role: &'static str) -> std::io::Result<()> {
        let fw = self.ctx.config().framework().clone();
        let stamp = crate::log_redaction::Stamp::of_process(&self.ctx, role, self.version.as_deref());
        init_tracing_with(&fw.log, stamp);
        let listener = tokio::net::TcpListener::bind((fw.server.host.as_str(), fw.server.port)).await?;
        let addr = listener.local_addr()?;
        let scheme = if self.tls.is_some() { "https" } else { "http" };
        println!(
            "  RoRs {} · {} · {}\n  ▸ app     {scheme}://{addr}\n  ▸ rotas   {} actions · health em {}",
            env!("CARGO_PKG_VERSION"),
            fw.app.name,
            self.ctx.env(),
            self.table.actions().len(),
            fw.web.health_path,
        );
        log_started(
            addr,
            scheme,
            self.ctx.env(),
            self.version.as_deref(),
            crate::metrics::build_commit(),
            crate::metrics::build_dirty(),
        );
        // Um sinal só para o servidor e o worker: os dois param juntos.
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let worker = jobs.map(|admin| {
            let ctx = self.ctx.clone();
            let mut rx = stop_rx.clone();
            tokio::spawn(async move {
                let stop = Box::pin(async move {
                    // Erro aqui significa que o emissor sumiu: também é hora de parar.
                    let _ = rx.wait_for(|stop| *stop).await;
                });
                if let Err(e) = admin.work(ctx, stop).await {
                    tracing::error!(error = %e, "o worker de jobs parou com erro");
                }
            })
        });
        let readiness = Arc::clone(&self.readiness);
        let shutdown = async move {
            shutdown_signal().await;
            // Conexões mantidas abertas (keep-alive) passam a ver `503` no `/ready` até o fim.
            readiness.begin_shutdown();
            // Sem receptores (sem worker), não há a quem avisar.
            let _ = stop_tx.send(true);
        };
        // O IP da conexão alimenta o limite de requisições (`security.rate_limit`).
        let service = self.router.into_make_service_with_connect_info::<std::net::SocketAddr>();
        let served = match self.tls {
            None => axum::serve(listener, service).with_graceful_shutdown(shutdown).await,
            #[cfg(feature = "tls")]
            Some(tls) => {
                use axum::serve::ListenerExt as _;
                tracing::info!(key_exchange = tls.key_exchange, "HTTPS com X25519MLKEM768");
                // `tap_io` mantém o `ConnectInfo<SocketAddr>` do Axum para o listener com TLS.
                let listener = crate::tls::TlsListener::new(listener, tls)?.tap_io(|_| {});
                axum::serve(listener, service).with_graceful_shutdown(shutdown).await
            }
            #[cfg(not(feature = "tls"))]
            Some(never) => match never {},
        };
        if let Some(worker) = worker
            && let Err(e) = worker.await
        {
            tracing::error!(error = %e, "o worker de jobs terminou com pânico");
        }
        served?;
        tracing::info!("servidor encerrado");
        Ok(())
    }
}

/// Os ids das entregas de webhook (ADR 0362): o `dyn WebhookDeliveries` registrado ou, com
/// `web.webhook_deliveries = "memory"`, um em memória; `database` sem o registrado (sem
/// `.database()`) impede o boot.
fn install_webhook_deliveries(store: &str, services: &mut rors_core::Services) -> Result<(), BootError> {
    if services.contains::<dyn crate::WebhookDeliveries>() {
        return Ok(());
    }
    if store == "database" {
        return Err(BootError::Config(ConfigError::Invalid(
            "`web.webhook_deliveries = \"database\"` precisa do banco: chame `.database()` no `App::builder()` e crie a tabela com uma migration que use `rors::webhook::create_webhook_deliveries_table`".into(),
        )));
    }
    services.insert::<dyn crate::WebhookDeliveries>(Arc::new(crate::webhook::MemoryDeliveries::new()));
    Ok(())
}

/// O armazenamento compartilhado da `Idempotency-Key` (ADR 0202): o registrado como
/// `dyn IdempotencyStore`, exigido com `web.idempotency.store = "database"`.
fn shared_idempotency(
    section: &rors_core::config::IdempotencySection,
    services: &rors_core::Services,
) -> Result<Option<Arc<dyn crate::IdempotencyStore>>, BootError> {
    let registered = services.get::<dyn crate::IdempotencyStore>();
    if section.enabled && section.store == "database" && registered.is_none() {
        return Err(BootError::Config(ConfigError::Invalid(
            "`web.idempotency.store = \"database\"` precisa do banco: chame `.database()` no `App::builder()` e crie a tabela com uma migration que use `rors::idempotency::create_idempotency_table`".into(),
        )));
    }
    Ok(registered)
}

/// Inicializa os logs (idempotente), com os padrões da seção `[log]` para o resto: os campos
/// sensíveis trocados por `[FILTERED]` (ADR 0197) e o limite por callsite (ADR 0198).
pub fn init_tracing(level: &str, format: LogFormat) {
    init_tracing_with(
        &LogSection { level: level.to_owned(), format, ..LogSection::default() },
        crate::log_redaction::Stamp::of_build(),
    );
}

/// O [`init_tracing`] com a seção `[log]` da configuração.
/// O log de início do servidor, com a versão do app e o commit do build quando existem: os
/// mesmos `service_version` e `commit` do `rors_build_info` (ADR 0250). Um build marcado
/// (`dirty`) ganha `dirty=true`, também no formato `pretty` (ADR 0320).
fn log_started(
    addr: std::net::SocketAddr,
    scheme: &str,
    env: &str,
    version: Option<&str>,
    commit: Option<&str>,
    dirty: bool,
) {
    let dirty = dirty_field(dirty);
    tracing::info!(%addr, scheme, env, service_version = version, commit, dirty, "servidor iniciado");
}

/// O log de início do `worker` e do `scheduler`, com o papel, a versão do app e o commit do
/// build quando existem, como o `servidor iniciado` (ADR 0251), e a marca de um build com
/// mudanças (ADR 0320).
pub(crate) fn log_process_started(role: &str, env: &str, version: Option<&str>, commit: Option<&str>, dirty: bool) {
    let dirty = dirty_field(dirty);
    tracing::info!(role, env, service_version = version, commit, dirty, "processo iniciado");
}

/// O campo `dirty` dos eventos de início: só `true`, num build marcado. O build limpo não ganha
/// campo, como na raiz das linhas `json` (ADR 0303).
fn dirty_field(dirty: bool) -> Option<bool> {
    dirty.then_some(true)
}

/// No formato `json`, toda linha leva a versão do app e o commit do build da `stamp` (ADR 0283).
pub(crate) fn init_tracing_with(log: &LogSection, stamp: crate::log_redaction::Stamp) {
    use tracing_subscriber::EnvFilter;
    use tracing_subscriber::layer::SubscriberExt as _;
    use tracing_subscriber::util::SubscriberInitExt as _;

    use crate::log_limit::{CallsiteLimit, LimitLayer};
    use crate::log_redaction::{RedactingFields, RedactingJson, Redaction};
    // Uma linha só de formatador `json`: a redação e a `stamp` passam pela mesma leitura.
    let json = |redaction| RedactingJson { inner: tracing_subscriber::fmt::format().json(), redaction, stamp };
    let filter = EnvFilter::try_new(&log.level).unwrap_or_else(|_| EnvFilter::new("info"));
    // Já fixada (outro boot no mesmo processo): a primeira vale, como o subscriber.
    let redaction = Redaction::new(&log.filter_fields).install().clone();
    let limit = Arc::new(CallsiteLimit::new(log.callsite_limit).with_debug_sample(log.debug_sample));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    let capture = crate::log_capture::Capture::global();
    // A camada do limite fica por fora: o evento recusado não chega ao terminal nem ao painel.
    let limit_layer = LimitLayer(Arc::clone(&limit));
    // Já inicializado (outro boot no mesmo processo): o primeiro vale.
    let installed = match (log.format, redaction.is_empty()) {
        (LogFormat::Json, _) => {
            builder.json().event_format(json(redaction)).finish().with(capture).with(limit_layer).try_init()
        }
        (LogFormat::Pretty, true) => builder.compact().finish().with(capture).with(limit_layer).try_init(),
        (LogFormat::Pretty, false) => {
            builder.fmt_fields(RedactingFields(redaction)).compact().finish().with(capture).with(limit_layer).try_init()
        }
    };
    if installed.is_ok() && log.callsite_limit > 0 {
        crate::log_limit::spawn_reporter(limit);
    }
}

/// O papel dos comandos que ficam no ar e escrevem o log do processo; os demais (`routes`,
/// `db migrate`…) não ligam o log.
fn process_role(words: &[&str]) -> Option<&'static str> {
    match words {
        [] | ["serve"] => Some("serve"),
        ["all"] => Some("all"),
        ["worker"] => Some("worker"),
        ["scheduler"] => Some("scheduler"),
        _ => None,
    }
}

/// Variável que o `rors server` define ao subir a aplicação (ADR 0051): com `stdin`, o fim da
/// entrada padrão também encerra a aplicação. A CLI segura a outra ponta do pipe, então a
/// aplicação não sobrevive à CLI, nem quando ela recebe `SIGTERM` ou `SIGKILL` sozinha.
pub(crate) const SUPERVISOR_ENV: &str = "RORS_DEV_SUPERVISOR";

/// Termina quando a entrada padrão chega ao fim, se `RORS_DEV_SUPERVISOR=stdin`; senão, nunca.
async fn supervisor_gone() {
    if std::env::var_os(SUPERVISOR_ENV).is_none_or(|v| v != "stdin") {
        return std::future::pending().await;
    }
    static GONE: std::sync::OnceLock<tokio::sync::watch::Receiver<bool>> = std::sync::OnceLock::new();
    let mut rx = GONE
        .get_or_init(|| {
            let (tx, rx) = tokio::sync::watch::channel(false);
            // Uma thread comum, não `spawn_blocking`: o runtime não espera por ela ao encerrar.
            let spawned = std::thread::Builder::new().name("rors-supervisor".into()).spawn(move || {
                wait_for_eof(&mut std::io::stdin().lock());
                // Sem receptores, ninguém espera o aviso.
                let _ = tx.send(true);
            });
            if let Err(e) = spawned {
                tracing::warn!(error = %e, "sem a thread que observa o `rors server`");
            }
            rx
        })
        .clone();
    // Erro aqui significa que o emissor sumiu sem avisar (a thread não subiu): nunca termina.
    if rx.wait_for(|gone| *gone).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Lê e descarta até o fim. Um erro de leitura também conta como a outra ponta fechada, menos a
/// leitura interrompida por um sinal, que só é repetida.
fn wait_for_eof(input: &mut impl std::io::Read) {
    let mut buf = [0u8; 256];
    loop {
        match input.read(&mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
}

pub(crate) async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
        () = supervisor_gone() => tracing::info!("o `rors server` encerrou; encerrando a aplicação"),
    }
}

// ---------------------------------------------------------------------------------------------
// Linha de comando do binário da aplicação
// ---------------------------------------------------------------------------------------------

/// Item estável do `check authz --json` (independente do formato de `routes --json`).
#[derive(serde::Serialize)]
struct AuthzItem<'a> {
    name: &'a str,
    method: &'a str,
    path: &'a str,
    file: &'a str,
    line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
}

/// O que o `check authz` não confere, dito em toda saída.
const AUTHZ_SCOPE: &str = "falha só por actions de comando (POST, PUT, PATCH, DELETE) declaradas com `#[action]`; \
                           avisa das leituras (GET) com `{id}` sem `Load` nem `authorize!`; as demais leituras e \
                           as rotas de `.routes(..)` dependem de revisão";

/// As leituras com um segmento `{id}` no caminho (ADR 0376): quantas leem pelo escopo de uma
/// policy (`Load`) e quais não decidem acesso (nem `Load`, nem `authorize!`, nem `skip_authz`).
/// Valores futuros de `Authz` não contam como escopo.
fn reads_by_id(infos: &[RouteInfo]) -> (usize, Vec<&RouteInfo>) {
    use crate::policy::Authz;
    let by_id = infos.iter().filter(|r| r.kind == crate::ActionKind::Query && r.path.split('/').any(|s| s == "{id}"));
    let scoped = by_id.clone().filter(|r| r.authz == Authz::Scoped).count();
    let unchecked = by_id.filter(|r| !matches!(r.authz, Authz::Authorized | Authz::Skipped | Authz::Scoped)).collect();
    (scoped, unchecked)
}

/// O código com que o `check authz` falha, se falha: os comandos sem autorização vêm antes
/// (`RORS-SEC-020`); as leituras por `{id}` sem decisão só falham com `reads_by_id = "deny"`
/// (`RORS-SEC-022`, ADR 0416).
fn authz_failure(
    commands_unchecked: usize,
    reads_unchecked: usize,
    reads: rors_core::config::ReadsById,
) -> Option<&'static str> {
    if commands_unchecked > 0 {
        Some("RORS-SEC-020")
    } else if reads_unchecked > 0 && reads == rors_core::config::ReadsById::Deny {
        Some("RORS-SEC-022")
    } else {
        None
    }
}

/// `check authz` (ADR 0025): actions de comando (`POST`, `PUT`, `PATCH`, `DELETE`) sem a
/// instrução `authorize!(..)?;` nem `skip_authz`. Falha (`RORS-SEC-020`) se houver alguma; as
/// `skip_authz` aparecem com o motivo, para revisão. Com `security.authz.reads_by_id = "deny"`
/// (ADR 0416), falha também (`RORS-SEC-022`) por uma leitura por `{id}` que não decide acesso.
fn check_authz(infos: &[RouteInfo], reads: rors_core::config::ReadsById, json: bool) -> ExitCode {
    use crate::policy::Authz;
    let commands: Vec<&RouteInfo> = infos.iter().filter(|r| r.kind == crate::ActionKind::Command).collect();
    fn item<'a>(r: &&'a RouteInfo) -> AuthzItem<'a> {
        AuthzItem {
            name: r.name,
            method: r.method.as_str(),
            path: r.path,
            file: &r.file,
            line: r.line,
            reason: r.skip_authz,
        }
    }
    let authorized = commands.iter().filter(|r| r.authz == Authz::Authorized).count();
    let skipped: Vec<AuthzItem<'_>> = commands.iter().filter(|r| r.authz == Authz::Skipped).map(item).collect();
    // Valores futuros de `Authz` contam como sem autorização: falha fechada.
    let unchecked: Vec<AuthzItem<'_>> =
        commands.iter().filter(|r| !matches!(r.authz, Authz::Authorized | Authz::Skipped)).map(item).collect();
    let queries = infos.len().saturating_sub(commands.len());
    let (reads_scoped, reads_unchecked) = reads_by_id(infos);
    let reads_unchecked: Vec<AuthzItem<'_>> = reads_unchecked.iter().map(item).collect();
    // Todas as rotas (comandos e leituras): o "permitido" delas vai para a auditoria (ADR 0383).
    let sensitive: Vec<AuthzItem<'_>> = infos.iter().filter(|r| r.sensitive).map(|r| item(&r)).collect();
    let reads_denied = reads == rors_core::config::ReadsById::Deny && !reads_unchecked.is_empty();
    let failure = authz_failure(unchecked.len(), reads_unchecked.len(), reads);
    let ok = failure.is_none();
    let code = failure.unwrap_or_default();
    if json {
        let mut report = serde_json::json!({
            "tool": "check.authz",
            "status": if ok { "ok" } else { "failed" },
            "commands": commands.len(),
            "authorized": authorized,
            "skipped": skipped,
            "unchecked": unchecked,
            "queries_not_checked": queries,
            "reads_scoped": reads_scoped,
            "reads_unchecked": reads_unchecked,
            "reads_by_id": reads.as_str(),
            "sensitive": sensitive,
            "scope": AUTHZ_SCOPE,
        });
        if !ok && let Some(map) = report.as_object_mut() {
            map.insert("code".into(), code.into());
        }
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    } else {
        if unchecked.is_empty() {
            println!(
                "✔ {} action(s) de comando: {authorized} com `authorize!`, {} com `skip_authz`",
                commands.len(),
                skipped.len()
            );
        } else {
            eprintln!("✗ [RORS-SEC-020] {} action(s) de comando sem autorização:", unchecked.len());
            for r in &unchecked {
                eprintln!("  {} {}  {}  ({}:{})", r.method, r.path, r.name, r.file, r.line);
            }
            eprintln!(
                "  Aplique `authorize!(sua_policy(..))?;` no corpo da action ou, se ela não decide acesso a \
                 dados de terceiros (login, cadastro, contato), declare `#[action(.., skip_authz = \"motivo\")]`."
            );
        }
        if !skipped.is_empty() {
            println!("  Com `skip_authz` (confira o motivo):");
            for r in &skipped {
                println!("    {} {}  {}  \"{}\"", r.method, r.path, r.name, r.reason.unwrap_or_default());
            }
        }
        if reads_denied {
            eprintln!(
                "✗ [RORS-SEC-022] {} leitura(s) por `{{id}}` sem `Load` nem `authorize!` (`security.authz.reads_by_id = \"deny\"`):",
                reads_unchecked.len()
            );
            for r in &reads_unchecked {
                eprintln!("  {} {}  {}  ({}:{})", r.method, r.path, r.name, r.file, r.line);
            }
            eprintln!(
                "  Leia pelo escopo da policy com `Load<Record, Policy>` ou, se o registro é público, declare \
                 `#[action(.., skip_authz = \"motivo\")]`."
            );
        } else if !reads_unchecked.is_empty() {
            println!(
                "  ⚠ {} leitura(s) por `{{id}}` sem `Load` nem `authorize!` (aviso; confira se o registro é de terceiros):",
                reads_unchecked.len()
            );
            for r in &reads_unchecked {
                println!("    {} {}  {}  ({}:{})", r.method, r.path, r.name, r.file, r.line);
            }
            println!(
                "    Leia pelo escopo da policy com `Load<Record, Policy>` ou, se o registro é público, declare \
                 `#[action(.., skip_authz = \"motivo\")]`. Para falhar por elas: `security.authz.reads_by_id = \"deny\"`."
            );
        }
        if !sensitive.is_empty() {
            println!("  Sensíveis (o `authorize!` registra também o permitido, alvo `rors.policy`):");
            for r in &sensitive {
                println!("    {} {}  {}", r.method, r.path, r.name);
            }
        }
        println!("  Nota: {AUTHZ_SCOPE} ({queries} leitura(s), {reads_scoped} pelo escopo de uma policy).");
    }
    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// O papel `all` (ADR 0190): aplica as migrations pendentes e sobe o servidor com o worker
/// (e o agendador, com `jobs.scheduler_in_worker`) no mesmo processo. Para apps pequenos.
async fn run_all(app: App, cli: &Cli) -> ExitCode {
    if app.ctx().try_get::<dyn DatabaseAdmin>().is_some() {
        let migrated = run_db(&app, "migrate", cli).await;
        if migrated != ExitCode::SUCCESS {
            return migrated;
        }
    }
    match app.serve_all().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("✗ erro no servidor: {e}");
            ExitCode::FAILURE
        }
    }
}

const HELP: &str = "\
Uso: <app> [comando] [opções]

Comandos:
  serve                     sobe o servidor HTTP (padrão)
  all                       aplica as migrations e sobe o servidor com o worker e o agendador
                            no mesmo processo (apps pequenos)
  routes [--json]           lista as rotas
  health                    confere se a instância desta máquina está pronta (GET web.ready_path);
                            sai com 0 só com `200`: o healthcheck de um contêiner sem curl
  health --live             confere só se o processo responde (GET web.health_path), mesmo com o
                            banco fora do ar ou migrations pendentes
  config show [chave] [--origin] [--json]
                            mostra a configuração efetiva e de onde veio cada valor
  config explain <chave>    documentação de uma chave
  config check              valida configuração, serviços, rotas e a conexão com o banco
  db create                 cria o banco da URL, se não existir
  db drop                   apaga o banco (development/test, build de depuração, banco local)
  db migrate                aplica as migrations pendentes
  db rollback [--steps N]   desfaz as N últimas migrations (padrão: 1)
  db redo [--steps N]       desfaz e aplica de novo as N últimas migrations
  db seed                   grava os dados iniciais (`.seeds(..)` em App::builder())
  db setup                  create + migrate + seed
  db reset                  drop + setup
  db status [--json]        estado de cada migration
  db schema [--check]       regenera db/schema.rs a partir do banco (--check: só confere)
  db lint [--json]          riscos das migrations para o deploy, sem consultar o banco
  db data [--json]          roda as migrations de dados pendentes, em lotes retomáveis
  db data status [--json]   progresso de cada migration de dados
  db query \"SQL\" [--limit N] [--json]
                            consulta só leitura (SELECT/WITH) em development/test, colunas sensíveis mascaradas
  db console [--write]      abre o psql ou o sqlite3 no banco do app (fora de development/test: só leitura, salvo --write)
  worker                    processa os jobs em segundo plano até Ctrl+C (e roda o agendador)
  scheduler                 só o agendador: enfileira os jobs com `cron` no horário, até Ctrl+C
  jobs status [--json]      jobs por fila e estado
  jobs failed [--json]      jobs que esgotaram as tentativas
  jobs schedules [--json]   jobs com `cron`, o último e o próximo horário (UTC)
  jobs retry <id>           devolve um job falho à fila
  jobs discard <id>         apaga um job falho
  jobs discard --tenant <id>  apaga todos os jobs de um tenant removido (pendentes, falhos e em execução)
  jobs status --tenant <id> [--json]  a contagem por fila só dos jobs de um tenant
  jobs failed --tenant <id> [--json]  os jobs falhos de um tenant
  jobs retry --tenant <id>  devolve à fila os jobs falhos de um tenant
  contracts [--check] [--allow-breaking]
                            grava contracts.ts, routes.ts, i18n.ts, openapi.json e api-client.ts em frontend.generated_dir (--check: só confere;
                            uma quebra de compatibilidade no openapi.json é recusada sem --allow-breaking)
  explain action <nome> [--json]
                            rota, acesso e pilha de middleware efetiva de uma action
  explain model <Record> [--json]
                            colunas, associações, schema e SQL de um Record
  check authz [--json]      lista as actions de comando sem `authorize!(..)?` nem `skip_authz` (falha se houver) e avisa das leituras por `{id}` sem `Load`
  check sql [--json]        prepara no banco, sem executar, cada consulta `sql!` (falha se o banco recusar alguma)
  check tenant [--json]     lista os Records com `#[record(tenant = \"..\")]` e o resolvedor de `.tenant::<T>()` (avisa se não houver)
  help                      esta ajuda

Opções globais:
  --env <nome>              ambiente (padrão: RORS_ENV ou development)
  --port <n>                sobrescreve server.port
  --host <endereço>         sobrescreve server.host
  --queues <a,b>            sobrescreve jobs.queues (ex.: `worker --queues critical,default`)
";

pub(crate) struct Cli {
    positional: Vec<String>,
    pub(crate) json: bool,
    origin: bool,
    pub(crate) check: bool,
    pub(crate) allow_breaking: bool,
    pub(crate) steps: Option<u32>,
    write: bool,
    limit: Option<usize>,
    /// `--tenant N`, de `jobs status`, `jobs failed`, `jobs retry` e `jobs discard` (ADRs 0397 a 0400).
    pub(crate) tenant: Option<i64>,
    /// `--live`, de `health` (ADR 0478): sonda o `web.health_path`.
    live: bool,
}

fn parse_cli(mut builder: AppBuilder, args: Vec<String>) -> Result<(AppBuilder, Cli), String> {
    let mut positional = Vec::new();
    let (mut json, mut origin, mut check, mut steps, mut write) = (false, false, false, None, false);
    let mut limit = None;
    let mut tenant = None;
    let mut allow_breaking = false;
    let mut live = false;
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--origin" => origin = true,
            "--check" => check = true,
            "--allow-breaking" => allow_breaking = true,
            "--write" => write = true,
            "--live" => live = true,
            "--steps" => {
                let n: u32 = it
                    .next()
                    .ok_or("--steps exige um valor")?
                    .parse()
                    .ok()
                    .filter(|n| *n >= 1)
                    .ok_or("--steps precisa ser um número inteiro maior que zero")?;
                steps = Some(n);
            }
            "--limit" => {
                let n: usize = it
                    .next()
                    .ok_or("--limit exige um valor")?
                    .parse()
                    .map_err(|_| "--limit precisa ser um número inteiro")?;
                limit = Some(n);
            }
            "--tenant" => {
                let id: i64 = it
                    .next()
                    .ok_or("--tenant exige o id do tenant")?
                    .parse()
                    .ok()
                    .filter(|id| *id > 0)
                    .ok_or("--tenant precisa ser o id do tenant, um número inteiro maior que zero")?;
                tenant = Some(id);
            }
            "--env" => builder = builder.env(it.next().ok_or("--env exige um valor")?),
            "--port" => {
                let port: i64 =
                    it.next().ok_or("--port exige um valor")?.parse().map_err(|_| "--port precisa ser um número")?;
                builder = builder.set("server.port", port);
            }
            "--host" => builder = builder.set("server.host", it.next().ok_or("--host exige um valor")?),
            // Só neste processo, como `RORS__JOBS__QUEUES`: um worker por grupo de filas. Os nomes
            // passam pela validação de `jobs.queues` no boot.
            "--queues" => {
                let list =
                    it.next().ok_or("--queues exige as filas, separadas por vírgula (ex.: `default,mailers`)")?;
                let queues: Vec<String> = list.split(',').map(|q| q.trim().to_owned()).collect();
                builder = builder.set("jobs.queues", Value::from(queues));
            }
            "-h" | "--help" => positional.push("help".into()),
            other if other.starts_with("--") => return Err(format!("opção desconhecida `{other}`")),
            other => positional.push(other.to_owned()),
        }
    }
    // Apagar a fila de um tenant é destrutivo: o `--tenant` não pode sobrar num comando que o
    // ignoraria, como `jobs discard 5 --tenant 4`, que apagaria o job 5 (ADR 0397).
    let scoped = matches!(positional.as_slice(), [jobs, verb] if jobs == "jobs" && ["status", "failed", "retry", "discard"].contains(&verb.as_str()));
    if tenant.is_some() && !scoped {
        return Err(
            "`--tenant` só vale em `jobs status`, `jobs failed`, `jobs retry` e `jobs discard` (`--tenant <id>`), \
             sem outros argumentos"
                .into(),
        );
    }
    // Sem a recusa, `serve --live` subiria o servidor e ignoraria a opção.
    if live && positional.as_slice() != ["health"] {
        return Err("`--live` só vale em `health` (`health --live`)".into());
    }
    Ok((builder, Cli { positional, json, origin, check, allow_breaking, steps, write, limit, tenant, live }))
}

/// Valor de configuração pronto para exibir, com segredos mascarados.
fn render_value(key: &str, v: &Value) -> String {
    match Config::display_value(key, v) {
        Value::String(s) => format!("\"{s}\""),
        other => other.to_string(),
    }
}

/// `db migrate | rollback | status`, pela porta [`DatabaseAdmin`] registrada por `.database()`.
async fn run_db(app: &App, action: &str, cli: &Cli) -> ExitCode {
    let Some(admin) = app.ctx().try_get::<dyn DatabaseAdmin>() else {
        eprintln!(
            "✗ [RORS-DB-010] esta aplicação não usa banco de dados. Ative a feature `sqlite` ou `postgres` do \
             crate `rors`, chame `.database()` em `App::builder()` e defina `RORS__DATABASE__URL`"
        );
        return ExitCode::FAILURE;
    };
    let (result, verb) = match action {
        "migrate" => (admin.migrate().await, "aplicada"),
        "rollback" => (admin.rollback(cli.steps.unwrap_or(1)).await, "desfeita"),
        "status" => (admin.status().await, ""),
        "schema" => return run_db_schema(app, admin.as_ref(), cli).await,
        "create" | "drop" | "seed" | "setup" | "reset" | "redo" => {
            return crate::db_lifecycle::run(app, admin.as_ref(), action, cli).await;
        }
        "lint" => return run_db_lint(admin.as_ref(), cli.json),
        "data" => return run_db_data(admin.as_ref(), cli).await,
        "query" => {
            let sql = cli.positional.get(2).map_or("", String::as_str);
            let env = app.ctx().config().env();
            return crate::db_query::run(admin.as_ref(), env, sql, cli.limit, cli.json).await;
        }
        "console" => {
            let config = app.ctx().config();
            let access = crate::db_console::Access::for_env(config.env(), cli.write);
            let database = &config.framework().database;
            return match crate::db_console::program(&database.url, config.root(), access) {
                Ok(program) => crate::db_console::run(program, &database.masked_url(), access).await,
                Err(reason) => {
                    eprintln!("✗ [RORS-DB-025] {reason}");
                    ExitCode::FAILURE
                }
            };
        }
        other => {
            eprintln!(
                "subcomando desconhecido `db {other}`; use `db create`, `db drop`, `db migrate`, `db rollback`, `db redo`, `db seed`, `db setup`, `db reset`, `db status`, `db schema`, `db lint`, `db data`, `db query` ou `db console`

{HELP}"
            );
            return ExitCode::from(2);
        }
    };
    let migrations = match result {
        Ok(list) => list,
        Err(e) => {
            eprintln!("✗ {e}");
            return ExitCode::FAILURE;
        }
    };

    // Depois de mudar o schema, `db/schema.rs` acompanha o banco (ADR 0008).
    let schema = if action == "status" { Ok(None) } else { auto_dump_schema(app, admin.as_ref()).await };
    let dumped = match &schema {
        Ok(Some(SchemaFile::Written)) => Some(SCHEMA_PATH),
        _ => None,
    };

    if cli.json {
        let mut report =
            serde_json::json!({ "command": action, "database": admin.describe(), "migrations": migrations });
        if action != "status"
            && let Some(map) = report.as_object_mut()
        {
            map.insert("schema".into(), serde_json::json!(dumped));
        }
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
        return schema_exit(schema);
    }
    println!("  banco: {}", admin.describe());
    match action {
        "status" if migrations.is_empty() => println!("  nenhuma migration declarada"),
        "status" => {
            for m in &migrations {
                let mark = match m.state {
                    MigrationState::Applied => "✔",
                    MigrationState::Pending => "·",
                    MigrationState::MissingFromCode => "⚠",
                    _ => "?",
                };
                let at = m.applied_at.as_deref().map(|a| format!("  ({a})")).unwrap_or_default();
                println!("  {mark} {}_{:<40} {}{at}", m.version, m.name, m.state);
            }
        }
        "migrate" if migrations.is_empty() => println!("✔ nenhuma migration pendente"),
        "rollback" if migrations.is_empty() => println!("✔ nenhuma migration aplicada para desfazer"),
        _ => {
            for m in &migrations {
                println!("  ▸ {verb} {}_{}", m.version, m.name);
            }
            println!("✔ {} migration(s) {verb}(s)", migrations.len());
        }
    }
    if dumped.is_some() {
        println!("  ▸ {SCHEMA_PATH} atualizado");
    }
    schema_exit(schema)
}

/// Caminho de `db/schema.rs`, relativo à raiz do projeto.
pub(crate) const SCHEMA_PATH: &str = "db/schema.rs";

/// Resultado de gravar `db/schema.rs`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SchemaFile {
    Written,
    Unchanged,
}

/// As migrations já foram aplicadas ou desfeitas: uma falha ao regravar `db/schema.rs` é
/// aviso, não falha do comando (um pipeline de deploy não deve repetir nem desfazer a migração).
pub(crate) fn schema_exit(result: Result<Option<SchemaFile>, String>) -> ExitCode {
    if let Err(e) = result {
        eprintln!("⚠ {e} (as migrations foram aplicadas; rode `db schema` para tentar de novo)");
    }
    ExitCode::SUCCESS
}

/// Regenera `db/schema.rs` depois de `migrate`/`rollback` só no ambiente `development`, com
/// `database.dump_schema` ligado e o código-fonte presente (`db/migrations/`). Migrar staging
/// ou produção, mesmo a partir de um checkout, nunca sobrescreve o arquivo versionado.
pub(crate) async fn auto_dump_schema(app: &App, admin: &dyn DatabaseAdmin) -> Result<Option<SchemaFile>, String> {
    let config = app.ctx().config();
    let root = config.root().to_path_buf();
    if config.env() != "development"
        || !config.framework().database.dump_schema
        || !root.join("db").join("migrations").is_dir()
    {
        return Ok(None);
    }
    write_schema(root, admin).await.map(Some)
}

/// Se o `db/schema.rs` do disco tem o conteúdo gerado. Ignora o CRLF: no Windows, o git faz o
/// checkout com `\r\n`, e o arquivo versionado com `\n` continua o mesmo.
fn same_schema(on_disk: &str, generated: &str) -> bool {
    if on_disk.contains('\r') { on_disk.replace("\r\n", "\n") == generated } else { on_disk == generated }
}

async fn write_schema(root: std::path::PathBuf, admin: &dyn DatabaseAdmin) -> Result<SchemaFile, String> {
    let content = admin.schema().await.map_err(|e| e.to_string())?;
    let path = root.join(SCHEMA_PATH);
    tokio::task::spawn_blocking(move || {
        if std::fs::read_to_string(&path).is_ok_and(|current| same_schema(&current, &content)) {
            return Ok(SchemaFile::Unchanged);
        }
        let write = |path: &std::path::Path| {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(path, &content)
        };
        write(&path).map(|()| SchemaFile::Written).map_err(|e| {
            format!("[RORS-DB-018] não foi possível gravar `{SCHEMA_PATH}`: {e}; confira as permissões da pasta `db/`")
        })
    })
    .await
    .map_err(|e| format!("[RORS-DB-018] falha ao gravar `{SCHEMA_PATH}`: {e}"))?
}

/// `db lint`: riscos das migrations (ADR 0043). Falha (`RORS-DB-021`) com um erro não aceito por
/// `m.allow(..)`; avisos não falham.
/// `db data` e `db data status` (ADR 0103).
async fn run_db_data(admin: &dyn DatabaseAdmin, cli: &Cli) -> ExitCode {
    let status = match cli.positional.get(2).map(String::as_str) {
        None => false,
        Some("status") => true,
        Some(other) => {
            eprintln!("subcomando desconhecido `db data {other}`; use `db data` ou `db data status`");
            return ExitCode::from(2);
        }
    };
    let result = if status { admin.data_status().await } else { admin.data_migrate().await };
    let list = match result {
        Ok(list) => list,
        Err(e) => {
            eprintln!("✗ {e}");
            return ExitCode::FAILURE;
        }
    };
    if cli.json {
        let command = if status { "data status" } else { "data" };
        let report = serde_json::json!({ "command": command, "database": admin.describe(), "data_migrations": list });
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    } else {
        println!("  banco: {}", admin.describe());
        print!("{}", data_report(&list, status));
    }
    ExitCode::SUCCESS
}

fn data_report(list: &[rors_core::admin::DataMigrationInfo], status: bool) -> String {
    let mut out = String::new();
    if list.is_empty() {
        out.push_str(if status {
            "  nenhuma migration de dados declarada\n"
        } else {
            "✔ nenhuma migration de dados pendente\n"
        });
        return out;
    }
    for m in list {
        let cursor = m.cursor.map(|c| format!("cursor {c}")).unwrap_or_else(|| "não começou".to_owned());
        let line = match (status, m.done) {
            (true, true) => format!("  ✔ {}_{} concluída\n", m.version, m.name),
            (true, false) => format!("  · {}_{} pendente ({cursor})\n", m.version, m.name),
            (false, _) => format!("  ▸ {}_{} concluída em {} lote(s)\n", m.version, m.name, m.batches),
        };
        out.push_str(&line);
    }
    if !status {
        out.push_str(&format!("✔ {} migration(s) de dados concluída(s)\n", list.len()));
    }
    out
}

fn run_db_lint(admin: &dyn DatabaseAdmin, json: bool) -> ExitCode {
    let Some(findings) = admin.lint() else {
        eprintln!("✗ esta camada de dados não tem lint de migrations");
        return ExitCode::FAILURE;
    };
    let (errors, warnings) = lint_counts(&findings);
    if json {
        let report = serde_json::json!({
            "command": "lint",
            "status": if errors > 0 { "failed" } else { "ok" },
            "code": (errors > 0).then_some("RORS-DB-021"),
            "errors": errors,
            "warnings": warnings,
            "findings": findings,
        });
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    } else {
        print!("{}", lint_report(&findings));
    }
    if errors > 0 { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// Erros e avisos ainda não aceitos.
fn lint_counts(findings: &[MigrationLint]) -> (usize, usize) {
    let open = |severity| findings.iter().filter(|f| f.is_open() && f.severity == severity).count();
    (open(LintSeverity::Error), open(LintSeverity::Warning))
}

fn lint_report(findings: &[MigrationLint]) -> String {
    let mut out = String::new();
    for f in findings {
        let mark = match (&f.allowed, f.severity) {
            (Some(_), _) => "·",
            (None, LintSeverity::Error) => "✗",
            (None, _) => "⚠",
        };
        out.push_str(&format!(
            "  {mark} {} [{}] {}
",
            f.migration, f.rule, f.message
        ));
        match &f.allowed {
            Some(reason) => out.push_str(&format!(
                "      aceito: {reason}
"
            )),
            None => out.push_str(&format!(
                "      {}
      como corrigir: {}
",
                f.file, f.fix
            )),
        }
    }
    let (errors, warnings) = lint_counts(findings);
    if errors > 0 {
        out.push_str(&format!(
            "✗ [RORS-DB-021] {errors} erro(s) e {warnings} aviso(s) nas migrations; corrija os erros (o `db migrate` \
             os recusaria)\n"
        ));
    } else if warnings > 0 {
        out.push_str(&format!(
            "⚠ {warnings} aviso(s) nas migrations: revise antes do deploy e, se o risco não se aplica, aceite-o com \
             `m.allow(rors::record::Lint::<Regra>, \"motivo\")`\n"
        ));
    } else {
        out.push_str("✔ nenhum risco nas migrations\n");
    }
    out
}

/// `check tenant` (ADR 0391): os Records com `#[record(tenant = "..")]` e o resolvedor do
/// tenant da requisição. Records com tenant sem `.tenant::<T>()` são um aviso
/// (`RORS-DB-046`), e não uma falha: o app pode abrir o escopo à mão, como num app só de jobs.
fn check_tenant(app: &App, json: bool) -> ExitCode {
    let records: Vec<(String, String, String)> = app
        .ctx()
        .try_get::<dyn DatabaseAdmin>()
        .map(|admin| admin.records())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| r.tenant.clone().map(|column| (r.name, r.table, column)))
        .collect();
    let (text, report) = tenant_report(&records, app.tenant_resolver);
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    } else {
        print!("{text}");
    }
    ExitCode::SUCCESS
}

/// O texto e o JSON do `check tenant`: `(nome, tabela, coluna)` de cada Record com tenant e o
/// tipo do resolvedor, se houver.
fn tenant_report(records: &[(String, String, String)], resolver: Option<&str>) -> (String, serde_json::Value) {
    let warning = !records.is_empty() && resolver.is_none();
    let report = serde_json::json!({
        "command": "check tenant",
        "status": if warning { "warning" } else { "ok" },
        "code": warning.then_some("RORS-DB-046"),
        "resolver": resolver,
        "records": records
            .iter()
            .map(|(name, table, column)| serde_json::json!({ "name": name, "table": table, "column": column }))
            .collect::<Vec<_>>(),
    });
    if records.is_empty() {
        return ("✔ nenhum Record com `#[record(tenant = \"..\")]`\n".to_owned(), report);
    }
    let mut text = format!("Records com tenant ({}):\n", records.len());
    for (name, table, column) in records {
        text.push_str(&format!("  {name}  {table}.{column}\n"));
    }
    match resolver {
        Some(resolver) => text.push_str(&format!("✔ o tenant da requisição vem de `{resolver}` (`.tenant::<T>()`)\n")),
        None => text.push_str(
            "⚠ [RORS-DB-046] nenhum `.tenant::<T>()` em `App::builder()`: as actions rodam sem escopo de tenant, e \
             esses Records falham com `RORS-DB-044`. Implemente `ResolveTenant` e ligue-o com `.tenant::<T>()`, ou \
             abra o escopo com `rors::record::tenant::with_tenant` onde for preciso\n",
        ),
    }
    (text, report)
}

/// `check sql`: prepara no banco cada consulta `sql!` do binário (ADR 0068). Falha
/// (`RORS-SQL-008`) se o banco recusar alguma.
async fn run_check_sql(app: &App, json: bool) -> ExitCode {
    let Some(admin) = app.ctx().try_get::<dyn DatabaseAdmin>() else {
        eprintln!(
            "✗ [RORS-DB-010] esta aplicação não usa banco de dados. Ative a feature `sqlite` ou `postgres` do \
             crate `rors`, chame `.database()` em `App::builder()` e defina `RORS__DATABASE__URL`"
        );
        return ExitCode::FAILURE;
    };
    let checks = match admin.check_sql().await {
        Ok(checks) => checks,
        Err(e) => {
            eprintln!("✗ não foi possível conferir as consultas `sql!` ({}): {e}", admin.describe());
            return ExitCode::FAILURE;
        }
    };
    let failed = checks.iter().filter(|c| c.error.is_some()).count();
    if json {
        let report = serde_json::json!({
            "command": "check sql",
            "status": if failed > 0 { "failed" } else { "ok" },
            "code": (failed > 0).then_some("RORS-SQL-008"),
            "database": admin.describe(),
            "total": checks.len(),
            "failed": failed,
            "queries": checks,
        });
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    } else {
        print!("{}", check_sql_report(&checks, &admin.describe()));
    }
    if failed > 0 { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

fn check_sql_report(checks: &[rors_core::admin::SqlCheck], database: &str) -> String {
    let mut out = String::new();
    for c in checks.iter().filter(|c| c.error.is_some()) {
        out.push_str(&format!("  ✗ {}:{}\n      {}\n", c.file, c.line, c.sql));
        if let Some(error) = &c.error {
            out.push_str(&format!("      banco: {error}\n"));
        }
    }
    let failed = checks.iter().filter(|c| c.error.is_some()).count();
    if failed > 0 {
        out.push_str(&format!(
            "✗ [RORS-SQL-008] o banco ({database}) recusou {failed} de {} consulta(s) `sql!`; confira se as \
             migrations foram aplicadas (`db migrate`) e se o SQL vale neste banco\n",
            checks.len()
        ));
    } else {
        out.push_str(&format!("✔ {} consulta(s) `sql!` aceitas pelo banco ({database})\n", checks.len()));
    }
    out
}

/// `db schema [--check]`: regenera `db/schema.rs` ou confere se está em dia.
async fn run_db_schema(app: &App, admin: &dyn DatabaseAdmin, cli: &Cli) -> ExitCode {
    let root = app.ctx().config().root().to_path_buf();
    let outcome = if cli.check {
        match admin.schema().await {
            Ok(content) => {
                let path = root.join(SCHEMA_PATH);
                let current =
                    tokio::task::spawn_blocking(move || std::fs::read_to_string(path).ok()).await.ok().flatten();
                if current.as_deref().is_some_and(|current| same_schema(current, &content)) {
                    Ok("up_to_date")
                } else {
                    Err(format!(
                        "[RORS-DB-019] `{SCHEMA_PATH}` {} em relação ao banco; rode `rors db migrate` (ou \
                         `rors db schema`) e versione o arquivo",
                        if current.is_some() { "está desatualizado" } else { "não existe" }
                    ))
                }
            }
            Err(e) => Err(e.to_string()),
        }
    } else {
        write_schema(root, admin).await.map(|f| if f == SchemaFile::Written { "written" } else { "unchanged" })
    };
    if cli.json {
        let report = serde_json::json!({
            "command": "schema",
            "database": admin.describe(),
            "path": SCHEMA_PATH,
            "status": outcome.as_ref().map_or("error", |s| s),
            "error": outcome.as_ref().err(),
        });
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
        return if outcome.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    match outcome {
        Ok(status) => {
            let msg = match status {
                "written" => "gravado",
                "unchanged" => "já estava em dia",
                _ => "em dia com o banco",
            };
            println!("✔ {SCHEMA_PATH} {msg} ({})", admin.describe());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("✗ {e}");
            ExitCode::FAILURE
        }
    }
}

/// Ponto de entrada do binário da aplicação: interpreta a linha de comando e executa.
pub async fn run(builder: AppBuilder) -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (builder, cli) = match parse_cli(builder, args) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("erro: {e}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    let words: Vec<&str> = cli.positional.iter().map(String::as_str).collect();

    if matches!(words.as_slice(), ["help"]) {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if let ["config", "explain", key] = words.as_slice() {
        return match Config::explain(key) {
            Some(doc) => {
                let default = Config::defaults().get(key).map(|v| render_value(key, v)).unwrap_or_default();
                println!(
                    "{}\n  {}\n  Tipo: {} · Padrão: {} · Recarregável: {} · Sensível: {} · Desde: {}",
                    doc.key,
                    doc.description,
                    doc.kind,
                    default,
                    if doc.reloadable { "sim" } else { "não" },
                    if doc.sensitive { "sim (valor mascarado na saída)" } else { "não" },
                    doc.since
                );
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("chave sem documentação ou desconhecida: `{key}`");
                ExitCode::FAILURE
            }
        };
    }

    if matches!(words.as_slice(), ["health"]) {
        let probe = if cli.live { crate::health::Probe::Live } else { crate::health::Probe::Ready };
        return crate::health::run(builder, probe).await;
    }

    // Os avisos do boot (`RORS-SEC-003`, as chaves `allow_insecure_*`) saem durante o `build`:
    // sem o log ligado antes dele, eles se perdem. A configuração inválida fica para o `build`,
    // que diz o que corrigir.
    if let Some(role) = process_role(&words)
        && let Ok(config) = builder.load_config()
    {
        let stamp = crate::log_redaction::Stamp::of_config(&config, role, builder.version.as_deref());
        init_tracing_with(&config.framework().log, stamp);
    }

    let app = match builder.build() {
        Ok(app) => app,
        Err(e) => {
            eprintln!("✗ a aplicação não pôde iniciar\n{e}");
            return ExitCode::FAILURE;
        }
    };

    match words.as_slice() {
        [] | ["serve"] => match app.serve().await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("✗ erro no servidor: {e}");
                ExitCode::FAILURE
            }
        },
        ["all"] => run_all(app, &cli).await,
        ["routes"] => {
            let infos = app.route_infos();
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&infos).unwrap_or_default());
            } else {
                print!("{}", format_routes(&infos));
            }
            ExitCode::SUCCESS
        }
        ["check", "authz"] => {
            let reads = app.ctx().config().framework().security.authz.reads_by_id;
            check_authz(&app.routes().infos(), reads, cli.json)
        }
        ["check", "sql"] => run_check_sql(&app, cli.json).await,
        ["check", "tenant"] => check_tenant(&app, cli.json),
        ["explain", "action", target] => crate::explain::run_action(&app, target, cli.json),
        ["explain", "model", target] => crate::explain::run_model(&app, target, cli.json),
        ["config", "check"] => {
            let cfg = app.ctx().config();
            println!("✔ configuração, serviços e rotas válidos (ambiente: {})", cfg.env());
            let reserved = cfg.reserved_sections();
            if !reserved.is_empty() {
                println!("  ⚠ seções aceitas, mas ainda não interpretadas por esta versão: {}", reserved.join(", "));
            }
            if cfg.framework().jobs.worker_in_server && app.ctx().try_get::<dyn rors_core::JobsAdmin>().is_none() {
                eprintln!("✗ {}", crate::jobs::MISSING_IN_SERVER);
                return ExitCode::FAILURE;
            }
            if let Some(admin) = app.ctx().try_get::<dyn DatabaseAdmin>() {
                match admin.check().await {
                    Ok(()) => println!("✔ banco acessível ({})", admin.describe()),
                    Err(e) => {
                        eprintln!(
                            "✗ banco inacessível ({})
{e}",
                            admin.describe()
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            ExitCode::SUCCESS
        }
        ["db", action] | ["db", action @ "data", _] | ["db", action @ "query", _] => run_db(&app, action, &cli).await,
        ["worker"] => crate::jobs::run_worker(&app).await,
        ["scheduler"] => crate::jobs::run_scheduler(&app).await,
        ["jobs", rest @ ..] => crate::jobs::run_jobs(&app, rest, &cli).await,
        ["contracts"] => crate::contracts::run_contracts(&app, &cli).await,
        ["config", "show", rest @ ..] => {
            let cfg = app.ctx().config();
            match rest {
                [] => {
                    let entries = cfg.entries();
                    if cli.json {
                        let json: Vec<_> = entries
                            .iter()
                            .map(|e| {
                                serde_json::json!({
                                    "key": e.key,
                                    "value": Config::display_value(&e.key, &e.value).to_string(),
                                    "source": e.source.to_string(),
                                })
                            })
                            .collect();
                        println!("{}", serde_json::to_string_pretty(&json).unwrap_or_default());
                    } else {
                        let w = entries.iter().map(|e| e.key.len()).max().unwrap_or(0);
                        for e in entries {
                            println!("{:<w$} = {:<24} # {}", e.key, render_value(&e.key, &e.value), e.source);
                        }
                    }
                    ExitCode::SUCCESS
                }
                [key] => match cfg.get(key) {
                    Some(value) => {
                        println!("{key} = {}", render_value(key, value));
                        if cli.origin {
                            let layers = cfg.origins(key);
                            for (i, layer) in layers.iter().enumerate() {
                                let last = i + 1 == layers.len();
                                println!(
                                    "  {} {} → {}{}",
                                    if last { "└─" } else { "├─" },
                                    layer.source,
                                    render_value(key, &layer.value),
                                    if last { "   ← efetivo" } else { "" }
                                );
                            }
                        }
                        ExitCode::SUCCESS
                    }
                    None => {
                        eprintln!("chave não encontrada: `{key}`");
                        ExitCode::FAILURE
                    }
                },
                _ => {
                    eprintln!("uso: config show [chave] [--origin]");
                    ExitCode::from(2)
                }
            }
        }
        other => {
            eprintln!("comando desconhecido: `{}`\n\n{HELP}", other.join(" "));
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_by_id_fail_the_check_only_when_denied_and_commands_come_first() {
        use rors_core::config::ReadsById::{Deny, Warn};
        assert_eq!(super::authz_failure(0, 3, Warn), None, "padrão: aviso");
        assert_eq!(super::authz_failure(0, 3, Deny), Some("RORS-SEC-022"));
        assert_eq!(super::authz_failure(0, 0, Deny), None);
        assert_eq!(super::authz_failure(2, 3, Deny), Some("RORS-SEC-020"), "os comandos vêm antes");
        assert_eq!(super::authz_failure(2, 0, Warn), Some("RORS-SEC-020"));
    }

    #[test]
    fn reads_by_id_count_the_scoped_and_list_the_ones_that_decide_nothing() {
        use crate::action::{ActionKind, RouteInfo};
        use crate::policy::Authz;
        let route = |name, path, kind, authz| RouteInfo { name, kind, authz, ..crate::deprecation::tests::info(path) };
        let infos = [
            route("posts.show", "/posts/{id}", ActionKind::Query, Authz::Scoped),
            route("posts.edit", "/posts/{id}/edit", ActionKind::Query, Authz::Unchecked),
            route("posts.public", "/posts/{id}/card", ActionKind::Query, Authz::Skipped),
            route("posts.owned", "/posts/{id}/raw", ActionKind::Query, Authz::Authorized),
            route("posts.index", "/posts", ActionKind::Query, Authz::Unchecked),
            route("pages.show", "/pages/{slug}", ActionKind::Query, Authz::Unchecked),
            route("posts.mixed", "/posts/x{id}", ActionKind::Query, Authz::Unchecked),
            route("posts.update", "/posts/{id}", ActionKind::Command, Authz::Unchecked),
        ];
        let (scoped, unchecked) = super::reads_by_id(&infos);
        assert_eq!(scoped, 1);
        let names: Vec<&str> = unchecked.iter().map(|r| r.name).collect();
        assert_eq!(names, ["posts.edit"], "só leituras com o segmento `{{id}}` que não decidem acesso");
    }

    /// Os campos do evento `servidor iniciado`, como `nome=valor`.
    fn started_fields(version: Option<&str>, commit: Option<&str>) -> Vec<String> {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 3000));
        event_fields(|| super::log_started(addr, "http", "production", version, commit, false))
    }

    /// Os campos dos eventos que `emit` registra, como `nome=valor`.
    fn event_fields(emit: impl FnOnce()) -> Vec<String> {
        use std::sync::{Arc, Mutex};

        use tracing_subscriber::layer::SubscriberExt as _;

        #[derive(Clone, Default)]
        struct Fields(Arc<Mutex<Vec<String>>>);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.lock().unwrap().push(format!("{}={value:?}", field.name()));
            }
            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                self.0.lock().unwrap().push(format!("{}={value}", field.name()));
            }
        }
        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Fields {
            fn on_event(&self, event: &tracing::Event<'_>, _ctx: tracing_subscriber::layer::Context<'_, S>) {
                event.record(&mut self.clone());
            }
        }
        let fields = Fields::default();
        let subscriber = tracing_subscriber::registry().with(fields.clone());
        tracing::subscriber::with_default(subscriber, emit);
        fields.0.lock().unwrap().clone()
    }

    #[test]
    fn the_start_log_carries_the_app_version_and_the_build_commit_only_when_present() {
        let sha = "81bcb940f4ea48881bffc1d63822656d68a710db";
        assert_eq!(
            started_fields(Some("0.1.0"), Some(sha)),
            [
                "message=servidor iniciado",
                "addr=127.0.0.1:3000",
                "scheme=http",
                "env=production",
                "service_version=0.1.0",
                &format!("commit={sha}")
            ]
        );
        assert_eq!(
            started_fields(None, None),
            ["message=servidor iniciado", "addr=127.0.0.1:3000", "scheme=http", "env=production"],
            "sem versão nem commit, os campos ficam de fora"
        );
    }

    #[test]
    fn the_worker_and_scheduler_start_log_carries_the_role_version_and_commit_only_when_present() {
        let sha = "81bcb940f4ea48881bffc1d63822656d68a710db";
        assert_eq!(
            event_fields(|| super::log_process_started("worker", "production", Some("0.1.0"), Some(sha), false)),
            [
                "message=processo iniciado",
                "role=worker",
                "env=production",
                "service_version=0.1.0",
                &format!("commit={sha}")
            ]
        );
        assert_eq!(
            event_fields(|| super::log_process_started("scheduler", "production", None, None, false)),
            ["message=processo iniciado", "role=scheduler", "env=production"]
        );
    }

    #[test]
    fn a_dirty_build_marks_the_start_events_and_a_clean_one_does_not() {
        let sha = "81bcb940f4ea48881bffc1d63822656d68a710db";
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 3000));
        let started = event_fields(|| super::log_started(addr, "http", "production", None, Some(sha), true));
        assert_eq!(started.last().map(String::as_str), Some("dirty=true"), "{started:?}");
        let process = event_fields(|| super::log_process_started("worker", "production", None, Some(sha), true));
        assert_eq!(process.last().map(String::as_str), Some("dirty=true"), "{process:?}");
        let clean = event_fields(|| super::log_process_started("worker", "production", None, Some(sha), false));
        assert!(clean.iter().all(|field| !field.starts_with("dirty")), "o build limpo não ganha campo: {clean:?}");
    }

    #[test]
    fn data_report_says_what_ran_and_where_each_migration_stopped() {
        use rors_core::admin::DataMigrationInfo;
        let ran = [DataMigrationInfo::new(20261208120000, "backfill_slugs", Some(42), true, 3)];
        assert_eq!(
            data_report(&ran, false),
            "  ▸ 20261208120000_backfill_slugs concluída em 3 lote(s)\n✔ 1 migration(s) de dados concluída(s)\n"
        );
        assert_eq!(data_report(&[], false), "✔ nenhuma migration de dados pendente\n");
        let status = [
            DataMigrationInfo::new(20261208120000, "backfill_slugs", Some(42), true, 0),
            DataMigrationInfo::new(20261208130000, "copy_stock", Some(7), false, 0),
            DataMigrationInfo::new(20261208140000, "fill_names", None, false, 0),
        ];
        assert_eq!(
            data_report(&status, true),
            "  ✔ 20261208120000_backfill_slugs concluída\n  · 20261208130000_copy_stock pendente (cursor 7)\n  · \
             20261208140000_fill_names pendente (não começou)\n"
        );
    }

    #[test]
    fn lint_report_counts_only_open_findings_and_says_how_to_fix() {
        use rors_core::admin::{LintSeverity, MigrationLint};
        let finding = |rule: &str, severity| {
            MigrationLint::new("2_change", "db/migrations/m.rs", rule, severity, format!("{rule} msg"), "faça x".into())
        };
        let findings = vec![
            finding("invalid_definition", LintSeverity::Error),
            finding("drop_column", LintSeverity::Warning),
            finding("rename_column", LintSeverity::Warning).allowed("tabela vazia"),
            finding("rename_table", LintSeverity::Error).allowed("ninguém usa"),
        ];
        assert_eq!(super::lint_counts(&findings), (1, 1));
        let report = super::lint_report(&findings);
        assert!(report.contains("  ✗ 2_change [invalid_definition] invalid_definition msg\n"), "{report}");
        assert!(report.contains("      db/migrations/m.rs\n      como corrigir: faça x\n"), "{report}");
        assert!(report.contains("  ⚠ 2_change [drop_column]"), "{report}");
        assert!(
            report.contains("  · 2_change [rename_column] rename_column msg\n      aceito: tabela vazia\n"),
            "{report}"
        );
        assert!(
            report.ends_with("✗ [RORS-DB-021] 1 erro(s) e 1 aviso(s) nas migrations; corrija os erros (o `db migrate` os recusaria)\n"),
            "{report}"
        );

        let warnings_only = findings.get(1..3).unwrap();
        assert_eq!(super::lint_counts(warnings_only), (0, 1));
        assert!(super::lint_report(warnings_only).ends_with(
            "⚠ 1 aviso(s) nas migrations: revise antes do deploy e, se o risco não se aplica, aceite-o com `m.allow(rors::record::Lint::<Regra>, \"motivo\")`\n"
        ));
        assert!(super::lint_report(&[]).ends_with("✔ nenhum risco nas migrations\n"));
    }

    use super::*;

    #[test]
    fn check_tenant_lists_the_records_and_warns_without_a_resolver() {
        let (text, report) = tenant_report(&[], None);
        assert_eq!(text, "✔ nenhum Record com `#[record(tenant = \"..\")]`\n");
        assert_eq!(report["status"], "ok");

        let records = [("Ticket".to_owned(), "tickets".to_owned(), "account_id".to_owned())];
        let (text, report) = tenant_report(&records, Some("app::AccountTenant"));
        assert!(text.contains("  Ticket  tickets.account_id\n"), "{text}");
        assert!(text.contains("✔ o tenant da requisição vem de `app::AccountTenant`"), "{text}");
        assert_eq!((report["status"].as_str(), report["code"].is_null()), (Some("ok"), true));
        assert_eq!(report["records"][0]["column"], "account_id");

        let (text, report) = tenant_report(&records, None);
        assert!(text.contains("⚠ [RORS-DB-046]") && text.contains(".tenant::<T>()"), "{text}");
        assert_eq!((report["status"].as_str(), report["code"].as_str()), (Some("warning"), Some("RORS-DB-046")));
        assert!(report["resolver"].is_null());
    }

    /// No Windows, o checkout traz o `db/schema.rs` com CRLF; o conteúdo continua o mesmo.
    #[test]
    fn the_schema_on_disk_matches_with_either_line_ending() {
        let generated = "// gerado\nschema! {}\n";
        assert!(same_schema(generated, generated));
        assert!(same_schema("// gerado\r\nschema! {}\r\n", generated), "CRLF do checkout no Windows");
        assert!(!same_schema("// gerado\r\nschema! { x }\r\n", generated), "conteúdo diferente continua diferente");
        assert!(!same_schema("// gerado\nschema! {}", generated));
    }
    use rors_core::admin::{AdminFuture, MigrationInfo};

    struct FakeAdmin;

    impl DatabaseAdmin for FakeAdmin {
        fn describe(&self) -> String {
            "fake".into()
        }
        fn check(&self) -> AdminFuture<'_, ()> {
            Box::pin(async { Ok(()) })
        }
        fn migrate(&self) -> AdminFuture<'_, Vec<MigrationInfo>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn rollback(&self, _steps: u32) -> AdminFuture<'_, Vec<MigrationInfo>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn status(&self) -> AdminFuture<'_, Vec<MigrationInfo>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn schema(&self) -> AdminFuture<'_, String> {
            Box::pin(async { Ok("rors::schema! {}\n".to_owned()) })
        }
    }

    fn app(root: &std::path::Path, env: &str, vars: &[(&str, &str)]) -> App {
        App::builder()
            .root(root)
            .env(env)
            .env_vars(vars.iter().map(|(k, v)| (k.to_string(), v.to_string())))
            .build()
            .unwrap()
    }

    #[test]
    fn the_log_stamp_carries_the_app_name_the_env_and_the_role() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(dir.path(), "test", &[("RORS__APP__NAME", "ecommerce")]);
        let stamp = crate::log_redaction::Stamp::of_process(app.ctx(), "worker", Some("1.4.2"));
        assert_eq!(stamp.service.as_deref(), Some("ecommerce"));
        assert_eq!(stamp.env.as_deref(), Some("test"));
        assert_eq!(stamp.role, Some("worker"));
        assert_eq!(stamp.service_version.as_deref(), Some("1.4.2"));
        assert_eq!(stamp.commit, crate::metrics::build_commit());
        let bare = crate::log_redaction::Stamp::of_build();
        assert!(bare.service.is_none() && bare.env.is_none() && bare.role.is_none() && bare.service_version.is_none());
    }

    /// Tenant pelo cabeçalho fictício `x-t` (um número), para o teste dos logs por tenant.
    struct LogTenant;

    impl crate::ResolveTenant for LogTenant {
        async fn resolve(_ctx: &Ctx, parts: &mut axum::http::request::Parts) -> Result<Option<i64>, AppError> {
            Ok(parts.headers.get("x-t").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()))
        }
    }

    #[tokio::test]
    async fn panel_logs_carry_and_filter_the_tenant_they_were_emitted_in() {
        use axum::extract::ConnectInfo;
        let dir = tempfile::tempdir().unwrap();
        init_tracing("info", LogFormat::Pretty);
        let builder = App::builder().root(dir.path()).env("development").tenant::<LogTenant>().routes(|r| {
            r.route(
                "/eco-tenant",
                axum::routing::get(|| async {
                    tracing::warn!(marker = "logs-tenant", "linha por tenant");
                    "ok"
                }),
            )
        });
        let app = crate::testing::TestApp::new(builder);
        for tenant in [Some("31"), Some("32"), None] {
            let mut req = axum::http::Request::builder().uri("/eco-tenant");
            if let Some(t) = tenant {
                req = req.header("x-t", t);
            }
            let res = app.request(req.body(axum::body::Body::empty()).unwrap()).await;
            assert_eq!(res.status, axum::http::StatusCode::OK);
        }
        let get = |uri: &str| {
            let mut req = axum::http::Request::builder().uri(uri).body(axum::body::Body::empty()).unwrap();
            req.extensions_mut().insert(ConnectInfo("127.0.0.1:50000".parse::<std::net::SocketAddr>().unwrap()));
            req
        };
        let marked = |body: &serde_json::Value| -> Vec<Option<i64>> {
            body["logs"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|l| l["fields"]["marker"] == "logs-tenant")
                .map(|l| l["tenant"].as_i64())
                .collect()
        };
        let all: serde_json::Value = app.request(get("/_rors/api/logs")).await.json();
        assert_eq!(marked(&all), [None, Some(32), Some(31)], "sem tenant, o campo fica de fora: {all}");
        let only: serde_json::Value = app.request(get("/_rors/api/logs?tenant=31")).await.json();
        assert_eq!(only["tenant"], 31);
        assert_eq!(marked(&only), [Some(31)], "{only}");
        assert!(only["logs"].as_array().unwrap().iter().all(|l| l["tenant"] == 31), "só as do tenant: {only}");
        let bad: serde_json::Value = app.request(get("/_rors/api/logs?tenant=0")).await.json();
        assert!(bad["error"].as_str().is_some_and(|e| e.contains("?tenant=")), "{bad}");
        assert_eq!(bad["logs"], serde_json::json!([]));

        let page = app.request(get("/_rors?tenant=32")).await.text();
        assert!(page.contains("<h2>Logs do tenant 32</h2>"), "{page}");
        assert!(page.contains("<a href=\"/_rors?tenant=32#logs\">32</a>"), "a coluna leva ao filtro: {page}");
        assert!(!page.contains("?tenant=31#logs"), "sem as linhas do outro tenant: {page}");
        let page = app.request(get("/_rors?tenant=99")).await.text();
        assert!(page.contains("Nenhuma linha de log do tenant 99."), "{page}");
    }

    #[tokio::test]
    async fn panel_lists_the_latest_log_lines_only_to_loopback() {
        use axum::extract::ConnectInfo;
        let dir = tempfile::tempdir().unwrap();
        init_tracing("info", LogFormat::Pretty);
        let builder = App::builder().root(dir.path()).env("development").routes(|r| {
            r.route(
                "/eco",
                axum::routing::get(|| async {
                    tracing::warn!("dentro da action");
                    "ok"
                }),
            )
        });
        let app = crate::testing::TestApp::new(builder);
        tracing::warn!(marker = "logs-api", "linha do teste de logs");
        let get = |from: &str| {
            let mut req =
                axum::http::Request::builder().uri("/_rors/api/logs").body(axum::body::Body::empty()).unwrap();
            req.extensions_mut().insert(ConnectInfo(from.parse::<std::net::SocketAddr>().unwrap()));
            req
        };
        let res = app.request(get("127.0.0.1:50000")).await;
        assert_eq!(res.status, axum::http::StatusCode::OK);
        let body: serde_json::Value = res.json();
        assert_eq!(body["max"], crate::log_capture::MAX_LINES);
        let lines = body["logs"].as_array().unwrap();
        let line = lines.iter().find(|l| l["fields"]["marker"] == "logs-api").unwrap_or_else(|| panic!("{body}"));
        assert_eq!(line["level"], "WARN");
        assert_eq!(line["message"], "linha do teste de logs");
        assert!(line["at_ms"].as_i64().is_some_and(|ms| ms > 0));

        // A linha emitida dentro da requisição leva o `request_id` dela (ADR 0153).
        let eco = app.get("/eco").await;
        let rid = eco.header("x-request-id").unwrap().to_owned();
        let body: serde_json::Value = app.request(get("127.0.0.1:50000")).await.json();
        let inside = body["logs"].as_array().unwrap().iter().find(|l| l["message"] == "dentro da action").unwrap();
        assert_eq!(inside["request_id"], rid.as_str(), "{body}");
        assert!(line.get("request_id").is_none(), "fora de requisição, sem id");

        let outside = app.request(get("203.0.113.7:50000")).await;
        assert_eq!(outside.status, axum::http::StatusCode::NOT_FOUND, "só do loopback");

        // A página mostra as mesmas linhas, escapadas.
        tracing::warn!(marker = "<b>campo</b>", "linha <script>x</script> da página");
        let mut req = axum::http::Request::builder().uri("/_rors").body(axum::body::Body::empty()).unwrap();
        req.extensions_mut().insert(ConnectInfo("127.0.0.1:50000".parse::<std::net::SocketAddr>().unwrap()));
        let page = app.request(req).await.text();
        assert!(page.contains("<section id=\"logs\">") && page.contains("href=\"#logs\""), "{page}");
        assert!(page.contains("linha &lt;script&gt;x&lt;/script&gt; da página"), "{page}");
        assert!(page.contains("marker=&lt;b&gt;campo&lt;/b&gt;"), "{page}");
        assert!(!page.contains("<script>x"), "nada sem escape");
    }

    #[tokio::test]
    async fn schema_is_dumped_only_in_development_with_sources() {
        let dir = tempfile::tempdir().unwrap();
        let schema = dir.path().join(SCHEMA_PATH);

        // sem db/migrations/ (binário de produção sem código-fonte): nada é escrito
        let dumped = auto_dump_schema(&app(dir.path(), "development", &[]), &FakeAdmin).await.unwrap();
        assert_eq!(dumped, None);

        std::fs::create_dir_all(dir.path().join("db/migrations")).unwrap();
        for env in ["test", "production", "staging"] {
            let dumped = auto_dump_schema(&app(dir.path(), env, &[]), &FakeAdmin).await.unwrap();
            assert_eq!(dumped, None, "{env} não sobrescreve o arquivo versionado");
        }
        let off = app(dir.path(), "development", &[("RORS__DATABASE__DUMP_SCHEMA", "false")]);
        assert_eq!(auto_dump_schema(&off, &FakeAdmin).await.unwrap(), None);
        assert!(!schema.exists());

        let dev = app(dir.path(), "development", &[]);
        assert_eq!(auto_dump_schema(&dev, &FakeAdmin).await.unwrap(), Some(SchemaFile::Written));
        assert_eq!(std::fs::read_to_string(&schema).unwrap(), "rors::schema! {}\n");
        assert_eq!(auto_dump_schema(&dev, &FakeAdmin).await.unwrap(), Some(SchemaFile::Unchanged));
    }

    #[tokio::test]
    async fn the_panel_exists_only_in_local_environments() {
        use axum::http::StatusCode;
        use tower::ServiceExt as _;

        let dir = tempfile::tempdir().unwrap();
        for (env, expected) in [
            ("development", StatusCode::OK),
            ("test", StatusCode::OK),
            ("production", StatusCode::NOT_FOUND),
            ("staging", StatusCode::NOT_FOUND),
        ] {
            let router = app(dir.path(), env, &[]).router();
            let mut req = axum::http::Request::builder().uri("/_rors").body(axum::body::Body::empty()).unwrap();
            req.extensions_mut().insert(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 9))));
            let res = router.oneshot(req).await.unwrap();
            assert_eq!(res.status(), expected, "{env}");
        }
    }

    #[test]
    fn failing_to_rewrite_the_schema_does_not_fail_an_applied_migration() {
        assert_eq!(schema_exit(Err("[RORS-DB-018] sem permissão".into())), ExitCode::SUCCESS);
    }
}
