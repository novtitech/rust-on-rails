//! Sessões de navegador e token sincronizado contra CSRF (docs/09 §9.3 e §9.7, ADR 0018).
//!
//! - **Sessão:** o cookie (`__Host-rors_session`) leva um token aleatório de 256 bits; o
//!   armazenamento conhece só o SHA-256 dele, então um vazamento do armazenamento não dá
//!   sessões válidas. A sessão nasce quando a action grava algo (`insert` ou `login`): visitante
//!   que só navega não ocupa o armazenamento. `login` troca o token (contra fixação de sessão).
//! - **CSRF (camada 3):** o segredo fica num cookie `HttpOnly` `__Host-` e uma cópia mascarada
//!   (nova a cada página, contra BREACH) no cookie `XSRF-TOKEN`, que o axios do Inertia devolve
//!   em `X-XSRF-TOKEN`. Requisições que mudam estado e trazem os cookies da aplicação precisam
//!   do token. O prefixo `__Host-` impede que um subdomínio plante o segredo.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::{FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, header};
use axum::response::{IntoResponse, Response};
use rors_core::config::{CsrfSection, SessionSection};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::error::AppError;
use crate::middleware::{Inner, Next};
use crate::security::{SecurityConfigError, invalid, is_local_env};
use crate::vary::append_vary;

/// Maior identificador (`login`) aceito, em bytes.
const MAX_SUBJECT: usize = 256;
/// Maior conjunto de valores da sessão, em bytes de JSON.
const MAX_VALUES: usize = 4 * 1024;
/// Intervalo mínimo entre gravações só para atualizar o último uso.
const TOUCH_INTERVAL: i64 = 60;
/// Bytes do token da sessão e do segredo do CSRF.
const SECRET_LEN: usize = 32;

/// Conteúdo de uma sessão, como o armazenamento o guarda.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SessionData {
    /// Quem está autenticado (`Session::login`), em geral o id do usuário.
    pub subject: Option<String>,
    /// Valores gravados com `Session::insert`.
    pub values: Map<String, Value>,
    /// Criação ou último `login`, em segundos desde 1970.
    pub created_at: i64,
    /// Última requisição, em segundos desde 1970 (atualizado no máximo a cada minuto).
    pub last_seen_at: i64,
}

impl fmt::Debug for SessionData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Identificador e valores podem ser dados pessoais: fora dos logs.
        f.debug_struct("SessionData")
            .field("authenticated", &self.subject.is_some())
            .field("values", &self.values.len())
            .field("created_at", &self.created_at)
            .field("last_seen_at", &self.last_seen_at)
            .finish()
    }
}

impl Default for SessionData {
    /// Sessão vazia, com as datas zeradas (para armazenamentos montarem a partir das colunas).
    fn default() -> Self {
        Self::new(0)
    }
}

impl SessionData {
    fn new(now: i64) -> Self {
        Self { subject: None, values: Map::new(), created_at: now, last_seen_at: now }
    }
}

/// Erro de um armazenamento de sessões.
#[derive(Debug, Clone)]
pub struct SessionStoreError(String);

impl SessionStoreError {
    /// Erro com a descrição `message` (vai para o log, não para a resposta).
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for SessionStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SessionStoreError {}

/// Futuro devolvido pelos métodos de [`SessionStore`].
pub type StoreFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, SessionStoreError>> + Send + 'a>>;

/// Onde as sessões ficam. O padrão é [`MemoryStore`]; registre outro com
/// `.provide::<dyn SessionStore>(Arc::new(..))`. `id` é o SHA-256 do token, em hexadecimal.
///
/// Criar e atualizar são operações separadas: `update` só grava uma sessão que ainda existe,
/// para que uma requisição lenta não traga de volta uma sessão apagada por `logout` ou
/// `revoke_subject` enquanto ela rodava (em SQL, `UPDATE`; no Redis, `SET … XX`).
pub trait SessionStore: fmt::Debug + Send + Sync + 'static {
    /// A sessão `id`, se existir.
    fn load<'a>(&'a self, id: &'a str) -> StoreFuture<'a, Option<SessionData>>;
    /// Cria a sessão `id` (um token novo).
    fn create<'a>(&'a self, id: &'a str, data: &'a SessionData) -> StoreFuture<'a, ()>;
    /// Atualiza a sessão `id` se ela ainda existir; devolve se existia.
    fn update<'a>(&'a self, id: &'a str, data: &'a SessionData) -> StoreFuture<'a, bool>;
    /// Remove a sessão `id` (sem erro se não existir).
    fn delete<'a>(&'a self, id: &'a str) -> StoreFuture<'a, ()>;
    /// Remove todas as sessões de `subject` e devolve quantas eram.
    fn delete_subject<'a>(&'a self, subject: &'a str) -> StoreFuture<'a, u64>;
}

/// Sessões em memória, limitadas a `max_sessions`. Cheio, descarta primeiro as expiradas,
/// depois as anônimas e as usadas há mais tempo. Somem ao reiniciar e não são compartilhadas
/// entre instâncias.
pub struct MemoryStore {
    max_sessions: usize,
    idle: i64,
    max_age: i64,
    sessions: Mutex<HashMap<String, SessionData>>,
}

impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryStore")
            .field("sessions", &self.map().len())
            .field("max_sessions", &self.max_sessions)
            .finish()
    }
}

