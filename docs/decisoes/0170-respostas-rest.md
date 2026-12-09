# 0170. Respostas `NoContent`, `Created<T>` e `Accepted<T>`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0075](0075-documento-openapi.md), [docs/08 §8.3](../08-sistema-web.md)

## Contexto

A tabela de respostas da docs/08 prevê `NoContent`, `Created<T>` e `Accepted<T>`. Hoje, a action que cria devolve `(StatusCode::CREATED, Json(valor))`, e a que apaga devolve `StatusCode::NO_CONTENT`. Funciona, mas o status fica no corpo da função, e o OpenAPI só consegue documentar `2XX`. O `Location` do `201`, que diz onde o recurso criado mora, fica esquecido.

## Decisão

1. **`rors::NoContent`**: `204` sem corpo.
2. **`rors::Created<T>`**: `201` com o recurso em JSON. `Created::new(valor).at("/categories/7")` põe o `Location`. Um endereço que não cabe num cabeçalho (com `\r\n`, por exemplo) vira `500`, e nunca um cabeçalho injetado.
3. **`rors::Accepted<T>(valor)`**: `202` com um corpo que diz como acompanhar o pedido (um job, por exemplo).
4. **No OpenAPI:** o `#[action]` lê o tipo de retorno e documenta `201` e `202` com o esquema de `T`, e `204` sem corpo. `(StatusCode, Json<T>)` continua `2XX`, porque ali a action escolhe o status.
5. **No exemplo:** o `categories.create` do `hello` devolve `Created` com o `Location`, e o `categories.delete` devolve `NoContent`.
6. **No código gerado:** o `rors g resource`, o `rors g scaffold` (com e sem `--owner`) e o `rors g api` geram o `create` com `Created::new(..).at(location)`, o endereço do recurso criado (`/products/7`, `/api/v1/products/7`), e o `delete` com `NoContent`. O teste HTTP gerado pelo `rors g resource` confere o `Location`. Os templates de autenticação (`rors g auth`, `rors g api-tokens`) continuam com `StatusCode`: ali o `201` e o `204` não descrevem um recurso com endereço.
7. **Fora deste incremento:** o `Location` montado pelo nome da rota.

## Alternativas consideradas

- **Só documentar o padrão `(StatusCode, Json<T>)`:** o OpenAPI não conhece o valor do `StatusCode` na compilação.
- **`Created` com o `Location` obrigatório:** nem todo recurso criado tem um endereço próprio.

## Consequências

- **Positivas:** o status fica na assinatura, o OpenAPI fica exato, e o `Location` tem um lugar óbvio.
- **Negativas:** duas formas de responder `201` convivem; `Created<T>` é a recomendada.
