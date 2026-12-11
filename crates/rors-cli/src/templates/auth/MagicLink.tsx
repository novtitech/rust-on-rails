import { useForm } from "@rors/react";
import { useEffect, useState } from "react";
import type { AuthPageProps } from "@/generated/contracts";
import { routes } from "@/generated/routes";

/**
 * Login por link enviado ao e-mail (gerado por `rors generate magic-link`). Sem `#token=…`, a
 * página pede o link; com ele, entra com um clique (um leitor de links não consome o token
 * sozinho). O token vem no fragmento, que o navegador não envia ao servidor: ele não aparece em
 * logs nem no `Referer`.
 */
export default function MagicLink({ redirect_to }: AuthPageProps) {
  // Lido uma vez: depois, o token sai da URL.
  const [token] = useState(() => new URLSearchParams(window.location.hash.slice(1)).get("token") ?? "");
  const [sent, setSent] = useState(false);
  // A conta em que o link entra, mascarada: quem recebe um link de outra pessoa vê que não é a sua.
  // `undefined` enquanto confere; `null` para um link inválido ou vencido.
  const [account, setAccount] = useState<string | null | undefined>(undefined);
  const request = useForm(routes.accounts.request_magic_link(), { email: "" });
  const signIn = useForm(routes.accounts.sign_in_with_magic_link(), { token });
  // Tira o token da barra de endereço e do histórico; ele segue só no formulário.
  useEffect(() => {
    if (window.location.hash) window.history.replaceState(window.history.state, "", window.location.pathname);
  }, []);
  useEffect(() => {
    if (token === "") return;
    const route = routes.accounts.preview_magic_link();
    void fetch(route.url, {
      method: "POST",
      headers: { "content-type": "application/json", accept: "application/json" },
      body: JSON.stringify({ token }),
    })
      .then((res) => (res.ok ? (res.json() as Promise<{ email: string }>) : null))
      .then((preview) => setAccount(preview?.email ?? null))
      .catch(() => setAccount(null));
  }, [token]);

  if (token !== "") {
    return (
      <main className="mx-auto max-w-sm p-8">
        <h1 className="text-2xl font-bold">Entrar</h1>
        <p className="mt-4">
          {account === undefined
            ? "Conferindo o link…"
            : account === null
              ? "O link é inválido ou venceu. Abra esta página sem o link para pedir um novo."
              : `Você vai entrar na conta ${account}. Se não for a sua, não continue.`}
        </p>
        <form
          className="mt-6 space-y-4"
          onSubmit={(event) => {
            event.preventDefault();
            void signIn.submit({ visit: redirect_to });
          }}
        >
          <Errors messages={signIn.errors._form} />
          <Errors messages={signIn.errors.token} />
          <button
            type="submit"
            disabled={signIn.processing || typeof account !== "string"}
            className="w-full rounded bg-black p-2 text-white disabled:opacity-50"
          >
            Entrar
          </button>
        </form>
      </main>
    );
  }

  return (
    <main className="mx-auto max-w-sm p-8">
      <h1 className="text-2xl font-bold">Entrar com um link</h1>
      {sent ? (
        <p role="status" className="mt-6">
          Se houver uma conta para este e-mail, o link chega em instantes.
        </p>
      ) : (
        <form
          className="mt-6 space-y-4"
          onSubmit={(event) => {
            event.preventDefault();
            void request.submit().then(setSent);
          }}
        >
          <label className="block">
            <span className="text-sm font-medium">E-mail</span>
            <input
              type="email"
              required
              autoComplete="email"
              className="mt-1 w-full rounded border p-2"
              value={request.data.email}
              onChange={(e) => request.setData("email", e.target.value)}
            />
            <Errors messages={request.errors.email} />
          </label>
          <Errors messages={request.errors._form} />
          <button
            type="submit"
            disabled={request.processing}
            className="w-full rounded bg-black p-2 text-white disabled:opacity-50"
          >
            Enviar o link
          </button>
        </form>
      )}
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
