//! Classificação de erros de domínio para a camada web (ADR 0004).
//!
//! O `rors-web` converte qualquer `std::error::Error` em `AppError` com `?`; sem mais nada,
//! todo erro vira `500`. Crates que não dependem do `rors-web` (como o `rors-record`)
//! classificam os próprios erros expondo um [`ErrorClass`] na cadeia de `source()`: o
//! `rors-web` procura o primeiro na cadeia e responde `404`, `422` ou `409` com o código e a
//! mensagem pública dele.
//!
//! ```
//! use rors_core::ErrorClass;
//!
//! #[derive(Debug, thiserror::Error)]
//! #[error("pedido {id} não existe")]
//! struct PedidoInexistente {
//!     id: u64,
//!     #[source]
//!     class: ErrorClass,
//! }
//!
//! let err = PedidoInexistente { id: 7, class: ErrorClass::not_found("PED-001", "Pedido não encontrado.") };
//! assert_eq!(rors_core::error_class::classify(&err).map(|c| c.code), Some("PED-001"));
//! ```

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

/// Erros por campo (`{"name": ["é obrigatório"]}`), na ordem dos nomes.
pub type FieldErrors = BTreeMap<String, Vec<String>>;

/// Tipo de falha, que a camada web traduz em status HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// O recurso pedido não existe (`404`).
    NotFound,
    /// Os dados enviados são inválidos (`422`), com erros por campo.
    Validation,
    /// O estado atual impede a operação (`409`).
    Conflict,
}

/// Classe de um erro: tipo, código estável e mensagem pública.
///
/// A mensagem pública vai para o corpo da resposta; não deve conter detalhes internos
/// (nomes de tabela, SQL, caminhos).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ErrorClass {
    pub kind: ErrorKind,
    pub code: &'static str,
    pub detail: String,
    pub fields: FieldErrors,
}

impl ErrorClass {
    /// Recurso inexistente.
    pub fn not_found(code: &'static str, detail: impl Into<String>) -> Self {
        Self { kind: ErrorKind::NotFound, code, detail: detail.into(), fields: FieldErrors::new() }
    }

    /// Dados inválidos, com os erros por campo.
    pub fn validation(code: &'static str, detail: impl Into<String>, fields: FieldErrors) -> Self {
        Self { kind: ErrorKind::Validation, code, detail: detail.into(), fields }
    }

    /// Conflito com o estado atual.
    pub fn conflict(code: &'static str, detail: impl Into<String>) -> Self {
        Self { kind: ErrorKind::Conflict, code, detail: detail.into(), fields: FieldErrors::new() }
    }
}

impl fmt::Display for ErrorClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

impl Error for ErrorClass {}

/// O código estável (`RORS-DB-047`) de um erro, para decidir pelo tipo da falha sem conhecer o
/// tipo do erro (ADR 0455).
///
/// Todo `std::error::Error` tem o código do primeiro [`ErrorClass`] da cadeia de `source()`, ou
/// nenhum; o `AppError` da camada web tem sempre o seu. Um erro próprio que envolve o erro de
/// outra camada como `#[source]` herda o código dela.
pub trait ErrorCode {
    /// O código estável, ou `None` se o erro não for classificado.
    fn error_code(&self) -> Option<&'static str>;
}

impl<E: Error + 'static> ErrorCode for E {
    fn error_code(&self) -> Option<&'static str> {
        classify(self).map(|class| class.code)
    }
}

/// O primeiro [`ErrorClass`] na cadeia que começa em `err` (o próprio erro, depois cada
/// `source()`), ou `None` se o erro não for classificado.
pub fn classify<'a>(err: &'a (dyn Error + 'static)) -> Option<&'a ErrorClass> {
    let mut current = Some(err);
    // A cadeia é finita em erros bem formados; o limite protege contra ciclos acidentais.
    for _ in 0..32 {
        let e = current?;
        if let Some(class) = e.downcast_ref::<ErrorClass>() {
            return Some(class);
        }
        current = e.source();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, thiserror::Error)]
    #[error("sumiu")]
    struct Gone(#[source] ErrorClass);

    #[derive(Debug, thiserror::Error)]
    #[error("contexto")]
    struct Wrapper(#[source] Gone);

    #[test]
    fn error_code_comes_from_the_class_in_the_source_chain() {
        let wrapped = Wrapper(Gone(ErrorClass::conflict("TEST-047", "Tente de novo.")));
        assert_eq!(wrapped.error_code(), Some("TEST-047"));
        assert_eq!(std::fmt::Error.error_code(), None);
    }

    #[test]
    fn the_class_is_found_anywhere_in_the_source_chain() {
        let direct = ErrorClass::conflict("TEST-002", "Ocupado.");
        assert_eq!(classify(&direct).map(|c| c.kind), Some(ErrorKind::Conflict));

        let wrapped = Wrapper(Gone(ErrorClass::not_found("TEST-001", "Sumiu.")));
        let class = classify(&wrapped).expect("a classe está na cadeia");
        assert_eq!((class.kind, class.code, class.detail.as_str()), (ErrorKind::NotFound, "TEST-001", "Sumiu."));
        assert!(classify(&std::fmt::Error).is_none());
    }
}
