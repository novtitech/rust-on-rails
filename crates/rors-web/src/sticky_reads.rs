//! *Sticky reads* (ADR 0207): numa requisição de escrita, e por `database.sticky_reads` nas
//! seguintes do mesmo cliente, o `db.reader()` usa o primário, que já tem o que foi escrito.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::Request;
use axum::http::{HeaderMap, Method, header};
use axum::response::{IntoResponse, Response};

use crate::cookies::Cookie;
use crate::middleware::{Inner, Next};

/// O nome do cookie, sem o prefixo `__Host-` que o [`Cookie`] acrescenta.
const NAME: &str = "rors_primary";
/// O nome como chega na requisição.
const COOKIE: &str = "__Host-rors_primary";

/// A camada: só existe com `database.reader_url` e um prazo maior que zero.
#[derive(Debug)]
pub(crate) struct StickyReads {
    /// O prazo em segundos inteiros, pelo menos 1.
    window: u64,
}

impl StickyReads {
    pub(crate) fn new(window: Duration) -> Self {
        Self { window: window.as_secs().max(1) }
    }

    pub(crate) async fn handle<S: Inner>(self: Arc<Self>, req: Request, next: Next<S>) -> Response {
        let now = now_secs();
        let write = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
        let response = if write || self.recent(req.headers(), now) {
            rors_core::read_routing::on_primary(next.run(req)).await
        } else {
            next.run(req).await
        };
        if !write {
            return response;
        }
        // Até quando as leituras deste cliente vão para o primário. Um erro aqui só tira a
        // aderência das próximas requisições: a resposta segue sem o cookie.
        let until = now.saturating_add(self.window).to_string();
        match Cookie::new(NAME, &until) {
            Ok(cookie) => (cookie.max_age(Duration::from_secs(self.window)), response).into_response(),
            Err(_) => response,
        }
    }

    /// Se o cookie diz que a última escrita do cliente foi há menos que o prazo. Um valor
    /// adiante do prazo (editado à mão) não vale: o cliente não prende as próprias leituras ao
    /// primário por mais tempo que o configurado.
    fn recent(&self, headers: &HeaderMap, now: u64) -> bool {
        cookie(headers)
            .and_then(|v| v.parse::<u64>().ok())
            .is_some_and(|until| until > now && until <= now.saturating_add(self.window))
    }
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(k, v)| (k == COOKIE).then_some(v))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(value: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_str(&format!("outro=1; {COOKIE}={value}")).unwrap());
        h
    }

    #[test]
    fn only_a_cookie_inside_the_window_keeps_reads_on_the_primary() {
        let sticky = StickyReads::new(Duration::from_secs(5));
        let now = 1_000;
        assert!(sticky.recent(&headers("1003"), now));
        assert!(!sticky.recent(&headers("1000"), now), "venceu");
        assert!(!sticky.recent(&headers("9999999"), now), "adiante do prazo: editado");
        assert!(!sticky.recent(&headers("x"), now));
        assert!(!sticky.recent(&HeaderMap::new(), now));
        assert_eq!(StickyReads::new(Duration::from_millis(200)).window, 1, "menos de 1s vira 1s");
    }
}
