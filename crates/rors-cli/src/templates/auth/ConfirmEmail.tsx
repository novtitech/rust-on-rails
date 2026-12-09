import { useForm } from "@rors/react";
import { useEffect, useState } from "react";
import type { AuthPageProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/**
 * Confirmação do e-mail com o token do link (gerado por `rors generate email-confirmation`). O
 * token vem no fragmento (`#token=…`), que o navegador não envia ao servidor: ele não aparece em
 * logs nem no `Referer`. A confirmação pede um clique: um leitor de links não a consome sozinho.
 */
export default function ConfirmEmail({ redirect_to }: AuthPageProps) {
  // Lido uma vez: depois, o token sai da URL.
  const [token] = useState(() => new URLSearchParams(window.location.hash.slice(1)).get("token") ?? "");
  const form = useForm(routes.accounts.confirm_email(), { token });
  // Tira o token da barra de endereço e do histórico; ele segue só no formulário.
  useEffect(() => {
    if (window.location.hash) window.history.replaceState(window.history.state, "", window.location.pathname);
  }, []);

  return (
    <main className="mx-auto max-w-sm p-8">
      <h1 className="text-2xl font-bold">Confirmar o e-mail</h1>
      <form
        className="mt-6 space-y-4"
        onSubmit={(event) => {
          event.preventDefault();
          void form.submit({ visit: redirect_to });
        }}
      >
        <Errors messages={form.errors._form} />
        <Errors messages={form.errors.token} />
        <button
          type="submit"
          disabled={form.processing || token === ""}
          className="w-full rounded bg-black p-2 text-white disabled:opacity-50"
        >
          Confirmar
        </button>
      </form>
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
