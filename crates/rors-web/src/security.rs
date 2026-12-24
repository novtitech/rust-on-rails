//! Proteções HTTP padrão (docs/09, ADR 0012): CSRF por Fetch Metadata e `Origin`, e cabeçalhos
//! de segurança com CSP por nonce.
//!
//! A configuração é validada no boot ([`Security::from_config`]): uma isenção sem motivo, uma
//! origem malformada ou uma proteção desligada em produção sem justificativa impedem a subida.

use crate::deprecation::Deprecations;
use axum::extract::{FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, header};
use axum::response::{IntoResponse, Response};
use rors_core::config::{Config, SecuritySection, Source};

use crate::error::AppError;
use crate::middleware::{Inner, Next};

/// Nonce da Content-Security-Policy desta requisição.
///
/// Use-o em `<script nonce="…">` e `<style nonce="…">`. A CSP padrão só executa scripts com
/// esse nonce; o valor é aleatório (128 bits, CSPRNG do sistema) e muda a cada requisição.
///
/// ```
/// use axum::response::Html;
/// use rors_web::CspNonce;
///
/// // Numa action: `#[action(GET "/painel")]`.
/// async fn painel(nonce: CspNonce) -> Html<String> {
///     Html(format!("<script nonce=\"{}\">iniciar()</script>", nonce.as_str()))
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CspNonce([u8; NONCE_LEN]);

/// Caracteres do nonce: 128 bits em hexadecimal.
const NONCE_LEN: usize = 32;

impl CspNonce {
    /// O nonce, em hexadecimal (pronto para um atributo `nonce`).
    pub fn as_str(&self) -> &str {
        // Só `new_nonce` o cria, com dígitos hexadecimais em ASCII.
        std::str::from_utf8(&self.0).unwrap_or_default()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for CspNonce {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts.extensions.get::<CspNonce>().cloned().ok_or_else(|| {
            AppError::internal("nonce de CSP indisponível: `security.headers` está desligado nesta aplicação")
        })
    }
}

/// Erro de configuração de `[security]`, com o código estável.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SecurityConfigError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl std::fmt::Display for SecurityConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

pub(crate) fn invalid(message: impl Into<String>) -> SecurityConfigError {
    SecurityConfigError { code: "RORS-SEC-004", message: message.into() }
}

/// Proteções validadas, prontas para o middleware.
#[derive(Debug, Clone)]
pub(crate) struct Security {
    csrf: Option<Csrf>,
    headers: Option<Headers>,
    /// `None` enquanto `security.cors.origins` estiver vazio (ADR 0143).
    cors: Option<Cors>,
    /// `[[web.deprecations]]` (ADR 0164): aqui porque esta camada já decora toda resposta,
    /// inclusive as de erro e as do limite.
    deprecations: Deprecations,
}

/// CORS validado (ADR 0143).
#[derive(Debug, Clone)]
struct Cors {
    /// `*`: qualquer origem (só sem credenciais).
    any: bool,
    /// `scheme://host[:porta]` em minúsculas.
    origins: Vec<String>,
    /// Prefixos sem a `/` final; vazio cobre tudo.
    paths: Vec<String>,
    methods: Vec<Method>,
    methods_value: HeaderValue,
    /// Em minúsculas.
    headers: Vec<String>,
    headers_value: HeaderValue,
    /// `Access-Control-Expose-Headers`, se houver cabeçalhos expostos.
    expose_value: Option<HeaderValue>,
    credentials: bool,
    max_age: HeaderValue,
}

#[derive(Debug, Clone)]
struct Csrf {
    /// `scheme://host[:porta]` em minúsculas.
    trusted: Vec<String>,
    skip: Vec<String>,
}

#[derive(Debug, Clone)]
struct Headers {
    /// Partes da CSP separadas em `{nonce}`; `None` = sem CSP.
    csp: Option<Vec<String>>,
    hsts: Option<HeaderValue>,
    referrer_policy: Option<HeaderValue>,
    permissions_policy: Option<HeaderValue>,
    coep: Option<HeaderValue>,
}

/// Ambientes de desenvolvimento local. Em qualquer outro (`production`, `staging`, `prod`, um
/// nome com erro de digitação…), desligar uma proteção exige motivo e o HSTS é enviado: o
/// framework falha fechado quando não reconhece o ambiente.
pub(crate) fn is_local_env(env: &str) -> bool {
    matches!(env, "development" | "test")
}

/// Ignora motivos de `security.allow_insecure.*` vindos de variáveis de ambiente: o motivo
/// precisa estar num arquivo versionado (docs/17 §17.6), não no ambiente do processo. Devolve os
/// avisos (`RORS-SEC-003`) das chaves ignoradas.
pub(crate) fn reasons_from_versioned_sources(cfg: &mut SecuritySection, config: &Config) -> Vec<String> {
    let allow = &mut cfg.allow_insecure;
    let mut ignored = Vec::new();
    for (name, field) in [
        ("csrf", &mut allow.csrf),
        ("headers", &mut allow.headers),
        ("csp", &mut allow.csp),
        ("rate_limit", &mut allow.rate_limit),
    ] {
        let key = format!("security.allow_insecure.{name}");
        if let Some(layer) = config.origins(&key).last()
            && let Source::Env(var) = &layer.source
        {
            field.clear();
            ignored.push(format!(
                "`{key}` veio da variável {var} e foi ignorado: o motivo precisa estar num arquivo de configuração versionado"
            ));
        }
    }
    ignored
}

/// Nonce de exemplo usado para validar a CSP no boot.
const SAMPLE_NONCE: &str = "00000000000000000000000000000000";

/// Como a proteção contra CSRF trata uma rota (`explain action`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CsrfCheck {
    /// `security.csrf.enabled = false`.
    Disabled,
    /// `GET`, `HEAD` e `OPTIONS` passam.
    SafeMethod,
    /// O path está em `security.csrf.skip` (o prefixo que casou).
    Skipped(String),
    /// Conferida (`Sec-Fetch-Site`/`Origin`).
    Checked,
}

