//! Contexto da aplicação (`Ctx`) e registro de serviços (ports → adapters).

use std::any::{Any, TypeId, type_name};
use std::collections::HashMap;
use std::convert::Infallible;
use std::fmt;
use std::sync::Arc;

use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;

use crate::config::Config;

/// Registro de serviços indexado por tipo. Aceita tipos concretos e trait objects:
///
/// ```
/// # use std::sync::Arc;
/// # use rors_core::Services;
/// trait PaymentGateway: Send + Sync { fn name(&self) -> &str; }
/// struct Fake;
/// impl PaymentGateway for Fake { fn name(&self) -> &str { "fake" } }
///
/// let mut services = Services::default();
/// services.insert::<dyn PaymentGateway>(Arc::new(Fake));
/// assert_eq!(services.get::<dyn PaymentGateway>().unwrap().name(), "fake");
/// ```
#[derive(Default)]
pub struct Services {
    map: HashMap<TypeId, (&'static str, Box<dyn Any + Send + Sync>)>,
}

impl Services {
    /// Registra (ou substitui) o serviço do tipo `T`.
    pub fn insert<T: ?Sized + Send + Sync + 'static>(&mut self, service: Arc<T>) -> Option<&'static str> {
        self.map.insert(TypeId::of::<Arc<T>>(), (type_name::<T>(), Box::new(service))).map(|(name, _)| name)
    }

    pub fn get<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.map.get(&TypeId::of::<Arc<T>>()).and_then(|(_, boxed)| boxed.downcast_ref::<Arc<T>>()).cloned()
    }

    pub fn contains<T: ?Sized + Send + Sync + 'static>(&self) -> bool {
        self.map.contains_key(&TypeId::of::<Arc<T>>())
    }

    /// Nomes dos tipos registrados, em ordem alfabética.
    pub fn names(&self) -> Vec<&'static str> {
        let mut names: Vec<_> = self.map.values().map(|(name, _)| *name).collect();
        names.sort_unstable();
        names
    }
}

impl fmt::Debug for Services {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.names()).finish()
    }
}

struct CtxInner {
    config: Arc<Config>,
    services: Services,
}

/// Contexto compartilhado da aplicação: configuração e serviços.
///
/// É barato de clonar (um `Arc`) e pode ser recebido diretamente como argumento de actions.
#[derive(Clone)]
pub struct Ctx {
    inner: Arc<CtxInner>,
}

impl Ctx {
    pub fn new(config: Config, services: Services) -> Self {
        Self { inner: Arc::new(CtxInner { config: Arc::new(config), services }) }
    }

    pub fn config(&self) -> &Config {
        &self.inner.config
    }

    /// Ambiente atual (`development`, `test`, `production`…).
    pub fn env(&self) -> &str {
        self.inner.config.env()
    }

    /// Serviço registrado do tipo `T`, se houver.
    pub fn try_get<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.inner.services.get::<T>()
    }

    /// Serviço registrado do tipo `T`.
    ///
    /// # Panics
    ///
    /// Se o serviço não foi registrado. Use `App::builder().require::<T>()` para que a
    /// ausência seja detectada no boot, e não durante uma requisição.
    #[expect(clippy::panic, reason = "contrato documentado em # Panics; `require::<T>()` detecta a ausência no boot")]
    pub fn get<T: ?Sized + Send + Sync + 'static>(&self) -> Arc<T> {
        self.try_get::<T>().unwrap_or_else(|| {
            panic!(
                "[RORS-CORE-001] serviço `{}` não registrado. Registre com `App::builder().provide::<{}>(...)`",
                type_name::<T>(),
                type_name::<T>()
            )
        })
    }

    pub fn services(&self) -> &Services {
        &self.inner.services
    }
}

impl fmt::Debug for Ctx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ctx").field("env", &self.env()).field("services", &self.inner.services).finish_non_exhaustive()
    }
}

impl<S> FromRequestParts<S> for Ctx
where
    Ctx: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = Infallible;

    async fn from_request_parts(_parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Ok(Ctx::from_ref(state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    trait Greeter: Send + Sync {
        fn greet(&self) -> String;
    }
    struct Pt;
    impl Greeter for Pt {
        fn greet(&self) -> String {
            "olá".into()
        }
    }
    struct En;
    impl Greeter for En {
        fn greet(&self) -> String {
            "hello".into()
        }
    }

    #[test]
    fn trait_objects_and_concrete_types_coexist() {
        let mut s = Services::default();
        s.insert::<dyn Greeter>(Arc::new(Pt));
        s.insert(Arc::new(42u32));
        let ctx = Ctx::new(Config::defaults(), s);
        assert_eq!(ctx.get::<dyn Greeter>().greet(), "olá");
        assert_eq!(*ctx.get::<u32>(), 42);
        assert!(ctx.try_get::<String>().is_none());
    }

    #[test]
    fn insert_replaces_previous_implementation() {
        let mut s = Services::default();
        s.insert::<dyn Greeter>(Arc::new(Pt));
        assert!(s.insert::<dyn Greeter>(Arc::new(En)).is_some());
        assert_eq!(s.get::<dyn Greeter>().unwrap().greet(), "hello");
    }

    #[test]
    #[should_panic(expected = "RORS-CORE-001")]
    fn missing_service_panics_with_code() {
        let ctx = Ctx::new(Config::defaults(), Services::default());
        let _ = ctx.get::<dyn Greeter>();
    }
}
