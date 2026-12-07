# 0024. Redefinição de senha por e-mail no `rors g auth` (M5.3)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0020](0020-gerador-de-autenticacao.md), [ADR 0022](0022-jobs-no-banco.md), [ADR 0023](0023-mailer.md), [docs/07 `rors generate auth`](../07-cli.md#rors-generate-auth), [docs/09 §9.4](../09-seguranca.md)

## Contexto

O MVP pede "senha + sessões + reset" no `rors g auth` (docs/13 §13.3). O ADR 0020 deixou o reset para quando houvesse envio de e-mail. Os jobs (ADR 0022) e o e-mail (ADR 0023) já existem.

O reset é um dos fluxos mais atacados de uma aplicação (OWASP ASVS 5.0 V6.4 e o *Forgot Password Cheat Sheet*):

- a resposta ou o tempo dela revelam quais e-mails têm conta;
- o token é fraco ou fica legível no banco;
- o link é montado a partir do cabeçalho `Host`, que o atacante controla (*host header poisoning*);
- o token vaza por logs de acesso ou pelo `Referer`;
- o link vale mais de uma vez, ou não encerra as sessões de quem invadiu a conta.

## Decisão

1. **Chave `app.url`** (padrão vazio): o endereço público da aplicação, base dos links enviados por e-mail.
   - Validada no boot: `http(s)://host[:porta][/caminho]`, com nome de servidor só de letras, dígitos, `.` e `-` (ou IPv6 entre colchetes), porta de 1 a 65535, e sem consulta, fragmento, credenciais nem `\`. Fora de `development` e `test`, só `https` (`RORS-CFG-002`).
   - `AppSection::public_url()` devolve o valor sem a barra final, ou `RORS-CFG-002` se estiver vazia.
   - O link nunca sai do cabeçalho `Host` da requisição.
2. **`rors::auth::OneTimeToken`**: token de uso único com 256 bits do gerador do sistema, em hexadecimal.
   - O banco guarda só o `hash()` (SHA-256). Com 256 bits aleatórios, um hash rápido basta: não há o que adivinhar, e o Argon2 só atrasaria a consulta.
   - `OneTimeToken::hash_of(texto)` recusa, sem consultar o banco, o que não tem o formato de um token.
   - O `Debug` não mostra o token, e ele é apagado da memória ao sair de escopo.
   - Falha do gerador aleatório: `RORS-AUTH-008`.
3. **O gerador cria**, além do que o ADR 0020 descreve:
   - a migration `create_password_resets`: `user_id` (apagado junto com a conta), `token_hash` único e `expires_at` em segundos;
   - a migration `create_rors_jobs`, se o projeto ainda não tiver;
   - `.jobs()`, `.mailer()` e `.on_boot(features::accounts::require_app_url)` no `src/lib.rs`: sem `app.url`, a aplicação não sobe;
   - `src/features/accounts/password_reset.rs` com:

     | Rota ou job | O que faz |
     |-------------|-----------|
     | `POST /password/reset` | Valida o e-mail e enfileira o job `accounts.SendPasswordReset`. Responde `202` para qualquer e-mail válido |
     | job `accounts.SendPasswordReset` (fila `mailers`) | Sem conta, não faz nada. Com conta, apaga os pedidos vencidos. Se a conta já tem 3 links válidos, para aí. Senão, grava o hash de um token novo (30 minutos) e envia o link `{app.url}/password/reset/edit#token=…` |
     | `PUT /password/reset` | Recebe o token e a senha nova (15 caracteres ou mais). Consome o token, troca a senha, sobe a `password_version` e encerra todas as sessões da conta. `204`; token inexistente, vencido ou já usado é `422` com a mesma mensagem |

   - limites por IP: `5/min` no pedido e `10/min` na troca;
   - `app.url` e `mailer.from` em `config/development.toml` e `config/test.toml`, e `jobs.worker_in_server = true` em development;
   - `/tmp/mails/` no `.gitignore`;
   - sete testes em `tests/accounts.rs`;
   - em projetos com o `@rors/react`, as páginas `accounts/ForgotPassword` (`GET /password/reset/new`) e `accounts/ResetPassword` (`GET /password/reset/edit`), e o link "Esqueci minha senha" no login.
