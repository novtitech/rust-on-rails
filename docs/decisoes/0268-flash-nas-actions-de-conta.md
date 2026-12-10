# 0268. Flash nas actions de conta do `rors g auth`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0020](0020-gerador-de-autenticacao.md), [ADR 0024](0024-redefinicao-de-senha.md), [ADR 0261](0261-flash.md), [ADR 0263](0263-flash-no-scaffold.md), [ADR 0264](0264-usuario-nas-props-compartilhadas.md)

## Contexto

O `rors g auth` gera o login, o logout, a troca e a redefinição de senha. As actions respondem `204`, e a página do formulário navega em seguida (`form.submit({ visit: … })`): para o `redirect_to` depois do login e da troca, e para o login depois da redefinição. Com o flash (ADR 0261) e o `AppLayout` que o mostra (ADR 0262), o scaffold já confirma as escritas (ADR 0263). As actions de conta ainda trocavam de página sem dizer nada, e o ADR 0263 deixou esse passo para depois.

## Decisão

1. **Num projeto com páginas** (com o `@rors/react` em `web/src/rors/index.ts`, o mesmo critério que gera as páginas de conta), as actions recebem o extrator `Flash` e gravam, depois da ação e antes da resposta:
   - `"Você entrou."` no login (`POST /session`), depois de `sign_in_as`, que troca o token da sessão;
   - `"Você saiu."` no logout (`DELETE /session`), depois de `session.logout()`;
   - `"Senha trocada. As outras sessões foram encerradas."` na troca (`PUT /password`), depois do novo login;
   - `"Senha redefinida. Entre com a senha nova."` na redefinição (`PUT /password/reset`).
2. **A mensagem é gravada depois de a sessão mudar,** para ir com a sessão que o navegador vai usar:
   - no login e na troca de senha, a sessão nova já leva a mensagem;
   - no logout, o flash abre uma sessão nova, sem login, só com a mensagem.

   O logout continua apagando a sessão antiga do banco e trocando o segredo do CSRF.
3. **No preset `api` (sem páginas), as actions ficam como antes,** sem flash. Nenhuma página leria a mensagem, e o logout de um cliente de API não deve ganhar uma sessão nova. O cadastro (`POST /registration`) também não grava flash, porque responde `201` com o usuário em JSON.
4. **O gerador aplica a mudança por trechos exatos** sobre os templates `actions.rs` e `password_reset.rs`, que continuam sendo um arquivo só para os dois presets. Cada trecho precisa aparecer uma vez só no template. Se uma mudança no template quebrar um trecho, o gerador para com um erro (bug do `rors`), em vez de gerar a action sem o flash. O teste do gerador cobre os dois presets.
5. **Textos em português, como no scaffold:** o projeto os troca por `t!(..)` quando quiser.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gravar o flash em todos os presets | No `api`, o logout passaria a abrir uma sessão nova só para guardar uma mensagem que ninguém lê |
| Dois templates completos de `actions.rs` (com e sem flash) | Duas cópias de código de segurança (login, tempo constante, troca de senha) para manter iguais à mão |
| Marcadores no template, trocados pelo gerador | O template deixa de ser Rust válido para quem o lê, e ainda precisaria de uma troca diferente por preset |
| Flash também no cadastro | O cadastro responde o usuário em JSON (`201`); a página de cadastro decide para onde ir, e "Conta criada" com o login já feito é redundante com o usuário no layout |

## Consequências

- **Positivas:**
  - Num projeto `fullstack`, o layout confirma o login, o logout e as trocas de senha sem código a mais no frontend.
  - O preset `api` não muda.
- **Negativas:**
  - Os trechos do gerador dependem do texto exato dos templates. Uma edição no template que os quebre faz o teste do gerador falhar, não o projeto gerado.
  - Depois do logout, o navegador recebe um cookie de sessão novo, sem login, com a mensagem. Ela some na página seguinte, mas a sessão anônima vive até expirar.
- **Fora deste incremento:**
  - o `AppLayout` gerado mostrar o usuário e o botão de sair (chegou no ADR 0269);
  - as mensagens no `.ftl` com `t!(..)` (chegou no [ADR 0310](0310-mensagens-de-conta-no-ftl.md));
  - um projeto que já rodou o `rors g auth` ganhar o flash (o gerador não reescreve a fatia).

## Verificação

- **Teste:** `auth_flashes_after_sign_in_sign_out_and_password_changes_only_with_pages` (`rors-cli/src/data/tests.rs`) cobre os dois presets:
  - no `fullstack`, confere o `flash: Flash` e cada mensagem nas quatro actions, e que o cadastro não grava flash;
  - no `api`, confere que `actions.rs` e `password_reset.rs` não citam o flash e que o logout continua `-> StatusCode`.
- **Provas de falha:** o teste quebra com cada defeito injetado no gerador:
  - não aplicar os trechos;
  - aplicá-los também sem páginas;
  - tirar o `flash: Flash` da redefinição.
- **Projeto gerado:** `rors new --preset fullstack`, `rors g auth`, `rors db migrate`, `rors contracts` e `rors verify` terminaram com `✔ verify passou`, com fmt, clippy e testes verdes. A etapa `web` só avisou que faltava `npm ci`, e o TypeScript não mudou.
- **Fluxo real:** um teste acrescentado no projeto gerado faz cadastro, logout, login e troca de senha com o mesmo cliente. Depois de cada passo, ele lê `props.shared` de `GET /`:
  ```text
  cadastro: {"flash":{},"user":{"email":"ana@example.com","id":1}}
  logout:   {"flash":{"notice":"Você saiu."},"user":null}
  depois:   {"flash":{},"user":null}
  login:    {"flash":{"notice":"Você entrou."},"user":{"email":"ana@example.com","id":1}}
  troca:    {"flash":{"notice":"Senha trocada. As outras sessões foram encerradas."},"user":{"email":"ana@example.com","id":1}}
  depois:   {"flash":{},"user":{"email":"ana@example.com","id":1}}
  ```
