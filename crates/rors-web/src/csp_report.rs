//! Relatórios de violação da CSP (ADR 0119): o endpoint que o `report-uri` da política aponta.
//!
//! O navegador envia o relatório sozinho, de qualquer página da aplicação, com os cookies dela.
//! O corpo é entrada não confiável: lido até [`MAX_BODY`], com no máximo [`MAX_REPORTS`]
//! relatórios por requisição. Do relatório ficam só a diretiva (de uma lista fixa), a origem
//! do recurso bloqueado e o path da página, sem query: nada de valores, tokens ou dados da
//! URL. A resposta é sempre `204`, para não dar a quem envia nenhuma informação.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::Request;
use axum::http::StatusCode;
use serde_json::Value;

/// Maior corpo lido; um relatório real tem menos de 2 KiB.
const MAX_BODY: usize = 16 * 1024;
/// Relatórios por requisição (`application/reports+json` manda uma lista).
const MAX_REPORTS: usize = 10;
/// Linhas de log por segundo, no processo: um ataque que dispara violações não inunda o log.
const LOGS_PER_SECOND: u64 = 10;
/// Maior path de página registrado no log.
const MAX_PATH: usize = 200;

/// Diretivas contadas pelo nome; as demais viram `other`.
pub(crate) const DIRECTIVES: [&str; 22] = [
    "default-src",
    "script-src",
    "script-src-elem",
    "script-src-attr",
    "style-src",
    "style-src-elem",
    "style-src-attr",
    "img-src",
    "font-src",
    "connect-src",
    "media-src",
    "object-src",
    "frame-src",
    "child-src",
    "worker-src",
    "manifest-src",
    "base-uri",
    "form-action",
    "frame-ancestors",
    "require-trusted-types-for",
    "trusted-types",
    "other",
];

static COUNTS: [AtomicU64; DIRECTIVES.len()] = [const { AtomicU64::new(0) }; DIRECTIVES.len()];
/// Segundo do relógio e linhas de log nele, para o limite de [`LOGS_PER_SECOND`].
static LOG_SECOND: AtomicU64 = AtomicU64::new(0);
static LOG_COUNT: AtomicU64 = AtomicU64::new(0);

/// Uma violação, já reduzida ao que pode ir para log e métrica.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Violation {
    pub directive: &'static str,
    pub blocked: String,
    pub page: String,
}

/// O endpoint: lê, registra e responde `204`.
pub(crate) async fn receive(req: Request) -> StatusCode {
    // Corpo grande demais ou que não chega inteiro: descartado, com a mesma resposta.
    if let Ok(bytes) = axum::body::to_bytes(req.into_body(), MAX_BODY).await {
        for violation in parse(&bytes) {
            record(&violation);
        }
    }
    StatusCode::NO_CONTENT
}

/// As violações de um corpo `application/csp-report` (`{"csp-report": {..}}`) ou
/// `application/reports+json` (`[{"type": "csp-violation", "body": {..}}]`).
pub(crate) fn parse(bytes: &[u8]) -> Vec<Violation> {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else { return Vec::new() };
    let bodies: Vec<&Value> = match &value {
        Value::Object(map) => map.get("csp-report").into_iter().collect(),
        Value::Array(items) => items
            .iter()
            .filter(|item| item.get("type").and_then(Value::as_str) == Some("csp-violation"))
            .filter_map(|item| item.get("body"))
            .collect(),
        _ => Vec::new(),
    };
    bodies.into_iter().take(MAX_REPORTS).filter_map(violation).collect()
}

fn violation(body: &Value) -> Option<Violation> {
    let field = |names: &[&str]| names.iter().find_map(|n| body.get(*n).and_then(Value::as_str));
    let directive = field(&["effective-directive", "effectiveDirective", "violated-directive", "violatedDirective"])?;
    Some(Violation {
        directive: directive_name(directive),
        blocked: blocked_origin(field(&["blocked-uri", "blockedURL"]).unwrap_or_default()),
        page: page_path(field(&["document-uri", "documentURL"]).unwrap_or_default()),
    })
}

/// O nome da diretiva, da lista fixa: a primeira palavra (`violated-directive` traz o valor).
fn directive_name(raw: &str) -> &'static str {
    let name = raw.split_ascii_whitespace().next().unwrap_or_default();
    DIRECTIVES.iter().find(|d| d.eq_ignore_ascii_case(name)).copied().unwrap_or("other")
}

