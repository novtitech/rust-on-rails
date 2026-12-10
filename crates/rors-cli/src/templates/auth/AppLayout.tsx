import { Link, useForm, useShared } from "@rors/react";
import type { ReactNode } from "react";

import type { SharedProps } from "../generated/contracts";
import { routes } from "../generated/routes";
import { nav } from "./nav";

/**
 * Layout persistente de toda página (não remonta entre navegações). Mostra o menu de
 * `./nav.ts`, quem está logado,
 * com a troca de senha e o "Sair", ou os links de login e cadastro, e o flash que a action
 * anterior gravou com `flash.notice(..)` ou `flash.alert(..)`. Tudo vem de
 * `src/shared/layouts.rs` pelas props compartilhadas (gerado por `rors generate auth`).
 */
export default function AppLayout({ children }: { children: ReactNode }) {
  const { flash, user } = useShared<Partial<SharedProps>>();
  return (
    <>
      {nav.length > 0 && (
        <nav className="mx-auto flex max-w-2xl gap-4 p-4 text-sm">
          {nav.map((link) => (
            <Link key={link.href.url} href={link.href}>
              {link.label}
            </Link>
          ))}
        </nav>
      )}
      <header className="mx-auto flex max-w-2xl items-center justify-end gap-4 p-4 text-sm">
        {user ? (
          <>
            <span>{user.email}</span>
            <Link href={routes.accounts.change_password_page()}>Trocar a senha</Link>
            <SignOut />
          </>
        ) : (
          <>
            <Link href={routes.accounts.sign_in_page()}>Entrar</Link>
            <Link href={routes.accounts.sign_up_page()}>Cadastre-se</Link>
          </>
        )}
      </header>
      {flash?.notice && (
        <p role="status" className="mx-auto mt-4 max-w-2xl rounded bg-green-50 p-3 text-green-800">
          {flash.notice}
        </p>
      )}
      {flash?.alert && (
        <p role="alert" className="mx-auto mt-4 max-w-2xl rounded bg-red-50 p-3 text-red-800">
          {flash.alert}
        </p>
      )}
      {children}
    </>
  );
}

/** Encerra a sessão (`DELETE /session`) e vai para o login, que mostra o "Você saiu.". */
function SignOut() {
  const form = useForm(routes.accounts.sign_out(), {});
  return (
    <button
      type="button"
      disabled={form.processing}
      className="underline disabled:opacity-50"
      onClick={() => void form.submit({ visit: routes.accounts.sign_in_page() })}
    >
      Sair
    </button>
  );
}
