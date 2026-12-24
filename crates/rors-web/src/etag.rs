//! `ETag` automático e `304 Not Modified` com `If-None-Match` (ADR 0163); `If-Match` com `412`
//! e `428` para a concorrência otimista (ADR 0166); `Last-Modified` com `If-Modified-Since`
//! (ADR 0330); `If-Unmodified-Since` com `412` (ADR 0331).
//!
//! Só em `GET` com resposta `200` e corpo de tamanho conhecido até [`MAX_BODY`]: o corpo já está
//! em memória, e o hash não lê nada além dele. Respostas com `ETag` próprio ou
//! `Cache-Control: no-store` passam intactas.

use axum::body::{Body, Bytes, HttpBody as _};
use axum::extract::{FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, IntoResponseParts, Response, ResponseParts};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::AppError;

/// Etiqueta forte de uma representação: a mesma que o `ETag` automático põe na resposta `200`
/// de `GET` com o mesmo corpo (ADR 0163, ADR 0166).
///
/// ```ignore
/// let current = ETag::of_json(&category)?;
/// if_match.check(&current)?;                 // 412 se o cliente editou outra versão
/// category.update(form, &db).await?;
/// Ok((ETag::of_json(&category)?, Json(category)))
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ETag(HeaderValue);

impl ETag {
    /// A etiqueta de um corpo: o SHA-256 truncado em 16 bytes, em hexadecimal e entre aspas.
    pub fn of_bytes(body: &[u8]) -> Self {
        Self(etag_of(body))
    }

    /// A etiqueta do JSON de `value`, como o `Json(value)` da action o serializa.
    ///
    /// # Errors
    ///
    /// `500` se `value` não virar JSON (um mapa com chaves que não são texto, por exemplo).
    pub fn of_json<T: Serialize + ?Sized>(value: &T) -> Result<Self, AppError> {
        serde_json::to_vec(value)
            .map(|body| Self::of_bytes(&body))
            .map_err(|e| AppError::internal(format!("representação sem JSON para o ETag: {e}")))
    }

    /// O valor do cabeçalho, com as aspas (`"9f86d081884c7d65…"`).
    pub fn as_str(&self) -> &str {
        self.0.to_str().unwrap_or_default()
    }
}

impl std::fmt::Display for ETag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `(ETag::of_json(&x)?, Json(x))`: a resposta leva o `ETag` da nova versão.
impl IntoResponseParts for ETag {
    type Error = std::convert::Infallible;

    fn into_response_parts(self, mut res: ResponseParts) -> Result<ResponseParts, Self::Error> {
        res.headers_mut().insert(header::ETAG, self.0);
        Ok(res)
    }
}

/// A data da última alteração do recurso, no cabeçalho `Last-Modified` (RFC 9110 §8.8.2,
/// ADR 0330).
///
/// Com ela na resposta `200` de um `GET`, o cliente que manda `If-Modified-Since` com a mesma
/// data ou uma mais nova recebe `304 Not Modified` sem corpo. A data HTTP tem resolução de
/// segundos: o que mudou duas vezes no mesmo segundo tem a mesma data, e o `ETag` automático
/// continua distinguindo as duas versões.
///
/// ```ignore
/// let category = Category::find(id, &db).await?;
/// let modified = LastModified::from_unix_micros(category.updated_at.unix_micros())
///     .ok_or_else(|| AppError::internal("`updated_at` fora das datas HTTP"))?;
/// Ok((modified, Json(category)))
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LastModified(i64);

impl LastModified {
    /// A data de `secs` segundos desde 1970-01-01 UTC; `None` antes de 1970 ou depois de 9999.
    pub fn from_unix_secs(secs: i64) -> Option<Self> {
        (0..crate::http_date::MAX_SECS).contains(&secs).then_some(Self(secs))
    }

