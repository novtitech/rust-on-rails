# 0367. Login por link enviado ao e-mail com `rors generate magic-link`

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0020](0020-gerador-de-autenticacao.md), [ADR 0024](0024-redefinicao-de-senha.md), [ADR 0209](0209-confirmacao-de-email.md), [docs/07](../07-cli.md), [docs/09 §9.7](../09-seguranca.md)

## Contexto

O docs/09 prevê "magic links de uso único e expiração curta" entre os fatores de autenticação, e o docs/07 lista `--magic-link` no `rors g auth`. A redefinição de senha (ADR 0024) e a confirmação de e-mail (ADR 0209) já têm as peças: o `OneTimeToken`, o link no fragmento, o envio por job e o mailer. Falta o login sem senha para aplicações em que a pessoa entra pelo e-mail.

## Decisão

1. **Um gerador à parte, `rors g magic-link [--dry-run] [--json]`**, com `kind: "magic_link"` no MCP, num projeto com `rors g auth`, como o `email-confirmation`.
   - Ele só cria arquivos novos e acrescenta linhas ao `mod.rs` e ao `config/default.toml`.
   - O `User` e as actions do `auth` não mudam, e projetos que já rodaram o `auth` adotam o link sem refazer a fatia.
2. **Duas tabelas na migration `create_magic_links`:**
   - `magic_links`, com os links pendentes: o dono (com `ON DELETE CASCADE`), o endereço do pedido, o SHA-256 do token (único), a `password_version` da conta no pedido e o vencimento;
   - `magic_link_emails`, com o endereço de cada conta já provado por um link (uma linha por conta).
3. **`POST /magic_link` (`{"email"}`, sem login) responde `202` para qualquer e-mail válido** e só enfileira o job `accounts.SendMagicLink`.
   - Nem a resposta nem o tempo revelam quais e-mails têm conta.
   - O job, sem conta para o endereço, não faz nada.
   - Com conta, gera o token (256 bits), guarda só o hash e envia `{app.url}/magic_link/edit#token=…`.
4. **O link vale uma vez só, por 15 minutos, e só enquanto o e-mail e a senha da conta forem os do pedido.**
   - Trocar ou redefinir a senha invalida os links pendentes, pela `password_version`.
   - Cada conta tem até 3 links válidos ao mesmo tempo.
   - Se o envio falhar, o token que ninguém recebeu é apagado.
   - O e-mail sai do próprio job com `deliver`, para o token não ficar no payload de outro job.
5. **`PUT /magic_link` (`{"token"}`) faz login.** Na mesma transação:
   - consome o token com um `DELETE`, de modo que, entre duas requisições com o mesmo token, só uma apaga a linha;
   - apaga os outros links da conta.

   Um link de um endereço ou de uma senha que a conta não tem mais é apagado na recusa: não volta a valer se o e-mail voltar a ser o do pedido. Depois do commit, abre a sessão como o login com senha. O `session.login(..)` troca o token da sessão, contra a fixação, e a `password_version` é gravada. Token inexistente, vencido, usado ou de outro endereço recebem a mesma resposta: `422` no campo `token`.
6. **O primeiro login por link de um endereço troca a senha por uma que ninguém conhece e encerra as outras sessões da conta**, como a redefinição de senha. Sem isso, há o sequestro de conta pré-criada:
   1. alguém cadastra o e-mail de outra pessoa com uma senha dele;
   2. o dono do e-mail entra pelo link;
   3. quem criou a conta continuaria entrando com a senha.

   O endereço provado vai para `magic_link_emails`, e os logins seguintes por link não repetem a troca. Para voltar a usar senha, a pessoa usa a redefinição. A versão da senha sobe, e o `current_user` já recusa as sessões antigas; o `revoke_subject` também as apaga do armazenamento.
7. **`POST /magic_link/preview` (`{"token"}`) devolve o e-mail mascarado da conta** (`a***@example.com`) sem consumir o token. A página o mostra antes do clique, contra o login na conta de outra pessoa:
   1. alguém pede um link para a própria conta e o manda à vítima;
   2. sem ver a conta, a vítima passaria a usar a conta de quem mandou.
8. **Os limites por IP são `5/min` no pedido e `10/min` no login e na prévia**, depois das regras do `auth`. Sem regras, a `global` é repetida. Com o limite declarado de outro jeito, nada é mexido e o gerador avisa.
9. **Com as páginas do `auth`, há também a página `accounts/MagicLink` (`GET /magic_link/edit`):**
   - sem `#token=`, ela pede o link;
   - com ele, tira o token da URL, mostra a conta e entra com um clique, para que um leitor de links não consuma o token sozinho.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `--magic-link` no `rors g auth` | Projetos que já rodaram o `auth` não teriam como adotar o link, e um gerador nunca sobrescreve arquivos |
