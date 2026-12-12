//! Resposta com o corpo gerado aos poucos (ADR 0363): [`StreamBody`] envia cada pedaço de um
//! [`Stream`] assim que ele fica pronto, sem montar a resposta inteira na memória.
//!
//! Um erro no meio corta a conexão sem o fim do corpo (o último pedaço do `chunked`): o
//! cliente percebe que a resposta veio incompleta, em vez de receber um arquivo truncado que
//! parece inteiro.

use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};

use axum::body::{Body, Bytes};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use futures_core::Stream;
use serde::Serialize;
use tokio::sync::mpsc;

use crate::AppError;

/// Maior capacidade aceita por [`StreamBody::channel`]; acima disso, ela é reduzida a este valor.
pub const MAX_STREAM_CHANNEL_CAPACITY: usize = 1024;

/// O motivo pelo qual o corpo foi cortado no meio. Vai para o log do servidor, nunca para o
/// cliente, que só vê a conexão encerrada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamAborted(String);

impl StreamAborted {
    /// Um corte com o motivo para o log.
    pub fn new(reason: impl Into<String>) -> Self {
        Self(reason.into())
    }
}

impl fmt::Display for StreamAborted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "corpo da resposta cortado: {}", self.0)
    }
}

impl std::error::Error for StreamAborted {}

/// Resposta `200` com o corpo vindo de um [`Stream`] de pedaços (ADR 0363).
///
/// Cada item é `Ok(pedaço)` (`Bytes`, `Vec<u8>`, `String` ou `&'static str`) ou `Err(..)`, que
/// corta a conexão sem terminar o corpo. Sai com `Content-Type: application/octet-stream`
/// (troque com [`content_type`](Self::content_type)) e `Cache-Control: no-store`, sem
/// `Content-Length` e sem `ETag`.
///
/// ```ignore
/// #[action(GET "/reports/sales.csv")]
/// pub async fn sales(ctx: Ctx) -> Result<StreamBody<ChunkReceiver>> {
///     let (mut sender, body) = StreamBody::channel(8);
///     tokio::spawn(async move {
///         // ... `sender.send(linha).await?` para cada linha
///         sender.finish(); // sem isto, a resposta é cortada: nunca parece completa
///     });
///     Ok(body.content_type("text/csv; charset=utf-8"))
/// }
/// ```
#[derive(Debug)]
pub struct StreamBody<S> {
    stream: S,
    content_type: String,
    filename: Option<String>,
}

impl<S> StreamBody<S> {
    /// O corpo com os pedaços de `stream`.
    pub fn new(stream: S) -> Self {
        Self { stream, content_type: "application/octet-stream".into(), filename: None }
    }

    /// Troca o `Content-Type` (um valor que não cabe no cabeçalho vira `500`).
    #[must_use]
    pub fn content_type(mut self, value: impl Into<String>) -> Self {
        self.content_type = value.into();
        self
    }

    /// Baixa o corpo como o arquivo `filename`, com `Content-Disposition: attachment`.
    ///
    /// O nome é limpo como no [`Download`](crate::Download): sem diretórios nem controles, com
    /// até 255 caracteres, em ASCII no `filename` e, com acentos, também no `filename*`.
    #[must_use]
    pub fn attachment(mut self, filename: &str) -> Self {
        self.filename = Some(crate::download::clean(filename));
        self
    }

    /// O nome do arquivo, já limpo, se a resposta for um anexo.
    pub fn filename(&self) -> Option<&str> {
        self.filename.as_deref()
    }
}

impl StreamBody<ChunkReceiver> {
    /// Um canal: o [`ChunkSender`] envia de outra tarefa, e a resposta entrega na ordem.
    ///
    /// `capacity` é quantos pedaços esperam sem o cliente os ler; com o canal cheio,
    /// [`ChunkSender::send`] espera. Fica entre 1 e [`MAX_STREAM_CHANNEL_CAPACITY`]. O corpo
    /// só termina bem com [`ChunkSender::finish`]: o emissor descartado sem ele corta a
    /// resposta, como um erro.
    pub fn channel(capacity: usize) -> (ChunkSender, Self) {
        let (tx, rx) = mpsc::channel(capacity.clamp(1, MAX_STREAM_CHANNEL_CAPACITY));
        let finished = Arc::new(AtomicBool::new(false));
        (ChunkSender { tx, finished: Arc::clone(&finished) }, Self::new(ChunkReceiver { rx, finished, done: false }))
    }
}

/// Cada valor de `stream` como uma linha JSON (`application/x-ndjson`).
pub struct Ndjson<S>(Pin<Box<S>>);

impl<S> fmt::Debug for Ndjson<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ndjson")
    }
}

impl<S> StreamBody<Ndjson<S>> {
    /// Um corpo NDJSON: cada valor de `stream` em JSON, seguido de `\n`. Um valor que não
    /// serializa corta a resposta ali.
    pub fn ndjson(stream: S) -> Self {
        Self { stream: Ndjson(Box::pin(stream)), content_type: "application/x-ndjson".into(), filename: None }
    }
}

