//! W3C Trace Context (ADR 0183): o `traceparent` da entrada aparece no span da requisição, e o
//! extrator [`TraceContext`] o repassa às chamadas de saída.

use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue};
use rors_core::Ctx;

use crate::error::AppError;

/// O cabeçalho da W3C Trace Context.
pub(crate) const TRACEPARENT: &str = "traceparent";

/// O cabeçalho com o estado de cada sistema do trace (W3C Trace Context, ADR 0203).
pub(crate) const TRACESTATE: &str = "tracestate";

/// Membros aceitos no `tracestate` (o limite da especificação).
const MAX_TRACESTATE_MEMBERS: usize = 32;

/// Tamanho máximo do `tracestate` repassado, em bytes (o mínimo que a especificação manda
/// propagar). Maior que isso, o cabeçalho inteiro é descartado: a memória por requisição fica
/// limitada e nada é cortado no meio.
const MAX_TRACESTATE_BYTES: usize = 512;

/// O `tracestate` normalizado (membros separados por `,`, sem espaços nem membros vazios), ou
/// `None` se algum cabeçalho for inválido, se houver chave repetida ou se passar dos limites: um
/// `tracestate` inválido é descartado inteiro, como manda a especificação.
pub(crate) fn tracestate(headers: &HeaderMap) -> Option<String> {
    let mut members: Vec<&str> = Vec::new();
    let mut keys: Vec<&str> = Vec::new();
    for value in headers.get_all(TRACESTATE) {
        let value = value.to_str().ok()?;
        for member in value.split(',') {
            let member = member.trim_matches([' ', '\t']);
            if member.is_empty() {
                continue;
            }
            let (key, val) = member.split_once('=')?;
            if !valid_key(key) || !valid_value(val) || keys.contains(&key) {
                return None;
            }
            keys.push(key);
            members.push(member);
            if members.len() > MAX_TRACESTATE_MEMBERS {
                return None;
            }
        }
    }
    let joined = members.join(",");
    (!joined.is_empty() && joined.len() <= MAX_TRACESTATE_BYTES).then_some(joined)
}

/// O cabeçalho W3C Baggage: pares `chave=valor` que acompanham a requisição pelos serviços
/// (ADR 0205).
pub(crate) const BAGGAGE: &str = "baggage";

/// Membros aceitos no `baggage` (o limite da especificação).
const MAX_BAGGAGE_MEMBERS: usize = 64;

/// Tamanho máximo do `baggage` repassado, em bytes (o limite da especificação).
const MAX_BAGGAGE_BYTES: usize = 8192;

/// O `baggage` normalizado (membros separados por `,`, sem espaços em volta de `=`, `;` e `,`
/// nem membros vazios), ou `None` se algum cabeçalho for inválido ou passar dos limites: como o
/// `tracestate`, um `baggage` inválido é descartado inteiro.
pub(crate) fn baggage(headers: &HeaderMap) -> Option<String> {
    let mut members: Vec<String> = Vec::new();
    for value in headers.get_all(BAGGAGE) {
        for member in value.to_str().ok()?.split(',') {
            let member = member.trim_matches([' ', '\t']);
            if member.is_empty() {
                continue;
            }
            let mut parts = member.split(';');
            let mut normalized = baggage_pair(parts.next()?, false)?;
            for property in parts {
                normalized.push(';');
                normalized.push_str(&baggage_pair(property, true)?);
            }
            members.push(normalized);
            if members.len() > MAX_BAGGAGE_MEMBERS {
                return None;
            }
        }
    }
    let joined = members.join(",");
    (!joined.is_empty() && joined.len() <= MAX_BAGGAGE_BYTES).then_some(joined)
}

/// `chave=valor` (ou só `chave`, numa propriedade) sem os espaços em volta.
fn baggage_pair(raw: &str, property: bool) -> Option<String> {
    let raw = raw.trim_matches([' ', '\t']);
    match raw.split_once('=') {
        Some((key, value)) => {
            let (key, value) = (key.trim_matches([' ', '\t']), value.trim_matches([' ', '\t']));
            (token(key) && value.bytes().all(baggage_octet)).then(|| format!("{key}={value}"))
        }
        None => (property && token(raw)).then(|| raw.to_owned()),
    }
}

