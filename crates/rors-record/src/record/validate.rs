//! Validações declaradas com `#[validate(...)]` nos changesets (ADR 0004). Usadas pelo código
//! gerado; as mensagens são as que o cliente recebe no `422`.

use std::cmp::Ordering;
use std::fmt::Display;

use rors_core::{ErrorClass, FieldErrors};

use crate::error::DbError;

/// Registra `message` no campo `field`.
pub fn push(errors: &mut FieldErrors, field: &str, message: impl Into<String>) {
    errors.entry(field.to_owned()).or_default().push(message.into());
}

/// Campo `#[changeset(nested)]` (ADR 0158): um changeset, um `Option` ou uma lista deles. O
/// changeset de fora prepara e valida os de dentro junto com os próprios campos.
#[diagnostic::on_unimplemented(
    message = "`#[changeset(nested)]` em `{Self}`, que não é um changeset nem uma lista deles",
    label = "use um tipo com `#[derive(Changeset)]`, `Option<..>` ou `Vec<..>` dele"
)]
pub trait Nested {
    /// O changeset de dentro.
    type Item: crate::record::Changeset;
    /// Os changesets de dentro, para gravar (nenhum, um ou vários).
    #[doc(hidden)]
    fn __into_items(self) -> Vec<Self::Item>;
    /// Roda o `prepare` dos changesets de dentro.
    #[doc(hidden)]
    fn __prepare_nested(&mut self);
    /// Registra os erros dos changesets de dentro sob `field` (`itens.0.nome` numa lista).
    #[doc(hidden)]
    fn __validate_nested(&self, errors: &mut FieldErrors, field: &str);
}

/// Junta os erros de um changeset de dentro aos de fora, com o prefixo `prefix.`.
fn merge(errors: &mut FieldErrors, prefix: &str, result: Result<(), DbError>) {
    match result {
        Ok(()) => {}
        Err(DbError::Validation(class)) => {
            for (field, messages) in class.fields {
                errors.entry(format!("{prefix}.{field}")).or_default().extend(messages);
            }
        }
        // `validate` só devolve erros de validação; outro erro fica no campo, sem detalhes.
        Err(_) => push(errors, prefix, "não pôde ser validado"),
    }
}

impl<C: crate::record::Changeset> Nested for C {
    type Item = C;

    fn __into_items(self) -> Vec<C> {
        vec![self]
    }

    fn __prepare_nested(&mut self) {
        self.__prepare();
    }

    fn __validate_nested(&self, errors: &mut FieldErrors, field: &str) {
        merge(errors, field, self.validate());
    }
}

impl<C: crate::record::Changeset> Nested for Option<C> {
    type Item = C;

    fn __into_items(self) -> Vec<C> {
        self.into_iter().collect()
    }

    fn __prepare_nested(&mut self) {
        if let Some(inner) = self {
            inner.__prepare();
        }
    }

    fn __validate_nested(&self, errors: &mut FieldErrors, field: &str) {
        if let Some(inner) = self {
            merge(errors, field, inner.validate());
        }
    }
}

impl<C: crate::record::Changeset> Nested for Vec<C> {
    type Item = C;

    fn __into_items(self) -> Vec<C> {
        self
    }

    fn __prepare_nested(&mut self) {
        for inner in self {
            inner.__prepare();
        }
    }

    fn __validate_nested(&self, errors: &mut FieldErrors, field: &str) {
        for (index, inner) in self.iter().enumerate() {
            merge(errors, &format!("{field}.{index}"), inner.validate());
        }
    }
}

/// `Ok(())` sem erros; senão `DbError::Validation` (`RORS-VAL-001`, `422`).
///
/// # Errors
///
/// Quando `errors` não está vazio.
pub fn finish(errors: FieldErrors) -> Result<(), DbError> {
    if errors.is_empty() { Ok(()) } else { Err(validation_error(errors)) }
}

pub(crate) fn validation_error(fields: FieldErrors) -> DbError {
    DbError::Validation(ErrorClass::validation("RORS-VAL-001", "Os dados enviados são inválidos.", fields))
}

/// Algo com comprimento: texto (em caracteres) ou lista (em itens).
pub trait Length {
    /// Unidade na mensagem ("caracteres", "itens").
    const UNIT: &'static str;
    fn length(&self) -> usize;
}

impl Length for String {
    const UNIT: &'static str = "caracteres";
    fn length(&self) -> usize {
        self.chars().count()
    }
}

impl Length for str {
    const UNIT: &'static str = "caracteres";
    fn length(&self) -> usize {
        self.chars().count()
    }
}

impl<T> Length for Vec<T> {
    const UNIT: &'static str = "itens";
    fn length(&self) -> usize {
        self.len()
    }
}

/// `length(min, max)`: comprimento dentro dos limites.
pub fn length<T: Length + ?Sized>(
    errors: &mut FieldErrors,
    field: &str,
    value: &T,
    min: Option<usize>,
    max: Option<usize>,
) {
    let n = value.length();
    let unit = T::UNIT;
    let message = match (min, max) {
        (Some(min), Some(max)) if n < min || n > max => format!("deve ter entre {min} e {max} {unit}"),
        (Some(min), None) if n < min => format!("deve ter pelo menos {min} {unit}"),
        (None, Some(max)) if n > max => format!("deve ter no máximo {max} {unit}"),
        _ => return,
    };
    push(errors, field, message);
}

/// `not_blank`: texto com algo além de espaços.
pub fn not_blank(errors: &mut FieldErrors, field: &str, value: &str) {
    if value.trim().is_empty() {
        push(errors, field, "não pode ficar em branco");
    }
}

