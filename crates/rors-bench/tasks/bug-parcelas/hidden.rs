//! Testes ocultos do RoRs-Bench: parcelas que somam o total.

use loja::features::products::pricing::installments;

#[test]
fn the_reported_case_is_fixed() {
    assert_eq!(installments(1000, 3), [334, 333, 333]);
}

#[test]
fn every_split_sums_to_the_total_with_at_most_one_cent_of_difference() {
    for total in [0_i64, 1, 2, 5, 99, 1000, 1001, 123_457] {
        for n in 1..=12_u32 {
            let parts = installments(total, n);
            assert_eq!(parts.len(), n as usize, "{total} em {n}");
            assert_eq!(
                parts.iter().sum::<i64>(),
                total,
                "{total} em {n}: {parts:?}"
            );
            let (max, min) = (parts.iter().max().unwrap(), parts.iter().min().unwrap());
            assert!(max - min <= 1, "{total} em {n}: {parts:?}");
            assert!(
                parts.windows(2).all(|w| w[0] >= w[1]),
                "maiores primeiro: {parts:?}"
            );
        }
    }
}

#[test]
fn zero_installments_is_an_empty_list() {
    assert!(installments(1000, 0).is_empty());
}
