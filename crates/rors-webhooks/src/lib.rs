//! Webhooks enviados (ADR 0426): `POST` JSON assinado com HMAC-SHA256 para um destino de
//! `[outgoing_webhooks.<nome>]`, entregue pelo job `rors.DeliverWebhook` com novas tentativas.
//!
//! ```ignore
//! // RORS__OUTGOING_WEBHOOKS__PARCEIRO__URL=https://parceiro.exemplo.com/hooks
//! // RORS__OUTGOING_WEBHOOKS__PARCEIRO__SECRET=<segredo combinado, 32 bytes ou mais>
//! let hook = rors::webhook::OutgoingWebhook::new("parceiro", "order.paid", &serde_json::json!({ "id": 42 }))?;
//! hook.deliver_later(&ctx, &mut *tx).await?;
//! ```
//!
//! Cada tentativa resolve o host, recusa endereços que não são públicos (contra SSRF, salvo com
//! `allow_private_networks`), conecta num dos endereços conferidos, assina o corpo no instante da
//! tentativa e só aceita resposta 2xx; redirecionamentos não são seguidos.

mod deliver;
mod net;

use std::future::Future;

use rors_core::Ctx;
use rors_core::webhook_metrics::{self, Outcome};
use rors_jobs::{EnqueueError, Job, JobDef, JobError, Perform};
use rors_record::Executor;
use serde::{Deserialize, Serialize};

/// Tamanho máximo do corpo JSON de um webhook: 32 KiB, abaixo do limite de dados de um job.
pub const MAX_BODY_BYTES: usize = 32 * 1024;

/// Tamanho máximo do nome do evento.
const MAX_EVENT_LEN: usize = 64;

/// Erro dos webhooks enviados.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WebhookError {
    /// O destino não está em `[outgoing_webhooks]` (`RORS-HOOK-001`).
    #[error(
        "[RORS-HOOK-001] o destino de webhook `{0}` não existe; declare-o com \
         `RORS__OUTGOING_WEBHOOKS__<NOME>__URL` e `RORS__OUTGOING_WEBHOOKS__<NOME>__SECRET`"
    )]
    UnknownDestination(String),
    /// O host resolveu para um endereço que não é público (`RORS-HOOK-002`).
    #[error(
        "[RORS-HOOK-002] o host do destino resolve para loopback, rede privada ou outro endereço que não \
         é público; use a URL pública de quem recebe ou ligue `allow_private_networks` no destino \
         (link-local e os metadados de nuvem, como 169.254.169.254, são recusados sempre)"
    )]
    PrivateAddress,
    /// A tentativa falhou: resolução, conexão, TLS, prazo ou status fora de 2xx (`RORS-HOOK-003`).
    #[error("[RORS-HOOK-003] o webhook não foi entregue: {0}")]
    Delivery(String),
    /// Evento, destino ou corpo inválidos (`RORS-HOOK-004`).
    #[error("[RORS-HOOK-004] webhook inválido: {0}")]
    Invalid(String),
    /// Não foi possível enfileirar a entrega (`RORS-JOB-005`).
    #[error(transparent)]
    Enqueue(#[from] EnqueueError),
}

/// Um webhook pronto para enviar: destino, evento e corpo JSON já conferidos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingWebhook {
    destination: String,
    event: String,
    body: String,
}

impl OutgoingWebhook {
    /// Confere o destino e o evento e converte `payload` em JSON.
    ///
    /// O evento usa letras minúsculas, dígitos, `_`, `.` e `-` (até 64), como `order.paid`.
    ///
    /// # Errors
    ///
    /// `RORS-HOOK-004`: nome de destino ou evento inválido, `payload` que não vira JSON ou corpo
    /// acima de [`MAX_BODY_BYTES`].
    pub fn new(destination: &str, event: &str, payload: &impl Serialize) -> Result<Self, WebhookError> {
        let valid_destination = !destination.is_empty()
            && destination.len() <= 64
            && destination.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !valid_destination {
            return Err(WebhookError::Invalid("o destino usa só letras minúsculas, dígitos e `_` (até 64)".into()));
        }
        let valid_event = !event.is_empty()
            && event.len() <= MAX_EVENT_LEN
            && event.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-'));
        if !valid_event {
            return Err(WebhookError::Invalid(
                "o evento usa só letras minúsculas, dígitos, `_`, `.` e `-` (até 64), como `order.paid`".into(),
            ));
        }
        let body = serde_json::to_string(payload)
            .map_err(|e| WebhookError::Invalid(format!("o corpo não virou JSON: {e}")))?;
        if body.len() > MAX_BODY_BYTES {
            return Err(WebhookError::Invalid(format!(
                "o corpo tem {} bytes, acima de {MAX_BODY_BYTES}; mande ids e o estado, não documentos inteiros",
                body.len()
            )));
        }
        Ok(Self { destination: destination.to_owned(), event: event.to_owned(), body })
    }

