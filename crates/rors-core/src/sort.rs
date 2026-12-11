//! A direção de uma ordenação, compartilhada pela camada de dados e pela web (ADR 0179).

/// Direção de uma ordenação.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    /// Do menor para o maior (`ASC`).
    Asc,
    /// Do maior para o menor (`DESC`), como "os mais recentes primeiro".
    Desc,
}
