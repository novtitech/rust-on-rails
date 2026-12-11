import { Link, useForm } from "@rors/react";
import { Errors } from "@/components/products/ProductForm";
import type { ProductProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/** Detalhe de `Product` (gerado por `rors generate scaffold`). */
export default function Show({ product }: ProductProps) {
  const remove = useForm(routes.products.delete({ id: product.id }), {});

  return (
    <main className="mx-auto max-w-xl p-8">
      <h1 className="text-2xl font-bold">Product {product.id}</h1>
      <dl className="mt-6 grid grid-cols-[auto_1fr] gap-x-6 gap-y-2">
        <dt className="font-medium">Category</dt>
        <dd>{product.category_id}</dd>
        <dt className="font-medium">Name</dt>
        <dd>{product.name}</dd>
        <dt className="font-medium">Slug</dt>
        <dd>{product.slug}</dd>
        <dt className="font-medium">Description</dt>
        <dd>{product.description}</dd>
        <dt className="font-medium">Price Cents</dt>
        <dd>{product.price_cents}</dd>
        <dt className="font-medium">Stock</dt>
        <dd>{product.stock}</dd>
        <dt className="font-medium">Active</dt>
        <dd>{product.active ? "sim" : "não"}</dd>
      </dl>
      <div className="mt-6 flex gap-4">
        <Link href={routes.products.edit({ id: product.id })}>Editar</Link>
        <Link href={routes.products.index()}>Voltar</Link>
        <button
          type="button"
          disabled={remove.processing}
          className="text-red-600 disabled:opacity-50"
          onClick={() => {
            if (window.confirm("Apagar este registro?")) void remove.submit({ visit: routes.products.index() });
          }}
        >
          Apagar
        </button>
      </div>
      <Errors messages={remove.errors._form} />
    </main>
  );
}
