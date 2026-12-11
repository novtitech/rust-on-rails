import { Link } from "@rors/react";
import type { CategoriesIndexProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/** Lista de `Category` (gerado por `rors generate scaffold`). */
export default function Index({ page }: CategoriesIndexProps) {
  return (
    <main className="mx-auto max-w-4xl p-8">
      <div className="flex items-center justify-between">
        <h1 className="text-2xl font-bold">Categories</h1>
        <Link href={routes.categories.new()} className="rounded bg-black px-3 py-2 text-white">
          Novo
        </Link>
      </div>
      {page.items.length === 0 ? (
        <p className="mt-6 text-gray-600">Nenhum registro ainda.</p>
      ) : (
        <table className="mt-6 w-full text-left text-sm">
          <thead>
            <tr>
              <th className="p-2">#</th>
              <th className="p-2">Name</th>
              <th className="p-2">Slug</th>
              <th className="p-2" />
            </tr>
          </thead>
          <tbody>
            {page.items.map((category) => (
              <tr key={category.id} className="border-t">
                <td className="p-2">
                  <Link href={routes.categories.show({ id: category.id })}>{category.id}</Link>
                </td>
                <td className="p-2">{category.name}</td>
                <td className="p-2">{category.slug}</td>
                <td className="p-2 text-right">
                  <Link href={routes.categories.edit({ id: category.id })}>Editar</Link>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {page.total_pages > 1 && (
        <nav className="mt-6 flex gap-4 text-sm">
          {page.page > 1 && <Link href={routes.categories.index({ page: page.page - 1 })}>Anterior</Link>}
          <span>
            Página {page.page} de {page.total_pages}
          </span>
          {page.page < page.total_pages && <Link href={routes.categories.index({ page: page.page + 1 })}>Próxima</Link>}
        </nav>
      )}
    </main>
  );
}
