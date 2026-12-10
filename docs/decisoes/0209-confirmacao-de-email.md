# 0209. Confirmação de e-mail com `rors generate email-confirmation`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0020](0020-gerador-de-autenticacao.md), [ADR 0024](0024-redefinicao-de-senha.md), [ADR 0073](0073-tokens-de-api.md), [docs/07](../07-cli.md), [docs/09](../09-seguranca.md)

## Contexto

O `rors g auth` cria contas com e-mail e senha, mas nada prova que o e-mail é da pessoa: qualquer um cadastra o endereço de outro. Um aviso, um convite ou um pagamento que dependa do e-mail precisa saber se ele foi confirmado. A docs/07 marcava a confirmação de e-mail como planejada. A redefinição de senha (ADR 0024) já tem o que a confirmação precisa: o token de uso único (`OneTimeToken`), o link no fragmento, o envio por job e o mailer.

## Decisão

- Um gerador à parte, `rors g email-confirmation [--dry-run] [--json]` (e `kind: "email_confirmation"` no MCP), num projeto com `rors g auth`, como o `rors g api-tokens` (ADR 0073). Ele só cria arquivos novos e acrescenta linhas ao `mod.rs` e ao `config/default.toml`; o `User` e as actions do `auth` não mudam.
- Duas tabelas na migration `create_email_confirmations`:
  - `email_confirmations`, com os links pendentes: o dono (`ON DELETE CASCADE`), o endereço que o link confirma, o SHA-256 do token (único) e o vencimento;
  - `confirmed_emails`, com uma linha por conta (`user_id` único) e o endereço confirmado.
- **A confirmação é do endereço, não da conta.** O e-mail está confirmado só se a linha de `confirmed_emails` tiver o e-mail **atual** da conta: se ele mudar, volta a não estar confirmado, e um link pedido para o endereço antigo não confirma o novo.
- Rotas em `accounts/email_confirmation.rs`:
  - `POST /email/confirmation`, com login, responde `202` e enfileira o job `accounts.SendEmailConfirmation`;
  - `PUT /email/confirmation` (`{"token"}`), sem login, confirma, consome o token e invalida os outros links da conta;
  - `GET /email/confirmation`, com login, devolve `{"email", "confirmed"}`.
- O job gera o token (256 bits), guarda só o hash e envia `{app.url}/email/confirmation/edit#token=…`; o token no fragmento não chega a logs nem ao `Referer`. Ele vale uma vez só, por 24 horas. Cada conta tem até 3 links válidos ao mesmo tempo. Já confirmado, o job não envia nada. Se o envio falhar, o token não enviado é apagado, como na redefinição de senha.
- `confirmed_user(&ctx, &session)` é o `current_user` que também exige o e-mail confirmado: `403` com mensagem que diz como confirmar. O envio no cadastro e a troca de `current_user` por `confirmed_user` nas actions ficam para a aplicação, com avisos do gerador que mostram a linha exata.
- Limites por IP em `config/default.toml`: `5/min` em `POST` e `10/min` em `PUT /email/confirmation`, depois das regras do `auth`. Sem regras, a `global` é repetida, porque definir regras substitui o padrão. Com o limite declarado de outro jeito, nada é mexido e o gerador avisa.
- Em projetos com as páginas do `auth`, também a página `accounts/ConfirmEmail` (`GET /email/confirmation/edit`), que lê o token do fragmento, tira-o da URL e confirma com um clique.

## Alternativas consideradas

- **Dentro do `rors g auth`:** os projetos que já rodaram o `auth` não teriam como adotar a confirmação sem refazer a fatia, e um gerador nunca sobrescreve arquivos. O gerador à parte serve aos dois casos.
- **Coluna `confirmed_at` em `users`:** exigiria mudar o `User` e o `records.rs` gerados, e a confirmação não acompanharia a troca de e-mail sem código extra em cada lugar que o troca. A tabela com o endereço resolve as duas coisas.
- **Bloquear o login sem confirmação:** quebraria o fluxo de cadastro (que já entra logado) e não serve a todo app. `confirmed_user` deixa a aplicação exigir a confirmação onde importa.
- **Confirmar com `GET` no link:** leitores de links e antivírus de e-mail abrem os links sozinhos e consumiriam o token, e o token na query string chega aos logs. O fragmento com um clique evita as duas coisas.

## Consequências

- Uma action pode exigir o e-mail confirmado com uma linha, e a confirmação continua certa depois de uma troca de e-mail.
- A aplicação decide quando enviar o link (no cadastro ou depois) e quais actions exigem a confirmação.
- Uma troca de e-mail feita pela aplicação não precisa apagar nada: a confirmação antiga deixa de valer sozinha.
