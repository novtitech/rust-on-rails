# 0026. I18n com Fluent, mensagens embutidas e conferidas na compilação (M5.5)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/03 §3.6](../03-arquitetura-interna.md#36-equivalentes-dos-recursos-amados-do-rails), [docs/06](../06-estrutura-de-pastas.md), [docs/13 §13.3](../13-roadmap.md#133-mvp-versão-0x-8-meses), [ADR 0023](0023-mailer.md)

## Contexto

O MVP pede I18n com [Project Fluent](https://projectfluent.org) (docs/13 §13.3). O docs/03 promete "chave ausente = erro de compilação", com gramática rica (plural, gênero). A convenção de pastas (docs/06) já reserva `config/locales/<idioma>/*.ftl` e o formato de chave `<fatia>-<contexto>-<mensagem>`.

Um I18n que só falha em tempo de execução, devolvendo a própria chave na tela, não serve a um framework que quer pegar erros cedo. Um agente que adiciona um texto precisa saber, ao compilar, que esqueceu um idioma ou passou o argumento errado.

## Decisão

1. **Crate `rors-i18n`, reexportado em `rors::i18n`.** `.i18n(rors::locales!())` no `AppBuilder` monta as mensagens no boot e registra o serviço `I18n` (`ctx.i18n()`).
2. **Arquivos embutidos no binário.** `rors::locales!()` lê `config/locales/<idioma>/*.ftl` na compilação e os embute com `include_str!`.
   - A sintaxe Fluent é conferida na compilação, e uma mensagem definida duas vezes no mesmo idioma é erro (`RORS-I18N-004`).
   - Links simbólicos em `config/locales` são recusados: o conteúdo vai para o binário, e um link poderia embutir um arquivo de fora do projeto. Cada arquivo vai até 1 MiB, e a pasta até 1000 arquivos.
   - O binário não lê arquivos de mensagem em produção: nada a copiar no deploy, nada a divergir entre versões.
   - O nome da pasta é o idioma (`pt-BR`, `en`), e o boot recusa um nome que não seja um identificador de idioma (`RORS-I18N-001`).
3. **`t!(locale, "chave", nome = valor)` conferido na compilação** (`RORS-I18N-004`):
   - a chave precisa existir em todos os idiomas;
   - os argumentos precisam ser exatamente a união das variáveis que as traduções usam, inclusive em seletores, funções e mensagens referenciadas (`{ outra-mensagem }`);
   - valores são texto (`&str`, `String`) ou número (inteiros e `f64`), e o número escolhe a forma do plural;
   - o `t!` devolve `String`.
   - Recompilação: `locales!()` e `t!` acompanham os arquivos existentes. Um arquivo novo só é visto depois de um `build.rs` com `cargo::rerun-if-changed=config/locales`, como o de `examples/hello`.
4. **Idioma da requisição.** O extrator `Locale` negocia o `Accept-Language`:
   - pela ordem de `q`, e com o mesmo `q`, pela ordem do cabeçalho;
   - `q=0` recusa o idioma;
   - sem o idioma exato, vale o mesmo idioma com outra região (`pt-PT` acha `pt-BR`);
   - sem nenhum disponível, vale `i18n.default_locale`;
   - o cabeçalho é lido até 512 bytes e 16 idiomas. Um valor inválido nunca é erro: vira o idioma padrão.
   - Fora de uma requisição (jobs, e-mails, preferência gravada do usuário), use `ctx.i18n().locale("en")`.
5. **Configuração e falhas.**
   - A seção `[i18n]` tem `default_locale`, padrão `pt-BR`.
   - O boot falha se esse idioma não tiver pasta (`RORS-I18N-001`), ou se um arquivo for inválido ou repetir uma mensagem (`RORS-I18N-002`).
   - `ctx.i18n()` e `Locale` sem `.i18n(..)` dão `RORS-I18N-003`: o extrator responde `500`, e `ctx.i18n()` entra em pânico, como `ctx.get`.
   - Uma chave que falte num idioma (só possível com `Locale::text`, com chave vinda de dados) cai no idioma padrão.
   - Um erro de formatação vira um aviso no log `rors.i18n` com a chave e o idioma, sem os valores dos argumentos.
6. **Argumentos sem controles bidirecionais, no lugar das marcas de isolamento.**
   - O Fluent envolve cada argumento em U+2068/U+2069 por padrão. Esses caracteres invisíveis apareceriam em JSON, em testes e em comparações de texto, então as marcas ficam desligadas.
   - Sem elas, um argumento como `"Ana\u{202E}"` inverteria o resto da frase traduzida, inclusive em e-mails e em JSON. Por isso, os argumentos de texto perdem os controles bidirecionais explícitos (U+202A–U+202E, U+2066–U+2069, U+200E, U+200F, U+061C) antes de formatar.
   - Quem exibe texto de usuário em idiomas da direita para a esquerda isola o valor no HTML (`<bdi>`).
7. **O `t!` não escapa HTML.** Ele devolve texto puro. Num `Html(format!(..))` escrito à mão, passe o resultado por `rors::html::escape`, a mesma função que o Bridge usa. Os templates Askama, quando chegarem, escapam por padrão.
8. **Funções do Fluent:** só `NUMBER` (com `type: "ordinal"` para ordinais). Outra função, que falharia ao formatar, é erro de compilação. `DATETIME`, moeda e formatação de datas por idioma ficam para depois.
9. **`rors new`** cria `config/locales/pt-BR/app.ftl` e `config/locales/en/app.ftl`, o `build.rs` do item 3 e `.i18n(rors::locales!())` no `src/lib.rs`. A página inicial dos presets sem React usa `t!` com o `Locale` e escapa o HTML. O `AGENTS.md` gerado ensina o `t!` e o escape.
10. **Fora deste incremento:**
   - mensagens nos geradores de fatia, recurso e autenticação;
   - `i18n.ts` para o React (docs/05), entregue no M5.10 ([ADR 0047](0047-i18n-ts.md));
   - `rors check i18n`, entregue pelo [ADR 0078](0078-check-i18n.md);
   - escolha do idioma por `?locale` ou cookie, entregue pelo [ADR 0077](0077-idioma-por-query-e-sessao.md) (`?locale` e a preferência na sessão);
   - `Vary: Accept-Language` automático nas respostas que usam `Locale`, entregue pelo [ADR 0077](0077-idioma-por-query-e-sessao.md);
   - recarga dos `.ftl` sem recompilar em desenvolvimento.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Arquivos lidos em tempo de execução | Chave faltando só aparece em produção, e o deploy precisa levar a pasta junto. Embutir dá o mesmo binário autocontido do resto do framework |
| `fluent-templates` ou `i18n-embed` | Trazem o próprio carregamento, macros e dependências (`ignore`, `rust-embed`), sem a conferência de argumentos. O `fluent-bundle` mais um parser na macro faz o necessário com menos crates |
| `rust-i18n` (YAML, interpolação simples) | Sem plural por regras CLDR nem gênero; o docs/01 já escolheu o Fluent |
| `t!("chave")` sem o `locale` explícito (idioma em task-local) | Esconde de onde vem o idioma e quebra em jobs e tarefas lançadas com `spawn`. Passar o `Locale` é explícito e testável |
| Conferir só a chave, não os argumentos | Um argumento esquecido vira `{$name}` na tela. A conferência custa pouco: os arquivos já são lidos para a chave |

## Consequências

- **Positivas:**
  - chave sem tradução, argumento a mais ou a menos e `.ftl` inválido são erros de compilação, com o código `RORS-I18N-004` e o arquivo;
  - plural e ordinais pelas regras CLDR de cada idioma;
  - testes de idioma sem servidor: `ctx.i18n().locale("en")` ou um `Accept-Language` no `TestApp`.
- **Negativas e riscos:**
  - novas dependências: `fluent-bundle` 0.16, `fluent-syntax` 0.12 e `unic-langid` 0.9, com `fluent-langneg`, `intl-memoizer`, `intl_pluralrules`, `rustc-hash`, `self_cell`, `type-map` e `unic-langid-impl`. Todas são MIT ou Apache-2.0; o `self_cell` é Apache-2.0 ou GPL-2.0, usado sob Apache-2.0, e passa no `cargo deny` sem mudar o `deny.toml`;
  - mudar um `.ftl` recompila o crate que chama `locales!()` e `t!`;
  - um arquivo novo exige o `build.rs` (item 3) ou um `cargo clean -p`;
  - com muitos `t!`, cada chamada relê os arquivos na compilação, o que só pesa com arquivos grandes;
  - o extrator `Locale` sem `.i18n(..)` só falha na requisição (`500`), não no boot.
- **Migração e compatibilidade:**
  - seção e API novas; aplicações que não chamam `.i18n(..)` não mudam;
  - `rors::t` e `rors::locales` entram na raiz da fachada, e `Locale` e `t!` entram no prelúdio.
