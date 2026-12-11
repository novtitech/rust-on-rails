//! Autorização (ADR 0025): a policy decide, `authorize!` aplica a decisão na action.

use crate::AppError;

/// Resposta de uma policy: permitido ou negado, com o motivo (para o log de auditoria).
///
/// Uma policy é uma função comum que recebe quem pede e o recurso e devolve `Decision` (ou
/// `bool`):
///
/// ```
/// use rors_web::policy::Decision;
///
/// pub struct Product { pub owner: String }
///
/// pub fn update(subject: Option<&str>, product: &Product) -> Decision {
///     Decision::from(subject == Some(product.owner.as_str())).with_reason("owner_only")
/// }
///
/// let p = Product { owner: "ana".into() };
/// assert!(update(Some("ana"), &p).is_allowed());
/// assert!(!update(Some("bia"), &p).is_allowed());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "uma decisão só vale quando aplicada com `authorize!(..)?`"]
pub struct Decision {
    allowed: bool,
    reason: Option<&'static str>,
}

impl Decision {
    /// Decisão que permite.
    pub fn allow() -> Self {
        Self { allowed: true, reason: None }
    }

    /// Decisão que nega.
    pub fn deny() -> Self {
        Self { allowed: false, reason: None }
    }

    /// A mesma decisão com um motivo, registrado no log e nunca na resposta.
    ///
    /// O motivo é um código fixo (`"owner_only"`), não uma mensagem montada: assim nenhum dado
    /// pessoal (e-mail, nome, id de outra pessoa) vai para o log.
    pub fn with_reason(mut self, reason: &'static str) -> Self {
        self.reason = Some(reason);
        self
    }

    /// Se a decisão permite.
    pub fn is_allowed(&self) -> bool {
        self.allowed
    }

    /// Se a decisão nega.
    pub fn is_denied(&self) -> bool {
        !self.allowed
    }

    /// O motivo dado por [`with_reason`](Self::with_reason), se houver.
    pub fn reason(&self) -> Option<&'static str> {
        self.reason
    }
}

impl From<bool> for Decision {
    fn from(allowed: bool) -> Self {
        Self { allowed, reason: None }
    }
}

/// Aplica uma decisão. Use pela macro `authorize!(..)?`, que também marca a action como
/// autorizada para o `rors check authz`.
///
/// Negar registra um evento com alvo `rors.policy` (nível `info`, campos `policy`, `decision` e
/// `reason`), e devolve
/// `403` (`RORS-SEC-021`) com uma mensagem genérica: a resposta não diz qual regra negou.
///
/// # Errors
///
/// `RORS-SEC-021` (`403`) quando a decisão nega.
pub fn authorize(decision: impl Into<Decision>, policy: &'static str) -> Result<(), AppError> {
    let decision = decision.into();
    if decision.allowed {
        return Ok(());
    }
    tracing::info!(
        target: "rors.policy",
        policy,
        decision = "deny",
        reason = decision.reason.unwrap_or(""),
        "acesso negado pela policy"
    );
    Err(forbidden())
}

/// O `authorize!` de uma action `#[action(.., sensitive)]` (ADR 0383): registra também a
/// decisão que permite, com o nome da rota no campo `action`, para a trilha de auditoria de
/// quem fez o quê nas ações sensíveis. A negação é a de [`authorize`], com o campo `action`.
///
/// # Errors
///
/// `RORS-SEC-021` (`403`) quando a decisão nega.
pub fn authorize_sensitive(
    decision: impl Into<Decision>,
    policy: &'static str,
    action: &'static str,
) -> Result<(), AppError> {
    let decision = decision.into();
    let reason = decision.reason.unwrap_or("");
    if decision.allowed {
        tracing::info!(
            target: "rors.policy",
            policy,
            action,
            decision = "allow",
            reason,
            "acesso permitido a uma ação sensível"
        );
        return Ok(());
    }
    tracing::info!(target: "rors.policy", policy, action, decision = "deny", reason, "acesso negado pela policy");
    Err(forbidden())
}

fn forbidden() -> AppError {
    AppError::new(axum::http::StatusCode::FORBIDDEN, "RORS-SEC-021", "Você não tem permissão para esta ação.")
}

/// Uma permissão do RBAC (ADR 0379): um enum sem dados com `#[derive(Permission)]`, cada
/// variante com a chave estável gravada no banco (`#[perm("orders.refund")]`).
///
/// A chave, e não o nome da variante, é o contrato com os dados: renomear a variante não muda
/// o que está gravado. Implemente pela derive, que confere as chaves na compilação.
pub trait Permission: Copy + Eq + std::fmt::Debug + Send + Sync + 'static {
    /// Todas as permissões, na ordem das variantes.
    const ALL: &'static [Self];

    /// A chave estável (`"orders.refund"`).
    fn key(self) -> &'static str;

    /// A permissão da chave, se houver.
    fn from_key(key: &str) -> Option<Self>;

    /// A posição da variante em [`ALL`](Self::ALL); usada por [`Permissions`].
    #[doc(hidden)]
    fn index(self) -> usize;
}

