//! Bridge, lado do servidor (docs/05, ADR 0015): [`Page`] e a camada que fala o protocolo
//! do Inertia (v2) e monta o shell HTML com os assets do Vite.

use std::collections::BTreeSet;
use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use axum::extract::{FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next as AxumNext;
use axum::response::{IntoResponse, Response};
use rors_core::Ctx;
use rors_core::config::FrontendSection;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::error::AppError;
use crate::middleware::{Inner, Next};
use crate::security::{CspNonce, is_local_env};

/// Prefixo em que os arquivos do `vite build` são servidos.
pub(crate) const ASSETS_PREFIX: &str = "/build/assets";
/// Manifest do Vite dentro de `frontend.build_dir`.
const MANIFEST: &str = ".vite/manifest.json";
/// Maior manifest aceito: um projeto grande tem dezenas de KiB.
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
/// Profundidade máxima dos `imports` do manifest (proteção contra ciclos e manifests forjados).
const MAX_IMPORT_DEPTH: usize = 32;

const X_INERTIA: &str = "x-inertia";
const X_INERTIA_VERSION: &str = "x-inertia-version";
const X_INERTIA_LOCATION: &str = "x-inertia-location";
const X_PARTIAL_COMPONENT: &str = "x-inertia-partial-component";
const X_PARTIAL_DATA: &str = "x-inertia-partial-data";
const X_PARTIAL_EXCEPT: &str = "x-inertia-partial-except";
/// Prop em que as props compartilhadas chegam a toda página (`useShared` no cliente).
const SHARED_PROP: &str = "shared";

type SharedFuture = Pin<Box<dyn Future<Output = Result<Map<String, Value>, Response>> + Send>>;
type SharedFn = dyn Fn(Parts, Ctx) -> SharedFuture + Send + Sync;

/// Props compartilhadas (ADR 0260): o extrator de [`crate::AppBuilder::shared_props`], rodado só
/// quando a resposta é uma [`Page`].
#[derive(Clone)]
pub(crate) struct SharedProps {
    type_name: &'static str,
    produce: Arc<SharedFn>,
}

impl fmt::Debug for SharedProps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedProps").field("type", &self.type_name).finish_non_exhaustive()
    }
}

impl SharedProps {
    pub(crate) fn of<S>() -> Self
    where
        S: FromRequestParts<Ctx> + Serialize + Send + 'static,
    {
        let type_name = std::any::type_name::<S>();
        let produce = move |mut parts: Parts, ctx: Ctx| -> SharedFuture {
            Box::pin(async move {
                let shared = S::from_request_parts(&mut parts, &ctx).await.map_err(IntoResponse::into_response)?;
                match serde_json::to_value(shared) {
                    Ok(Value::Object(map)) => Ok(map),
                    Ok(other) => Err(shared_error(format!(
                        "as props compartilhadas `{type_name}` viraram {} e não um objeto JSON",
                        kind_of(&other)
                    ))),
                    Err(e) => Err(shared_error(format!("as props compartilhadas `{type_name}` não serializam: {e}"))),
                }
            })
        };
        Self { type_name, produce: Arc::new(produce) }
    }
}

fn shared_error(detail: String) -> Response {
    AppError::internal(format!("[RORS-VIEW-004] {detail}")).with_code("RORS-VIEW-004").into_response()
}

/// Cópia das partes da requisição para o extrator das props compartilhadas, que roda depois da
/// action (a requisição original já foi consumida por ela).
fn snapshot(req: &Request) -> Parts {
    let (mut parts, ()) = Request::new(()).into_parts();
    parts.method = req.method().clone();
    parts.uri = req.uri().clone();
    parts.version = req.version();
    parts.headers = req.headers().clone();
    parts.extensions = req.extensions().clone();
    parts
}

/// Página React do Bridge: o componente (caminho em `web/src/pages/`, sem extensão) e as
/// props, que precisam serializar para um objeto JSON.
///
/// Na primeira visita a resposta é o HTML da aplicação com a página embutida; nas navegações
/// do cliente (`X-Inertia`), só o JSON da página. Exige `[frontend] kind = "react"`.
///
/// As props vão para o navegador: nunca coloque nelas dados que o usuário não pode ver.
///
/// ```
/// use rors_web::Page;
///
/// #[derive(serde::Serialize)]
/// struct Painel {
///     total: u32,
/// }
///
/// async fn painel() -> Page {
///     Page::new("Dashboard", Painel { total: 3 })
/// }
/// ```
#[derive(Debug, Clone)]
#[must_use = "uma Page só vira resposta quando devolvida pela action"]
pub struct Page {
    component: String,
    props: Result<Map<String, Value>, String>,
    /// Props adiadas por grupo (ADR 0266), em `deferredProps` do objeto da página.
    deferred: std::collections::BTreeMap<String, Vec<String>>,
}

