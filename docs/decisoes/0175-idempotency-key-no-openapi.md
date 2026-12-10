# 0175. `Idempotency-Key` no documento OpenAPI

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0075](0075-documento-openapi.md), [ADR 0174](0174-extrator-idempotency-key.md)

## Contexto

O [ADR 0174](0174-extrator-idempotency-key.md) deixou a action exigir `Idempotency-Key` pela assinatura, mas o documento OpenAPI não mostrava o cabeçalho. O cliente gerado e o agente que lê o documento só descobriam a exigência pelo `428`.

## Decisão

1. **O `#[action]` lê o extrator da assinatura:**
   - `IdempotencyKey` vira o parâmetro de cabeçalho `Idempotency-Key` com `required: true`;
   - `Option<IdempotencyKey>` vira o mesmo parâmetro com `required: false`.
2. **O esquema é o mesmo que o servidor confere:** `string` de 16 a 255 caracteres ASCII visíveis. A descrição do obrigatório cita o `428` (`RORS-WEB-008`).
3. **Campo novo em `Shape`:** `idempotency_key: Option<Requirement>`, com `Requirement::{Required, Optional}`. `Shape` é montado pela macro (`rors::__private`), e o campo novo não quebra código de aplicação.
4. **Sem o extrator, nada muda:** o middleware de `web.idempotency` aceita a chave em qualquer `POST` ou `PATCH`, mas só a action que declara o extrator a documenta.
5. **No exemplo:** o `api.v1.notes.create` do teste de OpenAPI do `hello` recebe `Option<IdempotencyKey>`.

## Alternativas consideradas

- **Documentar o cabeçalho em todo `POST` e `PATCH` quando `web.idempotency` está ligado:** o documento é gerado da assinatura, não da configuração, e o snapshot do `rors contracts` mudaria com a configuração do ambiente.

## Consequências

- **Positivas:** clientes gerados do OpenAPI enviam a chave que a action exige.
- **Negativas:** nenhuma relevante.
