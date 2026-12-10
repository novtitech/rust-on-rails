//! Regras do checkout, sem banco nem I/O: o que pode ser comprado e quanto custa.

use std::fmt;

/// Uma linha do carrinho com o produto como está agora.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub product_id: i64,
    pub name: String,
    pub active: bool,
    pub stock: i32,
    pub price_cents: i32,
    pub quantity: i32,
}

/// Por que o carrinho não pode virar pedido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckoutError {
    /// Carrinho vazio.
    Empty,
    /// Quantidade fora de 1 a [`MAX_QUANTITY`].
    InvalidQuantity { name: String },
    /// Produto desativado depois de ir para o carrinho.
    Unavailable { name: String },
    /// Estoque menor que a quantidade pedida.
    OutOfStock { name: String, available: i32 },
    /// Outro checkout levou o estoque entre a conferência e a baixa.
    StockChanged { name: String },
    /// O total não cabe no tipo do banco.
    TooLarge,
}

impl fmt::Display for CheckoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "o carrinho está vazio"),
            Self::InvalidQuantity { name } => write!(f, "quantidade inválida para `{name}`"),
            Self::Unavailable { name } => write!(f, "`{name}` não está mais à venda"),
            Self::OutOfStock { name, available } => {
                write!(f, "`{name}` tem só {available} unidade(s) em estoque")
            }
            Self::StockChanged { name } => write!(f, "o estoque de `{name}` acabou de mudar"),
            Self::TooLarge => write!(f, "o total do pedido passa do limite"),
        }
    }
}

/// Maior quantidade de um produto num pedido.
pub const MAX_QUANTITY: i32 = 99;

/// Confere as linhas e devolve o total em centavos.
///
/// # Errors
///
/// [`CheckoutError`] com a primeira linha que impede o pedido.
pub fn total(lines: &[Line]) -> Result<i32, CheckoutError> {
    if lines.is_empty() {
        return Err(CheckoutError::Empty);
    }
    let mut total: i32 = 0;
    for line in lines {
        if !(1..=MAX_QUANTITY).contains(&line.quantity) {
            return Err(CheckoutError::InvalidQuantity { name: line.name.clone() });
        }
        if !line.active {
            return Err(CheckoutError::Unavailable { name: line.name.clone() });
        }
        if line.stock < line.quantity {
            return Err(CheckoutError::OutOfStock { name: line.name.clone(), available: line.stock.max(0) });
        }
        let subtotal = line.price_cents.checked_mul(line.quantity).ok_or(CheckoutError::TooLarge)?;
        total = total.checked_add(subtotal).ok_or(CheckoutError::TooLarge)?;
    }
    Ok(total)
}

/// `8990` vira `R$ 89,90`.
pub fn brl(cents: i32) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let cents = i64::from(cents).abs();
    format!("{sign}R$ {},{:02}", cents / 100, cents % 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(name: &str, stock: i32, price_cents: i32, quantity: i32) -> Line {
        Line { product_id: 1, name: name.into(), active: true, stock, price_cents, quantity }
    }

    #[test]
    fn the_total_adds_every_line() {
        assert_eq!(total(&[line("livro", 5, 8990, 2), line("caneca", 1, 2500, 1)]), Ok(20_480));
    }

    #[test]
    fn a_cart_that_cannot_be_bought_says_why() {
        assert_eq!(total(&[]), Err(CheckoutError::Empty));
        assert_eq!(
            total(&[line("livro", 1, 8990, 2)]),
            Err(CheckoutError::OutOfStock { name: "livro".into(), available: 1 })
        );
        let off = Line { active: false, ..line("caneca", 9, 100, 1) };
        assert_eq!(total(&[off]), Err(CheckoutError::Unavailable { name: "caneca".into() }));
        for quantity in [0, -1, MAX_QUANTITY + 1] {
            assert!(matches!(total(&[line("x", 999, 1, quantity)]), Err(CheckoutError::InvalidQuantity { .. })));
        }
        assert_eq!(total(&[line("caro", 99, i32::MAX, 2)]), Err(CheckoutError::TooLarge));
    }

    #[test]
    fn prices_are_shown_in_reais() {
        assert_eq!(brl(8990), "R$ 89,90");
        assert_eq!(brl(5), "R$ 0,05");
        assert_eq!(brl(-150), "-R$ 1,50");
    }
}
