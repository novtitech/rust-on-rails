//! Checkout e pedidos do usuário logado, em JSON.

use std::collections::HashMap;

use rors::prelude::*;
use serde::{Deserialize, Serialize};

use super::domain::{self, CheckoutError, Line};
use super::mailers::{MailLine, OrderConfirmationMail};
use super::policies::view_order;
use super::records::{Order, OrderForm, OrderId, OrderItem, OrderItemForm, order_items, orders};
use crate::features::accounts::current_user;
use crate::features::cart::{CartItem, cart_items};
use crate::features::catalog::{Product, ProductId, products};

/// Situação de um pedido pago no checkout.
pub const CONFIRMED: &str = "confirmed";

/// Um pedido com os itens e os preços do momento da compra.
#[derive(Debug, Serialize)]
pub struct OrderView {
    pub order: Order,
    pub items: Vec<OrderItem>,
}

/// `?page=` (a partir de 1) e `?per_page=` (padrão 20, no máximo o teto do framework).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrdersPage {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

fn refused(err: &CheckoutError) -> AppError {
    match err {
        CheckoutError::Empty => AppError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "SHOP-ORDERS-001",
            "O carrinho está vazio: inclua um produto antes de fechar o pedido.",
        ),
        CheckoutError::InvalidQuantity { .. } | CheckoutError::TooLarge => {
            AppError::new(StatusCode::UNPROCESSABLE_ENTITY, "SHOP-ORDERS-002", format!("{err}: ajuste o carrinho."))
        }
        CheckoutError::Unavailable { .. } | CheckoutError::OutOfStock { .. } | CheckoutError::StockChanged { .. } => {
            AppError::conflict(format!("{err}: ajuste o carrinho e tente de novo.")).with_code("SHOP-ORDERS-003")
        }
    }
}

/// Fecha o pedido com o carrinho do usuário, numa transação: confere e baixa o estoque, grava
/// o pedido com os preços de agora, esvazia o carrinho e enfileira o e-mail de confirmação.
#[action(POST "/orders", name = "orders.create", skip_authz = "checkout do carrinho do próprio usuário da sessão")]
pub async fn checkout(ctx: Ctx, session: Session) -> Result<(StatusCode, Json<OrderView>)> {
    let user = current_user(&ctx, &session).await?;
    let mut tx = ctx.db().begin().await?;
    let cart =
        CartItem::query().filter(cart_items::user_id.eq(user.id)).order(cart_items::id.asc()).all(&mut tx).await?;
    let ids: Vec<ProductId> = cart.iter().map(|item| item.product_id).collect();
    let catalog: HashMap<ProductId, Product> =
        Product::query().filter(products::id.eq_any(ids)).all(&mut tx).await?.into_iter().map(|p| (p.id, p)).collect();
    let mut lines = Vec::with_capacity(cart.len());
    for item in &cart {
        let product = catalog
            .get(&item.product_id)
            .ok_or_else(|| refused(&CheckoutError::Unavailable { name: format!("produto #{}", item.product_id) }))?;
        lines.push(Line {
            product_id: product.id.get(),
            name: product.name.clone(),
            active: product.active,
            stock: product.stock,
            price_cents: product.price_cents,
            quantity: item.quantity,
        });
    }
    let total_cents = domain::total(&lines).map_err(|err| refused(&err))?;

    // O carrinho é a trava do checkout: dois pedidos simultâneos do mesmo usuário (clique
    // duplo, nova tentativa do cliente) leem o mesmo carrinho, mas só um consegue apagá-lo
    // inteiro. O outro apaga menos linhas e desiste antes de tocar no estoque.
    let removed = CartItem::query().filter(cart_items::user_id.eq(user.id)).delete_all(&mut tx).await?;
    if usize::try_from(removed).ok() != Some(cart.len()) {
        return Err(AppError::conflict("O carrinho mudou durante o checkout: confira o pedido e tente de novo.")
            .with_code("SHOP-ORDERS-004"));
    }

    // Baixa em ordem de produto: dois checkouts travam as linhas na mesma ordem, sem deadlock.
    lines.sort_by_key(|line| line.product_id);
    for line in &lines {
        // A conferência acima leu o estoque sem trava: a baixa só acontece se ele ainda bastar,
        // o que impede vender a mesma unidade em dois checkouts simultâneos.
        let (id, quantity) = (line.product_id, line.quantity);
        let changed = sql!(
            "UPDATE products SET stock = stock - {quantity} WHERE id = {id} AND active = {true} AND stock >= {quantity}"
        )
        .execute(&mut tx)
        .await?;
        if changed != 1 {
            return Err(refused(&CheckoutError::StockChanged { name: line.name.clone() }));
        }
    }

    let order =
        Order::create(OrderForm { user_id: user.id, status: CONFIRMED.to_owned(), total_cents }, &mut tx).await?;
    let mut items = Vec::with_capacity(lines.len());
    let mut mail_lines = Vec::with_capacity(lines.len());
    for line in &lines {
        let form = OrderItemForm {
            order_id: order.id,
            product_id: ProductId::new(line.product_id),
            quantity: line.quantity,
            unit_price_cents: line.price_cents,
        };
        items.push(OrderItem::create(form, &mut tx).await?);
        let subtotal = line.price_cents.saturating_mul(line.quantity);
        mail_lines.push(MailLine { name: line.name.clone(), quantity: line.quantity, subtotal: domain::brl(subtotal) });
    }
    OrderConfirmationMail { order_id: order.id.get(), lines: mail_lines, total: domain::brl(total_cents) }
        .to_mail(&user.email)?
        .deliver_later(&mut tx)
        .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(OrderView { order, items })))
}

/// Pedidos do usuário logado, do mais novo ao mais antigo, paginados.
#[action(GET "/orders", name = "orders.index")]
pub async fn list_orders(
    ctx: Ctx,
    session: Session,
    Query(params): Query<OrdersPage>,
) -> Result<Json<Paginated<Order>>> {
    let user = current_user(&ctx, &session).await?;
    let page = Order::query()
        .filter(orders::user_id.eq(user.id))
        .order(orders::id.desc())
        .paginate(params.page.unwrap_or(1), params.per_page.unwrap_or(20), &ctx.db())
        .await?;
    Ok(Json(page))
}

/// Um pedido do usuário logado, com os itens.
#[action(GET "/orders/{id}", name = "orders.show")]
pub async fn show_order(ctx: Ctx, session: Session, Path(id): Path<OrderId>) -> Result<Json<OrderView>> {
    let user = current_user(&ctx, &session).await?;
    let db = ctx.db();
    let order = Order::find(id, &db).await?;
    authorize!(view_order(&user, &order))?;
    let items =
        OrderItem::query().filter(order_items::order_id.eq(order.id)).order(order_items::id.asc()).all(&db).await?;
    Ok(Json(OrderView { order, items }))
}
