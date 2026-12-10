import { Link } from "@rors/react";
import type { ProductsIndexProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/** Lista de `Product` (gerado por `rors generate scaffold`). */
export default function Index({ page }: ProductsIndexProps) {
  return (
    <main className="mx-auto max-w-4xl p-8">
      <div className="flex items-center justify-between">
        <h1 className="text-2xl font-bold">Products</h1>
        <Link href={routes.products.new()} className="rounded bg-black px-3 py-2 text-white">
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
              <th className="p-2">Category</th>
              <th className="p-2">Name</th>
              <th className="p-2">Slug</th>
              <th className="p-2">Description</th>
              <th className="p-2" />
            </tr>
          </thead>
          <tbody>
            {page.items.map((product) => (
              <tr key={product.id} className="border-t">
                <td className="p-2">
                  <Link href={routes.products.show({ id: product.id })}>{product.id}</Link>
                </td>
                <td className="p-2">{product.category_id}</td>
                <td className="p-2">{product.name}</td>
                <td className="p-2">{product.slug}</td>
                <td className="p-2">{product.description}</td>
                <td className="p-2 text-right">
                  <Link href={routes.products.edit({ id: product.id })}>Editar</Link>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {page.total_pages > 1 && (
        <nav className="mt-6 flex gap-4 text-sm">
          {page.page > 1 && <Link href={routes.products.index({ page: page.page - 1 })}>Anterior</Link>}
          <span>
            Página {page.page} de {page.total_pages}
          </span>
          {page.page < page.total_pages && <Link href={routes.products.index({ page: page.page + 1 })}>Próxima</Link>}
        </nav>
      )}
    </main>
  );
}