impl<S, T> Stream for Ndjson<S>
where
    S: Stream<Item = T>,
    T: Serialize,
{
    type Item = Result<Bytes, StreamAborted>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.as_mut().poll_next(cx).map(|item| {
            item.map(|value| match serde_json::to_vec(&value) {
                Ok(mut line) => {
                    line.push(b'\n');
                    Ok(Bytes::from(line))
                }
                Err(e) => Err(StreamAborted::new(format!("um valor não pôde ser serializado: {e}"))),
            })
        })
    }
}

/// O lado que envia de [`StreamBody::channel`].
#[derive(Debug)]
pub struct ChunkSender {
    tx: mpsc::Sender<Result<Bytes, StreamAborted>>,
    finished: Arc<AtomicBool>,
}

/// O cliente desconectou: não há a quem enviar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientGone;

impl fmt::Display for ClientGone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("o cliente da resposta em fluxo desconectou")
    }
}

impl std::error::Error for ClientGone {}

impl ChunkSender {
    /// Envia um pedaço, esperando se o canal estiver cheio.
    ///
    /// # Errors
    ///
    /// [`ClientGone`] quando o cliente já não está lendo: pare de produzir.
    pub async fn send(&self, chunk: impl Into<Bytes>) -> Result<(), ClientGone> {
        self.tx.send(Ok(chunk.into())).await.map_err(|_| ClientGone)
    }

    /// Termina o corpo: só depois disto a resposta chega completa ao cliente. Os pedaços já
    /// enviados são entregues antes do fim.
    pub fn finish(self) {
        // Marcado antes de o emissor sair: o receptor, ao ver o canal fechado, sabe que foi o fim.
        self.finished.store(true, Ordering::Release);
    }

    /// Corta a resposta, com o motivo para o log: o cliente vê a conexão encerrada sem o fim
    /// do corpo. É o mesmo que descartar o emissor sem [`finish`](Self::finish).
    pub fn abort(self, reason: &str) {
        tracing::warn!(target: "rors.stream", reason, "resposta em fluxo cortada pela action");
    }
}

/// O lado que recebe de [`StreamBody::channel`].
#[derive(Debug)]
pub struct ChunkReceiver {
    rx: mpsc::Receiver<Result<Bytes, StreamAborted>>,
    finished: Arc<AtomicBool>,
    done: bool,
}

impl Stream for ChunkReceiver {
    type Item = Result<Bytes, StreamAborted>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.done {
            return Poll::Ready(None);
        }
        match self.rx.poll_recv(cx) {
            Poll::Ready(None) => {
                self.done = true;
                if self.finished.load(Ordering::Acquire) {
                    Poll::Ready(None)
                } else {
                    // O emissor sumiu sem `finish`: a produção parou no meio.
                    Poll::Ready(Some(Err(StreamAborted::new("o emissor foi descartado sem `finish`"))))
                }
            }
            other => other,
        }
    }
}

impl<S, B> IntoResponse for StreamBody<S>
where
    S: Stream<Item = Result<B, StreamAborted>> + Send + 'static,
    B: Into<Bytes> + 'static,
{
    fn into_response(self) -> Response {
        let Ok(content_type) = HeaderValue::try_from(self.content_type.as_str()) else {
            return AppError::internal("`StreamBody::content_type` recebeu um valor que não cabe no cabeçalho")
                .into_response();
        };
        // Só ASCII visível, espaço e `%XX`: sempre um cabeçalho válido.
        let disposition = match self.filename.as_deref().map(crate::download::attachment_disposition) {
            None => None,
            Some(value) => match HeaderValue::try_from(value) {
                Ok(value) => Some(value),
                Err(_) => return AppError::internal("`Content-Disposition` inválido").into_response(),
            },
        };
        let logged = Logged { inner: Box::pin(self.stream) };
        let mut response = Response::new(Body::from_stream(logged));
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_TYPE, content_type);
        if let Some(disposition) = disposition {
            headers.insert(header::CONTENT_DISPOSITION, disposition);
        }
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    }
}

/// Registra no log o motivo de um corte antes de entregá-lo ao corpo.
struct Logged<S> {
    inner: Pin<Box<S>>,
}

