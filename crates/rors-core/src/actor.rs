//! Quem faz a requisição (ADR 0352): a camada de sessões abre o escopo com o `subject` da
//! sessão, e o `login` e o `logout` o trocam. A auditoria de Records (`#[record(audited)]`)
//! usa esse valor como ator quando não há um `audit::with_actor` em volta.
//!
//! Tasks criadas com `tokio::spawn` ficam fora do escopo.

use std::cell::RefCell;
use std::future::Future;

// `RefCell` e não `Arc<Mutex<..>>`: o valor vive só nesta tarefa e não aloca por requisição
// (o teto de alocações do `rors-bench`).
tokio::task_local! {
    static REQUEST_ACTOR: RefCell<Option<String>>;
}

/// Executa `future` com `actor` como quem faz a requisição.
pub async fn in_request<F: Future>(actor: Option<String>, future: F) -> F::Output {
    REQUEST_ACTOR.scope(RefCell::new(actor), future).await
}

/// Troca quem faz a requisição (o `login` e o `logout`). Fora de [`in_request`], não faz nada.
pub fn set(actor: Option<String>) {
    // Fora do escopo não há requisição a atualizar: ignorar é o comportamento documentado. O
    // empréstimo nunca está ocupado (nenhuma função daqui o segura), então `try_borrow_mut` só
    // evita o pânico por construção.
    let _ = REQUEST_ACTOR.try_with(|cell| {
        if let Ok(mut current) = cell.try_borrow_mut() {
            *current = actor;
        }
    });
}

/// Quem faz a requisição, se houver alguém autenticado.
pub fn current() -> Option<String> {
    REQUEST_ACTOR.try_with(|cell| cell.try_borrow().ok().and_then(|actor| actor.clone())).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_actor_lives_in_the_request_and_follows_login_and_logout() {
        assert_eq!(current(), None);
        set(Some("fora".into()));
        assert_eq!(current(), None, "fora do escopo, `set` não faz nada");
        let seen = in_request(Some("ana".into()), async {
            let first = current();
            set(Some("bia".into()));
            let second = current();
            set(None);
            (first, second, current())
        })
        .await;
        assert_eq!(seen, (Some("ana".into()), Some("bia".into()), None));
        assert_eq!(current(), None, "o escopo acaba com o futuro");
    }
}
