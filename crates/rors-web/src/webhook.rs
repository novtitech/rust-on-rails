//! Webhooks recebidos (ADR 0361): o extrator [`Webhook<S>`] confere a assinatura HMAC-SHA256
//! e o horário de cada entrega antes de a action ver o corpo.
//!
//! O formato é o mesmo para qualquer fonte: o cabeçalho `t=<segundos unix>,v1=<hex>` (nome em
//! `webhooks.<nome>.header`), com o HMAC-SHA256 do texto `<t>.<corpo>` e o segredo de
//! `webhooks.<nome>.secret` como chave. Vários `v1=` são aceitos, para trocar o segredo sem
//! perder entregas. [`sign`] monta o cabeçalho, para os testes da aplicação.
//!
//! [`Webhook::first_delivery`] diz se o id de um evento chega pela primeira vez (ADR 0362),
//! com os ids guardados num [`WebhookDeliveries`]: em memória por padrão, ou no banco.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::{FromRef, FromRequest, Request};
use axum::http::StatusCode;
use hmac::{KeyInit, Mac};
use rors_core::Ctx;
use serde::de::DeserializeOwned;

use crate::AppError;

type HmacSha256 = hmac::Hmac<sha2::Sha256>;

/// Maior cabeçalho de assinatura lido, em bytes.
pub const MAX_SIGNATURE_HEADER_BYTES: usize = 1024;
/// Maior número de assinaturas `v1=` num cabeçalho.
pub const MAX_SIGNATURES: usize = 8;
/// Tamanho da saída do SHA-256, em bytes.
const MAC_BYTES: usize = 32;
/// Maior id de evento aceito por [`Webhook::first_delivery`], em bytes.
pub const MAX_EVENT_ID_BYTES: usize = 255;
/// Quantos ids o armazenamento em memória guarda; acima disso, sai o que vence primeiro.
pub const MAX_REMEMBERED_DELIVERIES: usize = 100_000;

/// O resultado de [`WebhookDeliveries::first`].
pub type DeliveriesFuture<'a> = Pin<Box<dyn Future<Output = Result<bool, WebhookDeliveriesError>> + Send + 'a>>;

/// Falha do armazenamento dos ids de entregas (o banco não respondeu, por exemplo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookDeliveriesError(String);

impl WebhookDeliveriesError {
    /// Um erro com a mensagem para o log do servidor (não vai para a resposta).
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for WebhookDeliveriesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for WebhookDeliveriesError {}

/// Onde ficam os ids das entregas já recebidas (ADR 0362), registrado como
/// `dyn WebhookDeliveries`. O padrão é [`MemoryDeliveries`]; com
/// `web.webhook_deliveries = "database"`, o da tabela `rors_webhook_deliveries`.
pub trait WebhookDeliveries: fmt::Debug + Send + Sync + 'static {
    /// Guarda `event` de `source` por `remember` e diz se ele ainda não estava guardado, de
    /// forma atômica: entre duas chamadas simultâneas com o mesmo id, só uma recebe `true`.
    fn first<'a>(&'a self, source: &'a str, event: &'a str, remember: Duration) -> DeliveriesFuture<'a>;
}

/// Os ids em memória, por processo, até [`MAX_REMEMBERED_DELIVERIES`].
#[derive(Debug, Default)]
pub struct MemoryDeliveries {
    seen: Mutex<HashMap<(String, String), Instant>>,
}

impl MemoryDeliveries {
    /// Um armazenamento vazio.
    pub fn new() -> Self {
        Self::default()
    }

    fn first_now(&self, source: &str, event: &str, remember: Duration, now: Instant) -> bool {
        // Um pânico com o lock em mãos não deixa o mapa inconsistente: cada operação é completa.
        let mut seen = self.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let key = (source.to_owned(), event.to_owned());
        if seen.get(&key).is_some_and(|&until| until > now) {
            return false;
        }
        if seen.len() >= MAX_REMEMBERED_DELIVERIES {
            seen.retain(|_, until| *until > now);
        }
        if seen.len() >= MAX_REMEMBERED_DELIVERIES
            && let Some(oldest) = seen.iter().min_by_key(|(_, until)| **until).map(|(k, _)| k.clone())
        {
            seen.remove(&oldest);
        }
        seen.insert(key, now + remember);
        true
    }
}

