# 0166. `If-Match` com `412`: concorrência otimista

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0163](0163-etag.md), [ADR 0044](0044-generate-api.md), [docs/08 §8.4](../08-sistema-web.md#84-apis-rest)

## Contexto

A docs/08 §8.4 prevê a concorrência otimista com `ETag` e `If-Match` (`412` em conflito). O [ADR 0163](0163-etag.md) trouxe o `ETag` automático nas leituras e deixou o `If-Match` para depois. Sem ele, duas pessoas que editam o mesmo recurso se sobrescrevem em silêncio: vale a última gravação, e a primeira alteração some.

## Decisão

1. **`rors::ETag`**: a etiqueta forte de uma representação. `ETag::of_json(&valor)` usa o mesmo hash do `ETag` automático. A etiqueta que o cliente recebeu no `GET` de `Json(valor)` é a que a action calcula do mesmo valor, sem guardar nada entre as requisições. Na resposta, `(etag, Json(valor))` põe o cabeçalho, e o cliente segue editando a nova versão.
2. **`rors::IfMatch`**, um extrator que lê o cabeçalho e nunca recusa sozinho. A action decide a regra depois de carregar o recurso:
   - `if_match.check(&atual)?`: sem `If-Match`, passa (clientes antigos continuam funcionando); com ele, a etiqueta atual precisa estar na lista, ou a lista ser `*`;
   - `if_match.require(&atual)?`: o mesmo, mas sem `If-Match` a alteração é recusada.
3. **Comparação forte** (RFC 9110 §13.1.1): `W/"…"` nunca casa. Uma etiqueta fraca não garante a mesma representação byte a byte.
4. **Erros novos:**
   - `412 Precondition Failed`, com `RORS-WEB-412`, quando a versão do cliente não é a atual;
   - `428 Precondition Required`, com `RORS-WEB-428`, quando o `require` não recebe o cabeçalho.

   Um `If-Match` acima de 4 KiB, vazio ou que não é texto é `400`.
5. **No exemplo:** o `categories.update` do `hello` usa o `check` e devolve o `ETag` novo.
6. **A conferência e a gravação não são atômicas:** entre o `find` e o `update`, outra requisição pode gravar. Para fechar essa janela, a action lê com `for_update()` numa transação ([ADR 0097](0097-for-update.md)).
7. **Fora deste incremento:**
   - `If-Unmodified-Since` (chegou no [ADR 0331](0331-if-unmodified-since.md));
   - `If-Match` gerado pelo `rors g api` (chegou no [ADR 0332](0332-if-match-no-generate-api.md));
   - o `428` como padrão de uma action declarada no `#[action]`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Middleware que confere o `If-Match` contra o `GET` da mesma rota | Exigiria chamar o `GET` antes de cada escrita, sem saber se o recurso do `PUT` é o mesmo do `GET` |
| Coluna de versão (`lock_version` do Rails) | Exige migration e muda o JSON; o hash da representação funciona com qualquer Record e com recursos que não vêm do banco |
| Recusar o `PUT` sem `If-Match` por padrão | Quebra clientes existentes; o `require` deixa a action escolher |
| `ETag` fraco aceito no `If-Match` | A RFC exige a comparação forte para pré-condições de escrita |

## Consequências

- **Positivas:**
  - edições concorrentes viram `412` em vez de perda silenciosa, com duas linhas na action.
- **Negativas e riscos:**
  - a etiqueta depende do JSON exato: um campo novo na resposta muda todas as etiquetas, e os clientes refazem o `GET` antes da próxima edição.
- **Migração e compatibilidade:**
  - API nova (`ETag`, `IfMatch`, no prelude) e os códigos `RORS-WEB-412` e `RORS-WEB-428`; a resposta do `categories.update` do exemplo ganha o `ETag`.