impl Security {
    /// Como o CSRF trata `method` em `path` (o modelo da rota, como `/products/{id}`).
    pub(crate) fn csrf_for(&self, method: &Method, path: &str) -> CsrfCheck {
        let Some(csrf) = &self.csrf else {
            return CsrfCheck::Disabled;
        };
        if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
            return CsrfCheck::SafeMethod;
        }
        match csrf.skip.iter().find(|p| path == *p || path.strip_prefix(p.as_str()).is_some_and(|r| r.starts_with('/')))
        {
            Some(prefix) => CsrfCheck::Skipped(prefix.clone()),
            None => CsrfCheck::Checked,
        }
    }

    /// Os prefixos depreciados de `[[web.deprecations]]` (ADR 0164).
    pub(crate) fn with_deprecations(mut self, deprecations: Deprecations) -> Self {
        self.deprecations = deprecations;
        self
    }

    /// Se os cabeçalhos de segurança e a CSP estão ligados: `(cabeçalhos, csp)`.
    pub(crate) fn headers_on(&self) -> (bool, bool) {
        (self.headers.is_some(), self.headers.as_ref().is_some_and(|h| h.csp.is_some()))
    }

    /// Valida `[security]` para o ambiente `env`.
    pub(crate) fn from_config(cfg: &SecuritySection, env: &str) -> Result<Self, SecurityConfigError> {
        let strict = !is_local_env(env);
        // A mesma regra do `rors check security` (ADR 0188). O `RORS-SEC-006` só sai com a faixa
        // das senhas válida; fora dela, o `RORS-SEC-004` abaixo vale em todo ambiente.
        if let Some(issue) = cfg.strict_issue(env) {
            return Err(SecurityConfigError { code: issue.code, message: issue.message });
        }
        cfg.password.check_range().map_err(invalid)?;

        let mut trusted = Vec::new();
        for origin in &cfg.csrf.trusted_origins {
            trusted.push(normalize_origin(origin).ok_or_else(|| {
                invalid(format!(
                    "`security.csrf.trusted_origins`: `{origin}` não é uma origem; use `https://host[:porta]`, sem path"
                ))
            })?);
        }
        let mut skip = Vec::new();
        for s in &cfg.csrf.skip {
            if !s.path.starts_with('/') || s.path.chars().any(char::is_control) {
                return Err(invalid(format!("`security.csrf.skip`: o path `{}` precisa começar com `/`", s.path)));
            }
            if s.reason.trim().is_empty() {
                return Err(invalid(format!(
                    "`security.csrf.skip`: a isenção de `{}` precisa de `reason` explicando por que é segura",
                    s.path
                )));
            }
            let path = s.path.trim_end_matches('/');
            // `/` isentaria a aplicação inteira: isso é desligar o CSRF, que tem chave própria.
            if path.is_empty() {
                return Err(invalid(
                    "`security.csrf.skip`: o path `/` isentaria a aplicação inteira; use `security.csrf.enabled = false` (que exige motivo fora de development e test)",
                ));
            }
            skip.push(path.to_owned());
        }
        let cors = Cors::from_config(&cfg.cors, &trusted)?;
        let csrf = cfg.csrf.enabled.then_some(Csrf { trusted, skip });

        let headers = if cfg.headers.enabled {
            let value = |key: &str, raw: &str| -> Result<Option<HeaderValue>, SecurityConfigError> {
                let raw = raw.trim();
                if raw.is_empty() {
                    return Ok(None);
                }
                HeaderValue::from_str(raw)
                    .map(Some)
                    .map_err(|_| invalid(format!("`security.headers.{key}` não é um valor de cabeçalho válido")))
            };
            let csp = cfg.headers.csp.trim();
            if cfg.headers.trusted_types && csp.is_empty() {
                return Err(invalid(
                    "`security.headers.trusted_types = true` exige a CSP: preencha `security.headers.csp` ou desligue os Trusted Types",
                ));
            }
            let csp = if cfg.headers.trusted_types && !csp.contains("require-trusted-types-for") {
                format!("{}; require-trusted-types-for 'script'", csp.trim_end_matches(';').trim_end())
            } else {
                csp.to_owned()
            };
            let csp = csp.as_str();
            let csp = if csp.is_empty() {
                None
            } else {
                value("csp", &csp.replace("{nonce}", SAMPLE_NONCE))?;
                Some(csp.split("{nonce}").map(str::to_owned).collect())
            };
            Some(Headers {
                csp,
                // Validado em todo ambiente (falha no CI, não no deploy); enviado fora dos locais.
                hsts: value("hsts", &cfg.headers.hsts)?.filter(|_| strict),
                referrer_policy: value("referrer_policy", &cfg.headers.referrer_policy)?,
                permissions_policy: value("permissions_policy", &cfg.headers.permissions_policy)?,
                coep: coep(&cfg.headers.coep)?,
            })
        } else {
            None
        };
        Ok(Self { csrf, headers, cors, deprecations: Deprecations::default() })
    }

    /// Registra no boot cada proteção desligada com motivo fora dos ambientes locais: um aviso
    /// `RORS-SEC-003` no alvo `rors.audit` (o log de auditoria, docs/17 §17.6), com os campos
    /// `event = "security.insecure"`, `env`, `protection` (`csrf`, `csrf.token`, `headers`, `csp`
    /// ou `rate_limit`) e `reason`.
    pub(crate) fn audit_insecure(cfg: &SecuritySection, env: &str) {
        for (protection, note) in Self::insecure_entries(cfg, env) {
            let reason = note.split_once(": ").map_or("", |(_, r)| r);
            tracing::warn!(
                target: "rors.audit",
                code = "RORS-SEC-003",
                event = "security.insecure",
                env,
                protection,
                reason,
                "proteção desligada em produção ({note})"
            );
        }
    }

    /// Registra no boot, fora de `development` e `test`, cada destino de webhook enviado com
    /// `allow_private_networks` (ADR 0429): `RORS-HOOK-005` no alvo `rors.audit`, com os campos
    /// `event = "webhooks.private_networks"`, `env` e `destination`. A URL não entra no registro.
    pub(crate) fn audit_outgoing_webhooks(
        destinations: &std::collections::BTreeMap<String, rors_core::config::OutgoingWebhookSection>,
        env: &str,
    ) {
        if is_local_env(env) {
            return;
        }
        for (destination, _) in destinations.iter().filter(|(_, d)| d.allow_private_networks) {
            tracing::warn!(
                target: "rors.audit",
                code = "RORS-HOOK-005",
                event = "webhooks.private_networks",
                env,
                destination = destination.as_str(),
                "webhook enviado aceita redes privadas em produção (`outgoing_webhooks.{destination}.allow_private_networks`)"
            );
        }
    }

    /// Proteções desligadas com motivo fora dos ambientes locais, para o aviso no boot.
    #[cfg(test)]
    pub(crate) fn insecure_notes(cfg: &SecuritySection, env: &str) -> Vec<String> {
        Self::insecure_entries(cfg, env).into_iter().map(|(_, note)| note).collect()
    }

    /// `(proteção, texto)` de cada proteção desligada com motivo fora dos ambientes locais.
    fn insecure_entries(cfg: &SecuritySection, env: &str) -> Vec<(&'static str, String)> {
        if is_local_env(env) {
            return Vec::new();
        }
        let allow = &cfg.allow_insecure;
        let mut notes = Vec::new();
        if !cfg.csrf.enabled {
            notes.push(("csrf", format!("security.csrf desligado: {}", allow.csrf.trim())));
        } else if !cfg.csrf.token {
            notes.push(("csrf.token", format!("security.csrf.token desligado: {}", allow.csrf.trim())));
        }
        if !cfg.headers.enabled {
            notes.push(("headers", format!("security.headers desligado: {}", allow.headers.trim())));
        } else if cfg.headers.csp.trim().is_empty() {
            notes.push(("csp", format!("CSP desligada: {}", allow.csp.trim())));
        }
        if !cfg.rate_limit.enabled || cfg.rate_limit.rules.is_empty() {
            notes.push(("rate_limit", format!("security.rate_limit desligado: {}", allow.rate_limit.trim())));
        }
        notes
    }

    /// Middleware: recusa CSRF, gera o nonce e aplica os cabeçalhos à resposta.
    pub(crate) async fn handle<S: Inner>(self: std::sync::Arc<Self>, mut req: Request, next: Next<S>) -> Response {
        // CORS (ADR 0143): `None` sem `origins` ou fora dos paths cobertos.
        let cors = self.cors.as_ref().filter(|c| c.covers(req.uri().path())).map(|c| (c, c.allowed(req.headers())));
        if let Some((cors, allowed)) = &cors
            && *req.method() == Method::OPTIONS
            && req.headers().contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
        {
            let mut response = cors.preflight(allowed.as_ref(), req.headers());
            if let Some(headers) = &self.headers {
                headers.apply(response.headers_mut(), "");
            }
            return response;
        }
        // Só com regras: a pilha padrão não copia o path.
        let deprecated_path = (!self.deprecations.is_empty()).then(|| req.uri().path().to_owned());
        let nonce = match &self.headers {
            Some(_) => match new_nonce() {
                Some(n) => Some(n),
                // Sem aleatoriedade do sistema não há nonce seguro: falha fechado.
                None => {
                    return AppError::internal("CSPRNG do sistema indisponível para o nonce da CSP").into_response();
                }
            },
            None => None,
        };
        let mut response = match &self.csrf {
            Some(csrf)
                if !csrf.allows(
                    req.method(),
                    req.uri().path(),
                    req.uri().authority().map(|a| a.as_str()),
                    req.headers(),
                ) =>
            {
                AppError::forbidden(
                "Requisição de outra origem recusada (proteção contra CSRF). Envie-a a partir da própria aplicação ou, se a origem é confiável, configure `security.csrf.trusted_origins`.",
            )
            .with_code("RORS-SEC-002")
            .into_response()
            }
            _ => {
                if let Some(n) = nonce {
                    // `Copy`: o nonce vive no próprio valor, sem `Arc` (ADR 0372).
                    req.extensions_mut().insert(n);
                }
                next.run(req).await
            }
        };
        if let (Some(headers), Some(nonce)) = (&self.headers, nonce) {
            headers.apply(response.headers_mut(), nonce.as_str());
        }
        if let Some((cors, allowed)) = cors {
            cors.decorate(response.headers_mut(), allowed);
        }
        if let Some(path) = deprecated_path {
            self.deprecations.apply(&path, response.headers_mut());
        }
        // O SSE (ADR 0293): um proxy não segura os eventos.
        crate::sse::mark_unbuffered(response.headers_mut());
        response
    }
}

