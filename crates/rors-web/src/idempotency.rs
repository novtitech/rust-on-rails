//! `Idempotency-Key` em `POST` e `PATCH` (ADR 0167).
//!
//! A primeira requisição com uma chave executa e a resposta fica guardada; a repetição, do
//! mesmo cliente e com o mesmo corpo, recebe a resposta guardada sem executar a action de novo.
//! Vive na camada do prazo, sem camada própria: requisições sem o cabeçalho não pagam nada.
//!
//! Com um [`IdempotencyStore`] (ADR 0202), as chaves e as respostas ficam nele, compartilhadas
//! entre instâncias; sem ele, em memória, por processo.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes, HttpBody as _};
use axum::extract::{FromRequestParts, OptionalFromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rors_core::config::IdempotencySection;
use sha2::{Digest, Sha256};

use crate::error::AppError;
use crate::idempotency_store::{Claim, IdempotencyStore, StoredResponse};

const HEADER: &str = "idempotency-key";
/// Maior corpo de requisição aceito com a chave, e maior resposta guardada.
pub(crate) const MAX_BODY: usize = 1024 * 1024;
/// Soma das respostas guardadas, por processo.
pub(crate) const MAX_STORED_BYTES: usize = 64 * 1024 * 1024;

/// O armazenamento das respostas, em memória.
#[derive(Debug)]
pub(crate) struct Idempotency {
    ttl: Duration,
    max_keys: usize,
    /// Nome do cookie da sessão: a chave vale por cliente, e não só pelo texto.
    session_cookie: String,
    store: Mutex<Store>,
    /// O armazenamento compartilhado, quando há (ADR 0202); senão, o `store` em memória.
    shared: Option<Arc<dyn IdempotencyStore>>,
    /// Quanto vale a reserva de uma execução no armazenamento compartilhado.
    lease: Duration,
}

#[derive(Debug, Default)]
struct Store {
    entries: HashMap<[u8; 32], Entry>,
    bytes: usize,
}

#[derive(Debug)]
struct Entry {
    /// Hash do corpo da primeira requisição.
    request: [u8; 32],
    expires: Instant,
    state: State,
}

#[derive(Debug)]
enum State {
    Running,
    Done(Stored),
}

#[derive(Debug, Clone)]
struct Stored {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
}

/// O que fazer com a requisição.
pub(crate) enum Begin {
    /// Executa; com o bilhete, a resposta é guardada no fim.
    Run(Request, Option<Ticket>),
    /// Responde sem executar: a resposta guardada ou a recusa.
    Respond(Response),
}

impl Idempotency {
    pub(crate) fn from_config(
        section: &IdempotencySection,
        session_cookie: &str,
        shared: Option<Arc<dyn IdempotencyStore>>,
        lease: Duration,
    ) -> Option<Arc<Self>> {
        section.enabled.then(|| {
            Arc::new(Self {
                ttl: section.ttl.as_duration(),
                max_keys: section.max_keys,
                session_cookie: session_cookie.to_owned(),
                store: Mutex::new(Store::default()),
                shared,
                lease,
            })
        })
    }

    /// Se a requisição usa a chave: `POST` ou `PATCH` com o cabeçalho.
    pub(crate) fn applies(req: &Request) -> bool {
        matches!(*req.method(), Method::POST | Method::PATCH) && req.headers().contains_key(HEADER)
    }

    pub(crate) async fn begin(self: &Arc<Self>, req: Request) -> Begin {
        let Some(key) = req.headers().get(HEADER).and_then(|v| v.to_str().ok()).filter(|k| valid_key(k)) else {
            return Begin::Respond(
                AppError::bad_request(
                    "`Idempotency-Key` precisa ter de 16 a 255 caracteres ASCII visíveis; use um UUID novo por operação.",
                )
                .into_response(),
            );
        };
        let scope = self.scope(&req, key);
        let (parts, body) = req.into_parts();
        let Ok(bytes) = axum::body::to_bytes(body, MAX_BODY).await else {
            return Begin::Respond(
                AppError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "RORS-WEB-413",
                    format!("Com `Idempotency-Key`, o corpo da requisição vai até {} KiB.", MAX_BODY / 1024),
                )
                .into_response(),
            );
        };
        let request: [u8; 32] = Sha256::digest(&bytes).into();
        let req = Request::from_parts(parts, Body::from(bytes));
        if let Some(shared) = &self.shared {
            return self.begin_shared(shared, req, scope, &request).await;
        }
        let now = Instant::now();
        let mut store = self.store.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = store.entries.get(&scope).filter(|e| e.expires > now) {
            if entry.request != request {
                return Begin::Respond(mismatch());
            }
            return Begin::Respond(match &entry.state {
                State::Running => running(),
                State::Done(stored) => replay(stored),
            });
        }
        if store.entries.len() >= self.max_keys {
            store.purge(now);
        }
        if store.entries.len() >= self.max_keys {
            tracing::warn!(target: "rors.idempotency", max_keys = self.max_keys, "armazenamento cheio: a resposta não será guardada");
            return Begin::Run(req, None);
        }
        store.remove(&scope);
        store.entries.insert(scope, Entry { request, expires: now + self.ttl, state: State::Running });
        drop(store);
        Begin::Run(req, Some(Ticket { owner: Arc::clone(self), scope, finished: false }))
    }

    /// A reserva no armazenamento compartilhado. Uma falha dele é `503`: executar sem a
    /// reserva poderia repetir a operação que a chave existe para evitar.
    async fn begin_shared(
        self: &Arc<Self>,
        shared: &Arc<dyn IdempotencyStore>,
        req: Request,
        scope: [u8; 32],
        request: &[u8; 32],
    ) -> Begin {
        match shared.claim(&hex(&scope), &hex(request), self.lease).await {
            Ok(Claim::Claimed) => Begin::Run(req, Some(Ticket { owner: Arc::clone(self), scope, finished: false })),
            Ok(Claim::Running) => Begin::Respond(running()),
            Ok(Claim::Mismatch) => Begin::Respond(mismatch()),
            Ok(Claim::Done(stored)) => Begin::Respond(replay_shared(&stored)),
            Err(e) => {
                tracing::error!(target: "rors.idempotency", code = "RORS-WEB-009", error = %e, "armazenamento da idempotência indisponível");
                Begin::Respond(
                    AppError::service_unavailable(
                        "Não foi possível conferir a `Idempotency-Key` agora; repita a requisição com a mesma chave em instantes.",
                    )
                    .with_code("RORS-WEB-009")
                    .into_response(),
                )
            }
        }
    }

    /// Hash de método, caminho, chave e credenciais do cliente (o `Authorization` e o cookie de
    /// sessão): a mesma chave de outro cliente é outra entrada, e nunca devolve a resposta dele.
    fn scope(&self, req: &Request, key: &str) -> [u8; 32] {
        let mut hash = Sha256::new();
        let mut part = |bytes: &[u8]| {
            hash.update((bytes.len() as u64).to_be_bytes());
            hash.update(bytes);
        };
        part(req.method().as_str().as_bytes());
        part(req.uri().path_and_query().map_or("", |p| p.as_str()).as_bytes());
        part(key.as_bytes());
        part(req.headers().get(header::AUTHORIZATION).map_or(&[][..], HeaderValue::as_bytes));
        part(session_cookie(req.headers(), &self.session_cookie).unwrap_or_default().as_bytes());
        hash.finalize().into()
    }
}

