// GERADO por `rors contracts` (Rust on Rails): não edite. Mude os tipos Rust e gere de novo.

/**
 * Props das páginas de `accounts/`.
 */
export interface AuthPageProps {
  /**
   * Para onde ir depois do login ou do cadastro.
   */
  redirect_to: string;
}

/**
 * Props da página `categories/Index`.
 */
export interface CategoriesIndexProps {
  page: { items: Category[]; page: number; per_page: number; total: number; total_pages: number };
}

/**
 * `Category` gravado na tabela `categories` (gerado por `rors generate scaffold`).
 */
export interface Category {
  id: number;
  name: string;
  slug: string;
  created_at: string;
  updated_at: string;
}

/**
 * Dados aceitos para criar ou alterar um `Category`: só estes campos são gravados.
 */
export interface CategoryForm {
  name: string;
  slug: string;
}

/**
 * Props das páginas `categories/Show` e `categories/Edit`.
 */
export interface CategoryProps {
  category: Category;
}

/**
 * Props da página `Home` (`web/src/pages/Home.tsx`).
 */
export interface HomeProps {
  title: string;
  env: string;
}

/**
 * Props da página `categories/New`.
 */
export interface NewCategoryProps {
}

/**
 * Props da página `products/New`.
 */
export interface NewProductProps {
}

/**
 * `Product` gravado na tabela `products` (gerado por `rors generate scaffold`).
 */
export interface Product {
  id: number;
  category_id: number;
  name: string;
  slug: string;
  description: string;
  price_cents: number;
  stock: number;
  active: boolean;
  created_at: string;
  updated_at: string;
}

/**
 * Dados aceitos para criar ou alterar um `Product`: só estes campos são gravados.
 */
export interface ProductForm {
  category_id: number;
  name: string;
  slug: string;
  description: string;
  price_cents: number;
  stock: number;
  active: boolean;
}

/**
 * Props das páginas `products/Show` e `products/Edit`.
 */
export interface ProductProps {
  product: Product;
}

/**
 * Props da página `products/Index`.
 */
export interface ProductsIndexProps {
  page: { items: Product[]; page: number; per_page: number; total: number; total_pages: number };
}
