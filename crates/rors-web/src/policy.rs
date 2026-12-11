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
    Err(AppError::new(axum::http::StatusCode::FORBIDDEN, "RORS-SEC-021", "Você não tem permissão para esta ação."))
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

    #[test]
    fn decisions_carry_their_reason() {
        let d = Decision::from(false).with_reason("tenant");
        assert!(d.is_denied() && !d.is_allowed());
        assert_eq!(d.reason(), Some("tenant"));
        assert_eq!(Decision::allow().reason(), None);
    }
}
