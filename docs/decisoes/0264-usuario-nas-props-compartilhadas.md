# 0264. Usuário logado nas props compartilhadas pelo `rors g auth`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0020](0020-gerador-de-autenticacao.md), [ADR 0201](0201-current-user.md), [ADR 0260](0260-props-compartilhadas.md), [ADR 0262](0262-layout-com-flash-no-projeto.md)

## Contexto

O preset `fullstack` gera `src/shared/layouts.rs` com o `SharedProps` só com o flash (ADR 0262): o projeto novo não tem usuário. Depois do `rors g auth`, o layout precisa saber quem está logado (o "Olá, ana@…" e o "Sair" do cabeçalho), e cada projeto teria de escrever o mesmo extrator. O risco é pôr o `User` inteiro nas props: ele vai para o navegador, e um campo novo do Record passaria a vazar sem ninguém perceber.

## Decisão

1. **O `rors g auth` troca o `src/shared/layouts.rs` só quando ele ainda é o do `rors new`,** igual byte a byte. O `SharedProps` passa a ter `user: Option<SignedInUser>`.
2. **`SignedInUser` tem só o `id` e o `email`,** copiados do `User`. Um campo novo do `User` não chega ao navegador sem alguém acrescentá-lo aqui. No TypeScript, `user: SignedInUser | null`.
3. **O usuário vem de `MaybeCurrent<User>`** (ADR 0201), que usa o mesmo `current_user` das actions. Sem login, com a sessão expirada ou depois de uma troca de senha, `user` é `null`, e a página não falha.
4. **Um `layouts.rs` editado fica como está.** O gerador avisa o que acrescentar: um campo lido com `MaybeCurrent<User>`, só com o que o usuário pode ver. Gerador nunca sobrescreve trabalho do projeto.
5. **Sem `src/shared/` (presets `api` e `minimal`, ou projeto anterior ao ADR 0262), nada muda.**
6. **O `AppLayout.tsx` não muda:** ele lê `Partial<SharedProps>`, e o projeto decide como mostrar o usuário. O `rors contracts`, que o gerador já manda rodar, declara `SignedInUser` no `contracts.ts`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `user: Option<User>` | O `User` vai inteiro para o navegador; o `#[serde(skip)]` protege o hash, mas qualquer campo novo vazaria por padrão |
| Aplicar uma alteração (*patch*) num `layouts.rs` editado | O arquivo é do projeto; um *patch* textual falha de jeitos difíceis de prever. Um aviso com a instrução é mais seguro |
| `Current<User>` (login obrigatório) | Toda página pública responderia `401` |

## Consequências

- **Positivas:** depois do `rors g auth`, toda página sabe quem está logado, tipado nos dois lados, com o mínimo de dados.
- **Negativas:** toda página faz a consulta do usuário (a mesma do `current_user`) quando há sessão com login.
- **Fora deste incremento:** o `AppLayout` gerado mostrar o usuário e o botão de sair (chegou no ADR 0269); as permissões no cliente (`can(...)`).

## Verificação

- **Teste:** `auth_adds_the_signed_in_user_to_the_shared_props_of_an_untouched_layout` (`rors-cli/src/data/tests.rs`) cobre três casos:
  - o `fullstack` intacto ganha `user` e `SignedInUser`, sem aviso;
  - um `layouts.rs` editado fica igual, com o aviso que cita `MaybeCurrent<User>`;
  - o preset `api` não ganha `src/shared/`.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - não gravar o arquivo;
  - trocar também o arquivo editado;
  - não chamar o passo.
- **Template:** o `layouts.rs` com o usuário passa no `rustfmt` padrão sem mudança.
- **Projeto gerado:** `rors new --preset fullstack`, `rors g auth`, `rors db migrate`, `rors contracts`, `npm run typecheck` e `rors verify` terminaram com `✔ verify passou`. O `contracts.ts` gravado:
  ```text
  export interface SharedProps {
    flash: { notice?: string; alert?: string };
    user: SignedInUser | null;
  }
  ```
- **Fluxo real:** um teste acrescentado no projeto gerado visita a `Home` sem login, faz o cadastro (que já faz o login) e visita de novo:
  ```text
  ANONIMO: {"flash":{},"user":null}
  LOGADO: {"flash":{},"user":{"email":"ana@example.com","id":1}}
  ```
