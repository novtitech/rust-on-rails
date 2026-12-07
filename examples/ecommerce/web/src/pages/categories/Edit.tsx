import { Link } from "@rors/react";
import { CategoryForm, formFrom } from "@/components/categories/CategoryForm";
import type { CategoryProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/** Alteração de `Category` (gerado por `rors generate scaffold`). */
export default function Edit({ category }: CategoryProps) {
  return (
    <main className="mx-auto max-w-xl p-8">
      <h1 className="text-2xl font-bold">Editar Category {category.id}</h1>
      <CategoryForm route={routes.categories.update({ id: category.id })} initial={formFrom(category)} submitLabel="Salvar" />
      <p className="mt-4 text-sm">
        <Link href={routes.categories.show({ id: category.id })}>Voltar</Link>
      </p>
    </main>
  );
}
