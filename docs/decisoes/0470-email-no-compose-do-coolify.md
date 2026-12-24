# 0470. E-mail no compose do Coolify

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0023](0023-mailer.md), [ADR 0467](0467-deploy-coolify.md), [ADR 0469](0469-smtp-sem-tls-na-rede-interna.md)

## Contexto

Em `production`, um app com `.mailer()` só sobe com `mailer.from`, `mailer.delivery = "smtp"` e `mailer.smtp.host` (ADR 0023). O compose do `rors deploy coolify` (ADR 0467) não trazia nada disso. O e-commerce de referência usa o mailer, e o deploy dele falharia no boot com `RORS-MAIL-001`.

Para o deploy de teste no Coolify local, o e-mail vai para um Mailpit no mesmo recurso. O mailer passou a aceitar esse servidor sem TLS com `mailer.smtp.allow_insecure_plaintext` (ADR 0469). A interface do Mailpit mostra os e-mails inteiros, inclusive os links de redefinição de senha.

## Decisão

1. **App com `.mailer()`:** o compose leva o SMTP nos serviços do app, com `RORS__MAILER__DELIVERY=smtp`, o único transporte que `production` aceita.
   - **Chaves obrigatórias:** `RORS__MAILER__FROM` e `RORS__MAILER__SMTP__HOST` entram como `${…:?}`, e o Coolify as pede antes do deploy.
   - **O que a configuração já define:** uma chave definida com valor não vazio em `config/production.toml`, `config/default.toml` ou `rors.toml` fica de fora. Uma variável vazia sobrescreveria o valor do arquivo.
   - **Porta, usuário e senha:** ficam como estão. A senha é um segredo, e o cabeçalho do compose já ensina a acrescentá-la com `${…:?}`.
2. **`--with-mailpit`** sobe um `axllent/mailpit:v1.34` no recurso, a mesma versão do compose de desenvolvimento.
   - **Envio:** os serviços do app mandam os e-mails para ele com `RORS__MAILER__SMTP__HOST=mailpit`, a porta `1025`, `tls = "none"` e `RORS__MAILER__SMTP__ALLOW_INSECURE_PLAINTEXT=true`.
   - **Remetente:** `RORS__MAILER__FROM` tem um padrão que pode ser trocado no Coolify.
   - **Restrição:** só vale para um app com `.mailer()`; sem ele, o comando recusa.
3. **A interface do Mailpit pede senha.** Ela recebe um domínio (`SERVICE_URL_MAILPIT_8025`) e `MP_UI_AUTH` com o usuário e a senha que o Coolify gera (`SERVICE_USER_MAILPIT`, `SERVICE_PASSWORD_MAILPIT`). Conferido na imagem: sem as credenciais, a interface responde `401`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Deixar o SMTP para quem edita o compose | O primeiro deploy falharia no boot, com um erro que só aparece no log do `migrate`. O gerador já sabe que o app usa o mailer. |
| Sempre `${…:?}`, sem olhar a configuração | Quem configurou o SMTP no `config/production.toml` teria de repetir o valor no Coolify. Com `${…:-}`, uma variável vazia apagaria o valor do arquivo. |
| A interface do Mailpit sem senha | Qualquer um com o domínio leria os links de redefinição de senha de todos os usuários. |
| A interface do Mailpit sem domínio | Quem testa precisaria entrar no servidor para ver os e-mails. Com senha, o domínio é seguro e mais simples. |

## Consequências

- O compose do e-commerce sai do gerador pronto para o boot em `production`: `rors deploy coolify --eject compose --image ecommerce:0.1.0 --with-postgres --with-mailpit`. O `docker compose config` o valida.
- A detecção do mailer procura `.mailer()` no `src/lib.rs`, como a de `.jobs()`. Um app que monta o builder noutro arquivo não ganha o SMTP.
- Um Mailpit não entrega nada. Para produção de verdade, use um SMTP com TLS e deixe o `--with-mailpit` de fora.

## Fora deste incremento

- `mailer.smtp.port`, `username` e `password` como variáveis do compose quando a configuração não os tem (chegou no [ADR 0482](0482-porta-e-credenciais-do-smtp-no-compose.md)).
- Detectar o mailer pelo app compilado, em vez de procurar no `src/lib.rs`.