impl Page {
    /// Página `component` com as `props`.
    pub fn new(component: impl Into<String>, props: impl Serialize) -> Self {
        let props = match serde_json::to_value(props) {
            Ok(Value::Object(map)) => Ok(map),
            Ok(other) => Err(format!("as props viraram {} e não um objeto JSON", kind_of(&other))),
            Err(e) => Err(format!("as props não serializam: {e}")),
        };
        Self { component: component.into(), props, deferred: std::collections::BTreeMap::new() }
    }

    /// Adia a prop `prop` (ADR 0266): ela fica fora da primeira resposta, e o cliente a busca
    /// numa recarga parcial logo depois de mostrar a página (`<Deferred data="prop">` no React).
    ///
    /// A action calcula a prop só quando ela é pedida, com
    /// [`PartialReload::requested`](crate::PartialReload::requested):
    ///
    /// ```
    /// use rors_web::{Page, PartialReload};
    ///
    /// async fn painel(reload: PartialReload) -> Page {
    ///     let mut props = serde_json::Map::new();
    ///     if reload.requested("Dashboard", "relatorio") {
    ///         // … a consulta lenta, fora da primeira resposta …
    ///         props.insert("relatorio".into(), serde_json::json!([]));
    ///     }
    ///     Page::new("Dashboard", props).defer("relatorio")
    /// }
    /// ```
    pub fn defer(self, prop: impl Into<String>) -> Self {
        self.defer_in("default", prop)
    }

    /// Como [`Page::defer`], no grupo `group`: cada grupo é uma requisição do cliente, e as props
    /// de um grupo lento não atrasam as dos outros.
    pub fn defer_in(mut self, group: impl Into<String>, prop: impl Into<String>) -> Self {
        let prop = prop.into();
        let list = self.deferred.entry(group.into()).or_default();
        if !list.contains(&prop) {
            list.push(prop);
        }
        self
    }

    /// O componente.
    pub fn component(&self) -> &str {
        &self.component
    }
}

fn kind_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "um booleano",
        Value::Number(_) => "um número",
        Value::String(_) => "um texto",
        Value::Array(_) => "uma lista",
        Value::Object(_) => "um objeto",
    }
}

/// O que a `Page` deixa na resposta para a camada `bridge` terminar.
#[derive(Debug, Clone)]
struct PagePayload {
    component: String,
    props: Map<String, Value>,
    deferred: std::collections::BTreeMap<String, Vec<String>>,
}

impl IntoResponse for Page {
    fn into_response(self) -> Response {
        match self.props {
            Ok(props) => {
                let mut response = StatusCode::OK.into_response();
                response.extensions_mut().insert(PagePayload {
                    component: self.component,
                    props,
                    deferred: self.deferred,
                });
                response
            }
            Err(detail) => AppError::internal(format!("[RORS-VIEW-004] página `{}`: {detail}", self.component))
                .with_code("RORS-VIEW-004")
                .into_response(),
        }
    }
}

/// Erro de configuração do frontend, com o código estável na mensagem.
#[derive(Debug)]
pub(crate) struct BridgeConfigError(String);

impl std::fmt::Display for BridgeConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn invalid(msg: impl std::fmt::Display) -> BridgeConfigError {
    BridgeConfigError(format!("[RORS-VIEW-001] {msg}"))
}

fn no_manifest(msg: impl std::fmt::Display) -> String {
    format!("[RORS-VIEW-002] {msg}")
}

/// Os scripts e estilos da entrada, já resolvidos pelo manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Assets {
    version: String,
    script: String,
    css: Vec<String>,
    preload: Vec<String>,
}

#[derive(Debug)]
enum Source {
    /// `kind = "none"`: uma `Page` é erro.
    Disabled,
    /// Servidor de desenvolvimento do Vite.
    DevServer { origin: String },
    /// Manifest lido no boot (fora dos ambientes locais).
    Fixed(Arc<Assets>),
    /// Manifest relido a cada página (ambientes locais, depois de cada `vite build`).
    Reload,
}

/// Configuração resolvida no boot.
#[derive(Debug)]
pub(crate) struct Bridge {
    source: Source,
    entry: String,
    build_dir: PathBuf,
    root_id: String,
    lang: String,
    title: String,
    /// Props compartilhadas e o `Ctx` que o extrator recebe; `None` sem `shared_props`.
    shared: Option<(SharedProps, Ctx)>,
}

