# 0296. `flatten` num `Option` nos contratos

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/05](../05-frontend.md), [ADR 0271](0271-flatten-nos-contratos.md), [ADR 0074](0074-json-schema-dos-contratos.md)

## Contexto

O ADR 0271 traduziu o `#[serde(flatten)]` para uma interseção no TypeScript e recusou o `flatten` num `Option<T>` com `RORS-CONTRACT-005`. O serde escreve todos os campos de `T` quando o valor é `Some`, e nenhum quando é `None`. A interseção simples diria que os campos sempre existem. Um `Partial<T>` diria que cada um pode faltar sozinho. O ADR 0271 deixou a união certa para quando houvesse um caso de uso. Um registro com um grupo de campos que só existe depois de um passo (a auditoria de um rascunho salvo, o endereço de um pedido com entrega) é esse caso.

## Decisão

1. **O `flatten` num `Option<T>` é aceito.** No TypeScript, o tipo achatado vira "todos os campos de `T` ou nenhum":

   ```ts
   export type Draft = {
     title: string;
   } & (Audit | { [K in keyof Audit]?: never });
   ```

   O segundo ramo aceita só a ausência de cada campo de `T`. O `tsc --strict` recusa um objeto com metade dos campos e estreita o tipo depois de `if (draft.created_by !== undefined)`.
2. **No JSON Schema, o tipo achatado é `anyOf` com o esquema de `T` e o esquema vazio** (`{ "anyOf": [{ "$ref": "…/Audit" }, {}] }`). O JSON Schema não sabe dizer "nenhum campo de `T`" sem conhecer esses campos, e o derive só vê a struct de fora. O `anyOf` documenta o tipo sem recusar o objeto sem os campos.
3. **Continuam recusados, com `RORS-CONTRACT-005`:**
   - o `flatten` num mapa;
   - o `flatten` com `skip_serializing_if`, que some com os campos sem o tipo dizer quando;
   - o `flatten` numa tupla, num newtype ou num campo de variante;
   - um `Option` sem o tipo de dentro.
4. **A conferência continua pelo nome** (o último segmento `Option` do caminho), como no ADR 0271.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `Partial<T>` | Diria que cada campo pode faltar sozinho; o serde escreve todos ou nenhum |
| `T \| {}` | `{}` aceita qualquer objeto no TypeScript, e um objeto com metade dos campos passaria |
| Continuar recusando | Obriga a aninhar o grupo de campos num objeto, o que muda o JSON da API só por causa do TypeScript |

## Consequências

- **Positivas:**
  - um grupo de campos opcional em bloco tem o tipo exato no TypeScript, sem mudar o JSON.
- **Negativas:**
  - o JSON Schema desse campo não recusa um objeto com só parte dos campos de `T`;
  - um `T` que é uma união (um enum achatado) dá um `keyof` só com as chaves comuns às variantes, e o ramo "nenhum" deixa passar as outras.

## Verificação

- **Teste de ponta a ponta** (`examples/hello/tests/contracts.rs`): `a_flattened_option_has_all_of_its_fields_or_none` confere:
  - a declaração com a união;
  - o JSON do serde com `None` (sem os campos) e com `Some` (com todos);
  - o `allOf` com o `anyOf` no JSON Schema.
- **Teste unitário** (`rors-macros/src/contract.rs`): `unsupported_shapes_are_compile_errors_with_a_code` agora recusa o `Option` sem o tipo de dentro e continua recusando os mapas e o `skip_serializing_if`.
- **O `contracts.ts` inteiro do `hello`** passa no `tsc --noEmit --strict`. O `tsc` aceita um `Draft` sem os campos e um com todos, e recusa um com metade (`@ts-expect-error`).
- **Provas de falha:**
  - sem a união no TypeScript, o teste de ponta a ponta falha;
  - sem o `anyOf` no esquema, ele também falha;
  - sem a recusa do `Option` sem tipo, o teste unitário falha.
