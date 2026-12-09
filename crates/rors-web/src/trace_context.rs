//! W3C Trace Context (ADR 0183): o `traceparent` da entrada aparece no span da requisição, e o
//! extrator [`TraceContext`] o repassa às chamadas de saída.

use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue};
use rors_core::Ctx;

use crate::error::AppError;

/// O cabeçalho da W3C Trace Context.
pub(crate) const TRACEPARENT: &str = "traceparent";

/// O `trace-id`, o `parent-id` e as flags de um `traceparent` válido da versão `00`
/// (`00-<32 hex>-<16 hex>-<2 hex>`, em minúsculas, sem ids zerados); `None` se inválido, e aí
/// a requisição começa um trace novo, como manda a especificação.
pub(crate) fn parse(value: &str) -> Option<(&str, &str, &str)> {
    let mut parts = value.trim().split('-');
    let (version, trace_id, parent_id, flags) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let hex =
        |s: &str, len: usize| s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let zero = |s: &str| s.bytes().all(|b| b == b'0');
    (version == "00"
        && parts.next().is_none()
        && hex(trace_id, 32)
        && !zero(trace_id)
        && hex(parent_id, 16)
        && !zero(parent_id)
        && hex(flags, 2))
    .then_some((trace_id, parent_id, flags))
}

/// O `trace-id` do `traceparent` da requisição, sem alocar: o campo `trace_id` do span.
pub(crate) fn trace_id(headers: &HeaderMap) -> Option<&str> {
    headers.get(TRACEPARENT).and_then(|v| v.to_str().ok()).and_then(parse).map(|(trace_id, _, _)| trace_id)
}

/// O trace da requisição, para propagá-lo às chamadas HTTP de saída.
///
/// Com um `traceparent` válido na entrada (e `web.traceparent` ligado), continua aquele trace;
/// sem ele, abre um trace novo. [`TraceContext::traceparent`] dá o cabeçalho para a chamada de
/// saída, com um `parent-id` novo a cada chamada.
///
/// ```ignore
/// #[action(POST "/pedidos", name = "orders.create")]
/// pub async fn create(trace: TraceContext, ..) -> Result<..> {
///     let res = http.post(url).header("traceparent", trace.traceparent()?).send().await?;
///     ..
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceContext {
    trace_id: String,
    parent_id: Option<String>,
    flags: String,
}

impl TraceContext {
    /// O `trace-id` (32 dígitos hexadecimais), o mesmo do campo `trace_id` nos logs quando veio
    /// da requisição.
    pub fn trace_id(&self) -> &str {
        &self.trace_id
    }

    /// O `parent-id` recebido; `None` num trace aberto aqui.
    pub fn parent_id(&self) -> Option<&str> {
        self.parent_id.as_deref()
    }

    /// Se o trace foi aberto aqui, sem `traceparent` válido na entrada.
    pub fn is_new(&self) -> bool {
        self.parent_id.is_none()
    }

    /// O `traceparent` para uma chamada de saída: o mesmo `trace-id` e as mesmas flags, com um
    /// `parent-id` novo.
    ///
    /// # Errors
    ///
    /// `500` se o gerador aleatório do sistema falhar.
    pub fn traceparent(&self) -> Result<String, AppError> {
        let span = random_hex::<8>()?;
        Ok(format!("00-{}-{span}-{}", self.trace_id, self.flags))
    }

    fn read(parts: &Parts, enabled: bool) -> Result<Self, AppError> {
        let incoming =
            enabled.then(|| parts.headers.get(TRACEPARENT)).flatten().and_then(|v| v.to_str().ok()).and_then(parse);
        match incoming {
            Some((trace_id, parent_id, flags)) => Ok(Self {
                trace_id: trace_id.to_owned(),
                parent_id: Some(parent_id.to_owned()),
                flags: flags.to_owned(),
            }),
            None => Ok(Self { trace_id: random_hex::<16>()?, parent_id: None, flags: "01".to_owned() }),
        }
    }
}

/// `N` bytes aleatórios em hexadecimal, nunca todos zero.
fn random_hex<const N: usize>() -> Result<String, AppError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| AppError::internal("gerador aleatório do sistema indisponível"))?;
    if bytes.iter().all(|b| *b == 0)
        && let Some(last) = bytes.last_mut()
    {
        *last = 1;
    }
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl<S> FromRequestParts<S> for TraceContext
where
    Ctx: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let enabled = Ctx::from_ref(state).config().framework().web.traceparent;
        Self::read(parts, enabled)
    }
}

impl TryFrom<&TraceContext> for HeaderValue {
    type Error = AppError;

    /// O `traceparent` de saída como cabeçalho.
    fn try_from(trace: &TraceContext) -> Result<Self, Self::Error> {
        HeaderValue::try_from(trace.traceparent()?).map_err(|_| AppError::internal("`traceparent` inválido"))
    }
}

#[cfg(test)]
mod tests {
    use axum::http::Request;

    use super::*;

    const VALID: &str = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";

    #[test]
    fn only_valid_version_00_headers_are_read() {
        assert_eq!(parse(VALID), Some(("4bf92f3577b34da6a3ce929d0e0e4736", "00f067aa0ba902b7", "01")));
        for bad in [
            "",
            "01-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
            "00-4bf92f3577b34da6a3ce929d0e0e473-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-extra",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902bz-01",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_context_continues_or_opens_a_trace_and_makes_child_headers() {
        let (parts, ()) = Request::get("/").header(TRACEPARENT, VALID).body(()).unwrap().into_parts();
        let trace = TraceContext::read(&parts, true).unwrap();
        assert_eq!(trace.trace_id(), "4bf92f3577b34da6a3ce929d0e0e4736");
        assert_eq!(trace.parent_id(), Some("00f067aa0ba902b7"));
        let child = trace.traceparent().unwrap();
        let (trace_id, parent_id, flags) = parse(&child).unwrap();
        assert_eq!((trace_id, flags), ("4bf92f3577b34da6a3ce929d0e0e4736", "01"));
        assert_ne!(parent_id, "00f067aa0ba902b7", "um `parent-id` novo");
        assert_ne!(trace.traceparent().unwrap(), child, "outro a cada chamada");

        let off = TraceContext::read(&parts, false).unwrap();
        assert!(off.is_new() && off.trace_id() != trace.trace_id(), "desligado: trace novo");
        let (none, ()) = Request::get("/").body(()).unwrap().into_parts();
        let fresh = TraceContext::read(&none, true).unwrap();
        assert!(fresh.is_new() && parse(&fresh.traceparent().unwrap()).is_some());
    }
}