impl<S, B> Stream for Logged<S>
where
    S: Stream<Item = Result<B, StreamAborted>>,
    B: Into<Bytes>,
{
    type Item = Result<Bytes, StreamAborted>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx).map(|item| {
            item.map(|chunk| {
                chunk.map(Into::into).inspect_err(|e| {
                    tracing::warn!(target: "rors.stream", reason = %e.0, "resposta em fluxo cortada no meio");
                })
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use super::*;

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

    #[tokio::test]
    async fn a_finished_channel_delivers_every_chunk_and_ends_the_body() {
        let (sender, body) = StreamBody::channel(1);
        // O canal fica cheio antes do `finish`: o fim não pode depender de caber mais um item.
        sender.send("a,b\n").await.unwrap();
        sender.finish();
        let response = body.content_type("text/csv").into_response();
        assert_eq!(response.headers().get(header::CONTENT_TYPE).unwrap(), "text/csv");
        assert_eq!(response.headers().get(header::CACHE_CONTROL).unwrap(), "no-store");
        assert!(response.headers().get(header::CONTENT_LENGTH).is_none());
        assert!(response.headers().get(header::CONTENT_DISPOSITION).is_none(), "sem anexo, o navegador mostra");
        assert_eq!(frames(response).await, [Ok("a,b\n".to_owned())]);
    }

    #[tokio::test]
    async fn an_attachment_carries_the_cleaned_filename_like_a_download() {
        let (sender, body) = StreamBody::channel(1);
        sender.finish();
        let body = body.attachment("../../relatório de vendas.csv").content_type("text/csv");
        assert_eq!(body.filename(), Some("relatório de vendas.csv"));
        let response = body.into_response();
        assert_eq!(
            response.headers().get(header::CONTENT_DISPOSITION).unwrap(),
            "attachment; filename=\"relat_rio de vendas.csv\"; filename*=UTF-8''relat%C3%B3rio%20de%20vendas.csv"
        );
        assert_eq!(response.headers().get(header::CACHE_CONTROL).unwrap(), "no-store");

        let (_sender, body) = StreamBody::channel(1);
        let hostile = body.attachment("x\";\r\nSet-Cookie: a=b.csv").into_response();
        let value = hostile.headers().get(header::CONTENT_DISPOSITION).unwrap().to_str().unwrap();
        assert!(value.starts_with("attachment; filename=\"x_;Set-Cookie: a=b.csv\""), "{value}");
        assert!(hostile.headers().get(header::SET_COOKIE).is_none());
    }

    #[tokio::test]
    async fn a_sender_dropped_or_aborted_without_finish_cuts_the_body() {
        let (sender, body) = StreamBody::channel(4);
        sender.send(b"parte".to_vec()).await.unwrap();
        drop(sender);
        let got = frames(body.into_response()).await;
        assert_eq!(got.first(), Some(&Ok("parte".to_owned())));
        assert!(matches!(got.as_slice(), [Ok(_), Err(_)]), "corte depois do que chegou: {got:?}");

        let (sender, body) = StreamBody::channel(4);
        sender.send("x").await.unwrap();
        sender.abort("o banco caiu");
        assert!(matches!(frames(body.into_response()).await.as_slice(), [Ok(_), Err(_)]));
    }

    #[tokio::test]
    async fn the_sender_learns_when_the_client_is_gone() {
        let (sender, body) = StreamBody::channel(0);
        assert_eq!(sender.tx.max_capacity(), 1, "capacidade 0 vira 1");
        let (big, _kept) = StreamBody::channel(usize::MAX);
        assert_eq!(big.tx.max_capacity(), MAX_STREAM_CHANNEL_CAPACITY);
        drop(body);
        assert_eq!(sender.send("x").await, Err(ClientGone));
    }

    #[tokio::test]
    async fn ndjson_writes_one_json_value_per_line_and_cuts_on_a_value_it_cannot_write() {
        let (tx, rx) = mpsc::channel::<serde_json::Value>(4);
        tx.send(serde_json::json!({"n": 1})).await.unwrap();
        tx.send(serde_json::json!("dois")).await.unwrap();
        drop(tx);
        let values = Receiver(rx);
        let response = StreamBody::ndjson(values).into_response();
        assert_eq!(response.headers().get(header::CONTENT_TYPE).unwrap(), "application/x-ndjson");
        let body: String = frames(response).await.into_iter().map(Result::unwrap).collect();
        assert_eq!(body, "{\"n\":1}\n\"dois\"\n");

        let (tx, rx) = mpsc::channel::<std::collections::BTreeMap<(u8, u8), u8>>(4);
        tx.send([((1, 2), 3)].into_iter().collect()).await.unwrap();
        drop(tx);
        let got = frames(StreamBody::ndjson(Receiver(rx)).into_response()).await;
        assert!(matches!(got.as_slice(), [Err(_)]), "{got:?}");
    }

    #[tokio::test]
    async fn a_content_type_that_does_not_fit_a_header_is_a_500() {
        let (sender, body) = StreamBody::channel(1);
        sender.finish();
        let response = body.content_type("text/csv\n").into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    /// Um `Stream` simples sobre o canal do tokio, para os testes do NDJSON.
    struct Receiver<T>(mpsc::Receiver<T>);

    impl<T> Stream for Receiver<T> {
        type Item = T;

        fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<T>> {
            self.0.poll_recv(cx)
        }
    }
}
