//! Adaptadores (implementações das portas).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::features::catalog::{NewProduct, Product, ProductId, ProductRepo};

/// Repositório em memória: usado em desenvolvimento e testes até o `rors-record` chegar.
#[derive(Debug, Default)]
pub struct InMemoryProducts {
    items: Mutex<Vec<Product>>,
    next_id: AtomicU64,
}

impl InMemoryProducts {
    pub fn seeded() -> Self {
        let repo = Self { items: Mutex::default(), next_id: AtomicU64::new(1) };
        for (name, slug, price, stock) in [
            ("Camiseta Básica", "camiseta-basica", 4_990, 30),
            ("Tênis de Corrida", "tenis-de-corrida", 29_990, 5),
            ("Boné", "bone", 5_990, 0),
        ] {
            repo.insert(NewProduct { name: name.into(), price_cents: price, stock }, slug.into());
        }
        repo
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Product>> {
        self.items.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl ProductRepo for InMemoryProducts {
    fn list(&self, search: Option<&str>, limit: usize) -> Vec<Product> {
        let needle = search.map(str::to_lowercase);
        self.lock()
            .iter()
            .filter(|p| needle.as_deref().is_none_or(|n| p.name.to_lowercase().contains(n)))
            .take(limit)
            .cloned()
            .collect()
    }

    fn get(&self, id: ProductId) -> Option<Product> {
        self.lock().iter().find(|p| p.id == id).cloned()
    }

    fn slug_taken(&self, slug: &str) -> bool {
        self.lock().iter().any(|p| p.slug == slug)
    }

    fn insert(&self, new: NewProduct, slug: String) -> Product {
        let product = Product {
            id: self.next_id.fetch_add(1, Ordering::Relaxed),
            name: new.name.trim().to_owned(),
            slug,
            price_cents: new.price_cents,
            stock: new.stock,
        };
        self.lock().push(product.clone());
        product
    }

    fn delete(&self, id: ProductId) -> bool {
        let mut items = self.lock();
        let before = items.len();
        items.retain(|p| p.id != id);
        items.len() != before
    }

    fn set_stock(&self, id: ProductId, stock: i32) -> Option<Product> {
        let mut items = self.lock();
        let product = items.iter_mut().find(|p| p.id == id)?;
        product.stock = stock;
        Some(product.clone())
    }
}
