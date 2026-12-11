import { Link } from "@rors/react";
import { ProductForm, emptyProduct } from "@/components/products/ProductForm";
import { routes } from "@/generated/routes";

/** Cadastro de `Product` (gerado por `rors generate scaffold`). */
export default function New() {
  return (
    <main className="mx-auto max-w-xl p-8">
      <h1 className="text-2xl font-bold">Novo Product</h1>
      <ProductForm route={routes.products.create()} initial={emptyProduct} submitLabel="Criar" />
      <p className="mt-4 text-sm">
        <Link href={routes.products.index()}>Voltar</Link>
      </p>
    </main>
  );
}
