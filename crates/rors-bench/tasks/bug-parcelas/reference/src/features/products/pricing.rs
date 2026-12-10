//! Parcelamento de valores em centavos.

/// Divide `total_cents` em `n` parcelas que somam o total: os centavos que sobram vão para as
/// primeiras parcelas, um em cada. Zero parcelas devolve uma lista vazia.
pub fn installments(total_cents: i64, n: u32) -> Vec<i64> {
    let Some(parts) = std::num::NonZeroI64::new(i64::from(n)) else {
        return Vec::new();
    };
    let base = total_cents / parts.get();
    let rest = total_cents % parts.get();
    (0..parts.get())
        .map(|i| base + i64::from(i < rest))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::installments;

    #[test]
    fn the_remainder_goes_to_the_first_installments() {
        assert_eq!(installments(1000, 3), [334, 333, 333]);
        assert_eq!(installments(0, 2), [0, 0]);
        assert!(installments(1000, 0).is_empty());
    }
}
