//! Apoio ao Server-Sent Events (ADR 0293): o extrator [`LastEventId`], que lê o cabeçalho com
//! que o navegador retoma um fluxo, e o `X-Accel-Buffering: no` nas respostas
//! `text/event-stream`, para um proxy (nginx) não segurar os eventos.
//!
//! Os eventos tipados (ADR 0360): [`SseEvent<T>`] leva um valor serializado em JSON, e
//! [`EventStream`] é a resposta `text/event-stream` com keep-alive, montada a partir de um
//! [`Stream`] ou de um canal ([`EventStream::channel`]) para a action não precisar de crate de
//! stream.

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
/// A trait de fluxo assíncrono aceita por [`EventStream::new`] (a do `futures-core`).
pub use futures_core::Stream;
use serde::Serialize;
use tokio::sync::mpsc;

use crate::AppError;

/// O cabeçalho que o `EventSource` envia ao reconectar, com o `id` do último evento recebido.
const HEADER: &str = "last-event-id";
/// Tamanho máximo do `Last-Event-ID` aceito, em bytes.
pub const MAX_LAST_EVENT_ID_BYTES: usize = 256;

/// O `Last-Event-ID` da requisição (ADR 0293): o `id` do último evento que o cliente recebeu,
/// para a action retomar o fluxo dali. `None` na primeira conexão ou com o cabeçalho vazio.
///
/// Um valor com mais de [`MAX_LAST_EVENT_ID_BYTES`] bytes, ou com caracteres fora do ASCII
/// visível e do espaço, é recusado com `400` (`RORS-WEB-400`). O valor vem do cliente: confira
/// que o evento pertence a quem pede antes de usá-lo.
///
/// ```ignore
/// #[action(GET "/imports/{id}/progress")]
/// pub async fn progress(Path(id): Path<i64>, last: LastEventId) -> Sse<impl Stream<..>> {
///     let since = last.as_str().and_then(|v| v.parse::<u64>().ok());
///     // ... os eventos depois de `since`
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LastEventId(Option<String>);

impl LastEventId {
    /// O `id` do último evento recebido, se o cliente o enviou.
    pub fn as_str(&self) -> Option<&str> {
        self.0.as_deref()
    }

    fn read(headers: &HeaderMap) -> Result<Self, AppError> {
        let Some(value) = headers.get(HEADER) else {
            return Ok(Self(None));
        };
        let refused = || {
            AppError::bad_request(format!(
                "`Last-Event-ID` precisa ter até {MAX_LAST_EVENT_ID_BYTES} caracteres ASCII visíveis; envie o `id` de um evento que o servidor mandou."
            ))
        };
        if value.len() > MAX_LAST_EVENT_ID_BYTES {
            return Err(refused());
        }
        // `to_str` só aceita ASCII visível, espaço e tabulação; a tabulação também é recusada.
        let text = value.to_str().map_err(|_| refused())?;
        if text.contains('\t') {
            return Err(refused());
        }
        Ok(Self((!text.is_empty()).then(|| text.to_owned())))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for LastEventId {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Self::read(&parts.headers)
    }
}

impl<S: Send + Sync> OptionalFromRequestParts<S> for LastEventId {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Option<Self>, Self::Rejection> {
        Self::read(&parts.headers).map(Some)
    }
}

const EVENT_STREAM: &str = "text/event-stream";

/// Numa resposta `text/event-stream`, põe `X-Accel-Buffering: no` (se a action não o pôs),
/// para um proxy reverso entregar cada evento na hora.
pub(crate) fn mark_unbuffered(headers: &mut HeaderMap) {
    let streaming = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        // Sem `to_ascii_lowercase`: a checagem roda em toda resposta e não pode alocar (ADR 0062).
        .and_then(|v| v.trim_start().get(..EVENT_STREAM.len()))
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(EVENT_STREAM));
    if streaming {
        headers.entry(HeaderName::from_static("x-accel-buffering")).or_insert(HeaderValue::from_static("no"));
    }
}

/// Intervalo padrão do keep-alive: um comentário vazio a cada 15 s mantém a conexão aberta
/// em proxies que fecham conexões ociosas.
pub const DEFAULT_KEEP_ALIVE: Duration = Duration::from_secs(15);
/// Maior capacidade aceita por [`EventStream::channel`]; acima disso, ela é reduzida a este valor.
pub const MAX_CHANNEL_CAPACITY: usize = 1024;