impl Bridge {
    /// Valida `[frontend]` e, fora dos ambientes locais, lê o manifest.
    pub(crate) fn from_config(
        cfg: &FrontendSection,
        root: &Path,
        env: &str,
        title: &str,
    ) -> Result<Self, BridgeConfigError> {
        let local = is_local_env(env);
        let react = match cfg.kind.as_str() {
            "none" => false,
            "react" => true,
            "leptos" | "htmx" => {
                return Err(invalid(format!(
                    "`frontend.kind = \"{}\"` é planejado e ainda não existe; use `none` ou `react`",
                    cfg.kind
                )));
            }
            other => return Err(invalid(format!("`frontend.kind = \"{other}\"` desconhecido; use `none` ou `react`"))),
        };
        if cfg.entry.trim().is_empty() || cfg.entry.split(['/', '\\']).any(|seg| seg == "..") {
            return Err(invalid(format!("`frontend.entry = \"{}\"` precisa ser um caminho sem `..`", cfg.entry)));
        }
        if !simple_token(&cfg.root_id, &['-', '_']) {
            return Err(invalid(format!(
                "`frontend.root_id = \"{}\"` aceita só letras, dígitos, `-` e `_`",
                cfg.root_id
            )));
        }
        if !simple_token(&cfg.lang, &['-']) {
            return Err(invalid(format!("`frontend.lang = \"{}\"` aceita só letras, dígitos e `-`", cfg.lang)));
        }
        let dev_server = cfg.dev_server.trim();
        if !dev_server.is_empty() {
            if !local {
                return Err(invalid(format!(
                    "`frontend.dev_server` só vale em `development` e `test` (ambiente `{env}`): a página carregaria scripts de `{dev_server}`"
                )));
            }
            if dev_origin(dev_server).is_none() {
                return Err(invalid(format!(
                    "`frontend.dev_server = \"{dev_server}\"` precisa ser `http(s)://host[:porta]`"
                )));
            }
        }
        let build_dir = confined_build_dir(root, &cfg.build_dir)?;
        let source = if !react {
            Source::Disabled
        } else if let Some(origin) = dev_origin(dev_server) {
            Source::DevServer { origin }
        } else if local {
            Source::Reload
        } else {
            let assets = read_assets(&build_dir, &cfg.entry).map_err(BridgeConfigError)?;
            Source::Fixed(Arc::new(assets))
        };
        Ok(Self {
            source,
            entry: cfg.entry.clone(),
            build_dir,
            root_id: cfg.root_id.clone(),
            lang: cfg.lang.clone(),
            title: title.to_owned(),
            shared: None,
        })
    }

    /// Liga as props compartilhadas; sem frontend, não há página que as receba.
    pub(crate) fn with_shared(mut self, shared: Option<SharedProps>, ctx: &Ctx) -> Self {
        if !matches!(self.source, Source::Disabled) {
            self.shared = shared.map(|s| (s, ctx.clone()));
        }
        self
    }

    /// Pasta servida em `/build/assets/`, quando os assets vêm do manifest. Só `assets/` é
    /// pública: o manifest e o resto de `build_dir` não são servidos.
    pub(crate) fn served_dir(&self) -> Option<PathBuf> {
        matches!(self.source, Source::Fixed(_) | Source::Reload).then(|| self.build_dir.join("assets"))
    }

    /// Versão atual dos assets; `None` se o manifest não puder ser lido agora.
    async fn assets(&self) -> Result<Option<Arc<Assets>>, String> {
        match &self.source {
            Source::Disabled | Source::DevServer { .. } => Ok(None),
            Source::Fixed(assets) => Ok(Some(Arc::clone(assets))),
            Source::Reload => {
                // Leitura de arquivo fora das threads assíncronas.
                let (dir, entry) = (self.build_dir.clone(), self.entry.clone());
                tokio::task::spawn_blocking(move || read_assets(&dir, &entry))
                    .await
                    .map_err(|_| no_manifest("leitura do manifest do Vite interrompida"))?
                    .map(|a| Some(Arc::new(a)))
            }
        }
    }

    fn version(&self, assets: Option<&Assets>) -> String {
        match (&self.source, assets) {
            (Source::DevServer { .. }, _) => "dev".into(),
            (_, Some(a)) => a.version.clone(),
            _ => String::new(),
        }
    }