impl MemoryStore {
    /// Armazenamento para até `max_sessions` sessões (no mínimo 1).
    pub fn new(max_sessions: usize) -> Self {
        Self {
            max_sessions: max_sessions.max(1),
            idle: i64::MAX,
            max_age: i64::MAX,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    /// Com os prazos da aplicação: cheio, descarta primeiro as sessões expiradas.
    pub fn with_timeouts(mut self, idle: Duration, max_age: Duration) -> Self {
        self.idle = i64::try_from(idle.as_secs()).unwrap_or(i64::MAX);
        self.max_age = i64::try_from(max_age.as_secs()).unwrap_or(i64::MAX);
        self
    }

    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, SessionData>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Abre espaço: expiradas, depois um décimo das restantes (anônimas e usadas há mais tempo
    /// primeiro). Descartar em lote dilui o custo da varredura.
    fn evict(&self, map: &mut HashMap<String, SessionData>) {
        let now = now_secs();
        map.retain(|_, s| {
            now.saturating_sub(s.last_seen_at) <= self.idle && now.saturating_sub(s.created_at) <= self.max_age
        });
        if map.len() < self.max_sessions {
            return;
        }
        let mut ranked: Vec<(bool, i64, &String)> =
            map.iter().map(|(k, s)| (s.subject.is_some(), s.last_seen_at, k)).collect();
        let take = (self.max_sessions / 10).clamp(1, ranked.len());
        ranked.select_nth_unstable(take - 1);
        let victims: Vec<String> = ranked.into_iter().take(take).map(|(_, _, k)| k.clone()).collect();
        for key in victims {
            map.remove(&key);
        }
    }
}

impl SessionStore for MemoryStore {
    fn load<'a>(&'a self, id: &'a str) -> StoreFuture<'a, Option<SessionData>> {
        let found = self.map().get(id).cloned();
        Box::pin(async move { Ok(found) })
    }

    fn create<'a>(&'a self, id: &'a str, data: &'a SessionData) -> StoreFuture<'a, ()> {
        let mut map = self.map();
        if map.len() >= self.max_sessions {
            self.evict(&mut map);
        }
        map.insert(id.to_owned(), data.clone());
        Box::pin(async { Ok(()) })
    }

    fn update<'a>(&'a self, id: &'a str, data: &'a SessionData) -> StoreFuture<'a, bool> {
        let existed = match self.map().get_mut(id) {
            Some(slot) => {
                *slot = data.clone();
                true
            }
            None => false,
        };
        Box::pin(async move { Ok(existed) })
    }

    fn delete<'a>(&'a self, id: &'a str) -> StoreFuture<'a, ()> {
        self.map().remove(id);
        Box::pin(async { Ok(()) })
    }

    fn delete_subject<'a>(&'a self, subject: &'a str) -> StoreFuture<'a, u64> {
        let mut map = self.map();
        let before = map.len();
        map.retain(|_, s| s.subject.as_deref() != Some(subject));
        let removed = u64::try_from(before.saturating_sub(map.len())).unwrap_or(u64::MAX);
        Box::pin(async move { Ok(removed) })
    }
}

/// A sessão da requisição: extrator das actions.
///
/// ```ignore
/// #[action(POST "/login", name = "sessions.create")]
/// async fn create(session: Session, ctx: Ctx, Json(form): Json<LoginForm>) -> Result<StatusCode> {
///     // … confere a senha com ctx.passwords() …
///     session.login(user.id.to_string())?;
///     Ok(StatusCode::NO_CONTENT)
/// }
/// ```
#[derive(Clone)]
pub struct Session {
    inner: Arc<Handle>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Nem o token nem os valores aparecem em logs.
        f.debug_struct("Session").field("authenticated", &self.is_authenticated()).finish_non_exhaustive()
    }
}

struct Handle {
    store: Arc<dyn SessionStore>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// Token recebido no cookie, se a sessão carregou.
    token: Option<String>,
    data: Option<SessionData>,
    dirty: bool,
    rotate: bool,
    /// `logout` (ou `revoke_subject` da própria sessão) nesta requisição.
    logged_out: bool,
    /// Token que o `logout` encerrou: é apagado mesmo que a action grave algo depois.
    discard: Option<String>,
    /// O cookie recebido não vale mais (expirado ou desconhecido): apague-o.
    clear_cookie: bool,
    /// Cabeçalhos de que a resposta depende, para o `Vary` (ver [`Session::vary_on`]).
    vary: Vec<HeaderName>,
    /// Se o token contra CSRF está ligado (o [`CsrfField`] só existe com ele).
    csrf_enabled: bool,
    /// O segredo do token desta página: o do cookie ou um novo, criado pelo [`CsrfField`].
    csrf_secret: Option<[u8; SECRET_LEN]>,
    /// O `csrf_secret` foi criado nesta requisição e precisa ir para o cookie.
    csrf_fresh: bool,
}

impl Session {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Quem está autenticado nesta sessão (o que foi passado a [`Session::login`]).
    pub fn subject(&self) -> Option<String> {
        self.state().data.as_ref().and_then(|d| d.subject.clone())
    }

    /// Há alguém autenticado?
    pub fn is_authenticated(&self) -> bool {
        self.state().data.as_ref().is_some_and(|d| d.subject.is_some())
    }

