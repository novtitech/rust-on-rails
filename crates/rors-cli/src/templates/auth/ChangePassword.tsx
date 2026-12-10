import { Link, useForm } from "@rors/react";
import type { AuthPageProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/**
 * Troca da senha da conta logada (gerado por `rors generate auth`). As outras sessões da conta
 * são encerradas, e esta continua aberta.
 */
export default function ChangePassword({ redirect_to }: AuthPageProps) {
  const form = useForm(routes.accounts.change_password(), { current_password: "", password: "" });

  return (
    <main className="mx-auto max-w-sm p-8">
      <h1 className="text-2xl font-bold">Trocar a senha</h1>
      <form
        className="mt-6 space-y-4"
        onSubmit={(event) => {
          event.preventDefault();
          void form.submit({ visit: redirect_to });
        }}
      >
        <Errors messages={form.errors._form} />
        <label className="block">
          <span className="text-sm font-medium">Senha atual</span>
          <input
            type="password"
            autoComplete="current-password"
            required
            className="mt-1 w-full rounded border p-2"
            value={form.data.current_password}
            onChange={(e) => form.setData("current_password", e.target.value)}
          />
          <Errors messages={form.errors.current_password} />
        </label>
        <label className="block">
          <span className="text-sm font-medium">Senha nova (ao menos 15 caracteres)</span>
          <input
            type="password"
            autoComplete="new-password"
            required
            minLength={15}
            className="mt-1 w-full rounded border p-2"
            value={form.data.password}
            onChange={(e) => form.setData("password", e.target.value)}
          />
          <Errors messages={form.errors.password} />
        </label>
        <button
          type="submit"
          disabled={form.processing}
          className="w-full rounded bg-black p-2 text-white disabled:opacity-50"
        >
          Trocar a senha
        </button>
      </form>
      <p className="mt-4 text-sm">
        <Link href={routes.accounts.forgot_password_page()}>Esqueci a senha atual</Link>
      </p>
    </main>
  );
}

function Errors({ messages }: { messages: string[] | undefined }) {
  if (!messages?.length) return null;
  return (
    <ul role="alert" className="mt-1 text-sm text-red-600">
      {messages.map((message) => (
        <li key={message}>{message}</li>
      ))}
    </ul>
  );
}
