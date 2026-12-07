# 0037. Preview dos e-mails capturados no painel (`/_rors/mail`) (M6.10)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/10 §10.10](../10-observabilidade.md#1010-painel-de-desenvolvimento-_rors), [ADR 0023](0023-mailer.md), [ADR 0035](0035-painel-de-desenvolvimento.md)

## Contexto

Em `development`, o `rors-mailer` grava cada e-mail como `.eml` em `tmp/mails` (`mailer.delivery = "file"`). Em `test`, guarda na memória (`"memory"`). Para ver um e-mail, hoje é preciso abrir o `.eml` num cliente de e-mail. Um agente precisa ler o MIME cru, com o corpo em quoted-printable ou base64.

A visão (docs/01) e o `rors server` (docs/07) prometem os e-mails capturados no painel, como o `letter_opener`.

O envio costuma rodar no worker (`deliver_later` e o job `rors.DeliverMail`), muitas vezes em outro processo. Uma lista só na memória do servidor web não veria esses e-mails.

## Decisão

1. **Porta `MailOutbox` no `rors-core`**, como a `JobsAdmin`:
   - `transport()`;
   - `captured(limit)`, do mais novo ao mais antigo;
   - `captured_mail(id)`.

   O `rors-mailer` a registra em `.mailer()`, e o `rors-web` não depende do mailer. O tipo `CapturedMail` traz `id` (UUID v7 em hexadecimal), `at_ms`, `from` efetivo, `to`, `reply_to`, `subject`, `text` e `html`.
2. **Entrega `file`:** ao lado de `<id>.eml`, grava `<id>.json` com o `CapturedMail`.
   - Como o painel lê a pasta, os e-mails enviados por um worker em outro processo também aparecem.
   - O id é um UUID v7, então a ordem do nome é a da data.
   - Só arquivos `<32 hex>.json` comuns, de até 5 MiB, são lidos. Lixo e links simbólicos ficam de fora.
3. **Entrega `memory`:** guarda o `CapturedMail` junto do `Mail`. O `deliveries()` dos testes continua igual.
4. **Caminhos do painel** (mesmas regras de acesso da ADR 0035: `development`/`test`, loopback, `GET`/`HEAD`):

   | Caminho | Conteúdo |
   |---------|----------|
   | `/_rors/mail` | Lista dos 50 mais recentes |
   | `/_rors/mail?id=<id>` | Cabeçalhos, o texto (escapado) e o HTML num `<iframe sandbox>` |
   | `/_rors/mail/html?id=<id>` | O HTML original do e-mail, com CSP própria (ver abaixo) |
   | `/_rors/api/mail` | `{"enabled", "transport", "mails": [...], "error"?}`, com os corpos |

   - Um `id` fora do formato, ou que não existe, responde `404`.
   - Com `smtp`, a lista diz que os e-mails são enviados, não capturados.
5. **Isolamento do HTML do e-mail.** O HTML vem do app e pode repetir dados de usuário, então nunca entra na página do painel.
   - Ele é servido em `/_rors/mail/html` com a CSP `default-src 'none'; style-src 'unsafe-inline'; img-src data: https:; font-src data: https:; frame-ancestors 'self'; base-uri 'none'; form-action 'none'; sandbox`.
   - A página do painel o mostra num `<iframe sandbox>`.
   - Nenhum script executa, não há formulários, e a origem é opaca.
6. **Fora deste incremento:** anexos, a visualização do `.eml` cru, apagar e-mails pelo painel e a busca.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Ler o `.eml` com um parser MIME | Mais uma dependência (`mail-parser`) só para desenvolvimento. O JSON ao lado já tem os campos que o painel mostra |
| Lista só na memória do servidor | Não vê os e-mails enviados pelo worker em outro processo, que é o caminho do `deliver_later` |
| HTML do e-mail direto na página, sanitizado | Sanitizar HTML é fácil de errar. A CSP `sandbox` com origem opaca isola sem interpretar o HTML |
| `srcdoc` no `<iframe>` | O documento herdaria a CSP do painel, que bloqueia os estilos inline dos e-mails |

## Consequências

- **Positivas:**
  - os e-mails do desenvolvimento aparecem formatados, inclusive os do worker;
  - um agente lê o assunto, os destinatários e os corpos em JSON.
- **Negativas e riscos:**
  - a entrega `file` grava dois arquivos por e-mail;
  - a pasta `tmp/mails` cresce até ser limpa à mão, como antes.
  - imagens `https:` no HTML são carregadas no preview: um e-mail com pixel de rastreamento faz uma requisição a partir do navegador de quem desenvolve.
- **Migração e compatibilidade:**
  - a porta nova `MailOutbox` e o tipo `CapturedMail` no `rors-core`;
  - o `rors-mailer` passou a usar o `serde_json` em produção (já no workspace);
  - caminhos novos reservados em `development` e `test`: `/_rors/mail`, `/_rors/mail/html` e `/_rors/api/mail`.
