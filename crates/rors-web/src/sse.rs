//! Apoio ao Server-Sent Events (ADR 0293): o extrator [`LastEventId`], que lê o cabeçalho com
//! que o navegador retoma um fluxo, e o `X-Accel-Buffering: no` nas respostas
//! `text/event-stream`, para um proxy (nginx) não segurar os eventos.
//!
//! O fluxo em si é o `rors::axum::response::sse::Sse` do axum, que já envia o
//! `Content-Type: text/event-stream` e o `Cache-Control: no-cache`.

use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, header};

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