impl WebhookDeliveries for MemoryDeliveries {
    fn first<'a>(&'a self, source: &'a str, event: &'a str, remember: Duration) -> DeliveriesFuture<'a> {
        let first = self.first_now(source, event, remember, Instant::now());
        Box::pin(async move { Ok(first) })
    }
}

/// Uma fonte de webhooks: o nome liga o tipo à seção `[webhooks.<nome>]` da configuração.
///
/// ```ignore
/// pub struct Payments;
///
/// impl rors::WebhookSource for Payments {
///     const NAME: &'static str = "payments"; // [webhooks.payments]
/// }
/// ```
pub trait WebhookSource: Send + Sync + 'static {
    /// O `<nome>` de `[webhooks.<nome>]`.
    const NAME: &'static str;
}

/// Uma entrega de webhook com a assinatura conferida (ADR 0361).
///
/// A extração recusa com `401` (`RORS-WEB-010`), sem chamar a action, a entrega sem o
/// cabeçalho, com ele malformado, com o `t` fora de `webhooks.<nome>.tolerance` ou com uma
/// assinatura que não confere. O corpo passa pelo limite de tamanho das actions (`413`).
///
/// ```ignore
/// #[action(POST "/webhooks/payments", skip_authz = "assinado por HMAC")]
/// pub async fn payment_event(hook: Webhook<Payments>) -> Result<StatusCode> {
///     let event: PaymentEvent = hook.json()?;
///     // `event.id` repete numa nova tentativa de quem envia: trate a entrega como idempotente.
///     Ok(StatusCode::NO_CONTENT)
/// }
/// ```
pub struct Webhook<S> {
    signed_at: i64,
    body: Bytes,
    remember: Duration,
    deliveries: Option<Arc<dyn WebhookDeliveries>>,
    _source: PhantomData<fn() -> S>,
}

impl<S> std::fmt::Debug for Webhook<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Webhook").field("signed_at", &self.signed_at).field("len", &self.body.len()).finish()
    }
}

impl<S> Webhook<S> {
    /// O corpo, exatamente como foi assinado.
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// O `t` assinado, em segundos desde 1970 (UTC).
    pub fn signed_at(&self) -> i64 {
        self.signed_at
    }

    /// Desserializa o corpo como JSON.
    ///
    /// # Errors
    ///
    /// `400` (`RORS-WEB-400`) para JSON malformado e `422` (`RORS-WEB-422`) para um corpo que
    /// não corresponde a `T`.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, AppError> {
        axum::Json::<T>::from_bytes(&self.body).map(|axum::Json(value)| value).map_err(|rejection| {
            let status = rejection.status();
            let code = if status.as_u16() == 422 { "RORS-WEB-422" } else { "RORS-WEB-400" };
            AppError::new(status, code, rejection.body_text())
        })
    }
}

impl<S: WebhookSource> Webhook<S> {
    /// Se o evento `id` chega pela primeira vez desta fonte (ADR 0362): `false` numa nova
    /// tentativa de quem envia, dentro de `webhooks.<nome>.remember`. Chame antes de mudar
    /// estado e responda `2xx` sem repetir o efeito quando for `false`.
    ///
    /// ```ignore
    /// let event: PaymentEvent = hook.json()?;
    /// if !hook.first_delivery(&event.id).await? {
    ///     return Ok(StatusCode::NO_CONTENT); // já processado
    /// }
    /// ```
    ///
    /// Guardar o id antes de processar faz uma entrega que falhou no meio não ser refeita
    /// numa nova tentativa. Quando o efeito precisa acontecer, use `first_delivery_in(&mut tx, ..)`
    /// (`rors::webhook::WebhookTxExt`, ADR 0366), que grava o id na mesma transação do efeito.
    ///
    /// # Errors
    ///
    /// `400` (`RORS-WEB-400`) para um id vazio, com mais de [`MAX_EVENT_ID_BYTES`] bytes ou
    /// com caracteres de controle; `503` (`RORS-WEB-012`) se o armazenamento não responder.
    pub async fn first_delivery(&self, id: &str) -> Result<bool, AppError> {
        check_event_id(id)?;
        let deliveries = self.deliveries.as_ref().ok_or_else(deliveries_unavailable)?;
        deliveries.first(S::NAME, id, self.remember).await.map_err(|e| {
            tracing::error!(target: "rors.webhook", source = S::NAME, error = %e, "registro de entregas indisponível");
            deliveries_unavailable()
        })
    }
}

