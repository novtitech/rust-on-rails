# 0469. SMTP sem TLS na rede interna

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0023](0023-mailer.md), [ADR 0467](0467-deploy-coolify.md), [ADR 0468](0468-s3-http-na-rede-interna.md), [docs/09](../09-seguranca.md)

## Contexto

O mailer (ADR 0023) só aceita `mailer.smtp.tls = "none"` em `development` e `test`. Em qualquer outro ambiente, o SMTP precisa de `starttls` ou `tls`, com o certificado verificado.

O deploy do e-commerce de referência no Coolify (ADR 0467) vai usar um Mailpit no mesmo Docker Compose. Ele recebe os e-mails pelo SMTP na rede interna e não os entrega a ninguém. O Mailpit fala SMTP sem TLS, e o app sobe com `RORS_ENV=production`, então o boot recusa a configuração. É o mesmo caso do S3 interno do ADR 0468, agora no SMTP.

O ADR 0468 escreveu a regra de "host da rede interna" dentro do `rors-storage`. Repetir a regra no `rors-mailer` deixaria duas cópias de uma checagem de segurança, que divergiriam com o tempo.

## Decisão

1. **A chave `mailer.smtp.allow_insecure_plaintext`**, padrão `false`. Com ela, `tls = "none"` passa fora de `development` e `test`, com três condições:
   - o `mailer.smtp.host` é um servidor da rede interna, pela regra do item 3;
   - não há `mailer.smtp.username` nem `password`. Sem TLS, a senha iria aberta pela rede, então quem precisa de autenticação precisa de TLS;
   - o boot avisa no log, com o ambiente e o host.

   Fora disso, o boot falha com `RORS-MAIL-001` e uma mensagem que diz o que fazer, sem repetir a senha. A chave não muda nada com `starttls` e `tls`.
2. **A mensagem ensina.** Sem a chave, o erro de `tls = "none"` em produção cita `mailer.smtp.allow_insecure_plaintext = true` para um servidor interno sem autenticação.
3. **Uma regra só, em `rors_core::net::is_internal_host`.** O `rors-storage` passa a usá-la, e o `rors-mailer` também. Ela olha só o texto, sem consultar o DNS, e aceita:
   - um nome sem ponto que começa por letra, com letras, dígitos, `-` e `_`;
   - um IPv4 privado ou de loopback;
   - um IPv6 de loopback ou local único, com ou sem colchetes.

   Ela recusa:
   - o link-local (`169.254/16`) e o `fd00:ec2::/32`, onde as nuvens servem as credenciais da máquina;
   - um IPv4 mapeado no IPv6;
   - um nome só de dígitos.

   O nome precisa começar por letra porque o SMTP passa o host direto ao resolvedor do sistema, que lê `134744072` como `8.8.8.8` e `0x8080808` também. No S3, o crate `url` já converte essas formas em IP antes da checagem, e a regra nova não muda o resultado dela.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Entregar os e-mails em arquivo (`delivery = "file"`) em produção | O `file` existe para desenvolvimento e também é recusado em produção. Abrir uma exceção nele espalharia arquivos com links de token no volume do app. |
| Dar ao Mailpit um certificado e usar `starttls` | O certificado precisaria de uma CA que o app aceite. É configuração demais para um servidor de teste na mesma rede, e o mailer verifica o certificado sempre. |
| Aceitar autenticação sem TLS na rede interna | A senha passaria aberta pela rede do Compose. Um servidor que pede senha é um servidor de verdade, e esse pode ter TLS. |
| Manter a regra de host em cada crate | Duas cópias de uma checagem de segurança divergem. O `rors-core` já é dependência dos dois. |

## Consequências

- O e-commerce no Coolify sobe com um Mailpit no compose, usando `RORS__MAILER__SMTP__HOST=mailpit`, `RORS__MAILER__SMTP__PORT=1025`, `RORS__MAILER__SMTP__TLS=none` e `RORS__MAILER__SMTP__ALLOW_INSECURE_PLAINTEXT=true`.
- Os e-mails, com os links de token que eles levam, trafegam sem criptografia até o servidor SMTP. Quem liga a chave assume que a rede do Compose é só do app e do servidor.
- A regra de host interno do S3 ficou mais estrita antes de sair numa versão: um nome sem ponto que começa por dígito, como `1bucket`, não é aceito com `storage.s3.allow_insecure_http`.

## Fora deste incremento

- O Mailpit no compose do `rors deploy coolify` (`--with-mailpit`) (chegou no [ADR 0470](0470-email-no-compose-do-coolify.md)).
- `mailer.smtp.ca_file`, para um servidor SMTP com certificado de uma CA própria (chegou no [ADR 0476](0476-ca-propria-do-smtp.md)).