impl Cors {
    fn from_config(
        cfg: &rors_core::config::CorsSection,
        trusted: &[String],
    ) -> Result<Option<Self>, SecurityConfigError> {
        if cfg.origins.is_empty() {
            return Ok(None);
        }
        let any = cfg.origins.iter().any(|o| o.trim() == "*");
        if any && cfg.origins.len() > 1 {
            return Err(invalid("`security.cors.origins`: `*` vale sozinho; liste as origens ou use só `[\"*\"]`"));
        }
        if any && cfg.credentials {
            return Err(invalid(
                "`security.cors.origins = [\"*\"]` com `security.cors.credentials = true` deixaria qualquer site ler respostas com os cookies do usuário; liste as origens confiáveis",
            ));
        }
        let mut origins = Vec::new();
        if !any {
            for origin in &cfg.origins {
                let normalized = normalize_origin(origin).ok_or_else(|| {
                    invalid(format!(
                        "`security.cors.origins`: `{origin}` não é uma origem; use `https://host[:porta]`, sem path"
                    ))
                })?;
                if cfg.credentials && !trusted.contains(&normalized) {
                    return Err(invalid(format!(
                        "`security.cors.credentials = true`: a origem `{normalized}` precisa estar também em `security.csrf.trusted_origins`, senão as escritas dela com cookies são recusadas pelo CSRF"
                    )));
                }
                origins.push(normalized);
            }
        }
        let mut paths = Vec::new();
        for p in &cfg.paths {
            if !p.starts_with('/') || !p.is_ascii() || p.chars().any(char::is_control) {
                return Err(invalid(format!("`security.cors.paths`: `{p}` precisa começar com `/` e ter só ASCII")));
            }
            paths.push(p.trim_end_matches('/').to_owned());
        }
        let mut methods = Vec::new();
        for m in &cfg.methods {
            let method = Method::from_bytes(m.trim().to_ascii_uppercase().as_bytes())
                .map_err(|_| invalid(format!("`security.cors.methods`: método `{m}` inválido")))?;
            if !methods.contains(&method) {
                methods.push(method);
            }
        }
        let mut headers = Vec::new();
        for h in &cfg.headers {
            let name = HeaderName::from_bytes(h.trim().to_ascii_lowercase().as_bytes())
                .map_err(|_| invalid(format!("`security.cors.headers`: cabeçalho `{h}` inválido")))?;
            headers.push(name.as_str().to_owned());
        }
        let mut expose = Vec::new();
        for h in &cfg.expose_headers {
            let trimmed = h.trim();
            // `*` só vale sem credenciais e esconde o que fica exposto; `Set-Cookie` o navegador
            // nunca entrega ao JavaScript. Os dois indicam uma configuração mal entendida.
            if trimmed == "*" {
                return Err(invalid(
                    "`security.cors.expose_headers`: `*` não é aceito; liste os cabeçalhos que o frontend lê",
                ));
            }
            let name = HeaderName::from_bytes(trimmed.to_ascii_lowercase().as_bytes())
                .map_err(|_| invalid(format!("`security.cors.expose_headers`: cabeçalho `{h}` inválido")))?;
            if matches!(name.as_str(), "set-cookie" | "set-cookie2") {
                return Err(invalid(
                    "`security.cors.expose_headers`: o navegador nunca expõe `set-cookie` ao JavaScript; tire-o da lista",
                ));
            }
            if !expose.contains(&name) {
                expose.push(name);
            }
        }
        let max_age = cfg.max_age.as_duration().as_secs();
        if max_age > 86_400 {
            return Err(invalid("`security.cors.max_age` precisa ser no máximo `24h`"));
        }
        let joined = |items: Vec<&str>| {
            HeaderValue::from_str(&items.join(", ")).map_err(|_| invalid("`security.cors`: lista inválida"))
        };
        Ok(Some(Self {
            any,
            origins,
            methods_value: joined(methods.iter().map(Method::as_str).collect())?,
            methods,
            headers_value: joined(headers.iter().map(String::as_str).collect())?,
            headers,
            expose_value: if expose.is_empty() {
                None
            } else {
                Some(joined(expose.iter().map(HeaderName::as_str).collect())?)
            },
            paths,
            credentials: cfg.credentials,
            max_age: HeaderValue::from(max_age),
        }))
    }