/// Um evento SSE cujo `data` é `T` serializado em JSON (ADR 0360).
///
/// ```ignore
/// SseEvent::new(Progress { done: 3, total: 10 }).with_id("3").with_event("progress")
/// ```
///
/// `id` e `event` não podem ter quebra de linha (`\n`, `\r`) nem o caractere nulo: o protocolo
/// não os representa. Um evento assim, ou um `T` cujo `Serialize` falha, encerra o fluxo no
/// ponto em que aparece, com um aviso no log; nada é enviado no lugar dele.
#[derive(Debug, Clone, PartialEq)]
pub struct SseEvent<T> {
    data: T,
    id: Option<String>,
    event: Option<String>,
    retry: Option<Duration>,
}

impl<T> SseEvent<T> {
    /// Um evento só com `data`.
    pub fn new(data: T) -> Self {
        Self { data, id: None, event: None, retry: None }
    }

    /// O `id` do evento, que o navegador devolve no `Last-Event-ID` ao reconectar ([`LastEventId`]).
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// O nome do evento (`event:`), ouvido no cliente com `addEventListener(nome, ..)`.
    #[must_use]
    pub fn with_event(mut self, name: impl Into<String>) -> Self {
        self.event = Some(name.into());
        self
    }

    /// Quanto o navegador espera antes de reconectar (`retry:`).
    #[must_use]
    pub fn with_retry(mut self, after: Duration) -> Self {
        self.retry = Some(after);
        self
    }

    /// O valor do evento.
    pub fn data(&self) -> &T {
        &self.data
    }

    /// O `id`, se houver.
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// O nome do evento, se houver.
    pub fn event(&self) -> Option<&str> {
        self.event.as_deref()
    }
}

/// Um texto que o protocolo SSE não representa num campo de uma linha.
fn breaks_the_line(value: &str) -> bool {
    value.contains(['\n', '\r', '\0'])
}

impl<T: Serialize> SseEvent<T> {
    /// O evento do axum, ou o motivo pelo qual ele não pode ser enviado.
    fn encode(self) -> Result<Event, String> {
        let mut event = Event::default();
        if let Some(id) = self.id {
            if breaks_the_line(&id) {
                return Err("o `id` do evento tem quebra de linha ou caractere nulo".into());
            }
            event = event.id(id);
        }
        if let Some(name) = self.event {
            if breaks_the_line(&name) {
                return Err("o nome do evento tem quebra de linha ou caractere nulo".into());
            }
            event = event.event(name);
        }
        if let Some(after) = self.retry {
            event = event.retry(after);
        }
        event.json_data(&self.data).map_err(|e| format!("o `data` do evento não pôde ser serializado: {e}"))
    }
}

/// Resposta `text/event-stream` com eventos tipados (ADR 0360).
///
/// Sai com `Cache-Control: no-cache`, `X-Accel-Buffering: no` e um keep-alive a cada
/// [`DEFAULT_KEEP_ALIVE`]. O fluxo termina quando o [`Stream`] termina, quando o cliente
/// desconecta ou no primeiro evento que não pode ser enviado (ver [`SseEvent`]).
///
/// ```ignore
/// #[action(GET "/imports/{id}/progress")]
/// pub async fn progress(ctx: Ctx, Path(id): Path<i64>) -> Result<EventStream<EventReceiver<Progress>>> {
///     let (sender, stream) = EventStream::channel(16);
///     tokio::spawn(async move {
///         for done in 1..=10 {
///             // `Err`: o cliente desconectou; não há a quem enviar.
///             if sender.send(SseEvent::new(Progress { done, total: 10 })).await.is_err() {
///                 break;
///             }
///         }
///     });
///     Ok(stream)
/// }
/// ```
#[derive(Debug)]
pub struct EventStream<S> {
    stream: S,
    keep_alive: Option<Duration>,
}

impl<S> EventStream<S> {
    /// Uma resposta com os eventos de `stream` e o keep-alive padrão.
    pub fn new(stream: S) -> Self {
        Self { stream, keep_alive: Some(DEFAULT_KEEP_ALIVE) }
    }

    /// Troca o intervalo do keep-alive.
    #[must_use]
    pub fn with_keep_alive(mut self, every: Duration) -> Self {
        self.keep_alive = Some(every);
        self
    }

    /// Sem keep-alive: só os eventos passam pela conexão.
    #[must_use]
    pub fn without_keep_alive(mut self) -> Self {
        self.keep_alive = None;
        self
    }
}