| Consumir o token no `GET` do link | Leitores de links e antivírus de e-mail abrem o link antes da pessoa e gastariam o token |
| Token na query string | Aparece em logs de acesso e no `Referer`; o fragmento não sai do navegador |
| Validade de 24 horas, como a confirmação | O link abre a conta; a confirmação só marca o endereço |
| Recusar o link para uma conta com senha | Impede o uso do link por quem já tem senha; a troca de senha no primeiro login resolve o sequestro e mantém o link para todos |
| Prender o link ao navegador que o pediu (nonce em cookie) | Quebra o caso comum de pedir no computador e abrir no celular; a conta mascarada na página resolve a troca de link sem isso |

## Consequências

- **Positivas:**
  - login sem senha com as mesmas garantias da redefinição de senha;
  - sem enumeração de contas;
  - o código fica no projeto, para a aplicação ajustar.
- **Negativas e riscos:**
  - quem lê o e-mail da pessoa entra na conta;
  - quem tinha senha e entra pela primeira vez por link perde a senha e precisa redefini-la para voltar a usá-la;
  - o e-mail do pedido fica no payload do job até ele rodar, como na redefinição de senha;
  - o limite de 3 links por conta não é atômico: jobs simultâneos podem enviar alguns a mais, como na redefinição de senha.
- **Migração e compatibilidade:**
  - aditiva: um gerador novo, uma linha nova no `AGENTS.md` gerado e um `kind` novo no MCP;
  - o `auth` não muda.

## Verificação

- **Revisão de segurança independente (agente `auditor-seguranca`), antes do commit.** Ela confirmou o fluxo: fixação de sessão, corrida e reuso do token, vazamento, enumeração e limites. Também apontou:
  - o sequestro de conta pré-criada (alta), corrigido pela decisão 6;
  - a troca de link (média), corrigida pela decisão 7;
  - os links que sobreviviam à troca de senha, corrigidos pela `password_version` no link;
  - o link de um endereço antigo, que voltava a valer, corrigido pela remoção na recusa;
  - a corrida no limite de 3 links, aceita como na redefinição de senha.
- **Testes unitários em `crates/rors-cli/src/data/tests.rs`:**
  - `magic_link_needs_the_accounts_slice_and_adds_the_module_the_migration_the_limits_and_the_test`;
  - `magic_link_adds_the_global_rule_only_when_there_are_no_rules_and_a_page_in_a_fullstack_project`.
- **Os 10 testes gerados em `tests/magic_link.rs`** cobrem:
  - o login único;
  - a mesma resposta sem conta;
  - os outros links invalidados;
  - o endereço antigo, inclusive quando o e-mail volta;
  - a conta pré-criada, cuja senha e sessões deixam de valer;
  - a troca de senha invalidando o link;
  - a prévia mascarada sem consumir o token;
  - o limite de 3 links;
  - o token vencido ou malformado;
  - o limite de pedidos.
- **Projetos gerados:**
  - `rors new --preset api` com `rors g auth` e `rors g magic-link`: o `cargo test` e o `rors verify` passam, sem avisos do projeto;
  - `rors new` (fullstack) com o mesmo, mais `npm install` e `rors contracts`: o `tsc` e o `rors verify` passam, com as etapas `contracts` e `web`.
- **Provas de falha:** os testes gerados quebram com cada defeito injetado no código gerado:
  - o link aceito para um endereço antigo;
  - o link recusado sem ser apagado;
  - os outros links não apagados;
  - o token não consumido;
  - o vencimento ignorado;
  - a `password_version` ignorada;
  - o login sem abrir a sessão;
  - o primeiro login sem trocar a senha;
  - a prévia sem máscara.

  Dois pontos não quebram nenhum teste, e ficam como defesa extra:
  - ignorar a contagem do `DELETE`, que só protege duas requisições simultâneas com o mesmo token;
  - tirar o `revoke_subject`, já que a versão da senha nova recusa as sessões antigas.

## Fora deste incremento

- O `--magic-link` como opção do `rors g auth`.
- Os links por SMS, que dependem do módulo de notificações.
- O MFA TOTP, que precisa do HMAC-SHA1 (uma dependência nova) e as passkeys.
- As mensagens traduzidas pelo I18n: as do módulo saem em pt-BR, mesmo num projeto com `.i18n(..)`.
