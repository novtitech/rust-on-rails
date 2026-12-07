import { type Route, router, useForm } from "@rors/react";
import type { Category, CategoryForm as CategoryFormData } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/** Formulário vazio de `Category`. */
export const emptyCategory: CategoryFormData = {
  name: "",
  slug: "",
};

/** Os campos editáveis de um `Category` existente. */
export function formFrom(category: Category): CategoryFormData {
  return {
    name: category.name,
    slug: category.slug,
  };
}

interface Props {
  route: Route;
  initial: CategoryFormData;
  submitLabel: string;
}

/** Formulário de `Category` (gerado por `rors generate scaffold`): envia JSON e mostra os erros do `422`. */
export function CategoryForm({ route, initial, submitLabel }: Props) {
  const form = useForm(route, initial);

  return (
    <form
      className="mt-6 space-y-4"
      onSubmit={(event) => {
        event.preventDefault();
        void form.submit({
          onSuccess: (body) => router.visit(routes.categories.show({ id: (body as Category).id })),
        });
      }}
    >
      <Errors messages={form.errors._form} />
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