/// `token` da RFC 9110: um ou mais `tchar`.
fn token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// `baggage-octet`: ASCII visível sem `"`, `,`, `;` e `\` (o resto vai em percent-encoding).
fn baggage_octet(b: u8) -> bool {
    (0x21..=0x7e).contains(&b) && !b"\",;\\".contains(&b)
}

/// `simple-key` ou `tenant-id@system-id`, em minúsculas.
fn valid_key(key: &str) -> bool {
    let rest = |s: &str, max: usize| {
        s.len() <= max && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-*/".contains(&b))
    };
    match key.split_once('@') {
        None => key.bytes().next().is_some_and(|b| b.is_ascii_lowercase()) && rest(key.get(1..).unwrap_or(""), 255),
        Some((tenant, system)) => {
            tenant.bytes().next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                && rest(tenant.get(1..).unwrap_or(""), 240)
                && system.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
                && rest(system.get(1..).unwrap_or(""), 13)
        }
    }
}

/// Até 256 caracteres ASCII visíveis ou espaços, sem `,` e `=`, sem espaço no fim.
fn valid_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && !value.ends_with(' ')
        && value.bytes().all(|b| (0x20..=0x7e).contains(&b) && b != b',' && b != b'=')
}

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
/// saída, com um `parent-id` novo a cada chamada, e [`TraceContext::tracestate`] o
/// `tracestate` recebido, que segue junto sem mudança, e [`TraceContext::baggage`] o `baggage`.
///
/// ```ignore
/// #[action(POST "/pedidos", name = "orders.create")]
/// pub async fn create(trace: TraceContext, ..) -> Result<..> {
///     let mut req = http.post(url).header("traceparent", trace.traceparent()?);
///     if let Some(state) = trace.tracestate() {
///         req = req.header("tracestate", state);
///     }
///     if let Some(baggage) = trace.baggage() {
///         req = req.header("baggage", baggage);
///     }
///     let res = req.send().await?;
///     ..
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceContext {
    trace_id: String,
    parent_id: Option<String>,
    flags: String,
    state: Option<String>,
    baggage: Option<String>,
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

    /// O `tracestate` recebido, para repassar junto do [`traceparent`](Self::traceparent) na
    /// chamada de saída; `None` num trace aberto aqui ou se o recebido era inválido ou passava
    /// de 32 membros ou 512 bytes.
    pub fn tracestate(&self) -> Option<&str> {
        self.state.as_deref()
    }

    /// O `baggage` (W3C) recebido, para repassar na chamada de saída: os pares `chave=valor`
    /// como chegaram, com os valores ainda em percent-encoding. Independe do `traceparent`;
    /// `None` sem o cabeçalho ou se ele era inválido ou passava de 64 membros ou 8192 bytes.
    ///
    /// O conteúdo vem do cliente: não confie nele para autorização e não o repasse a serviços
    /// de terceiros sem saber o que leva.
    pub fn baggage(&self) -> Option<&str> {
        self.baggage.as_deref()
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
        let baggage = enabled.then(|| baggage(&parts.headers)).flatten();
        let incoming =
            enabled.then(|| parts.headers.get(TRACEPARENT)).flatten().and_then(|v| v.to_str().ok()).and_then(parse);
        match incoming {
            Some((trace_id, parent_id, flags)) => Ok(Self {
                trace_id: trace_id.to_owned(),
                parent_id: Some(parent_id.to_owned()),
                flags: flags.to_owned(),
                // Só acompanha um `traceparent` válido: sem ele, o estado não tem a que se referir.
                state: tracestate(&parts.headers),
                baggage,
            }),
            None => Ok(Self {
                trace_id: random_hex::<16>()?,
                parent_id: None,
                flags: "01".to_owned(),
                state: None,
                baggage,
            }),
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

    fn state(values: &[&str]) -> Option<String> {
        let mut headers = HeaderMap::new();
        for v in values {
            headers.append(TRACESTATE, HeaderValue::from_str(v).unwrap());
        }
        tracestate(&headers)
    }

    #[test]
    fn tracestate_is_normalized_and_combined_across_headers() {
        assert_eq!(
            state(&["rojo=00f067aa0ba902b7, congo=t61rcWkgMzE"]).as_deref(),
            Some("rojo=00f067aa0ba902b7,congo=t61rcWkgMzE")
        );
        assert_eq!(state(&["a=1", " ,\tb=2 "]).as_deref(), Some("a=1,b=2"), "dois cabeçalhos são uma lista");
        assert_eq!(
            state(&["fw529a3039@dt=x y", "0tenant@sys-1=ok"]).as_deref(),
            Some("fw529a3039@dt=x y,0tenant@sys-1=ok")
        );
        assert_eq!(state(&[]), None);
        assert_eq!(state(&[" , "]), None);
    }

    #[test]
    fn an_invalid_or_oversized_tracestate_is_dropped_whole() {
        for bad in ["Rojo=1", "1abc=1", "a=", "a=1,a=2", "a", "a=b=c", "a@B=1", "tenant@sistemalongo15x=1", "a=x\ty"] {
            assert_eq!(state(&["ok=1", bad]), None, "{bad}");
        }
        let many: Vec<String> = (0..33).map(|i| format!("k{i}=v")).collect();
        assert_eq!(state(&[&many.join(",")]), None, "mais de 32 membros");
        let thirty_two = many.get(..32).unwrap().join(",");
        assert!(state(&[&thirty_two]).is_some());
        let long = format!("a={},b={}", "x".repeat(256), "y".repeat(256));
        assert_eq!(state(&[&long]), None, "mais de 512 bytes");
    }

    fn bag(values: &[&str]) -> Option<String> {
        let mut headers = HeaderMap::new();
        for v in values {
            headers.append(BAGGAGE, HeaderValue::from_str(v).unwrap());
        }
        baggage(&headers)
    }

    #[test]
    fn baggage_is_normalized_with_properties_and_combined_across_headers() {
        assert_eq!(
            bag(&["userId = alice , serverNode=DF%2028;meta ; ttl = 30", "isProduction=false"]).as_deref(),
            Some("userId=alice,serverNode=DF%2028;meta;ttl=30,isProduction=false")
        );
        assert_eq!(bag(&["a=", " , "]).as_deref(), Some("a="), "valor vazio vale");
        assert_eq!(bag(&[]), None);
        assert_eq!(bag(&[" , "]), None);
    }

    #[test]
    fn an_invalid_or_oversized_baggage_is_dropped_whole() {
        for bad in ["semvalor", "=x", "a b=1", "a=x y", "a=\"x\"", "a=x\\y", "a=1;=p", "a=1;p q", "chave(1)=x"] {
            assert_eq!(bag(&["ok=1", bad]), None, "{bad}");
        }
        let many: Vec<String> = (0..65).map(|i| format!("k{i}=v")).collect();
        assert_eq!(bag(&[&many.join(",")]), None, "mais de 64 membros");
        assert!(bag(&[&many.get(..64).unwrap().join(",")]).is_some());
        let long = format!("a={}", "x".repeat(8191));
        assert_eq!(bag(&[&long]), None, "mais de 8192 bytes");
    }

    #[test]
    fn baggage_is_read_without_a_traceparent_but_not_when_turned_off() {
        let (parts, ()) = Request::get("/").header(BAGGAGE, "a=1").body(()).unwrap().into_parts();
        assert_eq!(TraceContext::read(&parts, true).unwrap().baggage(), Some("a=1"), "independe do traceparent");
        assert_eq!(TraceContext::read(&parts, false).unwrap().baggage(), None, "web.traceparent desligado");
    }

    #[test]
    fn tracestate_follows_only_a_valid_traceparent() {
        let with = |traceparent: &str| {
            let req = Request::get("/").header(TRACEPARENT, traceparent).header(TRACESTATE, "rojo=1");
            let (parts, ()) = req.body(()).unwrap().into_parts();
            TraceContext::read(&parts, true).unwrap()
        };
        assert_eq!(with(VALID).tracestate(), Some("rojo=1"));
        assert_eq!(with("lixo").tracestate(), None, "trace novo não herda estado");
    }
}