4. **Defesas:**
   - **Sem enumeração:** o pedido só valida e enfileira. A consulta, o token e o envio acontecem no job, então nem a resposta nem o tempo dela dependem de a conta existir.
   - **Sem abuso por conta:** o limite por IP não basta contra pedidos vindos de vários endereços. Um pedido novo não invalida os links já enviados, e cada conta tem no máximo 3 links válidos: além disso, nada é enviado. Pedidos repetidos não enchem a caixa da pessoa nem derrubam o link que ela está usando.
   - **Token no fragmento (`#token=`):** o navegador não envia o fragmento ao servidor. O token não aparece em logs de acesso, em proxies nem no `Referer`. A página lê o token, tira-o da barra de endereço e do histórico (`history.replaceState`) e o envia no corpo do `PUT`.
   - **Argon2id só com token válido:** a troca procura o token (com o prazo) antes de calcular o hash da senha nova, e fora da transação.
   - **Uso único sem corrida:** a troca apaga a linha do token (com o prazo na mesma condição) dentro da transação. Entre duas requisições com o mesmo token, só uma apaga.
   - **O token não fica no banco:** o job envia o e-mail com `ctx.mailer().deliver` em vez de `deliver_later`. Senão, o texto com o token ficaria no payload de outro job em `rors_jobs`. Se o envio falhar, o job apaga o token que ninguém recebeu e tenta de novo com outro.
   - **Sessões:** a troca sobe a `password_version` e chama `revoke_subject`, como a troca de senha do ADR 0020. Quem estava logado com a senha antiga sai.
5. **Fora deste incremento:** confirmação de e-mail, login por link (*magic link*), notificação de "sua senha foi trocada" e templates HTML do e-mail.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Montar o link com o `Host` da requisição | O atacante pede o reset da vítima com `Host: atacante.com`, e a vítima recebe um link que entrega o token a ele |
| Token na consulta (`?token=`) | Fica em logs de acesso, no histórico e no `Referer` de qualquer recurso externo da página |
| Consultar a conta na própria requisição | O tempo da resposta (consulta e gravação, ou nada) revelaria quais e-mails têm conta |
| `deliver_later` dentro do job | O corpo do e-mail, com o token, ficaria gravado em `rors_jobs` até a entrega; um job falho o guardaria por tempo indeterminado |
| Argon2 para o hash do token | O token tem 256 bits aleatórios, não é uma senha: SHA-256 já impede usar um valor lido do banco, sem custo de CPU |
| Cada pedido invalidar os links anteriores | Quem conhece o e-mail derrubaria, a cada pedido, o link que a dona da conta está usando |
| JWT assinado em vez de tabela | Não dá para invalidar um token já enviado (novo pedido, troca concluída) sem guardar estado |

## Consequências

- **Positivas:**
  - o reset que o MVP pede, seguro por padrão e com o código no projeto;
  - `OneTimeToken` serve também para a confirmação de e-mail e convites.
- **Negativas e riscos:**
  - produção precisa de `app.url`, `mailer.*` e de um worker rodando (`<app> worker`). O gerador avisa; sem `app.url` ou `mailer.from`, o boot falha;
  - o cadastro (`POST /registration`) ainda responde `409` para um e-mail que já tem conta, o que revela contas. Isso continua até existir a confirmação de e-mail;
  - a regra `change_password` (`/password`, `PUT`) casa por prefixo e também conta as trocas por `PUT /password/reset`: as duas somam no mesmo IP;
  - cada pedido para um e-mail sem conta também vira um job (barato e limitado a `5/min` por IP);
  - o link aponta para `/password/reset/edit` da própria aplicação. Num projeto `api` com frontend em outro endereço, ajuste o link em `password_reset.rs`.
- **Migração e compatibilidade:** só afeta projetos que rodarem o `rors g auth` de novo. Quem já gerou a autenticação pode copiar `password_reset.rs`, as migrations e a configuração de um projeto novo.