    /// O valor `key`, se existir e tiver o tipo `T`.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let state = self.state();
        let value = state.data.as_ref()?.values.get(key)?.clone();
        serde_json::from_value(value).ok()
    }

    /// Grava `value` em `key` (cria a sessão, se preciso). Guarde só valores pequenos.
    ///
    /// # Errors
    ///
    /// `RORS-AUTH-007` se o valor não serializar ou os valores passarem de 4 KiB.
    pub fn insert(&self, key: &str, value: impl Serialize) -> Result<(), AppError> {
        let value = serde_json::to_value(value).map_err(|_| too_large("o valor não serializa em JSON"))?;
        let mut state = self.state();
        let data = state.data.get_or_insert_with(|| SessionData::new(now_secs()));
        let previous = data.values.insert(key.to_owned(), value);
        if serde_json::to_vec(&data.values).map_or(usize::MAX, |v| v.len()) > MAX_VALUES {
            match previous {
                Some(old) => data.values.insert(key.to_owned(), old),
                None => data.values.remove(key),
            };
            return Err(too_large("os valores da sessão passariam de 4 KiB"));
        }
        state.dirty = true;
        Ok(())
    }

    /// Registra que a resposta depende do cabeçalho `name`: a camada de sessão o acrescenta ao
    /// `Vary` da resposta. Usado por extratores do framework (o `Locale` pelo `Accept-Language`).
    /// Fica na sessão, que já existe em toda requisição da pilha padrão, para não custar uma
    /// alocação a mais nas requisições que não o usam.
    #[doc(hidden)]
    pub fn vary_on(&self, name: HeaderName) {
        let mut state = self.state();
        if state.vary.len() < crate::vary::MAX_NAMES && !state.vary.contains(&name) {
            state.vary.push(name);
        }
    }

    /// Remove `key`.
    pub fn remove(&self, key: &str) {
        let mut state = self.state();
        if state.data.as_mut().and_then(|d| d.values.remove(key)).is_some() {
            state.dirty = true;
        }
    }

    /// Autentica `subject` (em geral o id do usuário). Troca o token da sessão e o segredo do
    /// CSRF, contra fixação de sessão, e reinicia a contagem de `max_age`. Os valores ficam.
    ///
    /// # Errors
    ///
    /// `RORS-AUTH-007` se `subject` for vazio ou passar de 256 bytes.
    pub fn login(&self, subject: impl Into<String>) -> Result<(), AppError> {
        let subject = subject.into();
        if subject.is_empty() || subject.len() > MAX_SUBJECT {
            return Err(too_large("o identificador do login precisa ter de 1 a 256 bytes"));
        }
        let mut state = self.state();
        let now = now_secs();
        let data = state.data.get_or_insert_with(|| SessionData::new(now));
        data.subject = Some(subject.clone());
        data.created_at = now;
        state.dirty = true;
        state.rotate = true;
        rors_core::actor::set(Some(subject));
        Ok(())
    }

    /// Encerra a sessão: apaga do armazenamento, expira o cookie e troca o segredo do CSRF. Um
    /// `insert` depois do `logout` (ex.: uma mensagem "você saiu") cria uma sessão anônima nova,
    /// com outro token.
    pub fn logout(&self) {
        let mut state = self.state();
        if let Some(token) = state.token.take() {
            state.discard = Some(token);
        }
        state.data = None;
        state.dirty = false;
        state.rotate = false;
        state.logged_out = true;
        rors_core::actor::set(None);
    }

    /// Encerra todas as sessões de `subject` (ex.: depois de trocar a senha) e devolve quantas
    /// eram. A sessão desta requisição também termina se for de `subject`.
    ///
    /// # Errors
    ///
    /// `RORS-AUTH-005` se o armazenamento falhar.
    pub async fn revoke_subject(&self, subject: &str) -> Result<u64, AppError> {
        let removed = self.inner.store.delete_subject(subject).await.map_err(|e| store_error(&e))?;
        if self.subject().as_deref() == Some(subject) {
            self.logout();
        }
        Ok(removed)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Session {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts.extensions.get::<Session>().cloned().ok_or_else(|| {
            AppError::internal("A sessão não foi montada para esta rota: ela passa fora da pilha padrão de middleware.")
                .with_code("RORS-AUTH-006")
        })
    }
}

fn too_large(detail: &str) -> AppError {
    AppError::internal(format!("Sessão: {detail}.")).with_code("RORS-AUTH-007")
}

fn store_error(e: &SessionStoreError) -> AppError {
    tracing::error!(code = "RORS-AUTH-005", error = %e, "armazenamento de sessões falhou");
    AppError::service_unavailable("Sessões indisponíveis no momento; tente de novo.").with_code("RORS-AUTH-005")
}

/// Sessões e token contra CSRF validados, prontos para o middleware.
#[derive(Debug, Clone)]
pub(crate) struct Sessions {
    store: Arc<dyn SessionStore>,
    cookie: String,
    secure: bool,
    same_site: &'static str,
    idle: i64,
    max_age: i64,
    csrf: Option<CsrfToken>,
    /// Prazo para ler um formulário à procura do token (o `web.timeout`).
    body_timeout: Duration,
    /// A camada `Tenant` (ADR 0389): roda aqui, depois de a sessão ser carregada, sem uma
    /// camada própria (cada camada custa alocações em toda requisição, ADR 0062).
    tenant: Option<crate::tenant::TenantLayer>,
    /// O limitador, se alguma regra usa `user` sem `tenant` na chave (ADR 0422).
    limiter: Option<Arc<crate::rate_limit::RateLimiter>>,
}

#[derive(Debug, Clone)]
struct CsrfToken {
    cookie: String,
    secret_cookie: String,
    skip: Vec<String>,
}

impl Sessions {
    /// Nome do cookie e se o token contra CSRF (`security.csrf.token`) está ligado.
    pub(crate) fn describe(&self) -> (&str, bool) {
        (&self.cookie, self.csrf.is_some())
    }

