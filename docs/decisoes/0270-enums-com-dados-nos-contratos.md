# 0270. Enums com dados nos contratos TypeScript

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0016](0016-contratos-typescript.md), [ADR 0074](0074-json-schema-dos-contratos.md)

## Contexto

O `#[derive(Contract)]` (ADR 0016) só aceitava enums sem dados, que viram uma união de textos. Um enum com dados, ou com `#[serde(tag)]`, `content` ou `untagged`, falhava na compilação com `RORS-CONTRACT-005`. É a forma natural de modelar estados com dados próprios em Rust: uma forma de pagamento (`Pix`, `Card { last4 }`), um evento de pedido ou o resultado de uma operação. O projeto precisava achatar o enum numa struct com campos opcionais, perdendo no TypeScript a garantia de que cada forma tem os seus campos.

## Decisão

1. **O derive aceita enums com dados nas quatro formas do serde,** e cada variante vira uma linha de uma união TypeScript:

   | Forma do serde | Sem dados | Newtype `A(T)` | Tupla `A(T, U)` | Struct `A { x }` |
   |---|---|---|---|---|
   | padrão (etiqueta externa) | `"A"` | `{ A: T }` | `{ A: [T, U] }` | `{ A: { x: X } }` |
   | `tag = "t"` (interna) | `{ t: "A" }` | `({ t: "A" } & T)` | erro de compilação (o serde também recusa) | `{ t: "A"; x: X }` |
   | `tag = "t", content = "c"` (adjacente) | `{ t: "A" }` | `{ t: "A"; c: T }` | `{ t: "A"; c: [T, U] }` | `{ t: "A"; c: { x: X } }` |
   | `untagged` | `null` | `T` | `[T, U]` | `{ x: X }` |

   A declaração tem uma variante por linha (`export type Payment =\n  | "pix"\n  | { card: … }`). Com etiqueta, o TypeScript estreita a união pelo campo da etiqueta (`e.kind === "shipped" ? e.tracking : …`).
2. **O nome de cada variante segue o serde:** `rename_all` do enum e `rename` da variante. Os campos de uma variante struct seguem `rename`, `skip`, `skip_serializing` e `skip_serializing_if` (campo opcional, `?`), como numa struct. O `rename_all` do enum não muda os campos, como no serde.
3. **O JSON Schema é um `oneOf`,** com um esquema por variante. Cada variante com etiqueta tem a etiqueta como `const` obrigatório. No `untagged`, o schema é um `anyOf`, porque as formas podem coincidir. A newtype com etiqueta interna é um `allOf` da etiqueta com o tipo de dentro.
4. **Um enum só com variantes sem dados, na forma padrão,** continua a união de textos de antes, com a mesma declaração e o mesmo `enum` no schema. Nenhum `contracts.ts` existente muda.
5. **O que continua recusado, com `RORS-CONTRACT-005`:**
   - genéricos e `flatten`;
   - `tag`, `content` e `untagged` numa struct;
   - `untagged` ou `rename_all` numa variante;
   - `rename_all_fields`.

   As combinações que o serde também recusa são erro de compilação com mensagem própria: `content` sem `tag`, `untagged` com `tag` e variante de tupla com etiqueta interna.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só a forma padrão do serde | `tag` é a forma mais usada para uniões discriminadas no frontend; recusá-la mantinha o achatamento em struct |
| Um tipo TypeScript nomeado por variante (`PaymentCard`) | Mais nomes no `contracts.ts`, com risco de colidir com outros contratos (`RORS-CONTRACT-001`); a união inline já estreita pela etiqueta |
| `anyOf` também nos enums com etiqueta | Com a etiqueta como `const`, as variantes nunca coincidem, e `oneOf` diz isso ao leitor do OpenAPI |

## Consequências

- **Positivas:**
  - Estados com dados próprios passam para o frontend com a mesma forma do Rust, sem campos opcionais artificiais.
  - O TypeScript recusa uma variante que não existe ou uma variante sem os seus campos.
- **Negativas:**
  - A newtype com etiqueta interna vira `{ t: "A" } & T`. Se `T` não for um objeto, o serde falha ao serializar, e o derive não tem como conferir isso na compilação.
  - O detector de quebras do `openapi.json` (ADR 0181) não olha dentro de `oneOf` e `anyOf`. Uma variante removida não aparece como quebra (até o ADR 0295).
- **Fora deste incremento:**
  - genéricos e `flatten` (o `flatten` chegou no ADR 0271, e os genéricos no ADR 0272);
  - o JSDoc das variantes e dos campos de variante (os `///` do enum continuam no tipo; chegou no ADR 0294);
  - as quebras dentro de `oneOf` no `rors contracts --breaking` (chegaram no ADR 0295).

## Verificação

- **Testes em `examples/hello/tests/contracts.rs`:**
  - `enums_with_data_follow_each_serde_representation` confere a declaração das quatro formas e que o JSON do serde de cada variante tem a forma declarada;
  - `enums_with_data_have_a_one_of_json_schema` confere o `oneOf` (com a etiqueta como `const` e os campos obrigatórios), o `allOf` da newtype interna e o `anyOf` do `untagged`.
- **Teste em `rors-macros/src/contract.rs`:** `unsupported_shapes_are_compile_errors_with_a_code` confere que as quatro formas compilam e que as três combinações recusadas pelo serde são erro, assim como `tag` e `untagged` numa struct.
- **Provas de falha:** os testes quebram com cada defeito injetado no derive:
  - o nome da variante sem o `rename_all` na forma padrão;
  - `|` em vez de `&` na newtype interna;
  - `oneOf` no `untagged`;
  - a etiqueta no lugar do `content`;
  - o campo opcional sem `?`;
  - `content` sem `tag` aceito como forma padrão.
- **Projeto gerado:** um projeto `fullstack` ganhou um `Payment` na forma padrão e um `OrderEvent` com `tag = "kind"`. Depois do `rors contracts`, o `contracts.ts` tinha:
  ```ts
  export type Payment =
    | "pix"
    | { card: { last4: string; installments?: number | null } }
    | { voucher: string };
  ```
  Um arquivo TypeScript fez estas checagens:
  - atribuiu aos tipos os valores que o serde escreve, e o `tsc` aceitou;
  - estreitou o `OrderEvent` pelo `kind`;
  - tentou uma variante inexistente e um `shipped` sem `tracking`, cada um marcado com `@ts-expect-error`, e o `npm run typecheck` passou.

  Sem a marcação, a variante inexistente falha: `error TS2353: Object literal may only specify known properties, and 'boleto' does not exist in type '{ card: { last4: string; installments?: number | null | undefined; }; } | { voucher: string; }'`. Restaurado o projeto, o `rors verify` passou.
