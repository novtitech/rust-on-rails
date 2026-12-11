//! Regras das declarações de métricas, conferidas em `const fn` (na compilação, num `static`).

pub(super) const fn snake_case(name: &str) -> bool {
    let mut rest = name.as_bytes();
    if rest.is_empty() || rest.len() > 100 {
        return false;
    }
    let mut first = true;
    while let [c, tail @ ..] = rest {
        let ok = c.is_ascii_lowercase() || *c == b'_' || (!first && c.is_ascii_digit());
        if !ok {
            return false;
        }
        first = false;
        rest = tail;
    }
    true
}

pub(super) const fn ends_with_total(name: &str) -> bool {
    matches!(name.as_bytes(), [_, .., b'_', b't', b'o', b't', b'a', b'l'])
}

pub(super) const fn starts_with(text: &[u8], prefix: &[u8]) -> bool {
    let (mut text, mut prefix) = (text, prefix);
    loop {
        match (text, prefix) {
            (_, []) => return true,
            ([a, text_tail @ ..], [b, prefix_tail @ ..]) if *a == *b => {
                text = text_tail;
                prefix = prefix_tail;
            }
            _ => return false,
        }
    }
}

pub(super) const fn reserved(name: &str) -> bool {
    let mut prefixes: &[&str] = &super::RESERVED_PREFIXES;
    while let [prefix, tail @ ..] = prefixes {
        if starts_with(name.as_bytes(), prefix.as_bytes()) {
            return true;
        }
        prefixes = tail;
    }
    false
}

pub(super) const fn has_newline(text: &str) -> bool {
    let mut rest = text.as_bytes();
    while let [c, tail @ ..] = rest {
        if *c == b'\n' || *c == b'\r' {
            return true;
        }
        rest = tail;
    }
    false
}

pub(super) const fn equal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && starts_with(a, b)
}

pub(super) const fn labels_ok(labels: &[&str]) -> bool {
    let mut rest = labels;
    while let [label, tail @ ..] = rest {
        if !snake_case(label) || label.len() > 64 || starts_with(label.as_bytes(), b"__") {
            return false;
        }
        let mut others = tail;
        while let [other, others_tail @ ..] = others {
            if equal(label.as_bytes(), other.as_bytes()) {
                return false;
            }
            others = others_tail;
        }
        rest = tail;
    }
    true
}

pub(super) const fn buckets_ok(buckets: &[f64]) -> bool {
    if buckets.is_empty() || buckets.len() > super::MAX_BUCKETS {
        return false;
    }
    let mut rest = buckets;
    let mut previous: Option<f64> = None;
    while let [limit, tail @ ..] = rest {
        if !limit.is_finite() {
            return false;
        }
        if let Some(previous) = previous
            && *limit <= previous
        {
            return false;
        }
        previous = Some(*limit);
        rest = tail;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declarations_are_checked() {
        assert!(snake_case("orders_placed_total") && ends_with_total("orders_placed_total"));
        assert!(!ends_with_total("_total") && !ends_with_total("orders") && !ends_with_total("orders_totals"));
        assert!(!snake_case("Orders_total") && !snake_case("9_total") && !snake_case("a-b_total") && !snake_case(""));
        assert!(reserved("rors_x_total") && reserved("http_x_total") && !reserved("shop_x_total"));
        assert!(has_newline("a\nb") && !has_newline("ab"));
        assert!(labels_ok(&["method", "plan"]));
        assert!(!labels_ok(&["method", "method"]) && !labels_ok(&["__name"]) && !labels_ok(&["Method"]));
    }

    #[test]
    fn buckets_are_finite_increasing_and_few() {
        assert!(buckets_ok(&[0.1, 0.5, 1.0]) && buckets_ok(&[-1.0, 0.0]));
        assert!(!buckets_ok(&[]) && !buckets_ok(&[1.0, 1.0]) && !buckets_ok(&[2.0, 1.0]));
        assert!(!buckets_ok(&[f64::NAN]) && !buckets_ok(&[1.0, f64::INFINITY]));
        assert!(!buckets_ok(&[0.0; super::super::MAX_BUCKETS + 1]));
    }
}
