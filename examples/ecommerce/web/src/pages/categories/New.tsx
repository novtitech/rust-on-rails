import { Link } from "@rors/react";
import { CategoryForm, emptyCategory } from "@/components/categories/CategoryForm";
import { routes } from "@/generated/routes";

/** Cadastro de `Category` (gerado por `rors generate scaffold`). */
export default function New() {
  return (
    <main className="mx-auto max-w-xl p-8">
      <h1 className="text-2xl font-bold">Novo Category</h1>
      <CategoryForm route={routes.categories.create()} initial={emptyCategory} submitLabel="Criar" />
      <p className="mt-4 text-sm">
        <Link href={routes.categories.index()}>Voltar</Link>
      </p>
    </main>
  );
}
