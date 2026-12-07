# 0020. `rors generate auth`: autenticação com o código no projeto (M4.9)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/07 `rors generate auth`](../07-cli.md#rors-generate-auth), [docs/09 §9.4](../09-seguranca.md), [ADR 0014](0014-senhas-argon2id.md), [ADR 0018](0018-sessoes-e-token-csrf.md), [ADR 0019](0019-sessoes-no-banco.md), [ADR 0007](0007-geradores-de-dados.md)

## Contexto

O framework já tem as peças da autenticação: senhas com Argon2id (ADR 0014), sessões com token contra CSRF (ADR 0018) e sessões no banco (ADR 0019). Falta juntar essas peças numa aplicação. O docs/07 pede um gerador no estilo do Rails 8: o código fica no projeto, e não numa "caixa-preta". O MVP (docs/13 §13.3) pede "senha + sessões + reset". O reset depende de enviar e-mail, e o framework ainda não envia e-mail.

## Decisão

1. **`rors generate auth [--dry-run] [--json]`**, também pela ferramenta MCP `generate` (`kind: "auth"`). Ele planeja tudo antes de gravar (o `Plan` do ADR 0007), e não grava nada se:
   - o projeto não tem banco;
   - `src/features/accounts` ou `tests/accounts.rs` já existem;
   - já existe um Record `User`;
   - o `src/lib.rs` não chama `.database()`.
2. **Arquivos gerados**, todos editáveis:
   - **Fatia `accounts`:**
     - `records.rs`: `User` (`email` único, `password_hash` e `password_version`; o hash e a versão não saem no JSON, e o hash também não sai no `Debug`) e changesets que gravam só as colunas de cada caso;
     - `actions.rs` com as rotas:

       | Rota | O que faz |
       |------|-----------|
       | `POST /registration` | Cadastro, já com login. `201` |
       | `POST /session` | Login. `204` |
       | `DELETE /session` | Logout |
       | `GET /me` | Dados de quem está logado |
       | `PUT /password` | Troca de senha |

     - `current_user(&ctx, &session)`, que devolve o `User` ou `401`. Uma conta apagada, ou uma sessão aberta com outra versão da senha, também dá `401`.
   - **Migrations** `create_users` e `create_rors_sessions` (esta com `rors::auth::create_sessions_table`), com carimbos distintos. A segunda não é gerada se já existir.
   - **`src/lib.rs`:** `.passwords()` logo depois de `.database()`, e o `use` em ordem alfabética.
   - **`config/default.toml`:**
     - `security.session.store = "database"`;
     - regras de `security.rate_limit` com a `global` repetida (definir regras substitui a padrão) e `10/min` por IP em `POST /session`, `POST /registration` e `PUT /password`. A troca de senha também confere uma senha, então precisa do mesmo limite.
   - **`config/test.toml`:** Argon2id barato, aceito só em `development` e `test`.
   - **`tests/accounts.rs`:** cobre os fluxos com um `Browser` que guarda cookies e devolve o token contra CSRF.
3. **Configuração existente não é trocada.** Se `[security.session]`, `security.rate_limit` ou `[security.password]` (em `config/test.toml`) já estiverem declarados, o gerador não mexe neles e diz o que conferir.
4. **Regras de segurança no código gerado:**
   - **E-mail:** normalizado (sem espaços nas pontas e em minúsculas), até 254 bytes, com conferência simples de formato.
   - **Senha:** de 15 caracteres (o mínimo recomendado pela ASVS 5.0 sem segundo fator) até 1024 bytes. `Password` não aparece em `Debug` e é apagada da memória.
   - **Login:**
     - um e-mail inexistente e uma senha errada recebem a mesma resposta, `401` "E-mail ou senha incorretos.";
     - para o e-mail inexistente, `verify_unknown_user_async` gasta o mesmo tempo de uma verificação real;
     - um hash com parâmetros antigos é refeito no login (`ValidNeedsRehash`). O `UPDATE` só grava se o hash ainda for o que foi conferido, para não desfazer uma troca de senha concorrente;
     - `login` troca o token da sessão.
   - **Troca de senha:**
     - exige a senha atual;
     - incrementa `password_version`, encerra todas as sessões da conta com `revoke_subject` e abre uma nova para quem trocou;
     - um login que conferiu a senha antiga e só gravou a sessão depois do `revoke_subject` escaparia da revogação. Por isso a sessão guarda a `password_version` do login, e `current_user` recusa uma sessão com outra versão.
   - **Sessão:** o `subject` é o id do usuário.
5. **Gerador seguro:**
   - nenhum componente dos caminhos lidos ou gravados pode ser um link simbólico, para que o gerador não saia da raiz;
   - na ferramenta MCP, a simulação não devolve o conteúdo dos arquivos de configuração (`config/`, `*.toml`), que podem ter segredos. Ela só diz que o arquivo muda.
6. **Páginas (M4.11):**
   - em projetos com o `@rors/react` (`web/src/rors/index.ts`, ADR 0021), o gerador também grava `src/features/accounts/pages.rs`, com `GET /session/new` (`accounts/SignIn`) e `GET /registration/new` (`accounts/SignUp`), as props `AuthPageProps { redirect_to }` e as páginas `web/src/pages/accounts/SignIn.tsx` e `SignUp.tsx`;
   - as páginas usam `useForm` sobre as actions JSON e mostram os erros do `422`;
   - `tests/accounts.rs` ganha um teste das duas páginas pelo Bridge;
   - as páginas usam `routes.accounts.*`, por isso o gerador avisa para rodar `rors contracts`;
   - num `web/` sem o `@rors/react` (projetos do M4.6), as páginas não são geradas, e o gerador avisa.
7. **Fora deste incremento:**
   - confirmação de e-mail e reset de senha (dependem do envio de e-mail);
   - passkeys, MFA, OAuth e *magic link*;
   - `Current<User>` e `require_login()` no framework;
   - página de troca de senha e menu com o usuário logado (exigem props compartilhadas);
   - lista de dispositivos;
   - mensagens em inglês.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Autenticação dentro do framework (estilo Devise) | O docs/07 pede o código no projeto: regras visíveis e mudáveis por pessoas e agentes |
| Esperar o envio de e-mail para gerar tudo de uma vez | Atrasaria login e logout, que não dependem de e-mail. Reset e confirmação entram depois como acréscimos ao gerador |
| `Current<User>` no framework já agora | Exigiria que o framework conhecesse o Record da aplicação. Uma função na fatia resolve sem acoplar e pode virar extrator depois |
| Senha mínima de 8 caracteres | A ASVS 5.0 aceita 8, mas recomenda 15 quando não há segundo fator. A constante fica no código gerado |
| Mensagem de cadastro igual para e-mail novo e repetido | Sem confirmação por e-mail, não há como avisar o dono da conta; o limite de tentativas reduz a enumeração (ver riscos) |

## Consequências

- **Positivas:**
  - autenticação completa e testada num comando, com padrões seguros;
  - o agente lê e muda o código como qualquer fatia.
- **Negativas e riscos:**
  - **o cadastro revela se um e-mail já tem conta** (`409`/`422` no e-mail repetido). O limite de `10/min` por IP reduz a enumeração, e a correção completa vem com a confirmação por e-mail;
  - o código gerado não acompanha as melhorias do gerador: projetos antigos não recebem correções automaticamente;
  - o mínimo de 15 caracteres pode surpreender. A constante `MIN_PASSWORD_CHARS` fica em `actions.rs`.
- **Migração e compatibilidade:** comando novo; nada muda em projetos que não o rodam.