    /// Valida `[security.session]` e o token de `[security.csrf]` para o ambiente `env`.
    pub(crate) fn from_config(
        session: &SessionSection,
        csrf: &CsrfSection,
        allow_insecure_csrf: &str,
        env: &str,
        store: Option<Arc<dyn SessionStore>>,
    ) -> Result<Self, SecurityConfigError> {
        let local = is_local_env(env);
        let same_site = match session.same_site.trim().to_ascii_lowercase().as_str() {
            "lax" => "Lax",
            "strict" => "Strict",
            other => {
                return Err(invalid(format!(
                    "`security.session.same_site = \"{other}\"` não é aceito; use `lax` ou `strict` (`none` deixaria o navegador enviar a sessão em requisições de outros sites)"
                )));
            }
        };
        if !session.secure && !local {
            return Err(invalid(format!(
                "`security.session.secure = false` só é aceito em `development` e `test` (ambiente `{env}`): sem `Secure`, o cookie da sessão viaja sem TLS"
            )));
        }
        let names = [
            ("security.session.cookie_name", &session.cookie_name),
            ("security.csrf.cookie_name", &csrf.cookie_name),
            ("security.csrf.secret_cookie_name", &csrf.secret_cookie_name),
        ];
        for (key, name) in names {
            if name.is_empty() || !name.bytes().all(is_cookie_name_byte) {
                return Err(invalid(format!(
                    "`{key} = \"{name}\"` não é um nome de cookie válido (letras, dígitos e `!#$%&'*+-.^_`|~`)"
                )));
            }
            let prefixed = name.starts_with("__Host-") || name.starts_with("__Secure-");
            if prefixed && !session.secure {
                return Err(invalid(format!(
                    "`{key} = \"{name}\"` usa um prefixo que exige `Secure`, mas `security.session.secure = false`; use um nome sem `__Host-`/`__Secure-`"
                )));
            }
        }
        if session.cookie_name == csrf.cookie_name
            || session.cookie_name == csrf.secret_cookie_name
            || csrf.cookie_name == csrf.secret_cookie_name
        {
            return Err(invalid("os cookies da sessão e do CSRF precisam ter nomes diferentes"));
        }
        let secs = |key: &str, d: Duration| -> Result<i64, SecurityConfigError> {
            match i64::try_from(d.as_secs()) {
                Ok(s) if s > 0 => Ok(s),
                _ => Err(invalid(format!("`{key}` precisa ser maior que zero"))),
            }
        };
        let idle = secs("security.session.idle_timeout", session.idle_timeout.as_duration())?;
        let max_age = secs("security.session.max_age", session.max_age.as_duration())?;
        if session.max_memory_sessions == 0 {
            return Err(invalid("`security.session.max_memory_sessions` precisa ser maior que zero"));
        }
        if csrf.enabled && !csrf.token && !local && allow_insecure_csrf.trim().is_empty() {
            return Err(SecurityConfigError {
                code: "RORS-SEC-003",
                message: format!(
                    "`security.csrf.token` está desligado no ambiente `{env}` sem motivo registrado; religue-o ou escreva o motivo em `security.allow_insecure.csrf` num arquivo de configuração versionado"
                ),
            });
        }
        let csrf = (csrf.enabled && csrf.token).then(|| CsrfToken {
            cookie: csrf.cookie_name.clone(),
            secret_cookie: csrf.secret_cookie_name.clone(),
            // Já validados pela camada de segurança.
            skip: csrf.skip.iter().map(|s| s.path.trim_end_matches('/').to_owned()).collect(),
        });
        let store = match (session.store.as_str(), store) {
            // O valor é conferido mesmo com um armazenamento registrado: um erro de digitação não passa.
            ("memory" | "database", Some(store)) => Some(store),
            ("memory", None) => None,
            ("database", None) => {
                return Err(invalid(
                    "`security.session.store = \"database\"` precisa do banco: chame `.database()` no `App::builder()` e crie a tabela com uma migration que use `rors::auth::create_sessions_table`",
                ));
            }
            (other, _) => {
                return Err(invalid(format!(
                    "`security.session.store = \"{other}\"` não existe; use `memory` ou `database`"
                )));
            }
        };
        let store = store.unwrap_or_else(|| {
            Arc::new(
                MemoryStore::new(usize::try_from(session.max_memory_sessions).unwrap_or(usize::MAX))
                    .with_timeouts(session.idle_timeout.as_duration(), session.max_age.as_duration()),
            )
        });
        Ok(Self {
            store,
            cookie: session.cookie_name.clone(),
            secure: session.secure,
            same_site,
            idle,
            max_age,
            csrf,
            body_timeout: Duration::from_secs(30),
            tenant: None,
            limiter: None,
        })
    }

    /// O prazo para ler um formulário à procura do token contra CSRF.
    #[must_use]
    pub(crate) fn with_body_timeout(mut self, timeout: Duration) -> Self {
        self.body_timeout = timeout;
        self
    }

    /// O resolvedor de tenant do app (`.tenant::<T>()`), se houver.
    pub(crate) fn with_tenant(mut self, tenant: Option<crate::tenant::TenantLayer>) -> Self {
        self.tenant = tenant;
        self
    }

    /// O limitador, para as regras com a parte `user` e sem `tenant` (ADR 0422); sem nenhuma, a
    /// camada não o guarda.
    pub(crate) fn with_limiter(mut self, limiter: Option<Arc<crate::rate_limit::RateLimiter>>) -> Self {
        self.limiter = limiter.filter(|l| l.has_rules_in(crate::rate_limit::Phase::Session));
        self
    }