impl Store {
    fn purge(&mut self, now: Instant) {
        let expired: Vec<[u8; 32]> = self.entries.iter().filter(|(_, e)| e.expires <= now).map(|(k, _)| *k).collect();
        for key in expired {
            self.remove(&key);
        }
    }

    fn remove(&mut self, scope: &[u8; 32]) {
        if let Some(Entry { state: State::Done(stored), .. }) = self.entries.remove(scope) {
            self.bytes = self.bytes.saturating_sub(stored.body.len());
        }
    }
}

/// A entrada em andamento de uma requisição. Se a requisição não termina (prazo estourado,
/// pânico), a entrada sai no `Drop`, e uma nova tentativa executa de novo.
pub(crate) struct Ticket {
    owner: Arc<Idempotency>,
    scope: [u8; 32],
    finished: bool,
}

impl Ticket {
    /// Guarda a resposta (status abaixo de 500, corpo até [`MAX_BODY`]) e a devolve. Um `5xx`
    /// não é guardado: a repetição executa de novo.
    pub(crate) async fn finish(mut self, response: Response) -> Response {
        let storable = !response.status().is_server_error()
            && response.body().size_hint().exact().is_some_and(|len| len <= MAX_BODY as u64);
        if !storable {
            return response;
        }
        let (parts, body) = response.into_parts();
        let Ok(bytes) = axum::body::to_bytes(body, MAX_BODY).await else {
            return AppError::internal("corpo da resposta ilegível ao guardar a idempotência").into_response();
        };
        let mut headers = parts.headers.clone();
        // A repetição não renova nem troca a sessão de ninguém.
        headers.remove(header::SET_COOKIE);
        if let Some(shared) = self.owner.shared.clone() {
            let stored = StoredResponse {
                status: parts.status.as_u16(),
                headers: headers
                    .iter()
                    .map(|(name, value)| (name.as_str().to_owned(), value.as_bytes().to_vec()))
                    .collect(),
                body: bytes.to_vec(),
            };
            // A action já executou: sem guardar, a chave fica reservada até o fim do `lease`, e
            // a repetição recebe `409` em vez de executar de novo logo em seguida.
            if let Err(e) = shared.complete(&hex(&self.scope), &stored, self.owner.ttl).await {
                tracing::error!(target: "rors.idempotency", code = "RORS-WEB-009", error = %e, "a resposta não foi guardada no armazenamento da idempotência");
            }
            self.finished = true;
            return Response::from_parts(parts, Body::from(bytes));
        }
        let stored = Stored { status: parts.status, headers, body: bytes.clone() };
        let mut store = self.owner.store.lock().unwrap_or_else(PoisonError::into_inner);
        if store.bytes.saturating_add(bytes.len()) > MAX_STORED_BYTES {
            store.purge(Instant::now());
        }
        if store.bytes.saturating_add(bytes.len()) <= MAX_STORED_BYTES
            && let Some(entry) = store.entries.get_mut(&self.scope)
        {
            entry.state = State::Done(stored);
            store.bytes = store.bytes.saturating_add(bytes.len());
            self.finished = true;
        } else {
            tracing::warn!(target: "rors.idempotency", "armazenamento cheio: a resposta não foi guardada");
        }
        drop(store);
        Response::from_parts(parts, Body::from(bytes))
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        if let Some(shared) = self.owner.shared.clone() {
            // O `Drop` não espera: a liberação roda numa task. Sem runtime (fora do servidor),
            // a reserva vence sozinha no fim do `lease`.
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                let scope = hex(&self.scope);
                runtime.spawn(async move {
                    if let Err(e) = shared.release(&scope).await {
                        tracing::warn!(target: "rors.idempotency", error = %e, "a chave não foi liberada; ela vence no fim do prazo da execução");
                    }
                });
            }
            return;
        }
        {
            let mut store = self.owner.store.lock().unwrap_or_else(PoisonError::into_inner);
            if matches!(store.entries.get(&self.scope), Some(Entry { state: State::Running, .. })) {
                store.entries.remove(&self.scope);
            }
        }
    }
}

