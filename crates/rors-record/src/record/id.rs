//! Chave primária tipada `Id<T>` (ADR 0004).

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Chave primária de um Record: um `i64` que carrega o tipo da tabela.
///
/// `Id<Product>` e `Id<Order>` são tipos diferentes, então passar o id de um pedido onde se
/// espera o de um produto não compila. O `#[derive(Record)]` cria o apelido `ProductId`.
/// Serializa como número (`42`) e é lido de rotas e query strings (`/products/{id}`).
///
/// ```
/// use rors_record::Id;
///
/// struct Product;
/// let id: Id<Product> = "42".parse()?;
/// assert_eq!(id.get(), 42);
/// # Ok::<(), std::num::ParseIntError>(())
/// ```
pub struct Id<T> {
    value: i64,
    // `fn() -> T`: o id não possui um `T`, então é `Send + Sync + Copy` para qualquer `T`.
    _record: PhantomData<fn() -> T>,
}

impl<T> Id<T> {
    /// Id com o valor dado.
    pub const fn new(value: i64) -> Self {
        Self { value, _record: PhantomData }
    }

    /// O valor numérico.
    pub const fn get(self) -> i64 {
        self.value
    }
}

impl<T> Clone for Id<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Id<T> {}

impl<T> PartialEq for Id<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T> Eq for Id<T> {}

impl<T> PartialOrd for Id<T> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<T> Ord for Id<T> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.value.cmp(&other.value)
    }
}

impl<T> Hash for Id<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.value.hash(state);
    }
}

impl<T> fmt::Debug for Id<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Id({})", self.value)
    }
}

impl<T> fmt::Display for Id<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.value, f)
    }
}

impl<T> FromStr for Id<T> {
    type Err = std::num::ParseIntError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.parse().map(Self::new)
    }
}

impl<T> From<Id<T>> for i64 {
    fn from(id: Id<T>) -> Self {
        id.value
    }
}

impl<T> Serialize for Id<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i64(self.value)
    }
}

impl<'de, T> Deserialize<'de> for Id<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        i64::deserialize(deserializer).map(Self::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct A;

    #[test]
    fn ids_compare_hash_and_round_trip_through_json() {
        let a: Id<A> = Id::new(3);
        assert!(a < Id::new(4) && a == Id::new(3));
        assert_eq!(format!("{a} {a:?}"), "3 Id(3)");
        assert_eq!(serde_json::to_string(&a).unwrap(), "3");
        assert_eq!(serde_json::from_str::<Id<A>>("3").unwrap(), a);
        assert!(serde_json::from_str::<Id<A>>("\"x\"").is_err());
        assert_eq!(i64::from(a), 3);
        let set: std::collections::HashSet<Id<A>> = [a, a].into();
        assert_eq!(set.len(), 1);
    }
}