    /// Middleware: carrega a sessão, confere o token contra CSRF, entrega a `Session` à action e
    /// grava as mudanças depois dela.
    pub(crate) async fn handle<S: Inner>(self: Arc<Self>, mut req: Request, next: Next<S>) -> Response {
        let token = cookie(req.headers(), &self.cookie).filter(|t| decode_hex::<SECRET_LEN>(t).is_some());
        let secret = self
            .csrf
            .as_ref()
            .and_then(|c| cookie(req.headers(), &c.secret_cookie))
            .and_then(|s| decode_hex::<SECRET_LEN>(&s));

        if let Some(csrf) = &self.csrf
            && !csrf.exempt(&req, token.is_some(), secret.as_ref())
        {
            let sent = header_token(&req);
            let (sent, rebuilt) = match sent {
                Some(sent) => (Some(sent), req),
                None => match Box::pin(form_token(req, self.body_timeout)).await {
                    Ok(found) => found,
                    Err(response) => return *response,
                },
            };
            req = rebuilt;
            if let Err(response) = verify(sent.as_deref(), secret.as_ref()) {
                return response;
            }
        }

        // O campo dos formulários usa o segredo desta página: o do cookie ou, sem ele, um
        // novo, criado só se a action pedir o campo e gravado no cookie com a página.
        let mut state = State { csrf_enabled: self.csrf.is_some(), csrf_secret: secret, ..State::default() };
        if let Some(token) = token {
            let id = session_id(&token);
            match self.store.load(&id).await {
                Ok(Some(data)) if !self.expired(&data, now_secs()) => {
                    state.token = Some(token);
                    state.data = Some(data);
                }
                Ok(found) => {
                    if found.is_some()
                        && let Err(e) = self.store.delete(&id).await
                    {
                        return store_error(&e).into_response();
                    }
                    state.clear_cookie = true;
                }
                Err(e) => return store_error(&e).into_response(),
            }
        }
        let had_session = state.token.is_some();
        let subject = state.data.as_ref().and_then(|d| d.subject.clone());
        let session = Session { inner: Arc::new(Handle { store: self.store.clone(), state: Mutex::new(state) }) };
        req.extensions_mut().insert(session.clone());
        // As regras por usuário (ADR 0422), com a sessão carregada e antes do tenant e da action.
        if let (Some(limiter), Some(user)) = (&self.limiter, subject.as_deref())
            && let Some(denied) = limiter.check_session(&req, user)
        {
            return denied;
        }
        // Quem faz a requisição, para a auditoria de Records (ADR 0352).
        // O tenant (ADR 0389) é resolvido com a sessão já carregada: o resolvedor lê o usuário.
        let work = async {
            match &self.tenant {
                Some(tenant) => Box::pin(tenant.run(req, next)).await,
                None => next.run(req).await,
            }
        };
        let mut response = rors_core::actor::in_request(subject, work).await;
        let cookies_before = response.headers().get_all(header::SET_COOKIE).iter().count();

        let mut state = std::mem::take(&mut *session.state());
        let (state_fresh, state_secret) = (state.csrf_fresh, state.csrf_secret);
        append_vary(response.headers_mut(), std::mem::take(&mut state.vary));
        let rotated = match self.persist(state, &mut response).await {
            Ok(rotated) => rotated,
            Err(e) => return store_error(&e).into_response(),
        };
        let mut sensitive = response.headers().get_all(header::SET_COOKIE).iter().count() > cookies_before;
        if let Some(csrf) = &self.csrf {
            // O segredo criado pelo campo do formulário, se a página não tinha um.
            let fresh = if state_fresh { state_secret } else { None };
            match self.issue_csrf(csrf, secret, fresh, rotated, &mut response) {
                Ok(new_secret) => sensitive |= new_secret,
                Err(e) => return e.into_response(),
            }
        }
        // O token mascarado sozinho não serve sem o segredo; os demais cookies sim.
        if sensitive {
            // Cookie de sessão ou segredo nunca pode ir para um cache compartilhado.
            response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        }
        if had_session {
            response.headers_mut().append(header::VARY, HeaderValue::from_static("Cookie"));
        }
        response
    }

    /// Entrega o token mascarado nas páginas. O segredo é criado na primeira página e trocado
    /// no login e no logout; devolve se um segredo novo foi gravado.
    fn issue_csrf(
        &self,
        csrf: &CsrfToken,
        secret: Option<[u8; SECRET_LEN]>,
        fresh: Option<[u8; SECRET_LEN]>,
        rotated: bool,
        response: &mut Response,
    ) -> Result<bool, AppError> {
        let page = is_page(response);
        if !page && !rotated {
            return Ok(false);
        }
        let unavailable = || AppError::internal("CSPRNG do sistema indisponível");
        let (secret, new_secret) = match secret {
            Some(s) if !rotated => (s, false),
            _ => {
                // O do campo do formulário vale se a sessão não trocou nesta resposta.
                let s = match fresh {
                    Some(s) if !rotated => s,
                    _ => random_bytes().ok_or_else(unavailable)?,
                };
                self.set_cookie(response, &csrf.secret_cookie, &encode_hex(&s), true);
                (s, true)
            }
        };
        let masked = mask(&secret).ok_or_else(unavailable)?;
        self.set_cookie(response, &csrf.cookie, &masked, false);
        Ok(new_secret)
    }

    fn expired(&self, data: &SessionData, now: i64) -> bool {
        now.saturating_sub(data.last_seen_at) > self.idle || now.saturating_sub(data.created_at) > self.max_age
    }

    /// Grava as mudanças da action; devolve se o token foi trocado (login ou logout), caso em
    /// que o segredo do CSRF também troca.
    async fn persist(&self, state: State, response: &mut Response) -> Result<bool, SessionStoreError> {
        let now = now_secs();
        if let Some(old) = &state.discard {
            self.store.delete(&session_id(old)).await?;
        }
        let expire = state.logged_out || state.clear_cookie;
        let data = match state.data {
            Some(data) if state.dirty || state.token.is_some() => data,
            // Sessão nova só quando algo foi gravado (um `insert` recusado não cria nada).
            _ => {
                if expire {
                    self.expire_cookie(response);
                }
                return Ok(state.logged_out);
            }
        };
        match state.token {
            Some(old) if state.rotate => {
                self.store.delete(&session_id(&old)).await?;
                self.create(data, now, response).await?;
                Ok(true)
            }
            None => {
                self.create(data, now, response).await?;
                Ok(state.rotate || state.logged_out)
            }
            Some(token) => {
                let mut data = data;
                if state.dirty || now.saturating_sub(data.last_seen_at) >= TOUCH_INTERVAL {
                    data.last_seen_at = now;
                    // Apagada enquanto a action rodava (logout ou revogação em outra
                    // requisição): não volta, e o cookie expira.
                    if !self.store.update(&session_id(&token), &data).await? {
                        self.expire_cookie(response);
                    }
                }
                Ok(false)
            }
        }
    }