    fn covers(&self, path: &str) -> bool {
        self.paths
            .iter()
            .any(|p| p.is_empty() || path == p || path.strip_prefix(p.as_str()).is_some_and(|r| r.starts_with('/')))
    }

    /// O valor de `Access-Control-Allow-Origin` para o `Origin` da requisição, se ele é aceito.
    fn allowed(&self, headers: &HeaderMap) -> Option<HeaderValue> {
        let origin = headers.get(header::ORIGIN)?;
        if self.any {
            return Some(HeaderValue::from_static("*"));
        }
        let normalized = normalize_origin(origin.to_str().ok()?)?;
        self.origins.contains(&normalized).then(|| origin.clone())
    }

    /// Resposta do preflight: `204`, com as permissões só se a origem, o método e os cabeçalhos
    /// pedidos são aceitos. Sem elas, o navegador bloqueia a requisição.
    fn preflight(&self, allowed: Option<&HeaderValue>, req: &HeaderMap) -> Response {
        let mut response = axum::http::StatusCode::NO_CONTENT.into_response();
        let out = response.headers_mut();
        out.insert(
            header::VARY,
            HeaderValue::from_static("Origin, Access-Control-Request-Method, Access-Control-Request-Headers"),
        );
        let method_ok = req
            .get(header::ACCESS_CONTROL_REQUEST_METHOD)
            .and_then(|v| Method::from_bytes(v.as_bytes()).ok())
            .is_some_and(|m| self.methods.contains(&m));
        let headers_ok =
            req.get(header::ACCESS_CONTROL_REQUEST_HEADERS).and_then(|v| v.to_str().ok()).is_none_or(|list| {
                list.split(',')
                    .map(|h| h.trim().to_ascii_lowercase())
                    .filter(|h| !h.is_empty())
                    .all(|h| self.headers.contains(&h))
            });
        if let (Some(origin), true, true) = (allowed, method_ok, headers_ok) {
            out.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
            out.insert(header::ACCESS_CONTROL_ALLOW_METHODS, self.methods_value.clone());
            out.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, self.headers_value.clone());
            out.insert(header::ACCESS_CONTROL_MAX_AGE, self.max_age.clone());
            if self.credentials {
                out.insert(header::ACCESS_CONTROL_ALLOW_CREDENTIALS, HeaderValue::from_static("true"));
            }
        }
        response
    }

    /// Resposta comum num path coberto: `Vary: Origin` sempre e, para a origem aceita, a
    /// permissão e os cabeçalhos expostos.
    fn decorate(&self, out: &mut HeaderMap, allowed: Option<HeaderValue>) {
        out.append(header::VARY, HeaderValue::from_static("Origin"));
        if let Some(origin) = allowed {
            out.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
            if let Some(expose) = &self.expose_value {
                out.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, expose.clone());
            }
            if self.credentials {
                out.insert(header::ACCESS_CONTROL_ALLOW_CREDENTIALS, HeaderValue::from_static("true"));
            }
        }
    }
}