fn running() -> Response {
    AppError::new(
        StatusCode::CONFLICT,
        "RORS-WEB-006",
        "A primeira requisição com esta `Idempotency-Key` ainda está em andamento; tente de novo em instantes.",
    )
    .into_response()
}

fn mismatch() -> Response {
    AppError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "RORS-WEB-007",
        "Esta `Idempotency-Key` já foi usada com outro corpo; gere uma chave nova para outra operação.",
    )
    .into_response()
}

fn hex(bytes: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(64), |mut out, b| {
        // Escrever numa `String` não falha.
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// A resposta guardada no armazenamento compartilhado. Um cabeçalho que não é mais válido
/// (gravado à mão, por outra versão) fica de fora; um status inválido é `500`.
fn replay_shared(stored: &StoredResponse) -> Response {
    let Ok(status) = StatusCode::from_u16(stored.status) else {
        return AppError::internal("status inválido no armazenamento da idempotência").into_response();
    };
    let mut headers = HeaderMap::new();
    for (name, value) in &stored.headers {
        if let (Ok(name), Ok(value)) = (header::HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_bytes(value))
        {
            headers.append(name, value);
        }
    }
    replay(&Stored { status, headers, body: Bytes::from(stored.body.clone()) })
}

fn replay(stored: &Stored) -> Response {
    let mut response = Response::new(Body::from(stored.body.clone()));
    *response.status_mut() = stored.status;
    *response.headers_mut() = stored.headers.clone();
    response.headers_mut().insert("idempotent-replayed", HeaderValue::from_static("true"));
    response
}

/// De 16 a 255 caracteres ASCII visíveis: uma chave curta demais seria fácil de adivinhar.
fn valid_key(key: &str) -> bool {
    (16..=255).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic())
}

/// O valor do cookie `name` nos cabeçalhos `Cookie`.
fn session_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(k, v)| (k == name).then_some(v))
}

