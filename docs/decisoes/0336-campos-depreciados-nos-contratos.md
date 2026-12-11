# 0336. Campos depreciados nos contratos

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0335](0335-deprecated-no-api-client.md), [ADR 0294](0294-jsdoc-das-variantes-nos-contratos.md), [ADR 0181](0181-quebra-de-compatibilidade-do-openapi.md), [ADR 0016](0016-contratos-typescript.md), [docs/05](../05-frontend.md)

## Contexto

Uma rota inteira já pode ser depreciada, e o aviso chega:
- aos cabeçalhos da resposta ([ADR 0164](0164-deprecation-e-sunset.md) e [ADR 0334](0334-depreciacao-por-action.md));
- ao OpenAPI;
- ao `api-client.ts` ([ADR 0335](0335-deprecated-no-api-client.md)).

Muitas vezes, porém, sai da API só um campo, como um `price` em texto trocado por `price_cents`. Remover o campo quebra o cliente: o `rors contracts` recusa a remoção com `RORS-CONTRACT-006` ([ADR 0181](0181-quebra-de-compatibilidade-do-openapi.md)). O caminho é avisar primeiro e remover depois. O ADR 0335 deixou de fora o aviso nos tipos do `contracts.ts`.

## Decisão

1. **O campo se marca com `#[contract(deprecated)]` ou `#[contract(deprecated = "Use `price_cents`.")]`,** num campo de uma struct com campos nomeados ou de uma variante com campos nomeados.
2. **No `contracts.ts`,** o JSDoc do campo termina com `@deprecated` e a nota, depois dos `///`. O editor risca o uso do campo. A nota fica numa linha só, e um `*/` vira `*\/`.
3. **No JSON Schema e no OpenAPI,** a propriedade ganha `deprecated: true`, a palavra do vocabulário de metadados do 2020-12. Um campo obrigatório continua obrigatório, porque o servidor ainda o envia.
4. **Não é quebra de compatibilidade:** o `rors contracts` compara tipo, referência, formato e valores, e o `deprecated` passa.
5. **A macro recusa na compilação** um `deprecated` que não teria onde aparecer:
   - numa tupla, num newtype ou num `transparent`;
   - num campo com `skip` ou `flatten`;
   - repetido;
   - num `#[contract(...)]` de variante.

   Uma opção desconhecida no `#[contract(...)]` de um campo também é erro. Antes, um `#[contract(..)]` num campo era ignorado sem aviso.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| O `#[deprecated]` do Rust | Também avisa no código do próprio servidor, que ainda precisa preencher o campo: cada construção exigiria `#[allow(deprecated)]` |
| `#[serde(..)]` | O serde não tem essa opção, e o derive recusa as que não conhece (ADR 0016) |
| Depreciar uma variante inteira | Não tem onde aparecer num `oneOf` sem `deprecated` por ramo nos editores; fica para quando houver uso |

## Consequências

- **Positivas:**
  - o aviso aparece no editor de quem consome o tipo, e a remoção vira um processo em duas etapas: avisar e, numa versão nova, remover.
- **Negativas e riscos:**
  - um `#[contract(...)]` num campo que antes era ignorado agora falha na compilação, com a mensagem do que usar.
- **Migração e compatibilidade:**
  - o `contracts.ts` e o `openapi.json` só mudam nos campos marcados;
  - o `rors contracts --check` acusa o arquivo desatualizado até ser regravado.
- **Fora deste incremento:**
  - variantes depreciadas;
  - o `deprecated` nos parâmetros de query e nos filtros do OpenAPI (chegou no [ADR 0337](0337-parametros-depreciados-no-openapi.md)).