impl<S> Webhook<S> {
    /// Por quanto tempo o id de um evento é lembrado: `webhooks.<nome>.remember`.
    pub fn remember(&self) -> Duration {
        self.remember
    }
}

/// Confere o id de um evento: de 1 a [`MAX_EVENT_ID_BYTES`] bytes, sem caracteres de controle.
///
/// # Errors
///
/// `400` (`RORS-WEB-400`) com o que o id precisa ter.
pub fn check_event_id(id: &str) -> Result<(), AppError> {
    if id.is_empty() || id.len() > MAX_EVENT_ID_BYTES || id.chars().any(char::is_control) {
        return Err(AppError::bad_request(format!(
            "o id do evento precisa ter de 1 a {MAX_EVENT_ID_BYTES} bytes, sem caracteres de controle"
        )));
    }
    Ok(())
}

/// `503` (`RORS-WEB-012`): o registro de entregas não respondeu. O motivo fica no log.
pub fn deliveries_unavailable() -> AppError {
    AppError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "RORS-WEB-012",
        "O registro de entregas de webhook não respondeu; tente de novo.",
    )
}

impl<S, St> FromRequest<St> for Webhook<S>
where
    S: WebhookSource,
    Ctx: FromRef<St>,
    St: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &St) -> Result<Self, Self::Rejection> {
        let ctx = Ctx::from_ref(state);
        let Some(source) = ctx.config().framework().webhooks.get(S::NAME) else {
            return Err(AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "RORS-WEB-011",
                format!("a fonte de webhooks `{}` não está em `[webhooks.{}]`", S::NAME, S::NAME),
            ));
        };
        let header = req.headers().get(source.header.as_str()).map(|v| v.as_bytes().to_vec());
        let signature = Signature::parse(header.as_deref())?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let tolerance = source.tolerance.as_duration().as_secs();
        // `t` só tem dígitos (lido em `Signature::parse`): nunca é negativo.
        if now.abs_diff(signature.timestamp.unsigned_abs()) > tolerance {
            return Err(refused("o horário da assinatura está fora da tolerância; não reenvie entregas antigas"));
        }
        let body = Bytes::from_request(req, state).await.map_err(|rejection| {
            let code = if rejection.status().as_u16() == 413 { "RORS-WEB-413" } else { "RORS-WEB-400" };
            AppError::new(rejection.status(), code, rejection.body_text())
        })?;
        if !signature.matches(source.secret.as_bytes(), &body) {
            return Err(refused("a assinatura não confere com o segredo da fonte"));
        }
        Ok(Self {
            signed_at: signature.timestamp,
            body,
            remember: source.remember.as_duration(),
            deliveries: ctx.services().get::<dyn WebhookDeliveries>(),
            _source: PhantomData,
        })
    }
}