impl<T> EventStream<EventReceiver<T>> {
    /// Um canal: o [`EventSender`] envia de outra tarefa, e a resposta entrega na ordem.
    ///
    /// `capacity` é quantos eventos esperam sem o cliente os ler; com o canal cheio,
    /// [`EventSender::send`] espera. Fica entre 1 e [`MAX_CHANNEL_CAPACITY`].
    pub fn channel(capacity: usize) -> (EventSender<T>, Self) {
        let (tx, rx) = mpsc::channel(capacity.clamp(1, MAX_CHANNEL_CAPACITY));
        (EventSender(tx), Self::new(EventReceiver(rx)))
    }
}

/// O lado que envia de [`EventStream::channel`].
#[derive(Debug)]
pub struct EventSender<T>(mpsc::Sender<SseEvent<T>>);

impl<T> Clone for EventSender<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

/// O cliente desconectou (ou a resposta foi descartada): não há a quem enviar o evento.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Disconnected;

impl std::fmt::Display for Disconnected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("o cliente do fluxo de eventos desconectou")
    }
}

impl std::error::Error for Disconnected {}

impl<T> EventSender<T> {
    /// Envia um evento, esperando se o canal estiver cheio.
    ///
    /// # Errors
    ///
    /// [`Disconnected`] quando o cliente já não está ouvindo: pare de produzir eventos.
    pub async fn send(&self, event: SseEvent<T>) -> Result<(), Disconnected> {
        self.0.send(event).await.map_err(|_| Disconnected)
    }

    /// Se o cliente já desconectou.
    pub fn is_closed(&self) -> bool {
        self.0.is_closed()
    }
}

/// O lado que recebe de [`EventStream::channel`], um [`Stream`] de eventos.
#[derive(Debug)]
pub struct EventReceiver<T>(mpsc::Receiver<SseEvent<T>>);