impl Csrf {
    /// A requisição pode seguir? Segue o `CrossOriginProtection` do Go 1.25: `GET`, `HEAD` e
    /// `OPTIONS` passam; depois valem as origens confiáveis, `Sec-Fetch-Site` e, na falta dele,
    /// `Origin` comparado com o host da requisição (`Host` ou `:authority`). Sem nenhum dos dois,
    /// não é um navegador. Além do Go: isenções por path e `Authorization: Bearer` **sem**
    /// `Cookie` (sem credencial ambiente não há CSRF; com cookie, a verificação continua).
    fn allows(&self, method: &Method, path: &str, authority: Option<&str>, headers: &HeaderMap) -> bool {
        if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
            return true;
        }
        if self.skip.iter().any(|p| path == p || path.strip_prefix(p.as_str()).is_some_and(|r| r.starts_with('/'))) {
            return true;
        }
        let text = |name: HeaderName| headers.get(name).and_then(|v| v.to_str().ok()).map(str::trim);
        let bearer =
            text(header::AUTHORIZATION).is_some_and(|v| v.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("bearer ")));
        if bearer && !headers.contains_key(header::COOKIE) {
            return true;
        }
        let origin = text(header::ORIGIN);
        if origin.and_then(normalize_origin).is_some_and(|o| self.trusted.contains(&o)) {
            return true;
        }
        match text(HeaderName::from_static("sec-fetch-site")) {
            Some(site) => site.eq_ignore_ascii_case("same-origin") || site.eq_ignore_ascii_case("none"),
            None => match origin {
                None => true,
                Some(origin) => {
                    let host = text(header::HOST).or(authority);
                    origin_host(origin).zip(host).is_some_and(|(o, h)| o.eq_ignore_ascii_case(h))
                }
            },
        }
    }
}

/// `security.headers.coep`: vazio desliga; só `require-corp` e `credentialless` são aceitos.
fn coep(raw: &str) -> Result<Option<HeaderValue>, SecurityConfigError> {
    match raw.trim() {
        "" => Ok(None),
        "require-corp" => Ok(Some(HeaderValue::from_static("require-corp"))),
        "credentialless" => Ok(Some(HeaderValue::from_static("credentialless"))),
        other => Err(invalid(format!(
            "`security.headers.coep = \"{}\"` é inválido; use `require-corp`, `credentialless` ou vazio para desligar",
            other.escape_debug()
        ))),
    }
}

