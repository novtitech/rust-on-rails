import { Link, useForm } from "@rors/react";
import { useEffect, useState } from "react";
import type { AuthPageProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/**
 * Senha nova com o token do link (gerado por `rors generate auth`). O token vem no fragmento
 * (`#token=…`), que o navegador não envia ao servidor: ele não aparece em logs nem no `Referer`.
 */
export default function ResetPassword(_props: AuthPageProps) {
  // Lido uma vez: depois, o token sai da URL.
  const [token] = useState(() => new URLSearchParams(window.location.hash.slice(1)).get("token") ?? "");
  const form = useForm(routes.accounts.reset_password(), { token, password: "" });
  // Tira o token da barra de endereço e do histórico; ele segue só no formulário.
  useEffect(() => {
    if (window.location.hash) window.history.replaceState(window.history.state, "", window.location.pathname);
  }, []);

  return (
    <main className="mx-auto max-w-sm p-8">
      <h1 className="text-2xl font-bold">Nova senha</h1>
      <form
        className="mt-6 space-y-4"
        onSubmit={(event) => {
          event.preventDefault();
          void form.submit({ visit: routes.accounts.sign_in_page() });
        }}
      >
        <Errors messages={form.errors._form} />
        <Errors messages={form.errors.token} />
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
          disabled={form.processing || token === ""}
          className="w-full rounded bg-black p-2 text-white disabled:opacity-50"
        >
          Trocar a senha
        </button>
      </form>
      <p className="mt-4 text-sm">
        <Link href={routes.accounts.forgot_password_page()}>Pedir outro link</Link>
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
