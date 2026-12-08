//! Carrinho do usuário logado, em JSON: ver, incluir, alterar a quantidade e remover.

use std::collections::HashMap;

use rors::prelude::*;
use serde::{Deserialize, Serialize};

use super::policies::manage_item;
use super::records::{CartItem, CartItemForm, CartItemId, cart_items};
use crate::features::accounts::current_user;
use crate::features::catalog::{Product, ProductId, products};

/// Maior quantidade de um produto no carrinho.
pub const MAX_QUANTITY: i32 = 99;

/// Maior número de produtos diferentes num carrinho: limita a transação do checkout.
pub const MAX_LINES: i64 = 50;

/// Corpo de `POST /cart/items`. O dono é sempre o usuário da sessão, nunca o corpo.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddToCart {
    pub product_id: ProductId,
    pub quantity: i32,
}

/// Corpo de `PATCH /cart/items/{id}`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeQuantity {
    pub quantity: i32,
}

/// Uma linha do carrinho com o preço atual do produto.
#[derive(Debug, Serialize)]
pub struct CartLine {
    pub id: CartItemId,
    pub product_id: ProductId,
    pub name: String,
    pub unit_price_cents: i32,
    pub quantity: i32,
    pub subtotal_cents: i64,
}

/// O carrinho inteiro.
#[derive(Debug, Serialize)]
pub struct CartView {
    pub lines: Vec<CartLine>,
    pub total_cents: i64,
}

/// O carrinho do usuário logado com os preços atuais.
#[action(GET "/cart", name = "cart.show")]
pub async fn show_cart(ctx: Ctx, session: Session) -> Result<Json<CartView>> {
    let user = current_user(&ctx, &session).await?;
    let db = ctx.db();
    let items = CartItem::query().filter(cart_items::user_id.eq(user.id)).order(cart_items::id.asc()).all(&db).await?;
    let ids: Vec<ProductId> = items.iter().map(|item| item.product_id).collect();
    let products: HashMap<ProductId, Product> =
        Product::query().filter(products::id.eq_any(ids)).all(&db).await?.into_iter().map(|p| (p.id, p)).collect();
    let mut total_cents: i64 = 0;
    let mut lines = Vec::with_capacity(items.len());
    for item in items {
        let Some(product) = products.get(&item.product_id) else { continue };
        let subtotal_cents = i64::from(product.price_cents) * i64::from(item.quantity);
        total_cents = total_cents.saturating_add(subtotal_cents);
        lines.push(CartLine {
            id: item.id,
            product_id: product.id,
            name: product.name.clone(),
            unit_price_cents: product.price_cents,
            quantity: item.quantity,
            subtotal_cents,
        });
    }
    Ok(Json(CartView { lines, total_cents }))
}

/// Inclui um produto à venda. Se ele já estiver no carrinho, soma a quantidade.
#[action(POST "/cart/items", name = "cart.add", skip_authz = "carrinho do próprio usuário da sessão")]
pub async fn add_to_cart(
    ctx: Ctx,
    session: Session,
    Json(body): Json<AddToCart>,
) -> Result<(StatusCode, Json<CartItem>)> {
    let user = current_user(&ctx, &session).await?;
    Validation::new()
        .check("quantity", (1..=MAX_QUANTITY).contains(&body.quantity), "deve estar entre 1 e 99")
        .finish()?;
    let mut tx = ctx.db().begin().await?;
    let on_sale = Product::query()
        .filter(products::id.eq(body.product_id))
        .filter(products::active.eq(true))
        .first(&mut tx)
        .await?;
    if on_sale.is_none() {
        return Err(AppError::not_found("Produto não encontrado ou fora de venda.").with_code("SHOP-CART-001"));
    }
    let existing = CartItem::query()
        .filter(cart_items::user_id.eq(user.id))
        .filter(cart_items::product_id.eq(body.product_id))
        .first(&mut tx)
        .await?;
    let (status, item) = match existing {
        Some(mut item) => {
            let quantity = item.quantity.saturating_add(body.quantity);
            item.update(CartItemForm { user_id: user.id, product_id: body.product_id, quantity }, &mut tx).await?;
            (StatusCode::OK, item)
        }
        None => {
            let lines = CartItem::query().filter(cart_items::user_id.eq(user.id)).count(&mut tx).await?;
            if lines >= MAX_LINES {
                return Err(AppError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "SHOP-CART-002",
                    format!(
                        "O carrinho aceita até {MAX_LINES} produtos diferentes: feche um pedido ou remova um item."
                    ),
                ));
            }
            let form = CartItemForm { user_id: user.id, product_id: body.product_id, quantity: body.quantity };
            (StatusCode::CREATED, CartItem::create(form, &mut tx).await?)
        }
    };
    tx.commit().await?;
    Ok((status, Json(item)))
}

/// Troca a quantidade de um item do próprio carrinho.
#[action(PATCH "/cart/items/{id}", name = "cart.update")]
pub async fn update_cart_item(
    ctx: Ctx,
    session: Session,
    Path(id): Path<CartItemId>,
    body: Body<ChangeQuantity>,
) -> Result<Json<CartItem>> {
    let user = current_user(&ctx, &session).await?;
    let db = ctx.db();
    let mut item = CartItem::find(id, &db).await?;
    authorize!(manage_item(&user, &item))?;
    let body = body.parse()?;
    let form = CartItemForm { user_id: item.user_id, product_id: item.product_id, quantity: body.quantity };
    item.update(form, &db).await?;
    Ok(Json(item))
}

/// Remove um item do próprio carrinho.
#[action(DELETE "/cart/items/{id}", name = "cart.remove")]
pub async fn remove_cart_item(ctx: Ctx, session: Session, Path(id): Path<CartItemId>) -> Result<StatusCode> {
    let user = current_user(&ctx, &session).await?;
    let db = ctx.db();
    let item = CartItem::find(id, &db).await?;
    authorize!(manage_item(&user, &item))?;
    item.delete(&db).await?;
    Ok(StatusCode::NO_CONTENT)
}