impl Headers {
    fn apply(&self, headers: &mut HeaderMap, nonce: &str) {
        let mut set = |name: HeaderName, value: HeaderValue| {
            // O que a action definiu prevalece.
            headers.entry(name).or_insert(value);
        };
        // O `join` reserva o tamanho exato, e o `Bytes` assume o texto sem copiar (ADR 0062).
        if let Some(parts) = &self.csp
            && let Ok(v) = HeaderValue::from_maybe_shared(axum::body::Bytes::from(parts.join(nonce)))
        {
            set(header::CONTENT_SECURITY_POLICY, v);
        }
        set(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
        set(HeaderName::from_static("cross-origin-opener-policy"), HeaderValue::from_static("same-origin"));
        if let Some(v) = &self.referrer_policy {
            set(header::REFERRER_POLICY, v.clone());
        }
        if let Some(v) = &self.permissions_policy {
            set(HeaderName::from_static("permissions-policy"), v.clone());
        }
        if let Some(v) = &self.coep {
            set(HeaderName::from_static("cross-origin-embedder-policy"), v.clone());
        }
        if let Some(v) = &self.hsts {
            set(header::STRICT_TRANSPORT_SECURITY, v.clone());
        }
    }
}

/// `scheme://host[:porta]` em minúsculas, ou `None` se não for uma origem.
fn normalize_origin(origin: &str) -> Option<String> {
    let origin = origin.trim().to_ascii_lowercase();
    let (scheme, rest) = origin.split_once("://")?;
    let valid_host = !rest.is_empty()
        && rest.chars().all(|c| c.is_ascii_alphanumeric() || "-.:[]".contains(c))
        && !rest.starts_with(':');
    (matches!(scheme, "http" | "https") && valid_host).then_some(origin)
}

/// `host[:porta]` de uma origem.
fn origin_host(origin: &str) -> Option<&str> {
    origin.split_once("://").map(|(_, rest)| rest).filter(|h| !h.is_empty() && !h.contains('/'))
}

/// 128 bits do CSPRNG do sistema, em hexadecimal e no próprio valor, sem alocar (ADR 0372).
fn new_nonce() -> Option<CspNonce> {
    let digit = |n: u8| char::from_digit(u32::from(n), 16).and_then(|c| u8::try_from(c).ok()).unwrap_or(b'0');
    let mut bytes = [0u8; NONCE_LEN / 2];
    getrandom::fill(&mut bytes).ok()?;
    let mut hex = [0u8; NONCE_LEN];
    for (pair, b) in hex.as_chunks_mut::<2>().0.iter_mut().zip(bytes) {
        *pair = [digit(b >> 4), digit(b & 0xf)];
    }
    Some(CspNonce(hex))
}

/// `RORS-SEC-001`: actions que mudam estado, recebem a sessão por cookie (`Session` ou
/// `CsrfField`) e ficam sob uma isenção de `[[security.csrf.skip]]`. Uma isenção é para quem
/// não usa credencial ambiente (webhook assinado, API por token); com a sessão, ela abriria a
/// action para CSRF. Com a proteção desligada, quem decide é o `RORS-SEC-003`.
pub(crate) fn csrf_exemption_problems(
    csrf: &rors_core::config::CsrfSection,
    actions: &[&'static crate::action::ActionDef],
) -> Vec<crate::action::RouteProblem> {
    if !csrf.enabled {
        return Vec::new();
    }
    let mut problems = Vec::new();
    for def in actions.iter().filter(|d| d.kind() == crate::action::ActionKind::Command && d.api.cookies) {
        if let Some(skip) = csrf.skip.iter().find(|s| skip_covers(&s.path, def.path)) {
            problems.push(crate::action::RouteProblem {
                code: "RORS-SEC-001",
                message: format!(
                    "a action `{}` ({} {}) recebe a sessão por cookie e muda estado, mas `{}` está em \
                     `[[security.csrf.skip]]` (\"{}\"): sem a proteção, outro site pode usá-la com o cookie \
                     de quem está logado. Tire a sessão da action (use `BearerToken` ou a assinatura do \
                     webhook) ou estreite a isenção para não cobrir este path",
                    def.name,
                    def.method.as_str(),
                    def.path,
                    skip.path,
                    skip.reason,
                ),
            });
        }
    }
    problems
}

/// Se a isenção `skip` (um path literal, que cobre os de baixo) vale para alguma requisição
/// da rota `template`: cada segmento de `skip` é igual ao da rota ou cai num parâmetro dela.
fn skip_covers(skip: &str, template: &str) -> bool {
    let mut route = template.trim_matches('/').split('/');
    for want in skip.trim_matches('/').split('/').filter(|s| !s.is_empty()) {
        match route.next() {
            Some(seg) if seg.starts_with("{*") => return true,
            Some(seg) if seg == want || (seg.starts_with('{') && seg.ends_with('}')) => {}
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exemption_covers_routes_below_it_and_route_parameters() {
        assert!(skip_covers("/webhooks", "/webhooks"));
        assert!(skip_covers("/webhooks", "/webhooks/{provider}"));
        assert!(skip_covers("/webhooks/", "/webhooks/stripe"));
        assert!(skip_covers("/acme/orders", "/{tenant}/orders"));
        assert!(skip_covers("/files/a/b", "/files/{*rest}"));
        assert!(!skip_covers("/webhooks", "/webhooks-novos"));
        assert!(!skip_covers("/webhooks/stripe", "/webhooks"));
        assert!(!skip_covers("/conta", "/produtos/{id}"));
    }
    use rors_core::config::CsrfSkip;

    impl Csrf {
        fn allows_h(&self, method: &Method, path: &str, headers: &HeaderMap) -> bool {
            self.allows(method, path, None, headers)
        }
    }

    fn csrf(trusted: &[&str], skip: &[&str]) -> Csrf {
        Csrf {
            trusted: trusted.iter().map(|s| normalize_origin(s).unwrap()).collect(),
            skip: skip.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (k, v) in pairs {
            map.insert(HeaderName::from_static(k), HeaderValue::from_str(v).unwrap());
        }
        map
    }

    #[test]
    fn csrf_follows_fetch_metadata_then_origin() {
        let c = csrf(&["https://admin.exemplo.com"], &["/webhooks"]);
        let post = Method::POST;
        let host = ("host", "loja.exemplo.com");
        assert!(c.allows_h(&Method::GET, "/", &headers(&[("sec-fetch-site", "cross-site")])), "GET é seguro");
        assert!(c.allows_h(&post, "/", &headers(&[("sec-fetch-site", "same-origin")])));
        assert!(c.allows_h(&post, "/", &headers(&[("sec-fetch-site", "none")])), "digitado na barra");
        assert!(!c.allows_h(&post, "/", &headers(&[("sec-fetch-site", "cross-site")])));
        assert!(!c.allows_h(&post, "/", &headers(&[("sec-fetch-site", "same-site")])), "subdomínio não é confiável");
        assert!(!c.allows_h(&Method::DELETE, "/x", &headers(&[("sec-fetch-site", "cross-site")])));
        // Sem Fetch Metadata: Origin x Host.
        assert!(c.allows_h(&post, "/", &headers(&[host, ("origin", "https://loja.exemplo.com")])));
        assert!(!c.allows_h(&post, "/", &headers(&[host, ("origin", "https://mal.exemplo")])));
        assert!(!c.allows_h(&post, "/", &headers(&[host, ("origin", "null")])));
        assert!(c.allows_h(&post, "/", &headers(&[host])), "sem Origin: cliente que não é navegador");
        // Exceções.
        let cross = ("sec-fetch-site", "cross-site");
        assert!(c.allows_h(&post, "/", &headers(&[cross, ("origin", "https://ADMIN.exemplo.com")])));
        assert!(c.allows_h(&post, "/webhooks/stripe", &headers(&[cross])));
        assert!(c.allows_h(&post, "/webhooks", &headers(&[cross])));
        assert!(!c.allows_h(&post, "/webhooks-falsos", &headers(&[cross])), "prefixo só por segmento");
        assert!(c.allows_h(&post, "/api", &headers(&[cross, ("authorization", "Bearer abc")])));
        assert!(!c.allows_h(&post, "/api", &headers(&[cross, ("authorization", "Basic abc")])));
        let with_cookie = headers(&[cross, ("authorization", "Bearer x"), ("cookie", "sid=vitima")]);
        assert!(!c.allows_h(&post, "/api", &with_cookie), "Bearer com cookie continua verificado");
        assert!(!c.allows_h(&Method::TRACE, "/", &headers(&[cross])), "só GET, HEAD e OPTIONS são seguros");
        // HTTP/2: sem `Host`, vale o `:authority`.
        let origin_only = headers(&[("origin", "http://loja.test")]);
        assert!(c.allows(&post, "/", Some("loja.test"), &origin_only));
        assert!(!c.allows(&post, "/", Some("mal.test"), &origin_only));
    }

    fn section() -> SecuritySection {
        SecuritySection::default()
    }

    #[test]
    fn production_refuses_disabled_protections_without_a_reason() {
        let mut cfg = section();
        cfg.csrf.enabled = false;
        assert!(Security::from_config(&cfg, "development").is_ok(), "em desenvolvimento é permitido");
        assert_eq!(Security::from_config(&cfg, "production").unwrap_err().code, "RORS-SEC-003");
        for env in ["staging", "prod", "Production", "producao"] {
            assert_eq!(Security::from_config(&cfg, env).unwrap_err().code, "RORS-SEC-003", "{env}: falha fechado");
        }
        cfg.allow_insecure.csrf = "API só com Bearer, atrás do gateway".into();
        assert!(Security::from_config(&cfg, "production").is_ok());
        assert_eq!(Security::insecure_notes(&cfg, "production").len(), 1);

        // Só o token desligado (com motivo) também aparece no aviso do boot.
        let mut cfg = section();
        cfg.csrf.token = false;
        cfg.allow_insecure.csrf = "formulários legados, migração em andamento".into();
        let notes = Security::insecure_notes(&cfg, "production");
        assert!(notes.iter().any(|n| n.starts_with("security.csrf.token desligado")), "{notes:?}");

        let mut cfg = section();
        cfg.headers.csp = String::new();
        assert_eq!(Security::from_config(&cfg, "production").unwrap_err().code, "RORS-SEC-003");
        let mut cfg = section();
        cfg.headers.enabled = false;
        assert_eq!(Security::from_config(&cfg, "production").unwrap_err().code, "RORS-SEC-003");
    }

    /// Escritor em memória para conferir o que foi registrado.
    #[derive(Clone, Default)]
    struct Captured(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn disabled_protections_are_recorded_in_the_audit_log_at_boot() {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber =
            tracing_subscriber::fmt().with_writer(move || writer.clone()).with_ansi(false).with_target(true).finish();
        let mut cfg = section();
        cfg.csrf.enabled = false;
        cfg.allow_insecure.csrf = "API só com Bearer".into();
        tracing::subscriber::with_default(subscriber, || {
            Security::audit_insecure(&cfg, "production");
            Security::audit_insecure(&cfg, "development");
        });
        let text = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
        assert_eq!(text.lines().count(), 1, "só fora dos ambientes locais: {text}");
        for expected in [
            "rors.audit",
            "code=\"RORS-SEC-003\"",
            "event=\"security.insecure\"",
            "env=\"production\"",
            "protection=\"csrf\"",
            "reason=\"API só com Bearer\"",
        ] {
            assert!(text.contains(expected), "falta {expected}: {text}");
        }
    }

    #[test]
    fn a_webhook_destination_open_to_private_networks_is_recorded_in_the_audit_log_at_boot() {
        use rors_core::config::OutgoingWebhookSection;

        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber =
            tracing_subscriber::fmt().with_writer(move || writer.clone()).with_ansi(false).with_target(true).finish();
        let mut open = OutgoingWebhookSection::default();
        open.url = "https://interno.exemplo.com/hooks/t0k3n".into();
        open.allow_private_networks = true;
        let closed = OutgoingWebhookSection::default();
        let destinations: std::collections::BTreeMap<String, OutgoingWebhookSection> =
            [("interno".to_owned(), open), ("parceiro".to_owned(), closed)].into_iter().collect();
        tracing::subscriber::with_default(subscriber, || {
            Security::audit_outgoing_webhooks(&destinations, "production");
            Security::audit_outgoing_webhooks(&destinations, "test");
        });
        let text = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
        assert_eq!(text.lines().count(), 1, "só o destino aberto, só fora dos ambientes locais: {text}");
        for expected in [
            "rors.audit",
            "code=\"RORS-HOOK-005\"",
            "event=\"webhooks.private_networks\"",
            "env=\"production\"",
            "destination=\"interno\"",
        ] {
            assert!(text.contains(expected), "falta {expected}: {text}");
        }
        assert!(!text.contains("t0k3n"), "a URL não entra no registro: {text}");
    }

    #[test]
    fn weak_password_parameters_are_refused_outside_local_envs() {
        let mut cfg = section();
        cfg.password.memory_kib = 64;
        cfg.password.iterations = 1;
        assert!(Security::from_config(&cfg, "test").is_ok(), "testes rápidos");
        assert_eq!(Security::from_config(&cfg, "production").unwrap_err().code, "RORS-SEC-006");
        assert_eq!(Security::from_config(&cfg, "staging").unwrap_err().code, "RORS-SEC-006");
        cfg.password.parallelism = 0;
        assert_eq!(Security::from_config(&cfg, "test").unwrap_err().code, "RORS-SEC-004", "faixa vale sempre");
    }

    #[test]
    fn invalid_security_config_is_refused_at_boot() {
        let mut cfg = section();
        cfg.csrf.skip.push(CsrfSkip::new("/webhooks", " "));
        assert_eq!(Security::from_config(&cfg, "test").unwrap_err().code, "RORS-SEC-004");
        for path in ["webhooks", "/", "//"] {
            let mut cfg = section();
            cfg.csrf.skip.push(CsrfSkip::new(path, "HMAC"));
            assert_eq!(Security::from_config(&cfg, "production").unwrap_err().code, "RORS-SEC-004", "{path}");
        }
        let mut cfg = section();
        cfg.headers.hsts = "max-age=1\nX-Injetado: 1".into();
        assert_eq!(
            Security::from_config(&cfg, "development").unwrap_err().code,
            "RORS-SEC-004",
            "HSTS validado sempre"
        );
        for origin in ["admin.exemplo.com", "https://", "ftp://x", "https://x/path", "*"] {
            let mut cfg = section();
            cfg.csrf.trusted_origins.push(origin.into());
            assert_eq!(Security::from_config(&cfg, "test").unwrap_err().code, "RORS-SEC-004", "{origin}");
        }
        let mut cfg = section();
        cfg.headers.csp = "default-src 'self'
X-Injetado: 1"
            .into();
        assert_eq!(Security::from_config(&cfg, "test").unwrap_err().code, "RORS-SEC-004");
    }

    #[test]
    fn headers_carry_the_nonce_and_hsts_only_in_production() {
        let dev = Security::from_config(&section(), "development").unwrap().headers.unwrap();
        let mut map = HeaderMap::new();
        let nonce = new_nonce().unwrap();
        dev.apply(&mut map, nonce.as_str());
        let csp = map.get(header::CONTENT_SECURITY_POLICY).unwrap().to_str().unwrap();
        assert!(csp.contains(&format!("'nonce-{}'", nonce.as_str())) && !csp.contains("unsafe-inline"), "{csp}");
        assert_eq!(map.get(header::X_CONTENT_TYPE_OPTIONS).unwrap(), "nosniff");
        assert!(map.get(header::STRICT_TRANSPORT_SECURITY).is_none());
        let staging = Security::from_config(&section(), "staging").unwrap().headers.unwrap();
        assert!(staging.hsts.is_some(), "HSTS fora dos ambientes locais");
        let prod = Security::from_config(&section(), "production").unwrap().headers.unwrap();
        let mut map = headers(&[("content-security-policy", "default-src 'none'")]);
        prod.apply(&mut map, new_nonce().unwrap().as_str());
        assert!(map.get(header::STRICT_TRANSPORT_SECURITY).is_some());
        assert_eq!(map.get(header::CONTENT_SECURITY_POLICY).unwrap(), "default-src 'none'", "a da action prevalece");
    }

    #[test]
    fn reasons_from_env_vars_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("rors.toml"),
            "[security.allow_insecure]\nheaders = \"CDN aplica os cabeçalhos\"\n",
        )
        .unwrap();
        let config = rors_core::ConfigLoader::new(dir.path())
            .env("production")
            .env_vars([("RORS__SECURITY__CSRF__ENABLED", "false"), ("RORS__SECURITY__ALLOW_INSECURE__CSRF", "x")])
            .load()
            .unwrap();
        let mut cfg = config.framework().security.clone();
        let warnings = reasons_from_versioned_sources(&mut cfg, &config);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(cfg.allow_insecure.csrf.is_empty());
        assert_eq!(cfg.allow_insecure.headers, "CDN aplica os cabeçalhos", "do arquivo vale");
        assert_eq!(Security::from_config(&cfg, "production").unwrap_err().code, "RORS-SEC-003");
    }

    #[test]
    fn nonces_are_random_hex() {
        let (a, b) = (new_nonce().unwrap(), new_nonce().unwrap());
        let (a, b) = (a.as_str(), b.as_str());
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_digit() || matches!(c, 'a'..='f')));
        assert_ne!(a, b);
    }
}
