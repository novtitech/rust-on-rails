# ADR 0146: Assunto traduzido no `rors generate mailer`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O `rors g mailer` (ADR 0049) gera o assunto como uma constante em português (`SUBJECT = "Boas vindas"`), e o ADR deixou "assunto pelo I18n" para depois. O `rors new` já cria o projeto com I18n (`.i18n(rors::locales!())` e `config/locales/<idioma>/app.ftl`, ADR 0026). Num app com mais de um idioma, o assunto fixo é a primeira coisa que sai no idioma errado, e trocá-lo à mão em cada e-mail gerado é o tipo de ajuste que se esquece.

## Decisão

- **Quando:** o projeto usa I18n quando o `src/lib.rs` chama `.i18n(` e há ao menos um idioma em `config/locales/`. Só nomes de pasta com letras, dígitos e `-` contam como idioma. Sem I18n, o gerador continua como no ADR 0049.
- **Chave:** `<fatia>-mail-<email>-subject`, com `-` no lugar de `_`, como `accounts-mail-boas-vindas-subject`. A fatia no nome evita colisão entre e-mails de mesmo nome em fatias diferentes.
- **Arquivos:** a chave vai para `config/locales/<idioma>/mailers.ftl` de cada idioma, criado na primeira vez e depois acrescentado, com o assunto inicial (o nome do e-mail como frase). Nos idiomas que não são o padrão, a chave vem depois do comentário `# Traduza: copiado do idioma padrão.`. O padrão é `pt-BR` se existir, que é o padrão de `i18n.default_locale`, senão o primeiro idioma em ordem alfabética. Uma chave que já existe em algum idioma faz o gerador recusar tudo, sem gravar nada.
- **Código:**
  - `to_mail(&self, locale: &Locale, to)` monta o assunto com `t!(locale, "<chave>")`. Assim, chave ausente em algum idioma não compila (ADR 0026).
  - O teste e o preview gerados (ADR 0145) montam o `I18n` de `rors::locales!()` no idioma padrão. O teste confere o assunto nesse idioma.
  - Não há `SUBJECT`.
- **Corpos:** os templates `.txt` e `.html` continuam um por e-mail, sem variação por idioma.

## Alternativas consideradas

- **Pôr a chave no `app.ftl`:** misturaria assuntos de e-mail com as mensagens da interface e faria o gerador editar o arquivo principal do projeto. Um `mailers.ftl` por idioma é fácil de achar e de revisar.
- **Deixar a chave só no idioma padrão:** o `t!` exige a chave em todos os idiomas. O gerador cria a chave em todos, e o comentário marca o que falta traduzir.
- **Manter `SUBJECT` e acrescentar `to_mail_in(locale, ..)`:** seriam duas formas de fazer a mesma coisa, e a sem idioma continuaria sendo a mais fácil de escolher por engano.
- **Templates por idioma (`boas_vindas.en.html`):** é a próxima etapa natural, mas muda o `#[derive(MailTemplate)]` e o formato dos templates. Fica para quando houver um app de referência com e-mails em mais de um idioma.

## Consequências

- Num projeto novo, quem envia um e-mail gerado passa o idioma: `ctx.i18n().locale(&user.locale)`, ou o extrator `Locale` numa action.
- E-mails gerados antes continuam como estão, com `SUBJECT`. Nada é migrado.
- `rors verify` e `rors check i18n` tratam `mailers.ftl` como os demais `.ftl`.