    /// O nome do destino em `[outgoing_webhooks]`.
    pub fn destination(&self) -> &str {
        &self.destination
    }

    /// O nome do evento, enviado no cabeçalho `webhook-event`.
    pub fn event(&self) -> &str {
        &self.event
    }

    /// O corpo JSON enviado.
    pub fn body(&self) -> &str {
        &self.body
    }

    /// Confere que o destino existe e enfileira a entrega (`rors.DeliverWebhook`). Com
    /// `&mut tx`, o webhook só sai se a transação fizer commit. Devolve o id do job.
    ///
    /// A entrega é "pelo menos uma vez": todas as tentativas levam o mesmo `webhook-id`, para que
    /// quem recebe descarte cópias.
    ///
    /// # Errors
    ///
    /// `RORS-HOOK-001` (destino desconhecido) ou `RORS-JOB-005` (não enfileirou).
    pub fn deliver_later<'e>(
        &self,
        ctx: &Ctx,
        exec: impl Executor<'e>,
    ) -> impl Future<Output = Result<i64, WebhookError>> + Send {
        let known = ctx.config().framework().outgoing_webhooks.contains_key(&self.destination);
        let job = DeliverWebhook {
            destination: self.destination.clone(),
            id: uuid::Uuid::now_v7().to_string(),
            event: self.event.clone(),
            body: self.body.clone(),
        };
        async move {
            if !known {
                return Err(WebhookError::UnknownDestination(job.destination));
            }
            Ok(job.enqueue(exec).await?)
        }
    }
}

/// Job que entrega um webhook enviado, na fila `default`, com até 8 tentativas.
///
/// Montado só por [`OutgoingWebhook::deliver_later`], que confere o destino, o evento e o corpo.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliverWebhook {
    /// O nome do destino em `[outgoing_webhooks]`.
    destination: String,
    /// O `webhook-id`, o mesmo em todas as tentativas.
    id: String,
    /// O `webhook-event`.
    event: String,
    /// O corpo JSON.
    body: String,
}

impl Job for DeliverWebhook {
    const NAME: &'static str = "rors.DeliverWebhook";
    const QUEUE: &'static str = "default";
    const MAX_ATTEMPTS: u32 = 8;
}

impl Perform for DeliverWebhook {
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
        let Some(dest) = ctx.config().framework().outgoing_webhooks.get(&self.destination) else {
            return Err(WebhookError::UnknownDestination(self.destination).into());
        };
        let attempt = deliver::Attempt { id: &self.id, event: &self.event, body: &self.body };
        match deliver::deliver(dest, &attempt).await {
            Ok(status) => {
                webhook_metrics::record(&self.destination, Outcome::Delivered);
                tracing::info!(destination = %self.destination, event = %self.event, status, "webhook entregue");
                Ok(())
            }
            Err(failed) => {
                webhook_metrics::record(&self.destination, Outcome::Failed(failed.reason));
                Err(failed.error.into())
            }
        }
    }
}

#[linkme::distributed_slice(rors_jobs::JOBS)]
static DELIVER_WEBHOOK: JobDef = JobDef {
    name: DeliverWebhook::NAME,
    queue: DeliverWebhook::QUEUE,
    perform: rors_jobs::__perform::<DeliverWebhook>,
    priority: DeliverWebhook::PRIORITY,
    recurring: None,
};

#[cfg(test)]
mod tests;