/// O conjunto de permissões de quem pede, montado a partir das chaves concedidas (os papéis
/// dele, lidos do banco ou da sessão).
///
/// ```
/// use rors_web::policy::{Permission, Permissions};
///
/// #[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// enum Perm { OrdersRefund, ProductsCreate }
///
/// impl Permission for Perm {
///     const ALL: &'static [Self] = &[Self::OrdersRefund, Self::ProductsCreate];
///     fn key(self) -> &'static str {
///         match self { Self::OrdersRefund => "orders.refund", Self::ProductsCreate => "products.create" }
///     }
///     fn from_key(key: &str) -> Option<Self> {
///         Self::ALL.iter().copied().find(|p| p.key() == key)
///     }
///     fn index(self) -> usize { self as usize }
/// }
///
/// let perms = Permissions::<Perm>::from_keys(["products.create", "papel.removido"]);
/// assert!(perms.can(Perm::ProductsCreate));
/// assert!(perms.require(Perm::OrdersRefund).is_denied());
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct Permissions<P> {
    granted: Box<[bool]>,
    _permission: std::marker::PhantomData<fn() -> P>,
}

impl<P: Permission> Permissions<P> {
    /// Nenhuma permissão: o ponto de partida de quem não tem papel.
    pub fn none() -> Self {
        Self { granted: vec![false; P::ALL.len()].into_boxed_slice(), _permission: std::marker::PhantomData }
    }

    /// As permissões das chaves dadas. Uma chave que o enum não tem (uma permissão que saiu do
    /// código, um erro de digitação no banco) não concede nada e vira um aviso no log com alvo
    /// `rors.policy`: na dúvida, nega.
    pub fn from_keys<'a>(keys: impl IntoIterator<Item = &'a str>) -> Self {
        let mut perms = Self::none();
        for key in keys {
            match P::from_key(key) {
                Some(permission) => perms.grant(permission),
                None => tracing::warn!(target: "rors.policy", key, "permissão desconhecida ignorada"),
            }
        }
        perms
    }

    /// Concede uma permissão.
    pub fn grant(&mut self, permission: P) {
        if let Some(slot) = self.granted.get_mut(permission.index()) {
            *slot = true;
        }
    }

    /// Se a permissão foi concedida.
    pub fn can(&self, permission: P) -> bool {
        self.granted.get(permission.index()).copied().unwrap_or(false)
    }

    /// A decisão de exigir a permissão, com a chave dela como motivo no log:
    /// `authorize!(perms.require(Perm::OrdersRefund))?;`.
    pub fn require(&self, permission: P) -> Decision {
        Decision::from(self.can(permission)).with_reason(permission.key())
    }

    /// As permissões concedidas, na ordem das variantes.
    pub fn iter(&self) -> impl Iterator<Item = P> + '_ {
        P::ALL.iter().copied().filter(|p| self.can(*p))
    }
}

impl<P: Permission> Default for Permissions<P> {
    fn default() -> Self {
        Self::none()
    }
}

impl<P: Permission> FromIterator<P> for Permissions<P> {
    fn from_iter<I: IntoIterator<Item = P>>(iter: I) -> Self {
        let mut perms = Self::none();
        for permission in iter {
            perms.grant(permission);
        }
        perms
    }
}

impl<P: Permission> std::fmt::Debug for Permissions<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.iter().map(Permission::key)).finish()
    }
}