    /// A camada: valida a versão dos assets, entrega a página no formato pedido e ajusta os
    /// redirecionamentos do Inertia.
    pub(crate) async fn handle<S: Inner>(self: Arc<Self>, req: Request, next: Next<S>) -> Response {
        let inertia = is_inertia(req.headers());
        let method = req.method().clone();
        // O `Uri` é clonado sem copiar o texto; a URL só é montada se houver página ou conflito.
        let uri = req.uri().clone();
        let url = || same_origin_url(uri.path_and_query().map_or("/", |p| p.as_str()));
        let nonce = req.extensions().get::<CspNonce>().cloned();
        let partial = inertia.then(|| Partial::from_headers(req.headers()));
        let parts = self.shared.is_some().then(|| snapshot(&req));

        let sent_version = req.headers().get(X_INERTIA_VERSION).and_then(|v| v.to_str().ok()).map(str::to_owned);
        if inertia
            && method == Method::GET
            && !matches!(self.source, Source::Disabled)
            && let Some(sent) = sent_version
            // Sem manifest legível não há versão para comparar: a página decide o erro.
            && let Ok(assets) = self.assets().await
            && sent != self.version(assets.as_deref())
        {
            return version_conflict(&url());
        }

        let mut response = next.run(req).await;

        if let Some(payload) = response.extensions_mut().remove::<PagePayload>() {
            return self
                .render(
                    response,
                    payload,
                    Visit { url: &url(), inertia, partial, parts, nonce: nonce.as_ref().map(CspNonce::as_str) },
                )
                .await;
        }
        if inertia
            && response.status() == StatusCode::FOUND
            && matches!(method, Method::PUT | Method::PATCH | Method::DELETE)
        {
            *response.status_mut() = StatusCode::SEE_OTHER;
        }
        response
    }

    async fn render(&self, response: Response, mut page: PagePayload, visit: Visit<'_>) -> Response {
        let Visit { url, inertia, partial, parts, nonce } = visit;
        if matches!(self.source, Source::Disabled) {
            return AppError::internal(format!(
                "[RORS-VIEW-003] a action devolveu a página `{}`, mas `frontend.kind = \"none\"`",
                page.component
            ))
            .with_code("RORS-VIEW-003")
            .into_response();
        }
        let assets = match self.assets().await {
            Ok(assets) => assets,
            Err(e) => return AppError::internal(e).with_code("RORS-VIEW-002").into_response(),
        };
        let partial = partial.filter(|p| p.component.as_deref() == Some(page.component.as_str()));
        // Numa recarga parcial (a que busca as adiadas, inclusive), as adiadas não são anunciadas
        // de novo: o cliente não repete o pedido.
        if partial.is_some() {
            page.deferred.clear();
        }
        if let Some(partial) = partial {
            partial.apply(&mut page.props);
        }
        page.props.entry("errors").or_insert_with(|| Value::Object(Map::new()));
        if let (Some((shared, ctx)), Some(parts)) = (&self.shared, parts) {
            if page.props.contains_key(SHARED_PROP) {
                return AppError::internal(format!(
                    "[RORS-VIEW-005] a página `{}` tem a prop `{SHARED_PROP}`, reservada às props compartilhadas \
                     (`shared_props`); renomeie a prop da página",
                    page.component
                ))
                .with_code("RORS-VIEW-005")
                .into_response();
            }
            match (shared.produce)(parts, ctx.clone()).await {
                // Fora do filtro da recarga parcial: o layout lê as compartilhadas em toda visita.
                Ok(map) => {
                    page.props.insert(SHARED_PROP.to_owned(), Value::Object(map));
                }
                Err(response) => return response,
            }
        }
        let object = PageObject {
            component: &page.component,
            props: &page.props,
            url,
            version: self.version(assets.as_deref()),
            encrypt_history: false,
            clear_history: false,
            deferred_props: &page.deferred,
        };
        let json = match serde_json::to_string(&object) {
            Ok(json) => json,
            Err(e) => {
                return AppError::internal(format!("[RORS-VIEW-004] página `{}`: {e}", page.component))
                    .with_code("RORS-VIEW-004")
                    .into_response();
            }
        };
        let (mut parts, _) = response.into_parts();
        // Acrescenta: um `Vary` da action (`Cookie`, por exemplo) continua valendo.
        parts.headers.append(header::VARY, HeaderValue::from_static("X-Inertia"));
        // As props podem ter dados do usuário: nenhum cache compartilhado guarda a página.
        parts.headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("private, no-cache"));
        let body = if inertia {
            parts.headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            parts.headers.insert(X_INERTIA, HeaderValue::from_static("true"));
            json
        } else {
            parts.headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
            self.shell(&json, assets.as_deref(), nonce)
        };
        Response::from_parts(parts, axum::body::Body::from(body))
    }

    /// O HTML da primeira visita.
    fn shell(&self, page_json: &str, assets: Option<&Assets>, nonce: Option<&str>) -> String {
        let n = nonce.map(|n| format!(" nonce=\"{}\"", attr(n))).unwrap_or_default();
        let mut head = String::new();
        if let Some(nonce) = nonce {
            head.push_str(&format!("<meta property=\"csp-nonce\" nonce=\"{}\">\n", attr(nonce)));
        }
        match (&self.source, assets) {
            (Source::DevServer { origin }, _) => {
                let origin = attr(origin);
                // Preâmbulo do `@vitejs/plugin-react`: sem ele o React Refresh recusa a página.
                head.push_str(&format!(
                    "<script type=\"module\"{n}>import RefreshRuntime from \"{origin}/@react-refresh\";\
                     RefreshRuntime.injectIntoGlobalHook(window);window.$RefreshReg$ = () => {{}};\
                     window.$RefreshSig$ = () => (type) => type;window.__vite_plugin_react_preamble_installed__ = true;</script>\n\
                     <script type=\"module\" src=\"{origin}/@vite/client\"{n}></script>\n\
                     <script type=\"module\" src=\"{origin}/{entry}\"{n}></script>\n",
                    entry = attr(&self.entry),
                ));
            }
            (_, Some(assets)) => {
                for css in &assets.css {
                    head.push_str(&format!("<link rel=\"stylesheet\" href=\"{}\"{n}>\n", attr(&asset_url(css))));
                }
                for file in &assets.preload {
                    head.push_str(&format!("<link rel=\"modulepreload\" href=\"{}\"{n}>\n", attr(&asset_url(file))));
                }
                head.push_str(&format!(
                    "<script type=\"module\" src=\"{}\"{n}></script>\n",
                    attr(&asset_url(&assets.script))
                ));
            }
            _ => {}
        }
        format!(
            "<!DOCTYPE html>\n<html lang=\"{lang}\">\n<head>\n<meta charset=\"utf-8\">\n\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
             <title>{title}</title>\n{head}</head>\n<body>\n\
             <script data-page=\"{root}\" type=\"application/json\">{page}</script>\n<div id=\"{root}\"></div>\n</body>\n</html>\n",
            lang = attr(&self.lang),
            title = attr(&self.title),
            root = attr(&self.root_id),
            page = script_json(page_json),
        )
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PageObject<'a> {
    component: &'a str,
    props: &'a Map<String, Value>,
    url: &'a str,
    version: String,
    encrypt_history: bool,
    clear_history: bool,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    deferred_props: &'a std::collections::BTreeMap<String, Vec<String>>,
}

