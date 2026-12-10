import { Link, useForm } from "@rors/react";
import type { AuthPageProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/** Cadastro com e-mail e senha (gerado por `rors generate auth`). */
export default function SignUp({ redirect_to }: AuthPageProps) {
  const form = useForm(routes.accounts.sign_up(), { email: "", password: "" });

  return (
    <main className="mx-auto max-w-sm p-8">
      <h1 className="text-2xl font-bold">Criar conta</h1>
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
            autoComplete="new-password"
            minLength={15}
            required
            className="mt-1 w-full rounded border p-2"
            value={form.data.password}
            onChange={(e) => form.setData("password", e.target.value)}
          />
          <span className="text-xs text-gray-600">Ao menos 15 caracteres.</span>
          <Errors messages={form.errors.password} />
        </label>
        <button
          type="submit"
          disabled={form.processing}
          className="w-full rounded bg-black p-2 text-white disabled:opacity-50"
        >
          Criar conta
        </button>
      </form>
      <p className="mt-4 text-sm">
        Já tem conta? <Link href={routes.accounts.sign_in_page()}>Entrar</Link>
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
