import { Link, useForm } from "@rors/react";
import type { AuthPageProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/** Login com e-mail e senha (gerado por `rors generate auth`). */
export default function SignIn({ redirect_to }: AuthPageProps) {
  const form = useForm(routes.accounts.sign_in(), { email: "", password: "" });

  return (
    <main className="mx-auto max-w-sm p-8">
      <h1 className="text-2xl font-bold">Entrar</h1>
      <form
        className="mt-6 space-y-4"
        onSubmit={(event) => {
          event.preventDefault();
          void form.submit({ visit: redirect_to });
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
        <label className="block">
          <span className="text-sm font-medium">Senha</span>
          <input
            type="password"
            autoComplete="current-password"
            required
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
          Entrar
        </button>
      </form>
      <p className="mt-4 text-sm">
        <Link href={routes.accounts.forgot_password_page()}>Esqueci minha senha</Link>
      </p>
      <p className="mt-2 text-sm">
        Ainda não tem conta? <Link href={routes.accounts.sign_up_page()}>Cadastre-se</Link>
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
