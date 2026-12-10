import { Link, useForm } from "@rors/react";
import { useState } from "react";
import type { AuthPageProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/** Pedido do link de redefinição de senha (gerado por `rors generate auth`). */
export default function ForgotPassword(_props: AuthPageProps) {
  const form = useForm(routes.accounts.request_password_reset(), { email: "" });
  const [sent, setSent] = useState(false);

  return (
    <main className="mx-auto max-w-sm p-8">
      <h1 className="text-2xl font-bold">Esqueci minha senha</h1>
      {sent ? (
        <p role="status" className="mt-6">
          Se houver uma conta para esse e-mail, enviamos um link para redefinir a senha. Ele
          vale por 30 minutos.
        </p>
      ) : (
        <form
          className="mt-6 space-y-4"
          onSubmit={(event) => {
            event.preventDefault();
            void form.submit().then(setSent);
          }}
        >
          <Errors messages={form.errors._form} />
          <label className="block">
            <span className="text-sm font-medium">E-mail</span>
            <input
              type="email"
              autoComplete="username"
              required
              className="mt-1 w-full rounded border p-2"
              value={form.data.email}
              onChange={(e) => form.setData("email", e.target.value)}
            />
            <Errors messages={form.errors.email} />
          </label>
          <button
            type="submit"
            disabled={form.processing}
            className="w-full rounded bg-black p-2 text-white disabled:opacity-50"
          >
            Enviar o link
          </button>
        </form>
      )}
      <p className="mt-4 text-sm">
        <Link href={routes.accounts.sign_in_page()}>Voltar para o login</Link>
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