impl<T> Stream for EventReceiver<T> {
    type Item = SseEvent<T>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

/// Converte cada [`SseEvent`] no evento do axum. Um `Err` encerra o corpo da resposta: o
/// axum não pede mais eventos depois dele.
struct Encoded<S> {
    inner: Pin<Box<S>>,
}

impl<S, T> Stream for Encoded<S>
where
    S: Stream<Item = SseEvent<T>>,
    T: Serialize,
{
    type Item = Result<Event, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(event)) => match event.encode() {
                Ok(event) => Poll::Ready(Some(Ok(event))),
                Err(reason) => {
                    tracing::warn!(reason, "fluxo de eventos encerrado: um evento não pôde ser enviado");
                    Poll::Ready(Some(Err(axum::Error::new(reason))))
                }
            },
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl<S, T> IntoResponse for EventStream<S>
where
    S: Stream<Item = SseEvent<T>> + Send + 'static,
    T: Serialize,
{
    fn into_response(self) -> Response {
        let encoded = Encoded { inner: Box::pin(self.stream) };
        let sse = Sse::new(encoded);
        match self.keep_alive {
            Some(every) => sse.keep_alive(KeepAlive::new().interval(every)).into_response(),
            None => sse.into_response(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(value: &[u8]) -> Result<LastEventId, AppError> {
        let mut headers = HeaderMap::new();
        headers.insert(HEADER, HeaderValue::from_bytes(value).unwrap());
        LastEventId::read(&headers)
    }

    #[test]
    fn the_header_is_read_and_an_empty_one_is_none() {
        assert_eq!(LastEventId::read(&HeaderMap::new()).unwrap().as_str(), None);
        assert_eq!(read(b"").unwrap().as_str(), None);
        assert_eq!(read(b"42").unwrap().as_str(), Some("42"));
        assert_eq!(read(b"pedido 7:3").unwrap().as_str(), Some("pedido 7:3"));
    }

    #[test]
    fn a_long_or_non_visible_value_is_refused() {
        let long = vec![b'a'; MAX_LAST_EVENT_ID_BYTES + 1];
        // O `DEL` e os de controle já são recusados pelo `http` ao montar o cabeçalho.
        for bad in [&long[..], b"a\tb", "çã".as_bytes()] {
            assert!(read(bad).is_err(), "{bad:?}");
        }
        assert!(read(&vec![b'a'; MAX_LAST_EVENT_ID_BYTES]).is_ok());
    }

    /// Os pedaços do corpo, na ordem; um erro do corpo vira `Err` e encerra a leitura.
    async fn frames(response: Response) -> Vec<Result<String, String>> {
        let mut data = response.into_body().into_data_stream();
        let mut out = Vec::new();
        while let Some(frame) = std::future::poll_fn(|cx| Pin::new(&mut data).poll_next(cx)).await {
            match frame {
                Ok(bytes) => out.push(Ok(String::from_utf8_lossy(&bytes).into_owned())),
                Err(e) => {
                    out.push(Err(e.to_string()));
                    break;
                }
            }
        }
        out
    }

    #[derive(Serialize)]
    struct Progress {
        done: u32,
    }

    #[tokio::test]
    async fn typed_events_carry_json_data_id_name_and_retry() {
        let (sender, stream) = EventStream::channel(4);
        sender
            .send(
                SseEvent::new(Progress { done: 1 })
                    .with_id("1")
                    .with_event("progresso")
                    .with_retry(Duration::from_secs(3)),
            )
            .await
            .unwrap();
        sender.send(SseEvent::new(Progress { done: 2 })).await.unwrap();
        drop(sender);
        let response = stream.without_keep_alive().into_response();
        assert_eq!(response.headers().get(header::CONTENT_TYPE).unwrap(), "text/event-stream");
        let body: String = frames(response).await.into_iter().map(Result::unwrap).collect();
        assert_eq!(body, "id: 1\nevent: progresso\nretry: 3000\ndata: {\"done\":1}\n\ndata: {\"done\":2}\n\n");
    }

    #[tokio::test]
    async fn an_event_the_protocol_cannot_carry_ends_the_stream_there() {
        let bad = [
            SseEvent::new(Progress { done: 0 }).with_id("1\n2"),
            SseEvent::new(Progress { done: 0 }).with_id("1\0x"),
            SseEvent::new(Progress { done: 0 }).with_event("a\rb"),
        ];
        for event in bad {
            let (sender, stream) = EventStream::channel(4);
            sender.send(SseEvent::new(Progress { done: 1 })).await.unwrap();
            sender.send(event).await.unwrap();
            sender.send(SseEvent::new(Progress { done: 2 })).await.unwrap();
            drop(sender);
            let got = frames(stream.without_keep_alive().into_response()).await;
            assert_eq!(got.len(), 2, "{got:?}");
            assert_eq!(got[0], Ok("data: {\"done\":1}\n\n".to_owned()));
            assert!(got[1].is_err(), "o evento inválido encerra o fluxo: {got:?}");
        }

        // `T` que o JSON não representa (chaves que não são texto).
        let (sender, stream) = EventStream::channel(4);
        let map: std::collections::BTreeMap<(u8, u8), u8> = [((1, 2), 3)].into_iter().collect();
        sender.send(SseEvent::new(map)).await.unwrap();
        drop(sender);
        let got = frames(stream.without_keep_alive().into_response()).await;
        assert!(matches!(got.as_slice(), [Err(_)]), "{got:?}");
    }

    #[tokio::test]
    async fn the_channel_clamps_its_capacity_and_reports_a_gone_client() {
        let (sender, stream) = EventStream::<EventReceiver<u8>>::channel(0);
        assert!(!sender.is_closed());
        sender.send(SseEvent::new(1)).await.unwrap();
        assert_eq!(sender.0.max_capacity(), 1, "capacidade 0 vira 1");
        let (big, _kept) = EventStream::<EventReceiver<u8>>::channel(usize::MAX);
        assert_eq!(big.0.max_capacity(), MAX_CHANNEL_CAPACITY);

        drop(stream);
        assert!(sender.is_closed());
        assert_eq!(sender.send(SseEvent::new(2)).await, Err(Disconnected));
    }

    #[tokio::test]
    async fn the_keep_alive_is_on_by_default_and_can_be_changed_or_turned_off() {
        let (_sender, stream) = EventStream::<EventReceiver<u8>>::channel(1);
        assert_eq!(stream.keep_alive, Some(DEFAULT_KEEP_ALIVE));
        assert_eq!(stream.with_keep_alive(Duration::from_secs(5)).keep_alive, Some(Duration::from_secs(5)));
        let (_sender, stream) = EventStream::<EventReceiver<u8>>::channel(1);
        assert_eq!(stream.without_keep_alive().keep_alive, None);
    }

    #[test]
    fn only_event_streams_are_marked_unbuffered() {
        let mut stream = HeaderMap::new();
        stream.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
        mark_unbuffered(&mut stream);
        assert_eq!(stream.get("x-accel-buffering").unwrap(), "no");

        let mut chosen = stream.clone();
        chosen.insert("x-accel-buffering", HeaderValue::from_static("yes"));
        mark_unbuffered(&mut chosen);
        assert_eq!(chosen.get("x-accel-buffering").unwrap(), "yes", "o que a action pôs prevalece");

        let mut json = HeaderMap::new();
        json.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        mark_unbuffered(&mut json);
        assert!(json.get("x-accel-buffering").is_none());
    }
}