/// O que a camada leu da requisição para entregar a página.
struct Visit<'a> {
    url: &'a str,
    inertia: bool,
    partial: Option<Partial>,
    /// Cópia das partes da requisição, só com `shared_props` ligado.
    parts: Option<Parts>,
    nonce: Option<&'a str>,
}

/// Recarga parcial (`X-Inertia-Partial-*`).
#[derive(Debug, Default, Clone)]
struct Partial {
    component: Option<String>,
    only: Option<BTreeSet<String>>,
    except: Option<BTreeSet<String>>,
}

impl Partial {
    fn from_headers(headers: &HeaderMap) -> Self {
        let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
        let list = |name: &str| {
            text(name).map(|v| v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect())
        };
        Self { component: text(X_PARTIAL_COMPONENT), only: list(X_PARTIAL_DATA), except: list(X_PARTIAL_EXCEPT) }
    }

    fn apply(&self, props: &mut Map<String, Value>) {
        if let Some(only) = &self.only {
            // `errors` acompanha sempre: o formulário precisa dela em qualquer recarga.
            props.retain(|k, _| only.contains(k) || k == "errors");
        }
        if let Some(except) = &self.except {
            props.retain(|k, _| !except.contains(k));
        }
    }
}

/// A recarga parcial que o cliente pediu (`router.reload({ only: [..] })`), para a action calcular
/// só as props que vão na resposta (ADR 0265).
///
/// A camada `bridge` filtra as props de qualquer jeito; este extrator evita o trabalho de calcular
/// o que seria descartado. Fora de uma recarga parcial da mesma página, toda prop é pedida.
///
/// ```
/// use rors_web::{Page, PartialReload};
///
/// async fn painel(reload: PartialReload) -> Page {
///     let mut props = serde_json::Map::new();
///     props.insert("total".into(), 3.into());
///     if reload.wants("Dashboard", "relatorio") {
///         // … a consulta cara, só quando a prop vai na resposta …
///         props.insert("relatorio".into(), serde_json::json!([]));
///     }
///     Page::new("Dashboard", props)
/// }
/// ```
#[derive(Debug, Clone, Default)]
pub struct PartialReload {
    partial: Option<Partial>,
}

impl PartialReload {
    /// A recarga parcial, se for da página `component`.
    fn of(&self, component: &str) -> Option<&Partial> {
        self.partial.as_ref().filter(|p| p.component.as_deref() == Some(component))
    }

