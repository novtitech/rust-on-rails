//! Leituras no primário (*sticky reads*, ADR 0207): dentro de [`on_primary`], o `db.reader()`
//! devolve o primário em vez da réplica.
//!
//! A camada web abre o escopo numa requisição de escrita e, por `database.sticky_reads`, nas
//! seguintes do mesmo cliente, enquanto a réplica alcança o que foi escrito. Tasks criadas com
//! `tokio::spawn` ficam fora do escopo.

use std::future::Future;

tokio::task_local! {
    static PRIMARY: ();
}

/// Se as leituras da task atual devem ir para o primário.
pub fn prefers_primary() -> bool {
    PRIMARY.try_with(|()| ()).is_ok()
}

/// Executa `future` com as leituras de `db.reader()` no primário.
pub async fn on_primary<F: Future>(future: F) -> F::Output {
    PRIMARY.scope((), future).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_scope_covers_only_its_own_future() {
        assert!(!prefers_primary());
        assert!(on_primary(async { prefers_primary() }).await);
        assert!(!prefers_primary(), "o escopo acaba com o futuro");
    }
}