/// As actions que recebem `Webhook<S>` de uma fonte sem `[webhooks.<nome>]` (`RORS-WEB-011`).
pub(crate) fn unconfigured_sources(
    configured: &std::collections::BTreeMap<String, rors_core::config::WebhookSection>,
    actions: &[&'static crate::action::ActionDef],
) -> Vec<crate::action::RouteProblem> {
    actions
        .iter()
        .filter_map(|def| {
            let name = def.webhook?;
            (!configured.contains_key(name)).then(|| crate::action::RouteProblem {
                code: "RORS-WEB-011",
                message: format!(
                    "a action `{}` ({} {}) recebe webhooks da fonte `{name}`, mas `[webhooks.{name}]` não está na \
                     configuração: declare a seção e o segredo em `RORS__WEBHOOKS__{}__SECRET`",
                    def.name,
                    def.method.as_str(),
                    def.path,
                    name.to_ascii_uppercase(),
                ),
            })
        })
        .collect()
}

fn refused(reason: &str) -> AppError {
    AppError::new(StatusCode::UNAUTHORIZED, "RORS-WEB-010", format!("Webhook recusado: {reason}."))
}

/// O cabeçalho `t=<segundos>,v1=<hex>[,v1=<hex>…]` já lido.
#[derive(Debug, PartialEq)]
struct Signature {
    /// O `t` como veio, porque é ele que entra no texto assinado.
    t: String,
    timestamp: i64,
    macs: Vec<[u8; MAC_BYTES]>,
}

impl Signature {
    fn parse(header: Option<&[u8]>) -> Result<Self, AppError> {
        let malformed = || refused("envie `t=<segundos unix>,v1=<hex do HMAC-SHA256>` no cabeçalho da fonte");
        let header = header.ok_or_else(|| refused("o cabeçalho da assinatura não veio"))?;
        if header.len() > MAX_SIGNATURE_HEADER_BYTES {
            return Err(malformed());
        }
        let text = std::str::from_utf8(header).map_err(|_| malformed())?;
        let mut t = None;
        let mut macs = Vec::new();
        for part in text.split(',') {
            match part.trim().split_once('=') {
                Some(("t", value)) if t.is_none() => t = Some(value),
                Some(("v1", value)) if macs.len() < MAX_SIGNATURES => {
                    macs.push(decode_hex(value).ok_or_else(malformed)?)
                }
                // Outros esquemas (`v0=`, de outra versão) são ignorados.
                Some((key, _)) if key != "t" && key != "v1" => {}
                _ => return Err(malformed()),
            }
        }
        let t = t.ok_or_else(malformed)?;
        let valid_t = !t.is_empty() && t.len() <= 12 && t.bytes().all(|b| b.is_ascii_digit());
        let timestamp = if valid_t { t.parse::<i64>().map_err(|_| malformed())? } else { return Err(malformed()) };
        if macs.is_empty() {
            return Err(malformed());
        }
        Ok(Self { t: t.to_owned(), timestamp, macs })
    }

    /// Se alguma assinatura confere; a comparação é em tempo constante (`verify_slice`).
    fn matches(&self, secret: &[u8], body: &[u8]) -> bool {
        let Ok(mut mac) = HmacSha256::new_from_slice(secret) else { return false };
        mac.update(self.t.as_bytes());
        mac.update(b".");
        mac.update(body);
        self.macs.iter().any(|candidate| mac.clone().verify_slice(candidate).is_ok())
    }
}

/// O hex de exatamente 32 bytes, em minúsculas ou maiúsculas.
fn decode_hex(text: &str) -> Option<[u8; MAC_BYTES]> {
    let digits = text.as_bytes();
    if digits.len() != MAC_BYTES * 2 {
        return None;
    }
    let nibble = |c: u8| (c as char).to_digit(16).and_then(|d| u8::try_from(d).ok());
    let mut out = [0_u8; MAC_BYTES];
    for (byte, &[high, low]) in out.iter_mut().zip(digits.as_chunks::<2>().0) {
        *byte = (nibble(high)? << 4) | nibble(low)?;
    }
    Some(out)
}

/// O valor do cabeçalho de assinatura de `body` no instante `unix_seconds`, como uma fonte o
/// enviaria: `t=<segundos>,v1=<hex>`.
///
/// ```ignore
/// let header = rors::webhook::sign(b"segredo-de-teste-com-32-bytes-ou-mais", now, body);
/// ```
pub fn sign(secret: &[u8], unix_seconds: i64, body: &[u8]) -> String {
    use std::fmt::Write as _;

    let t = unix_seconds.to_string();
    let digest = match HmacSha256::new_from_slice(secret) {
        Ok(mut mac) => {
            mac.update(t.as_bytes());
            mac.update(b".");
            mac.update(body);
            mac.finalize().into_bytes()
        }
        // O HMAC aceita chave de qualquer tamanho: este ramo não acontece.
        Err(_) => Default::default(),
    };
    let mut header = format!("t={t},v1=");
    for byte in digest {
        // Escrever numa `String` não falha.
        let _ = write!(header, "{byte:02x}");
    }
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Segredo aleatório a cada execução: nenhum valor de chave fica escrito no código.
    fn random_secret() -> Vec<u8> {
        let mut bytes = vec![0_u8; 32];
        getrandom::fill(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn a_signed_header_is_read_and_matches_only_its_body_and_secret() {
        let secret = random_secret();
        let header = sign(&secret, 1_700_000_000, b"{\"id\":1}");
        let sig = Signature::parse(Some(header.as_bytes())).unwrap();
        assert_eq!(sig.timestamp, 1_700_000_000);
        assert!(sig.matches(&secret, b"{\"id\":1}"));
        assert!(!sig.matches(&secret, b"{\"id\":2}"), "outro corpo");
        assert!(!sig.matches(&random_secret(), b"{\"id\":1}"), "outro segredo");

        // Durante a troca do segredo, uma das assinaturas confere.
        let old = sign(&random_secret(), 1_700_000_000, b"x");
        let new = sign(&secret, 1_700_000_000, b"x");
        let both = format!("{old},{}", new.split_once(',').unwrap().1);
        assert!(Signature::parse(Some(both.as_bytes())).unwrap().matches(&secret, b"x"));
        // O hex em maiúsculas também vale, e esquemas desconhecidos são ignorados.
        let upper = format!("t=1700000000, v0=abc, v1={}", new.split_once("v1=").unwrap().1.to_ascii_uppercase());
        assert!(Signature::parse(Some(upper.as_bytes())).unwrap().matches(&secret, b"x"));
    }

    #[test]
    fn memory_deliveries_are_first_once_per_source_until_they_expire() {
        let store = MemoryDeliveries::new();
        let start = Instant::now();
        let keep = Duration::from_secs(60);
        assert!(store.first_now("payments", "evt_1", keep, start));
        assert!(!store.first_now("payments", "evt_1", keep, start + Duration::from_secs(59)), "nova tentativa");
        assert!(store.first_now("shipping", "evt_1", keep, start), "outra fonte");
        assert!(store.first_now("payments", "evt_1", keep, start + keep), "vencido");
    }

    #[test]
    fn memory_deliveries_stay_bounded_and_drop_what_expires_first() {
        let store = MemoryDeliveries::new();
        let start = Instant::now();
        for i in 0..MAX_REMEMBERED_DELIVERIES {
            let keep = Duration::from_secs(60 + u64::try_from(i).unwrap());
            assert!(store.first_now("s", &i.to_string(), keep, start));
        }
        assert!(store.first_now("s", "novo", Duration::from_secs(3600), start));
        let seen = store.seen.lock().unwrap();
        assert_eq!(seen.len(), MAX_REMEMBERED_DELIVERIES, "o limite vale");
        assert!(!seen.contains_key(&("s".to_owned(), "0".to_owned())), "sai o que vence primeiro");
        assert!(seen.contains_key(&("s".to_owned(), "1".to_owned())));
    }

    #[test]
    fn a_malformed_header_is_refused() {
        let mac = "ab".repeat(MAC_BYTES);
        let long = format!("t=1,{}", format!("v1={mac},").repeat(20));
        for bad in [
            String::new(),
            format!("v1={mac}"),
            "t=1700000000".to_owned(),
            format!("t=abc,v1={mac}"),
            format!("t=-5,v1={mac}"),
            format!("t=1,t=2,v1={mac}"),
            "t=1,v1=zz".to_owned(),
            format!("t=1,v1={}", "ab".repeat(MAC_BYTES - 1)),
            format!("t=1,v1={mac}x"),
            format!("t=1;v1={mac}"),
            format!("t=1234567890123,v1={mac}"),
            long,
        ] {
            assert!(Signature::parse(Some(bad.as_bytes())).is_err(), "`{bad}` deveria ser recusado");
        }
        let err = Signature::parse(None).unwrap_err();
        assert_eq!(err.code(), "RORS-WEB-010");
        assert_eq!(err.status(), StatusCode::UNAUTHORIZED);
    }
}