    async fn create(&self, mut data: SessionData, now: i64, response: &mut Response) -> Result<(), SessionStoreError> {
        let token =
            random_bytes().map(|b| encode_hex(&b)).ok_or_else(|| SessionStoreError::new("CSPRNG indisponível"))?;
        data.last_seen_at = now;
        self.store.create(&session_id(&token), &data).await?;
        self.set_cookie(response, &self.cookie, &token, true);
        Ok(())
    }

    fn set_cookie(&self, response: &mut Response, name: &str, value: &str, http_only: bool) {
        let secure = if self.secure { "; Secure" } else { "" };
        let http_only = if http_only { "; HttpOnly" } else { "" };
        let cookie =
            format!("{name}={value}; Path=/; Max-Age={}; SameSite={}{secure}{http_only}", self.max_age, self.same_site);
        if let Ok(value) = HeaderValue::from_str(&cookie) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }

    fn expire_cookie(&self, response: &mut Response) {
        let secure = if self.secure { "; Secure" } else { "" };
        let cookie = format!("{}=; Path=/; Max-Age=0; SameSite={}{secure}; HttpOnly", self.cookie, self.same_site);
        if let Ok(value) = HeaderValue::from_str(&cookie) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
}

impl CsrfToken {
    /// Se a requisição dispensa o token: leitura, caminho isento ou sem os cookies da
    /// aplicação.
    fn exempt(&self, req: &Request, has_session: bool, secret: Option<&[u8; SECRET_LEN]>) -> bool {
        if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
            return true;
        }
        let path = req.uri().path();
        if self.skip.iter().any(|p| path == p || path.strip_prefix(p.as_str()).is_some_and(|r| r.starts_with('/'))) {
            return true;
        }
        // Sem os cookies da aplicação não há credencial ambiente para um ataque usar.
        !has_session && secret.is_none()
    }
}

/// O token dos cabeçalhos `X-XSRF-TOKEN` ou `X-CSRF-Token`.
fn header_token(req: &Request) -> Option<String> {
    ["x-xsrf-token", "x-csrf-token"]
        .iter()
        .find_map(|h| req.headers().get(*h).and_then(|v| v.to_str().ok()))
        .map(|v| v.trim().to_owned())
}

/// Maior corpo de formulário lido para achar o campo do token: o limite padrão dos
/// extratores do axum, então um formulário que a action aceitaria nunca é cortado aqui.
const MAX_FORM_BODY: usize = 2 * 1024 * 1024;

/// O campo `_csrf_token` de um formulário `application/x-www-form-urlencoded` (ADR 0109),
/// e a requisição com o corpo sem ele: o `Form<T>` da action, com `deny_unknown_fields`, não
/// vê o campo. Outros tipos de corpo passam como vieram, sem token.
async fn form_token(req: Request, timeout: Duration) -> Result<(Option<String>, Request), Box<Response>> {
    let is_form = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/x-www-form-urlencoded"));
    if !is_form {
        return Ok((None, req));
    }
    let (mut parts, body) = req.into_parts();
    let read = tokio::time::timeout(timeout, axum::body::to_bytes(body, MAX_FORM_BODY)).await.map_err(|_| {
        Box::new(
            AppError::service_unavailable(format!(
                "O formulário não chegou em {}; tente de novo.",
                rors_core::HumanDuration(timeout)
            ))
            .into_response(),
        )
    })?;
    let bytes = read.map_err(|_| {
        Box::new(
            AppError::new(
                axum::http::StatusCode::PAYLOAD_TOO_LARGE,
                "RORS-SEC-008",
                "Formulário maior que 2 MiB: envie arquivos com `multipart/form-data` e o token em `X-CSRF-Token`.",
            )
            .into_response(),
        )
    })?;
    let mut token = None;
    let mut kept: Vec<&[u8]> = Vec::new();
    for pair in bytes.split(|b| *b == b'&') {
        match pair.strip_prefix(FORM_FIELD.as_bytes()).and_then(|rest| rest.strip_prefix(b"=")) {
            // O token é hexadecimal: não há o que decodificar.
            Some(value) if token.is_none() => token = std::str::from_utf8(value).ok().map(str::to_owned),
            Some(_) => {}
            None => kept.push(pair),
        }
    }
    let body = kept.join(&b'&');
    parts.headers.insert(header::CONTENT_LENGTH, HeaderValue::from(body.len()));
    Ok((token, Request::from_parts(parts, axum::body::Body::from(body))))
}

/// Confere o token enviado contra o segredo do cookie, em tempo constante.
fn verify(sent: Option<&str>, secret: Option<&[u8; SECRET_LEN]>) -> Result<(), Response> {
    let valid = match (secret, sent) {
        (Some(secret), Some(sent)) => unmask(sent).is_some_and(|s| bool::from(s.ct_eq(secret))),
        _ => false,
    };
    if valid {
        return Ok(());
    }
    Err(AppError::forbidden(
        "Token contra CSRF ausente ou inválido. Envie o valor do cookie `XSRF-TOKEN` no cabeçalho `X-XSRF-TOKEN` (o Inertia faz isso sozinho) ou, num formulário HTML, o campo do extrator `CsrfField`; se a página ficou aberta muito tempo, recarregue-a.",
    )
    .with_code("RORS-SEC-007")
    .into_response())
}

