# 0340. Falta de login no idioma da requisição

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0201](0201-current-user.md), [ADR 0318](0318-erros-de-conta-no-ftl.md), [ADR 0026](0026-i18n-fluent.md), [docs/08](../08-sistema-web.md)

## Contexto

O [ADR 0318](0318-erros-de-conta-no-ftl.md) passou as mensagens de erro das actions de conta para o `accounts.ftl`, respondidas no idioma da requisição. Ficou de fora o "Faça login para continuar.", que o extrator `Current<User>` responde sem login ([ADR 0201](0201-current-user.md)).

Essa mensagem sai do `rors-web`, que não depende do `rors-i18n` (é o contrário). Por isso, um app em inglês respondia em português justamente no erro mais comum da API: a chamada sem login.

## Decisão

1. **O trait `Authenticated` ganha `sign_in_required(ctx, parts) -> AppError`,** com padrão. O padrão é o `401` de sempre, "Faça login para continuar.", com `RORS-WEB-401`. O `Current<T>` sem login devolve o que o tipo responder, com a requisição na mão para ler o idioma.
2. **O `rors g auth`, num projeto com idiomas, gera a sobrescrita para `User`:** lê o `Locale` da requisição e responde `t!(locale, "accounts-sign-in-required")`. A chave entra no `accounts.ftl` em português ("Faça login para continuar.") e em inglês ("Sign in to continue."). O teste gerado `the_errors_follow_the_language_of_the_request` confere o `GET /me` sem login nos dois idiomas.
3. **Sem idiomas, nada muda:** o gerador não escreve a sobrescrita, e vale o padrão do framework.
4. **O método tem padrão, então não quebra quem já implementa `Authenticated`.**

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Traduzir no próprio `rors-web` | O `rors-web` não conhece o I18n; uma porta no `rors-core` só para uma mensagem é mais peso que um método com padrão |
| Uma mensagem fixa em inglês no framework | Troca um idioma fixo por outro; o app em português passaria a responder em inglês |
| Configurar o texto numa chave de configuração | Continua num idioma só por app, e não segue o `Accept-Language` |

## Consequências

- **Positivas:**
  - a chamada sem login responde no idioma da requisição, como os outros erros de conta;
  - qualquer tipo de identidade (um cliente da API, um tenant) escolhe a própria resposta sem login.
- **Negativas e riscos:**
  - nenhum além de um método a mais no trait.
- **Migração e compatibilidade:**
  - um projeto que já rodou o `rors g auth` continua com a mensagem padrão até implementar o método. O gerador não reescreve a fatia (ADR 0318).
- **Fora deste incremento:**
  - o "Faça login para continuar." das actions geradas que chamam `current_user(&ctx, &session)` direto, como as do `rors g resource --owned`, do `rors g api-tokens` e da confirmação de e-mail, que não recebem o `Locale`.