    /// A data de `micros` microssegundos desde 1970, a unidade do `Timestamp` do `rors-record`;
    /// a fração de segundo é descartada.
    pub fn from_unix_micros(micros: i64) -> Option<Self> {
        Self::from_unix_secs(micros.div_euclid(1_000_000))
    }

    /// A data de um `SystemTime`, como o `modified()` dos metadados de um arquivo.
    pub fn from_system_time(time: std::time::SystemTime) -> Option<Self> {
        let secs = time.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        Self::from_unix_secs(i64::try_from(secs).ok()?)
    }

    /// A data de um cabeçalho HTTP em qualquer dos três formatos da RFC 9110 (IMF-fixdate,
    /// RFC 850 e asctime), como o `Last-Modified` de um serviço de arquivos; `None` se não é
    /// uma data.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::from_unix_secs(crate::http_date::parse(text)?)
    }

    /// Os segundos desde 1970-01-01 UTC.
    pub fn unix_secs(self) -> i64 {
        self.0
    }

    /// A data como `SystemTime`.
    #[must_use]
    pub fn to_system_time(self) -> std::time::SystemTime {
        // `from_unix_secs` só aceita de 0 a 9999: a conversão não falha.
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(self.0).unwrap_or_default())
    }
}

/// A data HTTP (`Sun, 06 Nov 1994 08:49:37 GMT`).
impl std::fmt::Display for LastModified {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&crate::http_date::format(self.0))
    }
}

/// `(LastModified::from_unix_secs(s)?, Json(x))`: a resposta leva o `Last-Modified`.
impl IntoResponseParts for LastModified {
    type Error = std::convert::Infallible;

    fn into_response_parts(self, mut res: ResponseParts) -> Result<ResponseParts, Self::Error> {
        if let Ok(value) = HeaderValue::from_str(&self.to_string()) {
            res.headers_mut().insert(header::LAST_MODIFIED, value);
        }
        Ok(res)
    }
}

/// O `If-Match` da requisição, para a concorrência otimista (RFC 9110 §13.1.1, ADR 0166).
///
/// O cliente manda o `ETag` da versão que leu; a action confere contra a versão atual antes
/// de alterar. Nenhuma alteração de outra pessoa é sobrescrita sem aviso.
#[derive(Debug, Clone, Default)]
pub struct IfMatch(Option<String>);

/// Maior `If-Match` aceito; uma lista maior é `400`.
const MAX_IF_MATCH: usize = 4096;

impl IfMatch {
    /// Se a requisição trouxe `If-Match`.
    pub fn is_present(&self) -> bool {
        self.0.is_some()
    }

    /// Sem `If-Match`, passa; com ele, `current` precisa estar na lista (ou a lista ser `*`).
    ///
    /// # Errors
    ///
    /// `412` com `RORS-WEB-412` se a versão do cliente não é a atual.
    pub fn check(&self, current: &ETag) -> Result<(), AppError> {
        match &self.0 {
            None => Ok(()),
            Some(list) if strong_match(list, current.as_str()) => Ok(()),
            Some(_) => Err(stale()),
        }
    }

    /// Como [`IfMatch::check`], mas exige o cabeçalho: sem ele, a alteração é recusada.
    ///
    /// # Errors
    ///
    /// `428` com `RORS-WEB-428` sem `If-Match`; `412` com `RORS-WEB-412` se a versão não é a atual.
    pub fn require(&self, current: &ETag) -> Result<(), AppError> {
        if self.0.is_none() {
            return Err(AppError::new(
                StatusCode::PRECONDITION_REQUIRED,
                "RORS-WEB-428",
                "Envie em `If-Match` o `ETag` da versão que você leu (o `GET` do recurso devolve o `ETag`).",
            ));
        }
        self.check(current)
    }
}

fn stale() -> AppError {
    AppError::new(
        StatusCode::PRECONDITION_FAILED,
        "RORS-WEB-412",
        "O recurso mudou desde que você o leu: busque a versão atual (o `ETag` novo) e refaça a alteração sobre ela.",
    )
}

