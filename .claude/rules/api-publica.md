---
paths:
  - "crates/rors/**"
  - "crates/rors-core/src/**"
  - "crates/rors-web/src/**"
  - "crates/rors-macros/src/**"
---
# API pública e design do framework

A API do RoRs é usada principalmente por agentes de IA: precisa ser **óbvia, difícil de usar errado e estável**.

## Contrato

- Tudo que é `pub` e alcançável por `rors::` é contrato. Antes de tornar algo público, pergunte se precisa ser. Prefira `pub(crate)`.
- Mudanças incompatíveis (remover, renomear, mudar assinatura, mudar formato JSON ou de config, mudar código de erro) exigem `!` no commit, nota de migração e, se estrutural, ADR.
- Não exponha tipos de dependências na API pública sem reexportá-los de forma deliberada (ex.: `rors::axum`) [M-DONT-LEAK-TYPES]. Nada de `pub use dependencia::*` [M-NO-GLOB-REEXPORTS].
- Itens usados só pelas macros ficam em `rors::__private` (`#[doc(hidden)]`) [M-MACRO-HELPERS].

## Ergonomia e segurança por construção

- **Padrões seguros**, tudo configurável e desligável (docs/17). Um recurso inseguro só é ativado explicitamente e com nome que deixa isso claro (ex.: `allow_insecure_...`) [sharp-edges: dangerous defaults].
- Valide na fronteira e falhe **no boot**, não na primeira requisição (rotas, serviços obrigatórios, config) [C-VALIDATE].
- Construtores e builders com nomes previsíveis: `new`, `with_*`, `builder()`, `build() -> Result` [C-CTOR, C-BUILDER, M-BUILD-RESULT].
- Conversões seguem `as_`/`to_`/`into_` [C-CONV]; tipos públicos implementam `Debug` e, quando fizer sentido, `Clone`, `PartialEq`, `Default`, `Send + Sync` [C-COMMON-TRAITS, C-SEND-SYNC, M-PUBLIC-DEBUG].
- Macros não mentem: o que a macro aceita e gera é o que a documentação diz; erros de macro apontam o span do usuário com mensagem em pt-BR [M-MACROS-DONT-LIE].
- Uma forma óbvia de fazer cada coisa. Duas APIs para o mesmo fim precisam de justificativa em ADR.

## Documentação

- Todo item público tem doc comment começando por uma frase curta (cerca de 15 palavras) [M-FIRST-DOC-SENTENCE], exemplo compilável quando não for trivial [C-EXAMPLE] e seções `# Errors` / `# Panics` quando aplicável [C-FAILURE].
- Exemplos usam `?`, não `unwrap()` [C-QUESTION-MARK].

## Configuração

- Chave nova: entrada em `KEY_DOCS` (campos em [`contratos.md`](../referencias/contratos.md)), `deny_unknown_fields` na seção, teste de valor padrão e de sobrescrita.
- Nomes de chave em `snake_case`, agrupados por seção; durações como `HumanDuration` (`"30s"`).
