# 0318. Mensagens de erro das actions de conta no `.ftl`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/09](../09-seguranca.md), [ADR 0020](0020-gerador-de-autenticacao.md), [ADR 0026](0026-i18n-fluent.md), [ADR 0310](0310-mensagens-de-conta-no-ftl.md)

## Contexto

O ADR 0310 levou para o `.ftl` as mensagens do flash das actions de conta, e só nos projetos com páginas. As mensagens de erro (`401` e `422`) ficaram no código, em português. Um app em inglês respondia "E-mail ou senha incorretos." no login e "use ao menos 15 caracteres" no cadastro. Essas mensagens aparecem também no preset `api`, que não tem flash.

## Decisão

1. **As mensagens de erro das actions de conta vêm do `accounts.ftl`, pelo `t!` com o `Locale` da requisição:**

   | Chave | Onde |
   |---|---|
   | `accounts-invalid-email` | cadastro e pedido de redefinição (`422`) |
   | `accounts-short-password` | cadastro, troca e redefinição de senha (`422`) |
   | `accounts-wrong-current-password` | troca de senha (`422`) |
   | `accounts-invalid-credentials` | login (`401`) |
   | `accounts-invalid-token` | redefinição de senha (`422`) |

2. **Nos dois presets.** Num projeto com idiomas (`.i18n(rors::locales!())` e `config/locales/`), o `rors g auth` grava o `accounts.ftl` de cada idioma também no preset `api`, com as chaves de erro. Só com páginas o arquivo traz as chaves do flash (ADR 0310): no preset `api` elas ficariam sem uso, e o `rors verify` avisaria (`RORS-I18N-007`).
3. **Sem idiomas, as mensagens ficam em português no código,** como antes, e o aviso diz isso.
4. **Os auxiliares recebem a mensagem:** `invalid_credentials(&t!(..))` e `invalid_token(&t!(..))`. O idioma é resolvido na action, que recebe o `Locale`. O `valid_reset` recebe a mensagem pronta.
5. **O teste gerado `the_errors_follow_the_language_of_the_request`** confere o `detail` do `401` do login em inglês e em português, pelo `Accept-Language`.
6. **Fora deste incremento:**
   - o "Faça login para continuar." do `current_user`, que o extrator `Current<User>` chama sem o `Locale` (no `Current<User>`, chegou no [ADR 0340](0340-login-obrigatorio-no-idioma-da-requisicao.md));
   - um projeto que já rodou o `rors g auth` (o gerador não reescreve a fatia).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Os auxiliares receberem o `Locale` | O `valid_reset` passaria o `Locale` só para montar o erro; a mensagem pronta é mais simples |
| Só nos projetos com páginas, como o flash | A API JSON também mostra o `detail` e os erros de campo ao usuário |

## Consequências

- **Positivas:**
  - o login, o cadastro e a troca de senha respondem no idioma da requisição.
- **Negativas:**
  - as cinco actions ganham o parâmetro `locale: Locale` num projeto com idiomas.

## Verificação

- **Teste unitário** (`rors-cli/src/data/tests.rs`): `auth_errors_come_from_the_ftl_in_both_presets` confere, nos presets `api` e `fullstack`:
  - o `t!` no lugar de cada mensagem e o `Locale` nas actions;
  - as cinco chaves no `.ftl` em português e em inglês;
  - o teste gerado;
  - sem páginas, o `.ftl` sem as chaves do flash;
  - sem idiomas, o português no código, sem `Locale` e sem o teste.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - os idiomas lidos só com páginas;
  - o `t!` trocado pelo português mesmo com idiomas;
  - o teste gerado omitido;
  - uma chave faltando no `.ftl` em inglês;
  - a mensagem do `valid_reset` em português fixo no template;
  - as chaves do flash também sem páginas.
- **Em projetos gerados** (`rors new`, `rors g auth`, `rors db migrate` e, no `fullstack`, `rors contracts`):
  - no preset `api`, o `config/locales/en/accounts.ftl` saiu só com as cinco chaves de erro, o `rors verify` passou com a etapa `i18n` limpa, e os 16 testes de `tests/accounts.rs` passaram, entre eles o `the_errors_follow_the_language_of_the_request`;
  - no preset `fullstack`, o `rors verify` passou, com o `tsc`, e os 19 testes de `tests/accounts.rs` passaram.
  - Na primeira volta, o `.ftl` do preset `api` levava também as chaves do flash, e o `rors verify` avisou `RORS-I18N-007` (4 chaves sem uso); daí o item 2.
