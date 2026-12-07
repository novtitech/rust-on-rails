import { type Route, router, useForm } from "@rors/react";
import type { Product, ProductForm as ProductFormData } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/** Formulário vazio de `Product`. */
export const emptyProduct: ProductFormData = {
  category_id: 0,
  name: "",
  slug: "",
  description: "",
  price_cents: 0,
  stock: 0,
  active: false,
};

/** Os campos editáveis de um `Product` existente. */
export function formFrom(product: Product): ProductFormData {
  return {
    category_id: product.category_id,
    name: product.name,
    slug: product.slug,
    description: product.description,
    price_cents: product.price_cents,
    stock: product.stock,
    active: product.active,
  };
}

interface Props {
  route: Route;
  initial: ProductFormData;
  submitLabel: string;
}

/** Formulário de `Product` (gerado por `rors generate scaffold`): envia JSON e mostra os erros do `422`. */
export function ProductForm({ route, initial, submitLabel }: Props) {
  const form = useForm(route, initial);

  return (
    <form
      className="mt-6 space-y-4"
      onSubmit={(event) => {
        event.preventDefault();
        void form.submit({
          onSuccess: (body) => router.visit(routes.products.show({ id: (body as Product).id })),
        });
      }}
    >
      <Errors messages={form.errors._form} />
        <label className="block">
          <span className="text-sm font-medium">Category</span>
          <input
            type="number"
            step="1"
            required
            className="mt-1 w-full rounded border p-2"
            value={form.data.category_id ?? ""}
            onChange={(e) => form.setData("category_id", Number(e.target.value))}
          />
          <Errors messages={form.errors.category_id} />
        </label>
        <label className="block">
          <span className="text-sm font-medium">Name</span>
          <input
            type="text"
            required
            className="mt-1 w-full rounded border p-2"
            value={form.data.name ?? ""}
            onChange={(e) => form.setData("name", e.target.value === "" ? "" : e.target.value)}
          />
          <Errors messages={form.errors.name} />
        </label>
        <label className="block">
          <span className="text-sm font-medium">Slug</span>
          <input
            type="text"
            required
            className="mt-1 w-full rounded border p-2"
            value={form.data.slug ?? ""}
            onChange={(e) => form.setData("slug", e.target.value === "" ? "" : e.target.value)}
          />
          <Errors messages={form.errors.slug} />
        </label>
        <label className="block">
          <span className="text-sm font-medium">Description</span>
          <textarea
            required
            className="mt-1 w-full rounded border p-2"
            value={form.data.description ?? ""}
            onChange={(e) => form.setData("description", e.target.value === "" ? "" : e.target.value)}
          />
          <Errors messages={form.errors.description} />
        </label>
        <label className="block">
          <span className="text-sm font-medium">Price Cents</span>
          <input
            type="number"
            step="1"
            required
            className="mt-1 w-full rounded border p-2"
            value={form.data.price_cents ?? ""}
            onChange={(e) => form.setData("price_cents", Number(e.target.value))}
          />
          <Errors messages={form.errors.price_cents} />
        </label>
        <label className="block">
          <span className="text-sm font-medium">Stock</span>
          <input
            type="number"
            step="1"
            required
            className="mt-1 w-full rounded border p-2"
            value={form.data.stock ?? ""}
            onChange={(e) => form.setData("stock", Number(e.target.value))}
          />
          <Errors messages={form.errors.stock} />
        </label>
        <label className="flex items-center gap-2">
          <input
            type="checkbox"
            checked={form.data.active ?? false}
            onChange={(e) => form.setData("active", e.target.checked)}
          />
          <span className="text-sm font-medium">Active</span>
        </label>
        <Errors messages={form.errors.active} />
      <button
        type="submit"
        disabled={form.processing}
        className="rounded bg-black px-4 py-2 text-white disabled:opacity-50"
      >
        {submitLabel}
      </button>
    </form>
  );
}

export function Errors({ messages }: { messages: string[] | undefined }) {
  if (!messages?.length) return null;
  return (
    <ul role="alert" className="mt-1 text-sm text-red-600">
      {messages.map((message) => (
        <li key={message}>{message}</li>
      ))}
    </ul>
  );
}
