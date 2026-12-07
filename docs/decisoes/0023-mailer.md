# 0023. E-mail com entrega por job e SMTP com TLS obrigatório (M5.2)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/03 §3.6](../03-arquitetura-interna.md#36-equivalentes-dos-recursos-amados-do-rails), [docs/13 §13.3](../13-roadmap.md#133-mvp-versão-0x-8-meses), [ADR 0020](0020-gerador-de-autenticacao.md), [ADR 0022](0022-jobs-no-banco.md)

## Contexto

O MVP pede `rors g auth` com reset de senha (docs/13 §13.3), e o reset precisa mandar um e-mail. O ADR 0020 deixou o reset para quando houvesse envio. O docs/03 descreve o `rors-mailer` completo para a 1.0: `#[mailer]`, templates Askama, preview em `/_rors/mail` e envio sempre por job transacional.

Os jobs (ADR 0022) já resolvem a parte difícil: tentar de novo e enviar só depois do commit. Falta a mensagem, o transporte e uma configuração que não deixe produção mandar e-mail sem TLS nem "enviar" para lugar nenhum.

## Decisão

1. **Crate `rors-mailer`, reexportado em `rors::mailer`.** `.mailer()` no `AppBuilder` registra o serviço `Mailer` (`ctx.mailer()`). Sem `mailer.from`, ou com uma configuração inválida, o boot falha (`RORS-MAIL-001`).
2. **Mensagem:**

   ```rust
   let mail = Mail::new("ana@exemplo.com", "Redefina sua senha")
       .with_text("…")          // obrigatório
       .with_html("<p>…</p>")   // opcional: vai como multipart/alternative
       .with_reply_to("suporte@loja.com");
   mail.deliver_later(&mut tx).await?;   // com `.jobs()`
   ctx.mailer().deliver(&mail).await?;    // agora, dentro de um job
   ```

   - `Mail` é um dado serializável, que vai no payload do job.
   - A validação acontece num lugar só, ao entregar ou enfileirar (`RORS-MAIL-002`):
     - endereços que o `lettre` aceita, até 320 bytes cada, de 1 a 50 destinatários;
     - nenhuma quebra de linha nem caractere de controle em endereço ou assunto, contra injeção de cabeçalho;
     - assunto de 1 a 255 caracteres;
     - corpo em texto obrigatório;
     - texto e HTML somando até 48 KiB, o que cabe no payload de um job.
3. **Envio por job.** `deliver_later` valida a mensagem e enfileira o job `rors.DeliverMail` (fila `mailers`, 5 tentativas). Com `&mut tx`, o e-mail só sai se a transação fizer commit. Uma falha do SMTP volta à fila com espera crescente. `jobs.queues` passa a ter `["default", "mailers"]` por padrão.
   - A entrega é "pelo menos uma vez", como a dos jobs. Se o servidor aceitar e a confirmação se perder, o e-mail sai de novo.
   - `deliver_later` fixa o `Message-ID`, e todas as tentativas usam o mesmo, para que o destinatário possa descartar cópias.
   - Recusas permanentes (`5xx`) também são tentadas de novo até `max_attempts`.
4. **Transportes** (`mailer.delivery`):

   | Valor | O que faz | Onde vale |
   |-------|-----------|-----------|
   | `auto` (padrão) | `file` em `development`, `memory` em `test`; nos demais ambientes, o boot falha | todos |
   | `file` | Grava cada e-mail como `.eml` em `mailer.file_dir` (padrão `tmp/mails`, fora do git) | `development` e `test` |
   | `memory` | Guarda os e-mails no processo, para os testes: `ctx.mailer().deliveries()` | `development` e `test` |
   | `smtp` | `[mailer.smtp]`: `host`, `port` (587), `tls`, `username`, `password` (sensível), `timeout` (10s) | todos |

   - **TLS:** `starttls` (padrão) exige STARTTLS e falha se o servidor não o oferecer. `tls` usa TLS desde a conexão (porta 465). O certificado é sempre verificado (rustls com as raízes do `webpki-roots`, as mesmas do banco).
   - `tls = "none"` só é aceito em `development` e `test`, para um servidor local como o Mailpit.
   - Fora de `development` e `test`, só `smtp` é aceito: uma aplicação em produção não "envia" para um arquivo nem para a memória sem que ninguém perceba.
