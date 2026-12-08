# ADR 0145: Previews de e-mail com `#[mail_preview]` no painel

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O painel mostra em `/_rors/mail` os e-mails **capturados** (ADR 0037). Para ver um e-mail, é preciso dispará-lo de verdade: preencher o formulário, criar a conta, esperar o worker. Os ADRs 0048 e 0049 deixaram para depois os "previews de templates sem enviar", e o docs/07 os lista como planejados no `rors g mailer`. Quem ajusta um template quer ver o resultado ao salvar, com dados de exemplo, sem passar pelo fluxo que envia.

## Decisão

- **`#[rors::mailer::mail_preview]`** numa função sem argumentos que devolve `Result<Mail, MailError>` e monta o e-mail com dados fictícios. A macro mantém a função e a registra no slice `MAIL_PREVIEWS` (`linkme`), como migrations e jobs. `async fn`, parâmetros ou genéricos não compilam, com a mensagem em pt-BR no span da função.
- **Nome:** o caminho da função, `concat!(module_path!(), "::", nome)` (`loja::features::accounts::mailers::preview_boas_vindas`). É único por construção, então não há colisão entre fatias nem regra de nome para decorar.
- **Porta:** `MailOutbox` ganha `previews()` (a lista em ordem de nome, com arquivo e linha) e `preview(nome)`, que chama a função, valida o `Mail` e o devolve no formato de um capturado. As implementações padrão são vazias. O remetente padrão é o de `mailer.from`, como na entrega.
- **Painel:**
  - a página `/_rors/mail` ganha a seção "Previews", com link para cada um;
  - `?preview=<nome>` mostra o e-mail como um capturado, e `/_rors/mail/html?preview=<nome>` dá o HTML com a mesma CSP isolada;
  - `/_rors/api/mail` traz `previews`;
  - o nome aceita só letras, dígitos, `_` e `:`, com até 256 bytes; um nome desconhecido ou fora disso dá `404`;
  - um preview cuja função falha, ou cujo `Mail` é inválido, responde `500` com o erro escapado (`RORS-MAIL-005`, `RORS-MAIL-002`).

  Nada é enviado nem capturado. O painel continua só em development/test e só do loopback.
- **Gerador:** `rors g mailer` gera, para cada e-mail, `preview_<email>()` com o campo de exemplo preenchido.
- O `rors-mailer` passa a depender sempre do `linkme`, que antes vinha só com o banco. O `linkme` já é dependência do workspace, então nenhuma crate nova entra.

## Alternativas consideradas

- **Struct com um método por preview, como no Rails (`ActionMailer::Preview`):** daria mais estrutura, mas exigiria uma trait e um registro por tipo. Uma função por preview é o mínimo, e o gerador já a escreve.
- **Nome explícito no atributo (`#[mail_preview("boas_vindas")]`):** abriria a chance de dois previews com o mesmo nome. O caminho da função dispensa essa conferência.
- **Previews só com o `Default` do template:** os campos de um e-mail raramente têm um `Default` que faça sentido, e um e-mail montado (destinatário, `Reply-To`, assunto) mostra mais que só o corpo.
- **Compilar os previews só em `debug`:** o código fica no binário de produção, mas só o painel o chama, e o painel não sobe fora de development/test. Um `cfg` a mais complicaria o código gerado sem ganho real.

## Consequências

- Ver um template exige só abrir `/_rors/mail` com o app em `rors server`: o preview roda a função a cada pedido, então o resultado reflete o código recompilado.
- O assunto traduzido pelo I18n, a outra parte que o ADR 0049 deixou para depois, segue planejado.
- O `MailView` do JSON ganhou o campo `previews` (mudança aditiva).