/// A `Idempotency-Key` da requisição, para a action que exige uma (ADR 0174).
///
/// Como extrator obrigatório, sem o cabeçalho a resposta é `428` (`RORS-WEB-008`): a action que
/// cobra um cartão ou envia um pedido a um parceiro recusa o cliente que não pode repetir com
/// segurança. Com `Option<IdempotencyKey>`, o cabeçalho é opcional. Uma chave fora do formato
/// (de 16 a 255 caracteres ASCII visíveis) é `400` nos dois casos.
///
/// Com `web.idempotency` ligado, a repetição de um `POST` ou `PATCH` já recebe a resposta guardada
/// sem chegar à action; a chave serve para repassá-la adiante (ao gateway de pagamento, a um
/// job). Com ele desligado, a action recebe a chave e a deduplicação fica por conta dela.
///
/// ```ignore
/// #[action(POST "/pagamentos", name = "payments.create")]
/// pub async fn create(key: IdempotencyKey, ctx: Ctx, Json(input): Json<NewPayment>) -> Result<Created<Payment>> {
///     let payment = ctx.get::<Gateway>().charge(&input, key.as_str()).await?;
///     Ok(Created::new(payment))
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    /// A chave, como o cliente a enviou.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn read(parts: &Parts) -> Result<Option<Self>, AppError> {
        let Some(value) = parts.headers.get(HEADER) else {
            return Ok(None);
        };
        value.to_str().ok().filter(|k| valid_key(k)).map(|k| Some(Self(k.to_owned()))).ok_or_else(|| {
            AppError::bad_request(
                "`Idempotency-Key` precisa ter de 16 a 255 caracteres ASCII visíveis; use um UUID novo por operação.",
            )
        })
    }
}

impl<S: Send + Sync> FromRequestParts<S> for IdempotencyKey {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Self::read(parts)?.ok_or_else(|| {
            AppError::new(
                StatusCode::PRECONDITION_REQUIRED,
                "RORS-WEB-008",
                "Envie o cabeçalho `Idempotency-Key` com um UUID novo por operação; repita a mesma chave só ao repetir a mesma requisição.",
            )
        })
    }
}

impl<S: Send + Sync> OptionalFromRequestParts<S> for IdempotencyKey {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Option<Self>, Self::Rejection> {
        Self::read(parts)
    }
}

