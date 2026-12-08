//! `deliver_later`: o job `rors.DeliverMail` entrega a mensagem pelo [`Mailer`](crate::Mailer).

use std::future::Future;

use rors_core::Ctx;
use rors_jobs::{EnqueueError, Job, JobDef, JobError, Perform};
use rors_record::Executor;
use serde::{Deserialize, Serialize};

use crate::{Mail, MailError};

/// Job que entrega um [`Mail`], na fila `mailers`, com até 5 tentativas.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliverMail {
    pub mail: Mail,
}

impl Job for DeliverMail {
    const NAME: &'static str = "rors.DeliverMail";
    const QUEUE: &'static str = "mailers";
    const MAX_ATTEMPTS: u32 = 5;
}

impl Perform for DeliverMail {
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
        let Some(mailer) = ctx.try_get::<crate::Mailer>() else {
            return Err(JobError::new(crate::MISSING));
        };
        mailer.deliver(&self.mail).await?;
        Ok(())
    }
}

#[linkme::distributed_slice(rors_jobs::JOBS)]
static DELIVER_MAIL: JobDef = JobDef {
    name: DeliverMail::NAME,
    queue: DeliverMail::QUEUE,
    perform: rors_jobs::__perform::<DeliverMail>,
    priority: DeliverMail::PRIORITY,
    recurring: None,
};

impl Mail {
    /// Valida e enfileira a entrega (`rors.DeliverMail`, fila `mailers`). Com `&mut tx`, o
    /// e-mail só sai se a transação fizer commit. Devolve o id do job.
    ///
    /// A entrega é "pelo menos uma vez": se o servidor aceitar e a confirmação se perder, o job
    /// tenta de novo. Todas as tentativas usam o mesmo `Message-ID`, para que cópias possam ser
    /// descartadas.
    ///
    /// # Errors
    ///
    /// `RORS-MAIL-002` (mensagem inválida) ou `RORS-JOB-005` (não enfileirou).
    pub fn deliver_later<'e>(&self, exec: impl Executor<'e>) -> impl Future<Output = Result<i64, MailError>> + Send {
        let checked = self.validate().map(|()| DeliverMail { mail: self.clone().with_message_id() });
        async move {
            let job = checked?;
            job.enqueue(exec).await.map_err(|e: EnqueueError| MailError::Enqueue(e))
        }
    }
}
