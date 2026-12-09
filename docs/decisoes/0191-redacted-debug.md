# 0191. `#[derive(RedactedDebug)]` e `#[sensitive]`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0073](0073-tokens-de-api.md), [ADR 0184](0184-extrator-headers.md), [docs/10 §10.2](../10-observabilidade.md), [docs/09](../09-seguranca.md)

## Contexto

A docs/10 prevê que campos sensíveis e tipos marcados com `#[sensitive]` saiam como `[FILTERED]` **no tipo**: o `Debug` gerado já omite o valor. Sem apoio do framework, cada struct com senha, token ou documento precisava de um `Debug` escrito à mão para que um `tracing::debug!(?conta)` não gravasse o segredo no log, como o template dos tokens de API já fazia. Esquecer o `Debug` manual é silencioso, e o `#[derive(Debug)]` mostra tudo ([A09](https://owasp.org/Top10/2025/)).

## Decisão

1. **`rors::RedactedDebug`** (também no prelude) é um derive que gera o `Debug` com o formato do `#[derive(Debug)]`, inclusive o `{:#?}`, e `[FILTERED]` no lugar dos campos sensíveis.
2. **Quais campos são sensíveis:**
   - o campo marcado com `#[sensitive]`;
   - o campo cujo nome contém `password`, `token`, `secret`, `authorization`, `api_key`, `cpf` ou `card_number`. Esconder por engano um campo é inofensivo, e esquecer a marca vaza.
   - `#[sensitive(false)]` mostra um campo que só parece sensível (`token_count`). Outra forma do atributo é erro de compilação com a correção.
3. **Formas aceitas:** structs com campos nomeados, tuplas (`struct Cpf(#[sensitive] String)`, o "tipo sensível" da docs/10) e unitárias. Para um enum, o derive recusa com a mensagem de escrever o `Debug` à mão. Os parâmetros genéricos ganham o limite `Debug`, como no derive da biblioteca padrão.
4. **Convive com os outros derives:** o `#[sensitive]` é um atributo auxiliar do `RedactedDebug`, e o `#[derive(Record)]` o ignora. Um Record com `RedactedDebug` no lugar do `Debug` funciona igual.
5. **Fora deste incremento:**
   - a lista de nomes configurável no `rors.toml` (o derive roda na compilação, sem a configuração);
   - a redação dos campos dos logs estruturados (`info!(password = ..)`);
   - o uso do derive no código gerado pelos geradores.

## Alternativas consideradas

- **Só `#[sensitive]` explícito, sem os nomes:** a forma mais previsível, mas depende de lembrar a marca, e o vazamento por esquecimento é o caso que o recurso existe para evitar.
- **Um tipo `Secret<T>` no lugar do atributo:** muda o tipo do campo e o acesso ao valor em todo o código (e no Record, que grava o tipo), por um efeito que só importa no `Debug`.
- **Um atributo `#[sensitive]` também no tipo:** um atributo de mesmo nome do auxiliar do derive gera ambiguidade quando os dois estão no escopo. A tupla com o campo marcado dá o mesmo resultado.

## Consequências

- **Positivas:** uma linha troca o `Debug` que vaza por um que filtra, e os campos com nome de segredo já saem filtrados.
- **Negativas:** um campo inofensivo com nome parecido sai como `[FILTERED]` até receber `#[sensitive(false)]`.
- **Templates:** o `rors generate auth` e o `rors generate api-tokens` trocam os `Debug` escritos à mão pelo derive. O `CreatedApiToken` marca `api_token` com `#[sensitive(false)]`, porque o `Debug` do `ApiToken` já esconde o hash.