/// Comparação forte (RFC 9110 §8.8.3.2): `*`, ou uma etiqueta forte igual; `W/…` nunca casa.
fn strong_match(list: &str, current: &str) -> bool {
    list.split(',')
        .map(str::trim)
        .any(|candidate| candidate == "*" || (!candidate.starts_with("W/") && candidate == current))
}

impl<S: Send + Sync> FromRequestParts<S> for IfMatch {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let Some(value) = parts.headers.get(header::IF_MATCH) else { return Ok(Self(None)) };
        match value.to_str() {
            Ok(text) if text.len() <= MAX_IF_MATCH && !text.trim().is_empty() => Ok(Self(Some(text.to_owned()))),
            _ => Err(AppError::bad_request(format!(
                "`If-Match` precisa ser `*` ou uma lista de `ETag`s em texto, até {MAX_IF_MATCH} bytes."
            ))),
        }
    }
}

/// O `If-Unmodified-Since` da requisição: a concorrência otimista pela data, para clientes que
/// guardam o `Last-Modified` em vez do `ETag` (RFC 9110 §13.1.4, ADR 0331).
///
/// Como o [`IfMatch`], nunca recusa sozinho: a action confere depois de carregar o recurso. É
/// ignorado quando a requisição também traz `If-Match` (a etiqueta é mais precisa que a data)
/// ou quando o valor não é uma data HTTP, como manda a RFC.
///
/// ```ignore
/// let mut category = Category::find(id, &db).await?;
/// if_match.check(&ETag::of_json(&category)?)?;
/// if_unmodified_since.check(&LastModified::from_unix_micros(category.updated_at.unix_micros()).ok_or_else(..)?)?;
/// category.update(form, &db).await?;
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IfUnmodifiedSince(Option<i64>);

impl IfUnmodifiedSince {
    /// Se a requisição trouxe uma data que vale (sem `If-Match`).
    pub fn is_present(&self) -> bool {
        self.0.is_some()
    }

