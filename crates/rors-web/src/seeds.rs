//! Seeds: dados iniciais gravados por `db seed`, `db setup` e `db reset` (ADR 0053).

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use rors_core::Ctx;

/// Erro devolvido pela função de seeds registrada em [`AppBuilder::seeds`](crate::AppBuilder::seeds).
pub type SeedError = Box<dyn std::error::Error + Send + Sync + 'static>;

type SeedFuture = Pin<Box<dyn Future<Output = Result<(), SeedError>> + Send>>;

/// A função de seeds da aplicação, guardada nos serviços.
pub(crate) struct Seeds(Box<dyn Fn(Ctx) -> SeedFuture + Send + Sync>);

impl fmt::Debug for Seeds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Seeds")
    }
}

impl Seeds {
    pub(crate) fn new<F, Fut, E>(seed: F) -> Self
    where
        F: Fn(Ctx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), E>> + Send + 'static,
        E: Into<SeedError>,
    {
        Self(Box::new(move |ctx| {
            let fut = seed(ctx);
            Box::pin(async move { fut.await.map_err(Into::into) })
        }))
    }

    pub(crate) async fn run(&self, ctx: Ctx) -> Result<(), SeedError> {
        (self.0)(ctx).await
    }
}