    /// A prop `prop` da página `component` vai na resposta? Sempre, fora de uma recarga parcial
    /// dessa página; nela, se `only` a lista (ou não existe) e `except` não a lista.
    pub fn wants(&self, component: &str, prop: &str) -> bool {
        self.of(component).is_none_or(|p| {
            p.only.as_ref().is_none_or(|only| only.contains(prop))
                && !p.except.as_ref().is_some_and(|except| except.contains(prop))
        })
    }

    /// Prop preguiçosa: só numa recarga parcial da página `component` que a pede pelo nome em
    /// `only` (`router.reload({ only: ["prop"] })`). Na primeira visita e nas navegações, não vai.
    pub fn requested(&self, component: &str, prop: &str) -> bool {
        self.of(component).is_some_and(|p| {
            p.only.as_ref().is_some_and(|only| only.contains(prop))
                && !p.except.as_ref().is_some_and(|except| except.contains(prop))
        })
    }
}

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for PartialReload {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let partial = is_inertia(&parts.headers).then(|| Partial::from_headers(&parts.headers));
        Ok(Self { partial })
    }
}

fn is_inertia(headers: &HeaderMap) -> bool {
    headers.get(X_INERTIA).is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"true"))
}

/// `409` com `X-Inertia-Location`: o cliente recarrega a página inteira com os assets novos.
fn version_conflict(url: &str) -> Response {
    let mut response = StatusCode::CONFLICT.into_response();
    if let Ok(location) = HeaderValue::from_str(url) {
        response.headers_mut().insert(X_INERTIA_LOCATION, location);
    }
    response
}

/// O path da requisição como URL relativa à própria origem: `//mal.test/x` viraria uma URL
/// de outro host no cliente (`X-Inertia-Location`), então as barras iniciais são colapsadas.
fn same_origin_url(path_and_query: &str) -> String {
    format!("/{}", path_and_query.trim_start_matches(['/', '\\']))
}

/// `build_dir` relativo, sem `.`/`..` e dentro da raiz do projeto (sem ser a própria raiz):
/// o conteúdo de `assets/` é público em `/build/assets/`.
fn confined_build_dir(root: &Path, build_dir: &str) -> Result<PathBuf, BridgeConfigError> {
    use std::path::Component;
    let rel = Path::new(build_dir);
    let refuse = |why: &str| {
        invalid(format!(
            "`frontend.build_dir = \"{build_dir}\"` {why}: os assets dela são públicos em `/build/assets/`"
        ))
    };
    if build_dir.trim().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(refuse("precisa ser uma pasta relativa à raiz do projeto, sem `.` nem `..`"));
    }
    let dir = root.join(rel);
    // Com a pasta já criada, um link simbólico não pode levá-la para fora da raiz.
    if let (Ok(real), Ok(real_root)) = (dir.canonicalize(), root.canonicalize())
        && (!real.starts_with(&real_root) || real == real_root)
    {
        return Err(refuse("aponta para fora da raiz do projeto"));
    }
    Ok(dir)
}

fn simple_token(s: &str, extra: &[char]) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(&c))
}

/// `http(s)://host[:porta]`, sem barra final; `None` se for outra coisa.
pub(crate) fn dev_origin(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://"))?;
    let valid =
        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    valid.then(|| url.to_owned())
}

