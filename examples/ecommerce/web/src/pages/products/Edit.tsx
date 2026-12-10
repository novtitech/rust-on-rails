import { Link } from "@rors/react";
import { ProductForm, formFrom } from "@/components/products/ProductForm";
import type { ProductProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/** Alteração de `Product` (gerado por `rors generate scaffold`). */
export default function Edit({ product }: ProductProps) {
  return (
    <main className="mx-auto max-w-xl p-8">
      <h1 className="text-2xl font-bold">Editar Product {product.id}</h1>
      <ProductForm route={routes.products.update({ id: product.id })} initial={formFrom(product)} submitLabel="Salvar" />
      <p className="mt-4 text-sm">
        <Link href={routes.products.show({ id: product.id })}>Voltar</Link>
      </p>
    </main>
  );
}