    /// Sem data, passa; com ela, o recurso não pode ter mudado depois dela.
    ///
    /// # Errors
    ///
    /// `412` com `RORS-WEB-412` se `current` é mais novo que a data do cliente.
    pub fn check(&self, current: &LastModified) -> Result<(), AppError> {
        match self.0 {
            Some(since) if current.unix_secs() > since => Err(AppError::new(
                StatusCode::PRECONDITION_FAILED,
                "RORS-WEB-412",
                "O recurso mudou depois da data em `If-Unmodified-Since`: busque a versão atual (o `Last-Modified` novo) e refaça a alteração sobre ela.",
            )),
            _ => Ok(()),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for IfUnmodifiedSince {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if parts.headers.contains_key(header::IF_MATCH) {
            return Ok(Self(None));
        }
        Ok(Self(
            parts
                .headers
                .get(header::IF_UNMODIFIED_SINCE)
                .and_then(|v| v.to_str().ok())
                .and_then(crate::http_date::parse),
        ))
    }
}

/// Maior corpo que recebe `ETag`; acima disso, a resposta passa sem ele.
pub(crate) const MAX_BODY: u64 = 1024 * 1024;

/// O que a requisição diz ao `ETag`, lido antes de ela seguir adiante.
///
/// Vive dentro da camada do prazo, sem camada própria: cada camada custa alocações em toda
/// requisição (ADR 0062).
#[derive(Debug)]
pub(crate) enum Conditional {
    /// Não é `GET`, ou o `ETag` está desligado e não veio `If-Modified-Since`: a resposta passa
    /// intacta. No `HEAD` o corpo chega vazio, e o hash dele não seria o do `GET`.
    Skip,
    /// `GET`, com o que a requisição trouxe.
    Get {
        /// `web.etag`: se a resposta recebe o `ETag` automático.
        etag: bool,
        if_none_match: Option<HeaderValue>,
        /// O `If-Modified-Since` em segundos desde 1970, quando é uma data HTTP e não veio
        /// `If-None-Match` (RFC 9110 §13.1.3: com os dois, vale só a etiqueta).
        if_modified_since: Option<i64>,
    },
}

impl Conditional {
    pub(crate) fn of(req: &Request, etag: bool) -> Self {
        if req.method() != Method::GET {
            return Self::Skip;
        }
        let headers = req.headers();
        let if_none_match = headers.get(header::IF_NONE_MATCH).cloned();
        let if_modified_since = match if_none_match {
            Some(_) => None,
            // Uma data inválida é ignorada (RFC 9110 §13.1.3), e a resposta segue completa.
            None => {
                headers.get(header::IF_MODIFIED_SINCE).and_then(|v| v.to_str().ok()).and_then(crate::http_date::parse)
            }
        };
        if !etag && if_modified_since.is_none() {
            return Self::Skip;
        }
        Self::Get { etag, if_none_match, if_modified_since }
    }

    /// Põe o `ETag` na resposta, ou troca por `304` se o cliente já tem o mesmo corpo ou se o
    /// `Last-Modified` da action não é mais novo que o `If-Modified-Since`.
    pub(crate) async fn apply(self, response: Response) -> Response {
        match self {
            Self::Skip => response,
            Self::Get { etag, if_none_match, if_modified_since } => {
                // O `ETag` primeiro: o `304` leva o mesmo `ETag` que o `200` levaria (RFC 9110 §15.4.5).
                let response = if etag { tag(response, if_none_match.as_ref()).await } else { response };
                match if_modified_since {
                    Some(since) if unmodified_since(&response, since) => not_modified(response),
                    _ => response,
                }
            }
        }
    }
}

/// Se a resposta é um `200` revalidável (sem `no-store`) com `Last-Modified` que não passa de
/// `since`. A sessão marca `no-store` quando grava um cookie novo: essa resposta segue inteira.
fn unmodified_since(response: &Response, since: i64) -> bool {
    response.status() == StatusCode::OK
        && !no_store(response.headers())
        && response
            .headers()
            .get(header::LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .and_then(crate::http_date::parse)
            .is_some_and(|modified| modified <= since)
}

/// A resposta vira `304` sem corpo; os demais cabeçalhos ficam.
fn not_modified(response: Response) -> Response {
    let (mut parts, _body) = response.into_parts();
    parts.status = StatusCode::NOT_MODIFIED;
    strip_content_headers(&mut parts.headers);
    Response::from_parts(parts, Body::empty())
}

/// Se a resposta recebe `ETag`: `200`, sem `ETag` próprio, sem `no-store` e com corpo de
/// tamanho conhecido até [`MAX_BODY`].
fn taggable(response: &Response) -> bool {
    let headers = response.headers();
    response.status() == StatusCode::OK
        && !headers.contains_key(header::ETAG)
        && !no_store(headers)
        && response.body().size_hint().exact().is_some_and(|len| len <= MAX_BODY)
}

async fn tag(response: Response, if_none_match: Option<&HeaderValue>) -> Response {
    if !taggable(&response) {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let limit = usize::try_from(MAX_BODY).unwrap_or(usize::MAX);
    let Some(bytes) = whole_body(body, limit).await else {
        // O corpo de tamanho exato falhou na leitura: a resposta já não pode ser entregue inteira.
        return AppError::internal("corpo da resposta ilegível ao calcular o ETag").into_response();
    };
    let etag = etag_of(&bytes);
    if if_none_match.is_some_and(|value| matches(value, &etag)) {
        parts.status = StatusCode::NOT_MODIFIED;
        strip_content_headers(&mut parts.headers);
        parts.headers.insert(header::ETAG, etag);
        return Response::from_parts(parts, Body::empty());
    }
    parts.headers.insert(header::ETAG, etag);
    Response::from_parts(parts, Body::from(bytes))
}

/// O corpo inteiro, até `limit` bytes, ou `None` se a leitura falhar ou passar do limite. Um
/// corpo de um pedaço só, o caso comum, volta como veio, sem cópia e sem a fila que o
/// `axum::body::to_bytes` aloca em toda resposta (ADR 0062). Os *trailers* são descartados, como
/// no `to_bytes`.
async fn whole_body(mut body: Body, limit: usize) -> Option<Bytes> {
    let mut first: Option<Bytes> = None;
    let mut joined: Vec<u8> = Vec::new();
    let mut total = 0usize;
    while let Some(frame) = std::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx)).await {
        let Ok(data) = frame.ok()?.into_data() else { continue };
        total = total.checked_add(data.len()).filter(|t| *t <= limit)?;
        match first.take() {
            None if joined.is_empty() => first = Some(data),
            Some(previous) => {
                joined.extend_from_slice(&previous);
                joined.extend_from_slice(&data);
            }
            None => joined.extend_from_slice(&data),
        }
    }
    Some(first.unwrap_or_else(|| Bytes::from(joined)))
}

/// `Cache-Control: no-store`: a resposta não é guardada, então não é revalidada com `304`.
fn no_store(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::CACHE_CONTROL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.split(',').any(|d| d.trim().eq_ignore_ascii_case("no-store")))
}

/// `ETag` forte: os primeiros 16 bytes do SHA-256 do corpo, em hexadecimal e entre aspas.
fn etag_of(body: &[u8]) -> HeaderValue {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(body);
    let mut quoted = [b'"'; 34];
    let nibbles = digest.iter().take(16).flat_map(|b| [b >> 4, b & 0x0f]);
    for (slot, nibble) in quoted.iter_mut().skip(1).zip(nibbles) {
        *slot = HEX.get(usize::from(nibble)).copied().unwrap_or(b'0');
    }
    HeaderValue::from_bytes(&quoted).unwrap_or_else(|_| HeaderValue::from_static("\"\""))
}

/// Comparação fraca do `If-None-Match` (RFC 9110 §13.1.2): `*` ou uma das etiquetas, com ou sem `W/`.
fn matches(if_none_match: &HeaderValue, etag: &HeaderValue) -> bool {
    let Ok(list) = if_none_match.to_str() else { return false };
    let Ok(ours) = etag.to_str() else { return false };
    list.split(',')
        .map(str::trim)
        .any(|candidate| candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == ours)
}

/// Um `304` não tem corpo: os cabeçalhos que o descrevem saem.
fn strip_content_headers(headers: &mut HeaderMap) {
    for name in [header::CONTENT_LENGTH, header::CONTENT_TYPE, header::CONTENT_ENCODING] {
        headers.remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(s: &str) -> HeaderValue {
        HeaderValue::from_str(s).unwrap()
    }

    #[test]
    fn last_modified_parses_an_http_date_and_converts_to_system_time() {
        let date = LastModified::parse("Fri, 24 May 2013 00:00:00 GMT").expect("IMF-fixdate");
        assert_eq!(date.unix_secs(), 1_369_353_600);
        assert_eq!(date.to_system_time(), std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_369_353_600));
        assert_eq!(LastModified::parse("Friday, 24-May-13 00:00:00 GMT"), Some(date), "RFC 850");
        assert_eq!(LastModified::parse("ontem"), None);
    }

    #[test]
    fn if_match_uses_the_strong_comparison_and_require_demands_the_header() {
        let current = ETag::of_bytes(b"v2");
        let header = |s: &str| IfMatch(Some(s.to_owned()));
        assert!(IfMatch(None).check(&current).is_ok(), "sem If-Match, passa");
        assert!(header(current.as_str()).check(&current).is_ok());
        assert!(header(&format!("\"x\", {current}")).check(&current).is_ok(), "lista");
        assert!(header("*").check(&current).is_ok());
        let weak = header(&format!("W/{current}")).check(&current).unwrap_err();
        assert_eq!((weak.status(), weak.code()), (StatusCode::PRECONDITION_FAILED, "RORS-WEB-412"), "W/ nunca casa");
        let stale = header(ETag::of_bytes(b"v1").as_str()).check(&current).unwrap_err();
        assert_eq!(stale.code(), "RORS-WEB-412");
        let missing = IfMatch(None).require(&current).unwrap_err();
        assert_eq!((missing.status(), missing.code()), (StatusCode::PRECONDITION_REQUIRED, "RORS-WEB-428"));
        assert!(header(current.as_str()).require(&current).is_ok());
    }

    #[test]
    fn of_json_matches_the_etag_of_the_serialized_body() {
        let value = serde_json::json!({ "id": 1, "name": "Calçados" });
        let body = serde_json::to_vec(&value).unwrap();
        assert_eq!(ETag::of_json(&value).unwrap(), ETag::of_bytes(&body));
        assert_eq!(ETag::of_bytes(&body).0, etag_of(&body), "a mesma do ETag automático");
        let bad: std::collections::HashMap<(u8, u8), u8> = [((1, 2), 3)].into();
        assert_eq!(ETag::of_json(&bad).unwrap_err().status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    /// Corpo de vários pedaços, entregues um por vez.
    struct Chunks(std::collections::VecDeque<&'static [u8]>);

    impl futures_core::Stream for Chunks {
        type Item = Result<Bytes, std::io::Error>;

        fn poll_next(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Self::Item>> {
            std::task::Poll::Ready(self.0.pop_front().map(|chunk| Ok(Bytes::from_static(chunk))))
        }
    }

    fn chunks(parts: &[&'static [u8]]) -> Body {
        Body::from_stream(Chunks(parts.iter().copied().collect()))
    }

    #[tokio::test]
    async fn the_whole_body_keeps_a_single_chunk_and_joins_several_up_to_the_limit() {
        let single = Bytes::from_static(b"{\"ok\":true}");
        let read = whole_body(Body::from(single.clone()), 64).await.expect("um pedaço");
        assert_eq!(read.as_ptr(), single.as_ptr(), "um pedaço só volta sem cópia");

        assert_eq!(whole_body(chunks(&[b"ab", b"cd", b"e"]), 64).await.as_deref(), Some(&b"abcde"[..]));
        assert_eq!(whole_body(chunks(&[b"", b"xy"]), 64).await.as_deref(), Some(&b"xy"[..]));
        assert_eq!(whole_body(chunks(&[]), 64).await.as_deref(), Some(&b""[..]));
        assert_eq!(whole_body(chunks(&[b"abc", b"de"]), 5).await.as_deref(), Some(&b"abcde"[..]));
        assert!(whole_body(chunks(&[b"abc", b"def"]), 5).await.is_none(), "passa do limite");
        assert!(whole_body(Body::from("abcdef"), 5).await.is_none(), "um pedaço acima do limite");
    }

    #[test]
    fn etag_is_a_strong_quoted_digest_of_the_body() {
        let a = etag_of(b"{\"ok\":true}");
        assert_eq!(a.len(), 34, "32 dígitos hexadecimais entre aspas: {a:?}");
        assert!(a.to_str().unwrap().starts_with('"') && !a.to_str().unwrap().starts_with("W/"));
        assert_eq!(a, etag_of(b"{\"ok\":true}"), "o mesmo corpo, a mesma etiqueta");
        assert_ne!(a, etag_of(b"{\"ok\":false}"));
    }

    #[test]
    fn if_none_match_compares_weakly_against_any_tag_in_the_list() {
        let ours = value("\"abc\"");
        assert!(matches(&value("\"abc\""), &ours));
        assert!(matches(&value("W/\"abc\""), &ours), "comparação fraca");
        assert!(matches(&value("\"x\", \"abc\""), &ours));
        assert!(matches(&value("*"), &ours));
        assert!(!matches(&value("\"abcd\""), &ours));
        assert!(!matches(&value("abc"), &ours), "sem aspas não é a mesma etiqueta");
        assert!(!matches(&value(""), &ours));
    }

    /// O exemplo da RFC 9110 §5.6.7.
    const MODIFIED: &str = "Sun, 06 Nov 1994 08:49:37 GMT";

    async fn conditional(
        etag: bool,
        method: Method,
        request: &[(header::HeaderName, &str)],
        status: StatusCode,
    ) -> Response {
        let mut req = Request::builder().method(method).uri("/x");
        for (name, value) in request {
            req = req.header(name, *value);
        }
        let req = req.body(Body::empty()).unwrap();
        let mut response = Response::new(Body::from("corpo"));
        *response.status_mut() = status;
        response.headers_mut().insert(header::LAST_MODIFIED, value(MODIFIED));
        response.headers_mut().insert(header::CONTENT_TYPE, value("text/plain"));
        Conditional::of(&req, etag).apply(response).await
    }

    async fn body_of(response: Response) -> Vec<u8> {
        axum::body::to_bytes(response.into_body(), 1024).await.unwrap().to_vec()
    }

    #[tokio::test]
    async fn if_modified_since_answers_304_when_the_resource_did_not_change_after_it() {
        let ims = |date: &'static str| [(header::IF_MODIFIED_SINCE, date)];
        for (etag, date) in [(true, MODIFIED), (true, "Mon, 07 Nov 1994 00:00:00 GMT"), (false, MODIFIED)] {
            let res = conditional(etag, Method::GET, &ims(date), StatusCode::OK).await;
            assert_eq!(res.status(), StatusCode::NOT_MODIFIED, "{date} (etag = {etag})");
            assert_eq!(res.headers()[header::LAST_MODIFIED], MODIFIED);
            assert!(!res.headers().contains_key(header::CONTENT_TYPE));
            assert_eq!(res.headers().contains_key(header::ETAG), etag, "o 304 leva o ETag que o 200 levaria");
            assert!(body_of(res).await.is_empty());
        }
        let newer = conditional(true, Method::GET, &ims("Sun, 06 Nov 1994 08:49:36 GMT"), StatusCode::OK).await;
        assert_eq!(newer.status(), StatusCode::OK, "mudou depois da data do cliente");
        assert_eq!(body_of(newer).await, b"corpo");
    }

    #[tokio::test]
    async fn if_modified_since_is_ignored_with_if_none_match_an_invalid_date_or_another_answer() {
        let later = "Mon, 07 Nov 1994 00:00:00 GMT";
        let with_tag = conditional(
            true,
            Method::GET,
            &[(header::IF_NONE_MATCH, "\"outra\""), (header::IF_MODIFIED_SINCE, later)],
            StatusCode::OK,
        )
        .await;
        assert_eq!(with_tag.status(), StatusCode::OK, "RFC 9110 §13.1.3: vale só a etiqueta");
        for (method, date, status) in [
            (Method::GET, "ontem", StatusCode::OK),
            (Method::POST, later, StatusCode::OK),
            (Method::GET, later, StatusCode::CREATED),
        ] {
            let res = conditional(true, method.clone(), &[(header::IF_MODIFIED_SINCE, date)], status).await;
            assert_eq!(res.status(), status, "{method} {date}");
            assert_eq!(body_of(res).await, b"corpo");
        }
    }

    /// Achado da auditoria do ADR 0330: a sessão marca `no-store` quando grava um cookie novo,
    /// e essa resposta não vira `304` pela data, como já não virava pelo `ETag`.
    #[tokio::test]
    async fn a_no_store_response_is_not_revalidated_by_date() {
        let mut response = Response::new(Body::from("corpo"));
        response.headers_mut().insert(header::LAST_MODIFIED, value(MODIFIED));
        response.headers_mut().insert(header::CACHE_CONTROL, value("private, no-store"));
        response.headers_mut().insert(header::SET_COOKIE, value("sessao=nova"));
        for etag in [true, false] {
            let req = Request::get("/x").header(header::IF_MODIFIED_SINCE, MODIFIED).body(Body::empty()).unwrap();
            let mut copy = Response::new(Body::from("corpo"));
            *copy.headers_mut() = response.headers().clone();
            let res = Conditional::of(&req, etag).apply(copy).await;
            assert_eq!(res.status(), StatusCode::OK, "etag = {etag}");
            assert_eq!(body_of(res).await, b"corpo");
        }
    }

    #[tokio::test]
    async fn if_unmodified_since_refuses_a_resource_changed_after_the_client_date() {
        async fn read(headers: &[(header::HeaderName, &str)]) -> IfUnmodifiedSince {
            let mut req = Request::put("/x");
            for (name, value) in headers {
                req = req.header(name, *value);
            }
            let (mut parts, ()) = req.body(()).unwrap().into_parts();
            let Ok(read) = IfUnmodifiedSince::from_request_parts(&mut parts, &()).await;
            read
        }
        let at = LastModified::from_unix_secs(784_111_777).unwrap();
        let later = LastModified::from_unix_secs(784_111_778).unwrap();
        let since = read(&[(header::IF_UNMODIFIED_SINCE, MODIFIED)]).await;
        assert!(since.is_present());
        assert!(since.check(&at).is_ok(), "não mudou depois da data");
        let changed = since.check(&later).unwrap_err();
        assert_eq!((changed.status(), changed.code()), (StatusCode::PRECONDITION_FAILED, "RORS-WEB-412"));
        assert!(changed.to_string().contains("`Last-Modified` novo"), "a mensagem fala da data: {changed}");

        // Ignorado: sem o cabeçalho, com uma data inválida e com `If-Match` (RFC 9110 §13.1.4).
        for headers in [
            &[][..],
            &[(header::IF_UNMODIFIED_SINCE, "ontem")][..],
            &[(header::IF_UNMODIFIED_SINCE, MODIFIED), (header::IF_MATCH, "*")][..],
        ] {
            let ignored = read(headers).await;
            assert!(!ignored.is_present() && ignored.check(&later).is_ok(), "{headers:?}");
        }
    }

    #[test]
    fn last_modified_takes_the_dates_an_http_date_can_carry() {
        let at = LastModified::from_unix_secs(784_111_777).unwrap();
        assert_eq!(at.to_string(), MODIFIED);
        assert_eq!(LastModified::from_unix_micros(784_111_777_999_999), Some(at), "a fração é descartada");
        assert_eq!(LastModified::from_unix_secs(-1), None);
        assert_eq!(LastModified::from_unix_micros(-1), None, "antes de 1970");
        assert_eq!(LastModified::from_unix_secs(253_402_300_800), None, "depois de 9999");
        let file = std::time::UNIX_EPOCH + std::time::Duration::from_secs(784_111_777);
        assert_eq!(LastModified::from_system_time(file), Some(at));
        let response = (at, ()).into_response();
        assert_eq!(response.headers()[header::LAST_MODIFIED], MODIFIED);
    }

    #[test]
    fn only_complete_small_ok_responses_without_no_store_or_own_etag_are_tagged() {
        let ok = || Response::new(Body::from("corpo"));
        assert!(taggable(&ok()));
        let mut created = ok();
        *created.status_mut() = StatusCode::CREATED;
        assert!(!taggable(&created));
        let mut own = ok();
        own.headers_mut().insert(header::ETAG, value("\"dela\""));
        assert!(!taggable(&own));
        let mut private = ok();
        private.headers_mut().insert(header::CACHE_CONTROL, value("private, No-Store"));
        assert!(!taggable(&private));
        let big = Response::new(Body::from(vec![b'x'; usize::try_from(MAX_BODY).unwrap() + 1]));
        assert!(!taggable(&big), "acima do limite não lê o corpo");
    }
}
