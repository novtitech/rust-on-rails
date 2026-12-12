//! Eventos de domínio pela fila de jobs (ADR 0346): [`emit`] grava um job `rors.DeliverEvent`
//! por assinante, na conexão ou transação dada (outbox); o worker entrega cada um ao seu
//! assinante, declarado com `#[subscriber]`.

use std::future::Future;

use rors_core::Ctx;
use rors_record::Executor;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::{EnqueueError, Job, JobDef, JobError, JobsConfigError, Perform, PerformFuture};

/// Um evento de domínio: um fato que já aconteceu ("pedido pago"), com os dados que os
/// assinantes precisam (identificadores, não documentos inteiros).
///
/// ```ignore
/// #[derive(Serialize, Deserialize)]
/// pub struct OrderPaid {
///     pub order_id: i64,
/// }
///
/// impl Event for OrderPaid {
///     const NAME: &'static str = "orders.OrderPaid";
/// }
/// ```
pub trait Event: Serialize + DeserializeOwned + Send + 'static {
    /// Nome estável do evento, gravado na fila. Mudar o nome com entregas pendentes as deixa
    /// sem assinante: a entrega falha e fica em `jobs failed`.
    const NAME: &'static str;
}

/// Futuro da entrega de um evento a um assinante.
pub type DeliverFuture = PerformFuture;

/// Registro de um assinante, gerado por `#[subscriber]`.
#[derive(Debug)]
pub struct SubscriberDef {
    /// Nome único do assinante (padrão: caminho do módulo e nome da função).
    pub name: &'static str,
    /// [`Event::NAME`] do evento assinado.
    pub event: &'static str,
    /// Fila das entregas (`#[subscriber(queue = "…")]`, ADR 0347; padrão `default`).
    pub queue: &'static str,
    /// Lê os dados do evento e chama a função do assinante.
    pub handle: fn(Ctx, serde_json::Value) -> DeliverFuture,
}

/// Todos os assinantes declarados com `#[subscriber]` no binário (preenchido no link).
#[linkme::distributed_slice]
pub static SUBSCRIBERS: [SubscriberDef];

/// Job embutido que entrega um evento a um assinante, na fila do assinante (padrão `default`),
/// com até 5 tentativas.
/// Cada assinante tem a sua entrega: a falha de um não repete os outros.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliverEvent {
    /// [`SubscriberDef::name`].
    pub subscriber: String,
    /// [`Event::NAME`].
    pub event: String,
    /// Os dados do evento em JSON.
    pub data: serde_json::Value,
}

impl Job for DeliverEvent {
    const NAME: &'static str = "rors.DeliverEvent";
    const QUEUE: &'static str = "default";
    const MAX_ATTEMPTS: u32 = 5;
}

impl Perform for DeliverEvent {
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
        let found = SUBSCRIBERS.iter().find(|s| s.name == self.subscriber && s.event == self.event);
        let Some(subscriber) = found else {
            return Err(JobError::new(format!(
                "o assinante `{}` do evento `{}` não existe neste binário (foi renomeado ou removido?)",
                self.subscriber, self.event
            )));
        };
        let result = (subscriber.handle)(ctx, self.data).await;
        let outcome = if result.is_ok() {
            rors_core::event_metrics::Outcome::Done
        } else {
            rors_core::event_metrics::Outcome::Failed
        };
        rors_core::event_metrics::delivered(subscriber.event, subscriber.name, outcome);
        result
    }
}

/// O registro de [`DeliverEvent`]. Entra em [`crate::JOBS`] pela fachada `rors`: o `linkme`
/// gera `link_section` por uma macro local, e o workspace proíbe `unsafe_code` neste crate.
#[doc(hidden)]
pub const __DELIVER_EVENT: JobDef = JobDef {
    name: DeliverEvent::NAME,
    queue: DeliverEvent::QUEUE,
    perform: crate::__perform::<DeliverEvent>,
    priority: DeliverEvent::PRIORITY,
    recurring: None,
};

