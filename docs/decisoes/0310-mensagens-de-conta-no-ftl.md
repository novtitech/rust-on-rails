# 0310. Mensagens das actions de conta no `.ftl`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0268](0268-flash-nas-actions-de-conta.md), [ADR 0026](0026-i18n-fluent.md), [docs/07](../07-cli.md)

## Contexto

No preset `fullstack`, o `rors g auth` grava o flash depois do login, do logout e das trocas de senha (ADR 0268). As mensagens ficavam em português, no código das actions. O projeto gerado já vem com dois idiomas (`config/locales/pt-BR` e `config/locales/en`) e com o `t!`, que confere a chave na compilação (ADR 0026). Mesmo assim, quem pedia a página em inglês recebia "Você saiu.". O ADR 0268 deixou as mensagens no `.ftl` de fora.

## Decisão

1. **As quatro mensagens vão para `config/locales/<idioma>/accounts.ftl`**, uma chave cada:
   - `accounts-signed-in`;
   - `accounts-signed-out`;
   - `accounts-password-changed`;
   - `accounts-password-reset`.

   As actions recebem o extrator `Locale` e gravam `flash.notice(t!(locale, "accounts-signed-in"))`.
2. **Um arquivo por idioma do projeto,** uma pasta de `config/locales/` cada:
   - o `pt-BR` (ou `pt`) recebe o português;
   - o `en` recebe o inglês;
   - outro idioma recebe o inglês, com um `# TODO: traduza para …` no topo.

   O `t!` exige a chave em todos os idiomas, e um arquivo faltando seria erro de compilação.
3. **O gerador não sobrescreve:** um `accounts.ftl` que já existe em algum idioma faz o `rors g auth` parar sem gravar nada, como qualquer outro arquivo que já existe.
4. **Sem idiomas no app** (sem `.i18n(` no `src/lib.rs` ou sem `config/locales/`), as mensagens ficam em português no código, como antes. O gerador avisa disso, porque o `Locale` precisa do I18n registrado.
5. **O teste gerado** faz o logout com `Accept-Language: en` e com `pt-BR` e confere o `flash.notice` da página seguinte em cada idioma.
6. **No preset `api`, nada muda:** as actions continuam sem flash.
7. **Fora deste incremento:**
   - as mensagens de erro das actions de conta (`401`, `422`), que continuam no código (chegaram no [ADR 0318](0318-erros-de-conta-no-ftl.md), também no preset `api`);
   - um projeto que já rodou o `rors g auth` ganhar as mensagens no `.ftl` (o gerador não reescreve a fatia).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Acrescentar as chaves ao `app.ftl` | O gerador editaria um arquivo do projeto; um arquivo novo por fatia não toca no que a pessoa escreveu |
| Só o `pt-BR` e o `en`, sem olhar as pastas | Um projeto com outro idioma deixaria de compilar no `t!` |
| Usar `Locale::text`, sem conferência na compilação | Uma chave errada só apareceria em execução, no idioma padrão |

## Consequências

- **Positivas:**
  - o flash da conta sai no idioma da requisição;
  - as mensagens se traduzem no `.ftl`, sem editar o código.
- **Negativas:**
  - um idioma que não seja o português nem o inglês recebe as mensagens em inglês até alguém traduzi-las.

## Verificação

- **Teste unitário** (`rors-cli/src/data/tests.rs`): `auth_flashes_after_sign_in_sign_out_and_password_changes_only_with_pages` confere:
  - as actions com `Locale` e `t!`;
  - os dois `accounts.ftl` com as quatro chaves;
  - o teste gerado do idioma;
  - o idioma a mais com o aviso;
  - a recusa de um `accounts.ftl` que já existe;
  - o app sem idiomas, com as mensagens no código e o aviso.
- **Num projeto gerado** (`rors new --preset fullstack` e `rors g auth`), o gerador criou `config/locales/en/accounts.ftl` e `config/locales/pt-BR/accounts.ftl`. O `rors verify` passou, com o `rors check i18n` e o teste `the_flash_follows_the_language_of_the_request`.
- **Provas de falha:**
  - no teste do gerador, cada defeito injetado quebra o teste:
    - as mensagens sempre no código;
    - o idioma a mais sem o aviso;
    - o inglês no `pt-BR`;
    - o `t!` sem exigir o `.i18n(`;
    - sem o teste do idioma;
    - o `accounts.ftl` sobrescrito;
  - no projeto gerado, trocar "You are signed out." por "Você saiu." no `en/accounts.ftl` quebra o teste gerado, que esperava o inglês com `Accept-Language: en`.
