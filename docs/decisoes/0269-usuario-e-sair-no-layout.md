# 0269. Usuário logado e "Sair" no layout do `rors g auth`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0262](0262-layout-com-flash-no-projeto.md), [ADR 0264](0264-usuario-nas-props-compartilhadas.md), [ADR 0268](0268-flash-nas-actions-de-conta.md)

## Contexto

O `rors g auth` põe o usuário logado nas props compartilhadas (ADR 0264) e grava o flash no login e no logout (ADR 0268). O `AppLayout.tsx` do `rors new` (ADR 0262), porém, só mostra o flash. Num projeto `fullstack` com autenticação, nenhuma página mostra quem está logado nem oferece o logout. Sair exigia escrever um botão que chamasse `DELETE /session`. O ADR 0264 deixou esse passo para depois.

## Decisão

1. **O `rors g auth` troca o `web/src/layouts/AppLayout.tsx`** por uma versão com um cabeçalho e o mesmo flash de antes. No cabeçalho:
   - com login: o e-mail, o link "Trocar a senha" e o botão "Sair";
   - sem login: os links "Entrar" e "Cadastre-se".
2. **"Sair" usa o `useForm` do `@rors/react`** com `routes.accounts.sign_out()`:
   - envia `DELETE /session` com o token contra CSRF;
   - depois do `204`, visita o login, que mostra o "Você saiu." (ADR 0268).

   Os links e as rotas vêm do `routes.ts` gerado, sem URL escrita à mão.
3. **A troca só acontece com os dois arquivos intactos.** O layout novo lê `user`, que só existe quando o gerador também trocou o `src/shared/layouts.rs` (ADR 0264). Por isso:
   - com o `layouts.rs` e o `AppLayout.tsx` iguais aos do `rors new`, o layout é trocado;
   - com o `AppLayout.tsx` editado, ele fica como está, com um aviso que diz o que ler (`user` em `useShared`) e como sair (`useForm(routes.accounts.sign_out(), {})`);
   - com o `layouts.rs` editado, o `SharedProps` não ganha `user`, e o layout também fica como está, para o TypeScript não quebrar;
   - sem o arquivo (preset `api`), nada muda.
4. **O layout lê `Partial<SharedProps>`,** como o do `rors new`. Uma página sem as props compartilhadas mostra os links de login em vez de quebrar.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Pôr o usuário e o "Sair" no `AppLayout.tsx` do `rors new` | Um projeto sem `rors g auth` não tem `routes.accounts` nem `user`, e o TypeScript recusaria o layout |
| Um formulário HTML com `_method=DELETE` | O servidor não aceita sobrescrever o método por campo do formulário, e o token contra CSRF vai num cabeçalho |
| `router.delete(..)` do Inertia | Espera uma resposta Inertia; o logout responde `204` sem corpo, como as outras actions de conta |
| Trocar o layout mesmo editado (com `--force`) | Os geradores nunca sobrescrevem o trabalho do projeto; o aviso diz as duas linhas a acrescentar |

## Consequências

- **Positivas:** o projeto `fullstack` com autenticação já mostra quem está logado e sai com um clique. O "Você saiu." do ADR 0268 aparece na página seguinte.
- **Negativas:**
  - O cabeçalho aparece também nas páginas de login e cadastro, com os links para elas mesmas.
  - Até rodar `rors contracts`, o `routes.accounts` do layout não existe e o `npm run typecheck` falha. O `rors g auth` já avisa para rodar o comando, por causa das páginas de conta.
- **Fora deste incremento:**
  - as permissões no cliente (`can(...)`);
  - um menu de navegação gerado com as páginas do scaffold (chegou no [ADR 0316](0316-menu-de-navegacao-do-scaffold.md)).

## Verificação

- **Teste:** `auth_shows_the_signed_in_user_and_sign_out_in_an_untouched_app_layout` (`rors-cli/src/data/tests.rs`) cobre três casos:
  - o layout intacto ganha o usuário, os links, o "Sair" e o flash, sem aviso;
  - um layout editado fica igual, com o aviso que cita `routes.accounts.sign_out()`;
  - com o `layouts.rs` editado, o layout intacto não muda.
- **Provas de falha:** o teste quebra com cada defeito injetado no gerador:
  - não chamar o passo;
  - trocar também o layout editado;
  - trocar o layout com o `layouts.rs` editado.
- **Projeto gerado:** `rors new --preset fullstack`, `rors g auth`, `rors db migrate`, `rors contracts` e `npm install` em `web/`. Depois:
  - `npm run typecheck` e `npm run build` passaram;
  - trocar `user.email` por `user.emial` faz o `tsc` recusar: `error TS2551: Property 'emial' does not exist on type 'SignedInUser'. Did you mean 'email'?`;
  - o `rors verify` terminou com `✔ verify passou`, com a etapa `web` verde.
- **Logout como o layout envia:** um teste no projeto gerado manda `DELETE /session` com o corpo `{}` e `Content-Type: application/json`, como o `useForm`. A resposta foi `204 No Content`, e o `GET /me` seguinte, `401 Unauthorized`.