/// `email`: `local@dominio.tld` em ASCII, nos limites da RFC 5321 (64/254).
///
/// A parte local aceita letras, dígitos, `.` (não no início, no fim nem repetido) e
/// ``!#$%&'*+-/=?^_`{|}~``; aspas, comentários e delimitadores (`,` `;` `<` `>`...) não. O
/// domínio tem rótulos `[A-Za-z0-9-]` de até 63 caracteres; domínios internacionalizados
/// entram na forma `xn--`. Caracteres de controle e de formatação (bidi) nunca passam. É uma
/// checagem de formato: só a confirmação por e-mail prova que o endereço existe.
pub fn email(errors: &mut FieldErrors, field: &str, value: &str) {
    if !is_email(value) {
        push(errors, field, "não é um e-mail válido");
    }
}

fn is_email(value: &str) -> bool {
    if value.len() > 254 {
        return false;
    }
    let Some((local, domain)) = value.split_once('@') else { return false };
    let atext = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&b);
    let local_ok = !local.is_empty()
        && local.len() <= 64
        && local.split('.').all(|part| !part.is_empty() && part.bytes().all(atext));
    let label_ok = |l: &str| {
        (1..=63).contains(&l.len())
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    local_ok && domain.split('.').count() >= 2 && domain.split('.').all(label_ok)
}

/// `range(min, max)`: valor dentro dos limites (`NaN` é sempre inválido).
pub fn range<T: PartialOrd + Display>(
    errors: &mut FieldErrors,
    field: &str,
    value: &T,
    min: Option<T>,
    max: Option<T>,
) {
    let below = min.as_ref().is_some_and(|min| value.partial_cmp(min).is_none_or(|o| o == Ordering::Less));
    let above = max.as_ref().is_some_and(|max| value.partial_cmp(max).is_none_or(|o| o == Ordering::Greater));
    if !below && !above {
        return;
    }
    let message = match (min, max) {
        (Some(min), Some(max)) => format!("deve estar entre {min} e {max}"),
        (Some(min), None) => format!("deve ser no mínimo {min}"),
        (None, Some(max)) => format!("deve ser no máximo {max}"),
        (None, None) => return,
    };
    push(errors, field, message);
}

/// `custom = função`: a função devolve `Err(mensagem)` quando o valor é inválido.
pub fn custom(errors: &mut FieldErrors, field: &str, result: Result<(), String>) {
    if let Err(message) = result {
        push(errors, field, message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(f: impl FnOnce(&mut FieldErrors)) -> Vec<String> {
        let mut errors = FieldErrors::new();
        f(&mut errors);
        errors.remove("f").unwrap_or_default()
    }

    #[test]
    fn length_counts_characters_not_bytes() {
        assert!(run(|e| length(e, "f", "ção", Some(3), Some(3))).is_empty());
        assert_eq!(run(|e| length(e, "f", "ab", Some(3), None)), ["deve ter pelo menos 3 caracteres"]);
        assert_eq!(run(|e| length(e, "f", "abcd", None, Some(3))), ["deve ter no máximo 3 caracteres"]);
        assert_eq!(run(|e| length(e, "f", &vec![1, 2], Some(3), Some(5))), ["deve ter entre 3 e 5 itens"]);
    }

    #[test]
    fn range_rejects_values_outside_and_nan() {
        assert!(run(|e| range(e, "f", &5, Some(0), Some(10))).is_empty());
        assert_eq!(run(|e| range(e, "f", &-1, Some(0), None)), ["deve ser no mínimo 0"]);
        assert_eq!(run(|e| range(e, "f", &11, None, Some(10))), ["deve ser no máximo 10"]);
        assert_eq!(run(|e| range(e, "f", &f64::NAN, Some(0.0), Some(1.5))), ["deve estar entre 0 e 1.5"]);
    }

    #[test]
    fn email_accepts_common_addresses_and_rejects_malformed_ones() {
        for ok in ["ana@exemplo.com", "a.b+tag@sub.exemplo.com.br", "o'neil@x-y.com", "a@xn--caf-dma.com"] {
            assert!(is_email(ok), "{ok}");
        }
        let long_local = format!("{}@exemplo.com", "a".repeat(65));
        for bad in
            ["", "ana", "ana@", "@exemplo.com", "ana@exemplo", "a b@exemplo.com", "a@b@c.com", "a@-x.com", "a@x..com"]
        {
            assert!(!is_email(bad), "{bad}");
        }
        assert!(!is_email(&long_local));
        // controle, bidi, delimitadores e não ASCII (achados da auditoria de segurança)
        for bad in [
            "a@ex\u{0}ample.com",
            "a\u{7f}@x.com",
            "a\u{202e}b@x.com",
            "a,b@x.com",
            "<x>@x.com",
            "a@x.com,evil.com",
            "a;b@x.com",
            "\"a\"@x.com",
            ".a@x.com",
            "a.@x.com",
            "a..b@x.com",
            "ana@café.com",
            "a@x_y.com",
        ] {
            assert!(!is_email(bad), "{bad:?}");
        }
        assert!(!is_email(&format!("a@{}.com", "x".repeat(64))));
    }

    #[test]
    fn blank_and_custom_messages() {
        assert_eq!(run(|e| not_blank(e, "f", " \t")), ["não pode ficar em branco"]);
        assert_eq!(run(|e| custom(e, "f", Err("reservado".into()))), ["reservado"]);
        assert!(finish(FieldErrors::new()).is_ok());
    }
}
