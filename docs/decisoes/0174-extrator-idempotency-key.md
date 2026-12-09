# 0174. Extrator `IdempotencyKey`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0167](0167-idempotency-key.md), [docs/08 §8.3](../08-sistema-web.md)

## Contexto

O [ADR 0167](0167-idempotency-key.md) guarda e repete a resposta de um `POST` ou `PATCH` com `Idempotency-Key`. A chave, porém, é opcional para o cliente, e a action não a vê. Uma action que cobra um cartão ou envia um pedido a um parceiro precisa de duas coisas: recusar o cliente que não pode repetir com segurança, e repassar a chave ao serviço externo, que também deduplica. A tabela de extratores da docs/08 prevê o `IdempotencyKey`.

## Decisão

1. **`rors::IdempotencyKey`**, um extrator com `as_str()` e `Display`:
   - obrigatório: sem o cabeçalho, `428 Precondition Required` com o código novo `RORS-WEB-008`;
   - `Option<IdempotencyKey>`: sem o cabeçalho, `None`;
   - nos dois casos, uma chave fora do formato do ADR 0167 (de 16 a 255 caracteres ASCII visíveis) é `400`.
2. **Independente de `web.idempotency`:**
   - ligado, a repetição de um `POST` ou `PATCH` recebe a resposta guardada antes de chegar à action;
   - desligado, a action recebe a chave e a deduplicação fica por conta dela;
   - em `PUT` e `DELETE`, que o middleware não cobre, a action recebe a chave do mesmo jeito.
3. **Código próprio:** `RORS-WEB-428` é o `If-Match` ausente ([ADR 0166](0166-if-match.md)); a correção aqui é outra.
4. **No exemplo:** `POST /recibos` (`home.receipt`) no `hello` devolve `202` com a chave.

## Alternativas consideradas

- **Atributo `#[action(.., idempotent)]`:** exigiria a chave na macro, mas a action continuaria sem vê-la para repassar adiante.
- **Exigir a chave em todo `POST` por configuração:** quebraria formulários HTML, que não enviam o cabeçalho.

## Consequências

- **Positivas:** a action declara na assinatura que exige a chave, e quem lê o código (pessoa ou agente) vê isso sem procurar a configuração.
- **Negativas:** o parâmetro `Idempotency-Key` ainda não aparecia no documento OpenAPI da operação; o [ADR 0175](0175-idempotency-key-no-openapi.md) o acrescentou.
