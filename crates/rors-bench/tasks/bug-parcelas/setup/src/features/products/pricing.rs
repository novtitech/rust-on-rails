//! Parcelamento de valores em centavos.

/// Divide `total_cents` em `n` parcelas.
pub fn installments(total_cents: i64, n: u32) -> Vec<i64> {
    let parts = i64::from(n);
    (0..n).map(|_| total_cents / parts).collect()
}