/// A CSP com as origens do servidor de desenvolvimento (HTTP e WebSocket, para o HMR) em
/// `default-src`. Sem `default-src`, a CSP fica como está.
pub(crate) fn csp_with_dev_server(csp: &str, origin: &str) -> String {
    let ws = origin.replacen("http", "ws", 1);
    csp.split(';')
        .map(|directive| {
            let trimmed = directive.trim();
            if trimmed.split_whitespace().next() == Some("default-src") {
                format!(" {trimmed} {origin} {ws}")
            } else {
                directive.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(";")
        .trim()
        .to_owned()
}

/// Serviço de `<build_dir>/assets/`: arquivos com hash no nome, que nunca mudam. Arquivos e
/// pastas ocultos (`.algo`) não são servidos.
pub(crate) fn assets_service(dir: &Path) -> axum::Router {
    axum::Router::new().fallback_service(tower_http::services::ServeDir::new(dir)).layer(axum::middleware::from_fn(
        |req: Request, next: AxumNext| async move {
            let hidden = req
                .uri()
                .path()
                .split('/')
                .any(|seg| seg.starts_with('.') || seg.to_ascii_lowercase().starts_with("%2e"));
            if hidden {
                return AppError::not_found("Arquivo não encontrado.").into_response();
            }
            let mut response = next.run(req).await;
            if response.status().is_success() {
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable"));
            }
            response
        },
    ))
}

/// URL pública de um arquivo do manifest (`assets/x.js` → `/build/assets/x.js`).
fn asset_url(file: &str) -> String {
    format!("/build/{}", file.trim_start_matches('/'))
}

/// Escapa o JSON da página para dentro do elemento script do shell (barra e sinal de menor).
fn script_json(json: &str) -> String {
    json.replace('/', "\\/").replace('<', "\\u003c")
}

/// Escapa para atributo HTML entre aspas duplas (e para texto).
fn attr(s: &str) -> String {
    crate::html::escape(s)
}

/// Lê o manifest e resolve a entrada.
fn read_assets(build_dir: &Path, entry: &str) -> Result<Assets, String> {
    let path = build_dir.join(MANIFEST);
    let hint = "rode `npm run build` em `web/` ou, em desenvolvimento, defina `frontend.dev_server`";
    let meta = std::fs::metadata(&path)
        .map_err(|_| no_manifest(format!("manifest do Vite ausente em `{}`: {hint}", path.display())))?;
    if meta.len() > MAX_MANIFEST_BYTES {
        return Err(no_manifest(format!("manifest do Vite em `{}` passa de 4 MiB", path.display())));
    }
    let bytes =
        std::fs::read(&path).map_err(|e| no_manifest(format!("não foi possível ler `{}`: {e}", path.display())))?;
    resolve_manifest(&bytes, entry).map_err(|e| no_manifest(format!("`{}`: {e}", path.display())))
}

/// Resolve a entrada no manifest do Vite: o script, os CSS (da entrada e dos imports) e os
/// imports para `modulepreload`.
fn resolve_manifest(bytes: &[u8], entry: &str) -> Result<Assets, String> {
    let manifest: Map<String, Value> =
        serde_json::from_slice(bytes).map_err(|e| format!("manifest do Vite inválido: {e}"))?;
    let chunk = manifest
        .get(entry)
        .ok_or_else(|| format!("a entrada `{entry}` (`frontend.entry`) não está no manifest do Vite"))?;
    let script = file_of(chunk).ok_or_else(|| format!("a entrada `{entry}` do manifest não tem `file`"))?;
    let mut css = Vec::new();
    let mut preload = Vec::new();
    let mut seen = BTreeSet::from([entry.to_owned()]);
    collect(&manifest, chunk, 0, &mut seen, &mut css, &mut preload)?;
    Ok(Assets { version: format!("{:016x}", fnv1a(bytes)), script, css, preload })
}

fn file_of(chunk: &Value) -> Option<String> {
    chunk.get("file").and_then(Value::as_str).filter(|f| safe_file(f)).map(str::to_owned)
}

/// Arquivo de `assets/`, a única pasta servida, sem `..`.
fn safe_file(f: &str) -> bool {
    f.starts_with("assets/") && !f.contains("..") && !f.contains("://") && !f.contains('\\')
}

fn collect(
    manifest: &Map<String, Value>,
    chunk: &Value,
    depth: usize,
    seen: &mut BTreeSet<String>,
    css: &mut Vec<String>,
    preload: &mut Vec<String>,
) -> Result<(), String> {
    if depth > MAX_IMPORT_DEPTH {
        return Err(format!("imports do manifest do Vite com mais de {MAX_IMPORT_DEPTH} níveis"));
    }
    for file in chunk.get("css").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        if safe_file(file) && !css.iter().any(|c| c == file) {
            css.push(file.to_owned());
        }
    }
    for key in chunk.get("imports").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        if !seen.insert(key.to_owned()) {
            continue;
        }
        let Some(imported) = manifest.get(key) else { continue };
        if let Some(file) = file_of(imported) {
            preload.push(file);
        }
        collect(manifest, imported, depth + 1, seen, css, preload)?;
    }
    Ok(())
}

/// FNV-1a de 64 bits: identifica a versão do manifest (não é uso criptográfico).
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST_JSON: &str = r#"{
      "src/main.tsx": {"file": "assets/main-abc.js", "isEntry": true, "imports": ["_vendor.js"], "css": ["assets/main-abc.css"]},
      "_vendor.js": {"file": "assets/vendor-123.js", "css": ["assets/vendor-123.css"], "imports": ["src/main.tsx"]}
    }"#;

    #[test]
    fn manifest_resolves_script_css_and_preloads_without_looping() {
        let a = resolve_manifest(MANIFEST_JSON.as_bytes(), "src/main.tsx").unwrap();
        assert_eq!(a.script, "assets/main-abc.js");
        assert_eq!(a.css, ["assets/main-abc.css", "assets/vendor-123.css"]);
        assert_eq!(a.preload, ["assets/vendor-123.js"]);
        assert_eq!(a.version.len(), 16);
        assert!(resolve_manifest(MANIFEST_JSON.as_bytes(), "src/outro.tsx").unwrap_err().contains("frontend.entry"));
        assert!(resolve_manifest(b"[]", "src/main.tsx").is_err());
        let evil = r#"{"src/main.tsx": {"file": "../../etc/passwd"}}"#;
        assert!(resolve_manifest(evil.as_bytes(), "src/main.tsx").is_err());
    }

    #[test]
    fn build_dir_stays_inside_the_project_and_urls_on_the_same_origin() {
        let root = tempfile::tempdir().unwrap();
        for bad in ["", ".", "..", "./build", "../fora", "/", "/etc", "a/../.."] {
            assert!(confined_build_dir(root.path(), bad).is_err(), "{bad:?}");
        }
        assert!(confined_build_dir(root.path(), "public/build").is_ok());
        assert_eq!(same_origin_url("//mal.test/x?a=1"), "/mal.test/x?a=1");
        assert_eq!(same_origin_url("/\\mal.test"), "/mal.test");
        assert_eq!(same_origin_url("/painel?x=1"), "/painel?x=1");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_build_dir_cannot_escape_the_project() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("build")).unwrap();
        assert!(confined_build_dir(root.path(), "build").is_err());
    }

    #[test]
    fn page_json_cannot_close_the_script_element() {
        let json = serde_json::json!({"x": "</script><script>alert(1)</script><!--"}).to_string();
        let safe = script_json(&json);
        assert!(!safe.contains('<'), "{safe}");
        assert_eq!(serde_json::from_str::<Value>(&safe).unwrap()["x"], "</script><script>alert(1)</script><!--");
    }

    #[test]
    fn attributes_are_escaped() {
        assert_eq!(attr(r#"<a href="x">'&'</a>"#), "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;");
    }

    #[test]
    fn dev_server_origins_and_csp() {
        assert_eq!(dev_origin("http://localhost:5173/").as_deref(), Some("http://localhost:5173"));
        assert!(dev_origin("javascript:alert(1)").is_none());
        assert!(dev_origin("http://a b").is_none());
        assert!(dev_origin("http://x\"onload=").is_none());
        let csp = csp_with_dev_server("default-src 'self'; script-src 'nonce-{nonce}'", "http://localhost:5173");
        assert_eq!(csp, "default-src 'self' http://localhost:5173 ws://localhost:5173; script-src 'nonce-{nonce}'");
        assert_eq!(csp_with_dev_server("script-src 'self'", "http://x"), "script-src 'self'");
    }

    #[test]
    fn props_must_be_an_object() {
        assert!(Page::new("A", serde_json::json!({"a": 1})).props.is_ok());
        assert!(Page::new("A", 3).props.unwrap_err().contains("número"));
        assert!(Page::new("A", vec![1]).props.is_err());
    }

    #[test]
    fn partial_reloads_keep_only_or_drop_props_and_always_errors() {
        let mut props: Map<String, Value> = serde_json::from_str(r#"{"a":1,"b":2,"c":3,"errors":{}}"#).unwrap();
        let p = Partial { component: None, only: Some(["a".to_owned()].into()), except: None };
        p.apply(&mut props);
        assert_eq!(props.keys().collect::<Vec<_>>(), ["a", "errors"]);
        let mut props: Map<String, Value> = serde_json::from_str(r#"{"a":1,"b":2}"#).unwrap();
        Partial { component: None, only: None, except: Some(["a".to_owned()].into()) }.apply(&mut props);
        assert_eq!(props.keys().collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn config_is_validated() {
        let root = Path::new("/nao/existe");
        let ok = |f: &dyn Fn(&mut FrontendSection), env: &str| {
            let mut cfg = FrontendSection::default();
            f(&mut cfg);
            Bridge::from_config(&cfg, root, env, "app").map(|_| ()).map_err(|e| e.to_string())
        };
        assert!(ok(&|_| {}, "production").is_ok(), "kind = none não lê manifest");
        assert!(ok(&|c| c.kind = "vue".into(), "test").unwrap_err().contains("RORS-VIEW-001"));
        assert!(ok(&|c| c.kind = "leptos".into(), "test").unwrap_err().contains("planejado"));
        let dev = |c: &mut FrontendSection| {
            c.kind = "react".into();
            c.dev_server = "http://localhost:5173".into();
        };
        assert!(ok(&dev, "development").is_ok());
        assert!(ok(&dev, "staging").unwrap_err().contains("RORS-VIEW-001"));
        assert!(ok(&|c| c.root_id = "a\"b".into(), "test").is_err());
        assert!(ok(&|c| c.entry = "../x.tsx".into(), "test").is_err());
        let react = |c: &mut FrontendSection| c.kind = "react".into();
        assert!(ok(&react, "test").is_ok(), "ambiente local relê o manifest por página");
        assert!(ok(&react, "production").unwrap_err().contains("RORS-VIEW-002"));
    }
}
