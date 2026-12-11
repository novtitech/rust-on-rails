use super::records::{NewProduct, Product, ProductId};

/// Porta de persistência do catálogo. O adaptador em memória fica em `crate::infra`;
/// quando o `rors-record` chegar, um adaptador SQL substitui este sem mudar as actions.
pub trait ProductRepo: Send + Sync {
    fn list(&self, search: Option<&str>, limit: usize) -> Vec<Product>;
    fn get(&self, id: ProductId) -> Option<Product>;
    fn slug_taken(&self, slug: &str) -> bool;
    fn insert(&self, product: NewProduct, slug: String) -> Product;
    fn delete(&self, id: ProductId) -> bool;
    fn set_stock(&self, id: ProductId, stock: i32) -> Option<Product>;
}