/// Nome do campo do token nos formulários HTML.
const FORM_FIELD: &str = "_csrf_token";

/// O campo oculto com o token contra CSRF, para formulários HTML sem JavaScript (ADR 0109).
///
/// O middleware aceita o token no campo `_csrf_token` de um corpo
/// `application/x-www-form-urlencoded` e o tira do corpo antes da action, então o `Form<T>`
/// com `deny_unknown_fields` não o vê. O token é mascarado e muda a cada página.
///
/// ```
/// use axum::response::Html;
/// use rors_web::CsrfField;
///
/// // Numa action: `#[action(GET "/contato")]`.
/// async fn contato(csrf: CsrfField) -> Html<String> {
///     Html(format!("<form method=\"post\" action=\"/contato\">{}<button>Enviar</button></form>", csrf.hidden_input()))
/// }
/// ```
#[derive(Clone)]
pub struct CsrfField {
    session: Session,
}

impl fmt::Debug for CsrfField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CsrfField").finish_non_exhaustive()
    }
}

impl CsrfField {
    /// Nome do campo (`_csrf_token`).
    pub const NAME: &'static str = FORM_FIELD;

    /// O token mascarado, em hexadecimal; muda a cada chamada, e todos valem.
    ///
    /// # Errors
    ///
    /// `500` se o CSPRNG do sistema estiver indisponível.
    pub fn token(&self) -> Result<String, AppError> {
        let unavailable = || AppError::internal("CSPRNG do sistema indisponível");
        let mut state = self.session.state();
        let secret = match state.csrf_secret {
            Some(secret) => secret,
            None => {
                let fresh = random_bytes().ok_or_else(unavailable)?;
                state.csrf_secret = Some(fresh);
                state.csrf_fresh = true;
                fresh
            }
        };
        drop(state);
        mask(&secret).ok_or_else(unavailable)
    }

    /// `<input type="hidden" name="_csrf_token" value="…">`, pronto para o formulário. Vazio
    /// só se o CSPRNG falhar, caso em que o envio é recusado com `403`.
    pub fn hidden_input(&self) -> String {
        match self.token() {
            Ok(token) => format!("<input type=\"hidden\" name=\"{FORM_FIELD}\" value=\"{token}\">"),
            Err(_) => String::new(),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for CsrfField {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let session = Session::from_request_parts(parts, state).await?;
        if !session.state().csrf_enabled {
            return Err(AppError::internal(
                "token contra CSRF indisponível: `security.csrf.token` está desligado nesta aplicação",
            ));
        }
        Ok(Self { session })
    }
}

/// Uma página para o navegador (HTML ou navegação do Inertia), que leva o token mascarado.
fn is_page(response: &Response) -> bool {
    let headers = response.headers();
    headers.contains_key("x-inertia")
        || headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim_start().get(..9).is_some_and(|m| m.eq_ignore_ascii_case("text/html")))
}

/// O valor do cookie `name` (o primeiro, se houver mais de um).
fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.trim().trim_matches('"').to_owned())
}

fn is_cookie_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

fn session_id(token: &str) -> String {
    encode_hex(&Sha256::digest(token.as_bytes()))
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn random_bytes() -> Option<[u8; SECRET_LEN]> {
    let mut bytes = [0u8; SECRET_LEN];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    // `from_str_radix` aceitaria `+`: só dígitos hexadecimais.
    if text.len() != N * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; N];
    for (slot, pair) in out.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        let pair = std::str::from_utf8(pair).ok()?;
        *slot = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(out)
}

/// `máscara || (máscara XOR segredo)`, em hexadecimal: muda a cada página, o segredo não.
fn mask(secret: &[u8; SECRET_LEN]) -> Option<String> {
    let pad = random_bytes()?;
    let mut out = pad.to_vec();
    out.extend(pad.iter().zip(secret).map(|(p, s)| p ^ s));
    Some(encode_hex(&out))
}

