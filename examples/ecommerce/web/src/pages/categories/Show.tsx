import { Link, useForm } from "@rors/react";
import { Errors } from "@/components/categories/CategoryForm";
import type { CategoryProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/** Detalhe de `Category` (gerado por `rors generate scaffold`). */
export default function Show({ category }: CategoryProps) {
  const remove = useForm(routes.categories.delete({ id: category.id }), {});

  return (
    <main className="mx-auto max-w-xl p-8">
      <h1 className="text-2xl font-bold">Category {category.id}</h1>
      <dl className="mt-6 grid grid-cols-[auto_1fr] gap-x-6 gap-y-2">
        <dt className="font-medium">Name</dt>
        <dd>{category.name}</dd>
        <dt className="font-medium">Slug</dt>
        <dd>{category.slug}</dd>
      </dl>
      <div className="mt-6 flex gap-4">
        <Link href={routes.categories.edit({ id: category.id })}>Editar</Link>
        <Link href={routes.categories.index()}>Voltar</Link>
        <button
          type="button"
          disabled={remove.processing}
          className="text-red-600 disabled:opacity-50"
          onClick={() => {
            if (window.confirm("Apagar este registro?")) void remove.submit({ visit: routes.categories.index() });
          }}
        >
          Apagar
        </button>
      </div>
      <Errors messages={remove.errors._form} />
    </main>
  );
}