/// Como a action trata a autorização, segundo o `#[action]` (`rors check authz`).
///
/// O conjunto pode crescer: trate um valor desconhecido como [`Authz::Unchecked`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Authz {
    /// O corpo da action tem a instrução `authorize!(..)?;`.
    Authorized,
    /// Declarada `#[action(.., skip_authz = "motivo")]`: não decide acesso a dados de terceiros
    /// (login, cadastro, formulário de contato, ações sobre a própria conta ou sessão).
    Skipped,
    /// Nenhum dos dois.
    Unchecked,
    /// Recebe um `Load<R, P>` e não chama `authorize!`: lê o registro do `{id}` pelo escopo da
    /// policy (ADR 0374). Vale para leituras; numa action de comando, conta como sem
    /// autorização, porque ver não implica poder mudar (ADR 0376).
    Scoped,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Perm {
        OrdersRefund,
        ProductsCreate,
        ProductsUpdate,
    }

    impl Permission for Perm {
        const ALL: &'static [Self] = &[Self::OrdersRefund, Self::ProductsCreate, Self::ProductsUpdate];

        fn key(self) -> &'static str {
            match self {
                Self::OrdersRefund => "orders.refund",
                Self::ProductsCreate => "products.create",
                Self::ProductsUpdate => "products.update",
            }
        }

        fn from_key(key: &str) -> Option<Self> {
            Self::ALL.iter().copied().find(|p| p.key() == key)
        }

        fn index(self) -> usize {
            self as usize
        }
    }

    #[test]
    fn permissions_grant_only_the_known_keys_and_require_carries_the_key() {
        let perms = Permissions::<Perm>::from_keys(["products.update", "orders.refund", "papel.que.saiu", ""]);
        assert!(perms.can(Perm::OrdersRefund) && perms.can(Perm::ProductsUpdate));
        assert!(!perms.can(Perm::ProductsCreate), "a chave desconhecida não concede nada");
        assert_eq!(perms.iter().collect::<Vec<_>>(), [Perm::OrdersRefund, Perm::ProductsUpdate]);
        assert_eq!(format!("{perms:?}"), r#"{"orders.refund", "products.update"}"#);

        let denied = perms.require(Perm::ProductsCreate);
        assert!(denied.is_denied());
        assert_eq!(denied.reason(), Some("products.create"));
        assert!(perms.require(Perm::OrdersRefund).is_allowed());
        assert!(authorize(perms.require(Perm::ProductsCreate), "perms").is_err());

        assert_eq!(Permissions::<Perm>::default(), Permissions::none());
        assert!(Permissions::<Perm>::none().iter().next().is_none());
        let all: Permissions<Perm> = Perm::ALL.iter().copied().collect();
        assert_eq!(all.iter().count(), 3);
    }

    #[test]
    fn allow_passes_and_deny_is_a_generic_403() {
        assert!(authorize(true, "p").is_ok());
        assert!(authorize(Decision::allow().with_reason("x"), "p").is_ok());
        let err = authorize(Decision::deny().with_reason("owner_only"), "CatalogPolicy::delete").unwrap_err();
        assert_eq!(err.status(), axum::http::StatusCode::FORBIDDEN);
        assert_eq!(err.code(), "RORS-SEC-021");
        assert!(!err.detail().contains("owner_only"), "o motivo não vai para a resposta");
        assert!(authorize(false, "p").is_err());
    }

    /// Os campos dos eventos que `emit` registra, como `nome=valor`.
    fn event_fields(emit: impl FnOnce()) -> Vec<String> {
        use std::sync::{Arc, Mutex};

        use tracing_subscriber::layer::SubscriberExt as _;

        #[derive(Clone, Default)]
        struct Fields(Arc<Mutex<Vec<String>>>);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.lock().unwrap().push(format!("{}={value:?}", field.name()));
            }
            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                self.0.lock().unwrap().push(format!("{}={value}", field.name()));
            }
        }
        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Fields {
            fn on_event(&self, event: &tracing::Event<'_>, _ctx: tracing_subscriber::layer::Context<'_, S>) {
                event.record(&mut self.clone());
            }
        }
        let fields = Fields::default();
        let subscriber = tracing_subscriber::registry().with(fields.clone());
        tracing::subscriber::with_default(subscriber, emit);
        fields.0.lock().unwrap().clone()
    }

    #[test]
    fn a_sensitive_action_logs_the_allow_too_and_a_plain_one_only_the_deny() {
        let plain = event_fields(|| assert!(authorize(Decision::allow().with_reason("dono"), "p::ok").is_ok()));
        assert!(plain.is_empty(), "{plain:?}");

        let allowed = event_fields(|| {
            assert!(authorize_sensitive(Decision::allow().with_reason("dono"), "p::ok", "orders.refund").is_ok());
        });
        assert_eq!(
            allowed,
            [
                "message=acesso permitido a uma ação sensível",
                "policy=p::ok",
                "action=orders.refund",
                "decision=allow",
                "reason=dono"
            ]
        );

        let mut err = None;
        let denied = event_fields(|| err = authorize_sensitive(false, "p::no", "orders.refund").err());
        assert_eq!(
            denied,
            ["message=acesso negado pela policy", "policy=p::no", "action=orders.refund", "decision=deny", "reason="]
        );
        let err = err.expect("negado");
        assert_eq!((err.status(), err.code()), (axum::http::StatusCode::FORBIDDEN, "RORS-SEC-021"));
    }

    #[test]
    fn decisions_carry_their_reason() {
        let d = Decision::from(false).with_reason("tenant");
        assert!(d.is_denied() && !d.is_allowed());
        assert_eq!(d.reason(), Some("tenant"));
        assert_eq!(Decision::allow().reason(), None);
    }
}