/// Publica o evento: grava uma entrega (`rors.DeliverEvent`) para cada assinante dele, na fila
/// do assinante.
/// Com `&mut tx`, as entregas só existem se a transação fizer commit (outbox): o evento sai
/// junto com a mudança que o causou, ou não sai. Com `&db`, cada entrega é gravada por conta
/// própria. Devolve quantas entregas gravou (0 se o evento não tem assinantes).
///
/// A entrega é "pelo menos uma vez": um assinante pode receber o mesmo evento de novo depois
/// de uma falha, e deve tolerar isso.
///
/// # Errors
///
/// `RORS-JOB-005`: dados que não viram JSON, acima de [`crate::MAX_PAYLOAD_BYTES`], ou falha
/// do banco. `RORS-JOB-010`: publicado num escopo de tenant, sem a coluna `tenant_id`.
pub fn emit<'e, E: Event>(
    event: &E,
    exec: impl Executor<'e>,
) -> impl Future<Output = Result<usize, EnqueueError>> + Send {
    let data = serde_json::to_value(event).map_err(|e| EnqueueError::Encode(e.to_string()));
    async move {
        // O tenant de quem publica vai com cada entrega (ADR 0390), lido quando o futuro roda:
        // `with_tenant(7, emit(..))` cria o futuro antes de abrir o escopo.
        let tenant = crate::store::scope_tenant();
        let data = data?;
        let mut conn = exec.conn();
        let mut sent = 0;
        for subscriber in SUBSCRIBERS.iter().filter(|s| s.event == E::NAME) {
            let delivery =
                DeliverEvent { subscriber: subscriber.name.to_owned(), event: E::NAME.to_owned(), data: data.clone() };
            let payload = crate::encode(&delivery)?;
            let job = crate::store::NewJob {
                queue: subscriber.queue,
                name: DeliverEvent::NAME,
                payload: &payload,
                max_attempts: DeliverEvent::MAX_ATTEMPTS,
                delay: std::time::Duration::ZERO,
                priority: DeliverEvent::PRIORITY,
                tenant,
            };
            crate::store::insert(conn.__reborrow(), &job)
                .await
                .map_err(|e| if tenant.is_some() { EnqueueError::Tenant(e) } else { EnqueueError::Db(e) })?;
            sent += 1;
        }
        // Como o `rors_jobs_enqueued_total`, conta a publicação mesmo que a transação seja
        // desfeita depois (ADR 0356).
        rors_core::event_metrics::emitted(E::NAME);
        Ok(sent)
    }
}

/// Usado por `#[subscriber]`: lê os dados do evento e chama o assinante.
#[doc(hidden)]
pub fn __deliver<E, F, Fut>(ctx: Ctx, data: serde_json::Value, handler: F) -> DeliverFuture
where
    E: Event,
    F: FnOnce(Ctx, E) -> Fut + Send + 'static,
    Fut: Future<Output = Result<(), JobError>> + Send + 'static,
{
    Box::pin(async move {
        // Só a categoria e a posição: o texto do serde repete trechos dos dados.
        let event: E = serde_json::from_value(data).map_err(|e| {
            JobError::new(format!(
                "dados do evento `{}` ilegíveis ({:?} na linha {}, coluna {})",
                E::NAME,
                e.classify(),
                e.line(),
                e.column()
            ))
        })?;
        handler(ctx, event).await
    })
}

/// Confere no boot que os assinantes têm nomes únicos (`RORS-JOB-009`).
pub(crate) fn check_subscribers(defs: &[SubscriberDef]) -> Result<(), JobsConfigError> {
    let mut names: Vec<&str> = defs.iter().map(|d| d.name).collect();
    names.sort_unstable();
    if let Some(pair) = names.windows(2).find(|w| w.first() == w.get(1)) {
        let name = pair.first().copied().unwrap_or_default();
        return Err(JobsConfigError::DuplicateSubscriber(format!(
            "dois assinantes se chamam `{name}`; dê um nome único a um deles com `#[subscriber(name = \"…\")]`"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noop(_: Ctx, _: serde_json::Value) -> DeliverFuture {
        Box::pin(async { Ok(()) })
    }

    #[test]
    fn subscribers_with_the_same_name_fail_the_boot() {
        let defs = [
            SubscriberDef { name: "a::on_paid", event: "orders.Paid", queue: "default", handle: noop },
            SubscriberDef { name: "b::on_paid", event: "orders.Paid", queue: "default", handle: noop },
            SubscriberDef { name: "a::on_paid", event: "orders.Shipped", queue: "default", handle: noop },
        ];
        let err = check_subscribers(&defs).expect_err("nome repetido");
        assert!(err.to_string().starts_with("[RORS-JOB-009] dois assinantes se chamam `a::on_paid`"), "{err}");
        assert!(check_subscribers(defs.get(..2).expect("dois")).is_ok());
    }
}