5. **Segredos e dados pessoais:**
   - `mailer.smtp.password` é sensível. A senha não aparece em `config show` nem no `Debug`.
   - O mascaramento de valores sensíveis passa a apagar por inteiro todo segredo que não é URL. Antes, ele usava a máscara de URL, que devolveria uma senha comum intacta.
   - O log da entrega registra a quantidade de destinatários, não os endereços.
   - O erro de entrega (`RORS-MAIL-003`) traz o tipo da falha e o código SMTP, sem o texto do servidor. O texto costuma repetir o endereço recusado, e o erro vai para o log e para `rors_jobs.last_error`.
   - `mailer.file_dir` precisa ser relativa à raiz do projeto, sem `..`.
   - O `Mail` não deve vir pronto do cliente (`Json<Mail>`), porque o cliente escolheria o destinatário e o remetente. O exemplo monta o e-mail na action, com destinatário fixo, o visitante só em `Reply-To` (endereço puro, sem nome de exibição) e um limite de requisições próprio para o formulário.
6. **Fora deste incremento:**
   - `#[mailer]` e templates Askama (HTML e texto verificados na compilação). Os templates chegaram no M5.11 ([ADR 0048](0048-templates-de-email.md));
   - preview em `/_rors/mail`;
   - provedores por API (SES, SendGrid);
   - anexos, cópia oculta e DKIM;
   - `rors g mailer`;
   - o reset de senha no `rors g auth`, que é o próximo incremento.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Implementar o SMTP no framework | É um protocolo com muitos casos de borda (pipelining, autenticação, codificação MIME). O `lettre` é o cliente SMTP de referência em Rust, MIT, e reaproveita o rustls já usado pelo banco |
| `lettre` com os recursos padrão | Traria `native-tls` (OpenSSL no Linux) e `hostname`. Com `default-features = false`, entram 8 crates novos, todos pequenos |
| Templates Askama já agora | O reset precisa de um e-mail curto. Templates entram com o `#[mailer]`, sem mudar o `Mail` |
| Entrega padrão por log (`delivery = "log"`) | O e-mail de reset carrega um token. Gravar o corpo no log o espalharia por sistemas de log; o arquivo `.eml` local fica só na máquina de desenvolvimento |
| `deliver` (envio na hora) como forma principal | A requisição esperaria o SMTP, e uma falha perderia o e-mail. Fora dos jobs, use `deliver_later` |

## Consequências

- **Positivas:**
  - e-mail transacional seguro por padrão: TLS verificado, nenhum envio silenciosamente perdido em produção e envio só depois do commit;
  - testes de e-mail sem servidor: `perform_jobs()` e depois `ctx.mailer().deliveries()`.
- **Negativas e riscos:**
  - novas dependências: `lettre` e mais 8 crates (`async-trait`, `base64` 0.23, `email-encoding`, `email_address`, `nom`, `quoted_printable`, `tokio-rustls`). O `quoted_printable` usa a licença 0BSD, liberada no `deny.toml` só para ele (exige aprovação de mantenedor);
  - o HTML é escrito à mão até haver templates, então os valores vindos do usuário precisam ser escapados por quem escreve;
  - a caixa em memória guarda no máximo 1000 e-mails.
- **Migração e compatibilidade:**
  - comando e seção novos. Aplicações que não chamam `.mailer()` não mudam;
  - o padrão de `jobs.queues` ganhou `mailers`. Quem definiu `jobs.queues` precisa incluir `mailers` para usar `deliver_later`; senão, o worker avisa ao iniciar.