/// O que foi bloqueado: uma palavra-chave da CSP ou só a origem da URL.
fn blocked_origin(raw: &str) -> String {
    const KEYWORDS: [&str; 6] = ["inline", "eval", "wasm-eval", "self", "trusted-types-policy", "trusted-types-sink"];
    if let Some(keyword) = KEYWORDS.iter().find(|k| raw.eq_ignore_ascii_case(k)) {
        return (*keyword).to_owned();
    }
    match raw.split_once("://") {
        Some((scheme, rest)) => {
            let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
            let host = host.rsplit('@').next().unwrap_or_default();
            let valid = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-.:[]".contains(c));
            if valid(scheme) && valid(host) {
                format!("{}://{}", scheme.to_ascii_lowercase(), host.to_ascii_lowercase())
            } else {
                "other".to_owned()
            }
        }
        None if raw.is_empty() => String::new(),
        None => "other".to_owned(),
    }
}

/// O path da página, sem origem, query nem fragmento, e curto.
fn page_path(raw: &str) -> String {
    let rest =
        raw.split_once("://").map_or(raw, |(_, rest)| rest.find('/').map_or("", |i| rest.get(i..).unwrap_or("")));
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    path.chars().filter(|c| !c.is_control()).take(MAX_PATH).collect()
}

fn record(violation: &Violation) {
    let index = DIRECTIVES.iter().position(|d| *d == violation.directive).unwrap_or(DIRECTIVES.len() - 1);
    if let Some(count) = COUNTS.get(index) {
        count.fetch_add(1, Ordering::Relaxed);
    }
    if allow_log() {
        tracing::warn!(
            target: "rors.csp",
            directive = violation.directive,
            blocked = %violation.blocked,
            page = %violation.page,
            "violação da CSP relatada pelo navegador"
        );
    }
}

fn allow_log() -> bool {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if LOG_SECOND.swap(now, Ordering::Relaxed) != now {
        LOG_COUNT.store(0, Ordering::Relaxed);
    }
    LOG_COUNT.fetch_add(1, Ordering::Relaxed) < LOGS_PER_SECOND
}

/// As violações contadas por diretiva, para o `/metrics`; só as que já aconteceram.
pub(crate) fn counts() -> Vec<(&'static str, u64)> {
    DIRECTIVES.iter().zip(COUNTS.iter()).map(|(d, c)| (*d, c.load(Ordering::Relaxed))).filter(|(_, n)| *n > 0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(body: &str) -> Request {
        Request::builder()
            .method("POST")
            .uri("/_rors/csp-report")
            .body(axum::body::Body::from(body.to_owned()))
            .unwrap()
    }

    #[test]
    fn the_legacy_report_keeps_only_the_directive_origin_and_path() {
        let body = r#"{"csp-report": {"document-uri": "https://loja.test/pedidos/7?token=segredo#x",
            "violated-directive": "script-src-elem 'nonce-abc'", "effective-directive": "script-src-elem",
            "blocked-uri": "https://user:senha@cdn.mal.test/x.js?k=1", "original-policy": "..."}}"#;
        assert_eq!(
            parse(body.as_bytes()),
            [Violation {
                directive: "script-src-elem",
                blocked: "https://cdn.mal.test".into(),
                page: "/pedidos/7".into()
            }]
        );
    }

    #[test]
    fn the_reporting_api_list_is_read_and_limited() {
        let one = r#"{"type": "csp-violation", "body": {"documentURL": "https://loja.test/", "effectiveDirective": "img-src", "blockedURL": "inline"}}"#;
        let other = r#"{"type": "deprecation", "body": {"effectiveDirective": "img-src"}}"#;
        let list = format!("[{other},{}]", vec![one; 30].join(","));
        let found = parse(list.as_bytes());
        assert_eq!(found.len(), MAX_REPORTS);
        assert_eq!(
            found.first(),
            Some(&Violation { directive: "img-src", blocked: "inline".into(), page: "/".into() })
        );
    }

    #[test]
    fn unknown_or_malformed_input_is_reduced_or_dropped() {
        assert!(parse(b"nao e json").is_empty());
        assert!(parse(br#"{"outra": 1}"#).is_empty());
        assert!(parse(br#"{"csp-report": {"blocked-uri": "x"}}"#).is_empty(), "sem diretiva");
        let odd =
            parse(br#"{"csp-report": {"effective-directive": "inventada", "blocked-uri": "javascript:alert(1)"}}"#);
        assert_eq!(odd, [Violation { directive: "other", blocked: "other".into(), page: String::new() }]);
        assert_eq!(blocked_origin("https://<script>/"), "other");
    }

    #[tokio::test]
    async fn every_request_gets_no_content_and_counts_its_violations() {
        let body = r#"{"csp-report": {"effective-directive": "manifest-src", "blocked-uri": "eval"}}"#;
        let before = counts().into_iter().find(|(d, _)| *d == "manifest-src").map_or(0, |(_, n)| n);
        assert_eq!(receive(request(body)).await, StatusCode::NO_CONTENT);
        assert_eq!(receive(request(&"x".repeat(MAX_BODY + 1))).await, StatusCode::NO_CONTENT);
        let after = counts().into_iter().find(|(d, _)| *d == "manifest-src").map_or(0, |(_, n)| n);
        assert_eq!(after, before + 1);
    }
}