impl std::fmt::Display for IdempotencyKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::IdempotencyStoreError;

    fn store(max_keys: usize) -> Arc<Idempotency> {
        let section = IdempotencySection { max_keys, ..IdempotencySection::default() };
        Idempotency::from_config(&section, "__Host-rors_session", None, Duration::from_secs(60)).unwrap()
    }

    fn post(key: &str, body: &str, cookie: Option<&str>) -> Request {
        let mut req = Request::post("/pedidos").header(HEADER, key);
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        req.body(Body::from(body.to_owned())).unwrap()
    }

    const KEY: &str = "0b3f6a52-7a1e-4c55-9f5e-3f8a1d2b9c10";

    async fn run(store: &Arc<Idempotency>, req: Request, status: StatusCode, body: &str) -> Response {
        match store.begin(req).await {
            Begin::Respond(r) => r,
            Begin::Run(_, ticket) => {
                let mut response = Response::new(Body::from(body.to_owned()));
                *response.status_mut() = status;
                response.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_static("s=1"));
                match ticket {
                    Some(t) => t.finish(response).await,
                    None => response,
                }
            }
        }
    }

    #[tokio::test]
    async fn a_repeated_request_gets_the_stored_response_without_running_again() {
        let s = store(10);
        let first = run(&s, post(KEY, "{\"qtd\":1}", None), StatusCode::CREATED, "pedido 1").await;
        assert_eq!(first.status(), StatusCode::CREATED);
        assert!(first.headers().get("idempotent-replayed").is_none());
        let again = run(&s, post(KEY, "{\"qtd\":1}", None), StatusCode::CREATED, "pedido 2").await;
        assert_eq!(again.status(), StatusCode::CREATED);
        assert_eq!(again.headers()["idempotent-replayed"], "true");
        assert!(again.headers().get(header::SET_COOKIE).is_none(), "a repetição não traz cookies");
        let body = axum::body::to_bytes(again.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"pedido 1", "a resposta da primeira, não uma execução nova");
    }

    #[tokio::test]
    async fn another_body_another_client_and_server_errors_do_not_replay() {
        let s = store(10);
        run(&s, post(KEY, "a", None), StatusCode::CREATED, "1").await;
        let other = run(&s, post(KEY, "b", None), StatusCode::CREATED, "2").await;
        assert_eq!(other.status(), StatusCode::UNPROCESSABLE_ENTITY);
        // Outro cliente (outra sessão), mesma chave: executa à parte.
        let session = run(&s, post(KEY, "a", Some("__Host-rors_session=abc")), StatusCode::CREATED, "3").await;
        assert!(session.headers().get("idempotent-replayed").is_none());
        // Um 5xx não fica guardado: a nova tentativa executa.
        let key = "1111111111111111-erro";
        run(&s, post(key, "x", None), StatusCode::INTERNAL_SERVER_ERROR, "falhou").await;
        let retry = run(&s, post(key, "x", None), StatusCode::CREATED, "ok").await;
        assert_eq!(retry.status(), StatusCode::CREATED);
        assert!(retry.headers().get("idempotent-replayed").is_none());
    }

    #[tokio::test]
    async fn a_request_still_running_is_a_conflict_and_a_dropped_one_frees_the_key() {
        let s = store(10);
        let Begin::Run(_, Some(ticket)) = s.begin(post(KEY, "a", None)).await else { panic!("executa") };
        let Begin::Respond(busy) = s.begin(post(KEY, "a", None)).await else { panic!("409") };
        assert_eq!(busy.status(), StatusCode::CONFLICT);
        drop(ticket); // prazo estourado ou pânico: a chave fica livre
        assert!(matches!(s.begin(post(KEY, "a", None)).await, Begin::Run(_, Some(_))));
    }

    /// Armazenamento compartilhado de teste: um mapa por escopo e, com `fail`, sempre fora do ar.
    #[derive(Debug, Default)]
    struct Shared {
        rows: Mutex<HashMap<String, (String, Option<StoredResponse>)>>,
        fail: bool,
    }

    impl Shared {
        fn check(&self) -> Result<(), IdempotencyStoreError> {
            if self.fail { Err(IdempotencyStoreError::new("banco fora do ar em db.interno:5432")) } else { Ok(()) }
        }

        fn rows(&self) -> std::sync::MutexGuard<'_, HashMap<String, (String, Option<StoredResponse>)>> {
            self.rows.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    impl IdempotencyStore for Shared {
        fn claim<'a>(
            &'a self,
            scope: &'a str,
            request: &'a str,
            _lease: Duration,
        ) -> crate::IdempotencyFuture<'a, Claim> {
            Box::pin(async move {
                self.check()?;
                let mut rows = self.rows();
                Ok(match rows.get(scope) {
                    None => {
                        rows.insert(scope.to_owned(), (request.to_owned(), None));
                        Claim::Claimed
                    }
                    Some((r, _)) if r != request => Claim::Mismatch,
                    Some((_, None)) => Claim::Running,
                    Some((_, Some(done))) => Claim::Done(done.clone()),
                })
            })
        }

        fn complete<'a>(
            &'a self,
            scope: &'a str,
            response: &'a StoredResponse,
            _ttl: Duration,
        ) -> crate::IdempotencyFuture<'a, ()> {
            Box::pin(async move {
                self.check()?;
                if let Some(row) = self.rows().get_mut(scope) {
                    row.1 = Some(response.clone());
                }
                Ok(())
            })
        }

        fn release<'a>(&'a self, scope: &'a str) -> crate::IdempotencyFuture<'a, ()> {
            Box::pin(async move {
                self.check()?;
                let mut rows = self.rows();
                if matches!(rows.get(scope), Some((_, None))) {
                    rows.remove(scope);
                }
                Ok(())
            })
        }
    }

    fn instance(shared: &Arc<Shared>) -> Arc<Idempotency> {
        let shared: Arc<dyn IdempotencyStore> = Arc::clone(shared) as Arc<dyn IdempotencyStore>;
        Idempotency::from_config(
            &IdempotencySection::default(),
            "__Host-rors_session",
            Some(shared),
            Duration::from_secs(60),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn instances_sharing_a_store_replay_each_others_responses() {
        let shared = Arc::new(Shared::default());
        let (a, b) = (instance(&shared), instance(&shared));
        run(&a, post(KEY, "a", None), StatusCode::CREATED, "pedido 1").await;
        let again = run(&b, post(KEY, "a", None), StatusCode::CREATED, "pedido 2").await;
        assert_eq!(again.status(), StatusCode::CREATED);
        assert_eq!(again.headers()["idempotent-replayed"], "true");
        assert!(again.headers().get(header::SET_COOKIE).is_none(), "a repetição não traz cookies");
        let body = axum::body::to_bytes(again.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"pedido 1");
        assert_eq!(
            run(&b, post(KEY, "b", None), StatusCode::CREATED, "x").await.status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
        // O armazenamento vê só hashes: nem a chave nem o corpo.
        let rows = shared.rows();
        let (scope, (request, _)) = rows.iter().next().unwrap();
        assert_eq!((scope.len(), request.len()), (64, 64));
        assert!(!scope.contains(KEY));
    }

    #[tokio::test]
    async fn a_running_claim_is_a_conflict_and_server_errors_or_drops_release_it() {
        let shared = Arc::new(Shared::default());
        let (a, b) = (instance(&shared), instance(&shared));
        let Begin::Run(_, Some(ticket)) = a.begin(post(KEY, "a", None)).await else { panic!("executa") };
        let Begin::Respond(busy) = b.begin(post(KEY, "a", None)).await else { panic!("409") };
        assert_eq!(busy.status(), StatusCode::CONFLICT);
        // A liberação do `Drop` roda numa task.
        drop(ticket);
        for _ in 0..100 {
            if shared.rows().is_empty() {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(shared.rows().is_empty(), "a execução cortada libera a chave");
        run(&a, post(KEY, "a", None), StatusCode::INTERNAL_SERVER_ERROR, "falhou").await;
        for _ in 0..100 {
            if shared.rows().is_empty() {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(shared.rows().is_empty(), "um 5xx não fica guardado");
        assert!(matches!(b.begin(post(KEY, "a", None)).await, Begin::Run(_, Some(_))));
    }

    #[tokio::test]
    async fn a_failing_store_fails_closed_with_503_and_no_details() {
        let s = instance(&Arc::new(Shared { fail: true, ..Shared::default() }));
        let Begin::Respond(r) = s.begin(post(KEY, "a", None)).await else { panic!("não executa sem a reserva") };
        assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(r.into_body(), 4096).await.unwrap();
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("RORS-WEB-009") && !body.contains("db.interno"), "{body}");
    }

    #[tokio::test]
    async fn keys_are_validated_and_a_full_store_runs_without_storing() {
        let s = store(1);
        for bad in ["curta", &"x".repeat(256), "chave com espacos no meio"] {
            let Begin::Respond(r) = s.begin(post(bad, "a", None)).await else { panic!("400") };
            assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{bad}");
        }
        run(&s, post(KEY, "a", None), StatusCode::CREATED, "1").await;
        assert!(matches!(s.begin(post("2222222222222222-outra", "a", None)).await, Begin::Run(_, None)));
        let big = "x".repeat(MAX_BODY + 1);
        let Begin::Respond(r) = s.begin(post("3333333333333333-grande", &big, None)).await else { panic!("413") };
        assert_eq!(r.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[test]
    fn the_session_cookie_is_found_among_others() {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_static("tema=escuro; __Host-rors_session=abc; x=1"));
        assert_eq!(session_cookie(&h, "__Host-rors_session"), Some("abc"));
        assert_eq!(session_cookie(&h, "outro"), None);
    }

    #[tokio::test]
    async fn the_extractor_requires_a_valid_key_and_the_option_allows_none() {
        async fn parts(key: Option<&str>) -> Parts {
            let mut req = Request::post("/");
            if let Some(key) = key {
                req = req.header(HEADER, key);
            }
            req.body(Body::empty()).unwrap().into_parts().0
        }
        let mut p = parts(Some(KEY)).await;
        let key = <IdempotencyKey as FromRequestParts<()>>::from_request_parts(&mut p, &()).await.unwrap();
        assert_eq!(key.as_str(), KEY);

        let mut p = parts(None).await;
        let missing = <IdempotencyKey as FromRequestParts<()>>::from_request_parts(&mut p, &()).await.unwrap_err();
        assert_eq!((missing.status(), missing.code()), (StatusCode::PRECONDITION_REQUIRED, "RORS-WEB-008"));
        let none = <IdempotencyKey as OptionalFromRequestParts<()>>::from_request_parts(&mut p, &()).await.unwrap();
        assert_eq!(none, None);

        let mut p = parts(Some("curta")).await;
        let bad = <IdempotencyKey as OptionalFromRequestParts<()>>::from_request_parts(&mut p, &()).await.unwrap_err();
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    }
}
