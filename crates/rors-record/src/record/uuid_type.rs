//! `Uuid`: identificador universal como tipo de campo dos Records (ADR 0417).
//!
//! Implementado sobre a crate `uuid`, que não aparece na API pública, como o `time` por trás de
//! `Timestamp` e `Date`. No PostgreSQL a coluna é `UUID`; no SQLite, um `BLOB` com os 16 bytes,
//! como o `t.uuid(..)` das migrations a cria. Na ordem dos bytes, a versão 7 segue o tempo.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::ParseError;

/// Identificador universal de 128 bits (RFC 9562). Serializa na forma canônica, como
/// `"0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b"`.
///
/// ```
/// use rors_record::Uuid;
///
/// let id: Uuid = "0190B3C4-5D6E-7F80-9A1B-2C3D4E5F6A7B".parse()?;
/// assert_eq!(id.to_string(), "0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b");
/// assert!("0190b3c45d6e7f809a1b2c3d4e5f6a7b".parse::<Uuid>().is_err(), "só a forma com hífens");
/// assert!(Uuid::now_v7() < Uuid::now_v7(), "a versão 7 cresce com o tempo");
/// # Ok::<(), rors_record::ParseError>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Uuid(uuid::Uuid);

impl Uuid {
    /// Um UUID novo da versão 7: ordenado pelo instante em que foi gerado, o que mantém os
    /// índices compactos, e aleatório no resto (CSPRNG do sistema).
    #[must_use]
    pub fn now_v7() -> Self {
        Self(uuid::Uuid::now_v7())
    }

    /// O UUID com estes 128 bits (útil em testes e na migração de chaves numéricas).
    #[must_use]
    pub const fn from_u128(value: u128) -> Self {
        Self(uuid::Uuid::from_u128(value))
    }

    /// Os 128 bits.
    #[must_use]
    pub const fn as_u128(self) -> u128 {
        self.0.as_u128()
    }

    pub(crate) fn into_inner(self) -> uuid::Uuid {
        self.0
    }

    pub(crate) fn from_inner(value: uuid::Uuid) -> Self {
        Self(value)
    }
}

impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0.hyphenated(), f)
    }
}

impl fmt::Debug for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Uuid({self})")
    }
}

impl FromStr for Uuid {
    type Err = ParseError;

    /// Lê a forma com hífens (`8-4-4-4-12` dígitos hexadecimais, maiúsculos ou minúsculos).
    /// Outras formas (sem hífens, entre chaves, `urn:uuid:`) são recusadas: uma só grafia na
    /// entrada evita dois textos para o mesmo valor.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || {
            ParseError::new(format!(
                "UUID inválido `{}`: use 8-4-4-4-12 dígitos hexadecimais, ex.: 0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b",
                s.chars().take(64).collect::<String>()
            ))
        };
        let canonical = s.len() == 36
            && s.bytes()
                .enumerate()
                .all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() });
        if !canonical {
            return Err(invalid());
        }
        uuid::Uuid::try_parse(s).map(Self).map_err(|_| invalid())
    }
}

impl Serialize for Uuid {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Uuid {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_hyphenated_form_is_read_and_the_lowercase_one_is_written() {
        let id: Uuid = "0190B3C4-5D6E-7F80-9A1B-2C3D4E5F6A7B".parse().unwrap();
        assert_eq!(id.to_string(), "0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b");
        assert_eq!(format!("{id:?}"), "Uuid(0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b)");
        for bad in [
            "",
            "0190b3c45d6e7f809a1b2c3d4e5f6a7b",
            "{0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b}",
            "urn:uuid:0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b",
            "0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7",
            "0190b3c4-5d6e-7f80-9a1b_2c3d4e5f6a7b",
            "0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7g",
            "0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6aé",
        ] {
            let err = bad.parse::<Uuid>().unwrap_err().to_string();
            assert!(err.contains("8-4-4-4-12"), "{bad}: {err}");
        }
        assert!("x".repeat(10_000).parse::<Uuid>().unwrap_err().to_string().len() < 200, "a mensagem não ecoa tudo");
    }

    #[test]
    fn serde_uses_the_canonical_text_and_v7_grows_with_time() {
        let id = Uuid::from_u128(0x0190_b3c4_5d6e_7f80_9a1b_2c3d_4e5f_6a7b);
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b\"");
        assert_eq!(serde_json::from_str::<Uuid>("\"0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b\"").unwrap(), id);
        assert!(serde_json::from_str::<Uuid>("\"nope\"").is_err());
        assert_eq!(id.as_u128(), 0x0190_b3c4_5d6e_7f80_9a1b_2c3d_4e5f_6a7b);
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        assert!(a < b && a != b);
    }
}