fn unmask(token: &str) -> Option<[u8; SECRET_LEN]> {
    let raw = decode_hex::<{ SECRET_LEN * 2 }>(token)?;
    let (pad, masked) = raw.split_at(SECRET_LEN);
    let mut secret = [0u8; SECRET_LEN];
    for ((out, p), m) in secret.iter_mut().zip(pad).zip(masked) {
        *out = p ^ m;
    }
    Some(secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_recognized_by_content_type_in_any_case() {
        let with_type = |value: &'static str| {
            let mut response = Response::new(axum::body::Body::empty());
            response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(value));
            is_page(&response)
        };
        assert!(with_type("text/html; charset=utf-8"));
        assert!(with_type("  Text/HTML"));
        assert!(!with_type("text/htm"));
        assert!(!with_type("application/json"));
        assert!(!with_type("text/plain"));
        let mut inertia = Response::new(axum::body::Body::empty());
        inertia.headers_mut().insert("x-inertia", HeaderValue::from_static("true"));
        assert!(is_page(&inertia));
    }

    #[test]
    fn masked_tokens_differ_but_unmask_to_the_secret() {
        let secret = random_bytes().unwrap();
        let a = mask(&secret).unwrap();
        let b = mask(&secret).unwrap();
        assert_ne!(a, b, "cada página leva uma máscara nova (BREACH)");
        assert_eq!(unmask(&a), Some(secret));
        assert_eq!(unmask(&b), Some(secret));
        assert_eq!(unmask("zz"), None);
        assert_eq!(unmask(&a[..a.len() - 2]), None);
    }

    #[test]
    fn cookies_are_parsed_from_every_header() {
        let mut headers = HeaderMap::new();
        headers.append(header::COOKIE, HeaderValue::from_static("a=1; __Host-rors_session=abc"));
        headers.append(header::COOKIE, HeaderValue::from_static("XSRF-TOKEN=\"xyz\""));
        assert_eq!(cookie(&headers, "__Host-rors_session").as_deref(), Some("abc"));
        assert_eq!(cookie(&headers, "XSRF-TOKEN").as_deref(), Some("xyz"));
        assert_eq!(cookie(&headers, "rors_session"), None);
    }

    #[tokio::test]
    async fn memory_store_evicts_expired_then_anonymous_then_oldest() {
        let now = now_secs();
        let store = MemoryStore::new(10).with_timeouts(Duration::from_secs(3600), Duration::from_secs(86_400));
        let user = |subject: &str, seen: i64| {
            let mut d = SessionData::new(now);
            d.subject = Some(subject.into());
            d.last_seen_at = seen;
            d
        };
        store.create("velha-expirada", &user("x", now - 7200)).await.unwrap();
        for i in 0..8 {
            store.create(&format!("u{i}"), &user("ana", now - 100 + i)).await.unwrap();
        }
        store.create("anonima-recente", &SessionData::new(now)).await.unwrap();
        // Cheio: sai a expirada (e ainda sobra espaço).
        store.create("nova1", &SessionData::new(now)).await.unwrap();
        assert!(store.load("velha-expirada").await.unwrap().is_none());
        assert!(store.load("u0").await.unwrap().is_some());
        // Cheio de novo, sem expiradas: sai uma anônima antes de qualquer autenticada.
        store.create("nova2", &user("bia", now)).await.unwrap();
        let anonymous_left =
            [store.load("anonima-recente").await.unwrap(), store.load("nova1").await.unwrap()].iter().flatten().count();
        assert_eq!(anonymous_left, 1);
        assert!(store.load("u0").await.unwrap().is_some(), "autenticadas ficam enquanto há anônimas");
        assert_eq!(store.delete_subject("ana").await.unwrap(), 8);
    }

    #[tokio::test]
    async fn login_and_logout_change_the_request_actor() {
        let session = Session {
            inner: Arc::new(Handle { store: Arc::new(MemoryStore::new(10)), state: Mutex::new(State::default()) }),
        };
        let seen = rors_core::actor::in_request(None, async {
            session.login("ana").unwrap();
            let logged_in = rors_core::actor::current();
            session.logout();
            (logged_in, rors_core::actor::current())
        })
        .await;
        assert_eq!(seen, (Some("ana".to_owned()), None), "a auditoria vê o login na mesma requisição (ADR 0352)");
    }

    #[tokio::test]
    async fn update_never_recreates_a_deleted_session() {
        let store = MemoryStore::new(10);
        let data = SessionData::new(now_secs());
        assert!(!store.update("sumiu", &data).await.unwrap());
        assert!(store.load("sumiu").await.unwrap().is_none());
        store.create("existe", &data).await.unwrap();
        assert!(store.update("existe", &data).await.unwrap());
    }

    #[test]
    fn debug_output_hides_subjects_and_values() {
        let mut data = SessionData::new(0);
        data.subject = Some("ana@exemplo.test".into());
        data.values.insert("cpf".into(), Value::from("000.000.000-00"));
        let text = format!("{data:?} {:?}", MemoryStore::new(1));
        assert!(!text.contains("ana@") && !text.contains("000.000"), "{text}");
    }

    #[test]
    fn oversized_values_are_refused_without_creating_a_session() {
        let session = Session {
            inner: Arc::new(Handle { store: Arc::new(MemoryStore::new(1)), state: Mutex::new(State::default()) }),
        };
        let err = session.insert("grande", "x".repeat(5000)).unwrap_err();
        assert_eq!(err.code(), "RORS-AUTH-007");
        let state = session.state();
        assert!(!state.dirty, "um insert recusado não marca a sessão para gravar");
        drop(state);
        assert!(session.login("a".repeat(257)).is_err());
        assert!(session.login("").is_err());
    }

    #[test]
    fn insecure_cookie_settings_are_refused() {
        let csrf = CsrfSection::default();
        let check =
            |session: &SessionSection, env: &str| Sessions::from_config(session, &csrf, "", env, None).map(|_| ());
        let mut session = SessionSection::default();
        assert!(check(&session, "production").is_ok());
        session.same_site = "none".into();
        assert!(check(&session, "development").unwrap_err().to_string().contains("same_site"));
        session = SessionSection::default();
        session.secure = false;
        assert!(check(&session, "production").unwrap_err().to_string().contains("secure = false"));
        // Sem `Secure`, o prefixo `__Host-` é recusado pelo navegador: falha no boot.
        assert!(check(&session, "development").unwrap_err().to_string().contains("__Host-"));
        let mut csrf_off = CsrfSection::default();
        csrf_off.token = false;
        let err = Sessions::from_config(&SessionSection::default(), &csrf_off, "", "production", None).unwrap_err();
        assert!(err.to_string().contains("RORS-SEC-003"), "{err}");
        assert!(Sessions::from_config(&SessionSection::default(), &csrf_off, "gateway", "production", None).is_ok());
        let mut stored = SessionSection::default();
        stored.store = "redis".into();
        assert!(check(&stored, "development").unwrap_err().to_string().contains("memory` ou `database"));
        stored.store = "database".into();
        assert!(check(&stored, "development").unwrap_err().to_string().contains(".database()"));
        let custom: Arc<dyn SessionStore> = Arc::new(MemoryStore::new(1));
        assert!(
            Sessions::from_config(&stored, &csrf, "", "development", Some(custom.clone())).is_ok(),
            "o registrado vale"
        );
        stored.store = "Database".into();
        let err = Sessions::from_config(&stored, &csrf, "", "development", Some(custom)).unwrap_err();
        assert!(err.to_string().contains("memory` ou `database"), "valor errado não passa calado: {err}");
    }
}
