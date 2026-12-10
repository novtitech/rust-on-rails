# 0272. Tipos genéricos nos contratos TypeScript

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0016](0016-contratos-typescript.md), [ADR 0074](0074-json-schema-dos-contratos.md), [ADR 0270](0270-enums-com-dados-nos-contratos.md), [ADR 0271](0271-flatten-nos-contratos.md)

## Contexto

O `#[derive(Contract)]` recusava tipos genéricos com `RORS-CONTRACT-005`. Uma lista paginada, um resultado com valor ou erro e um envelope de resposta são escritos uma vez em Rust (`Listing<T>`, `Outcome<V, E>`). No contrato, porém, viravam um tipo concreto por uso (`ProductListing`, `OrderListing`). O framework já tinha um genérico próprio, o `Paginated<T>`, com o `TsType` escrito à mão e o tipo expandido em cada uso.

## Decisão

1. **O derive aceita parâmetros de tipo:**
   - a declaração leva os parâmetros: `export interface Listing<T> { items: T[]; … }` ou `export type Outcome<V, E> = …`;
   - cada uso leva os argumentos: `Listing<Stock>`, `Outcome<number, string>`.

   Vale para structs e enums, em todas as formas aceitas (ADRs 0270 e 0271).
2. **Um registro por tipo genérico.** O `contracts.ts` traz uma declaração de `Listing<T>`, não uma por uso. O registro usa um tipo marcador gerado por parâmetro (`__RorsContractParam_Listing_T`), cujo TypeScript é o nome do parâmetro (`T`). Os `impl` de `TsType` e `Contract` são genéricos, com `T: TsType`.
3. **O JSON Schema de um uso vem inline,** com o esquema de cada argumento. O JSON Schema e os `components` do OpenAPI não têm tipos genéricos. Por isso:
   - um campo `Listing<Stock>` tem o objeto da lista com `{"$ref": "#/components/schemas/Stock"}` nos itens;
   - o `components.schemas.Listing` registrado traz o parâmetro como `{}` (qualquer valor).
4. **Só parâmetros de tipo sem limites nem padrão na definição.** Um limite (`T: Clone`), um `where`, um padrão (`T = u32`), um lifetime (aceito no ADR 0297) ou um `const` continuam recusados com `RORS-CONTRACT-005`. O marcador teria de cumprir o limite, e o derive não tem como gerar isso para um trait qualquer. Em Rust, o costume é pôr os limites nos `impl`, e o `#[derive(Serialize)]` faz isso sozinho.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma declaração por uso (`Listing_Stock`) | Nomes artificiais no `contracts.ts`, que crescem com cada combinação e podem colidir com outros contratos (`RORS-CONTRACT-001`) |
| `$defs` com o esquema genérico e `$dynamicRef` | O 2020-12 permite, mas os geradores de cliente do OpenAPI quase não entendem; o esquema inline é o que eles leem |
| Aceitar limites gerando um marcador que implementa os traits comuns (`Clone`, `Debug`, `Serialize`…) | Lista arbitrária; um limite fora dela daria um erro de compilação confuso, longe do derive |

## Consequências

- **Positivas:**
  - Envelopes e listas genéricos viram um contrato só, com os argumentos conferidos pelo TypeScript em cada uso.
  - O `contracts.ts` existente não muda: só os tipos sem parâmetros eram aceitos.
- **Negativas:**
  - O `components.schemas` de um genérico tem os parâmetros como `{}`. Um leitor do OpenAPI deve olhar o uso (inline), não o componente.
  - Um tipo genérico com limite na definição precisa movê-lo para os `impl`.
- **Fora deste incremento:**
  - lifetimes (props com `&'a str`; chegaram no ADR 0297);
  - parâmetros `const`;
  - limites na definição.

## Verificação

- **Teste em `examples/hello/tests/contracts.rs`:** `generic_contracts_declare_their_parameters_and_are_used_with_arguments` confere:
  - as declarações de `Listing<T>` e `Outcome<V, E>`, este um enum com `tag`;
  - o uso em `CatalogProps` (`Listing<Stock>`, `Outcome<number, string>`);
  - uma declaração só por genérico;
  - o esquema inline com o `$ref` do argumento;
  - o `ts_type` com os argumentos.
- **Teste em `rors-macros/src/contract.rs`:** `unsupported_shapes_are_compile_errors_with_a_code` confere os dois casos aceitos e as cinco recusas (limite, `where`, lifetime, `const` e padrão).
- **Provas de falha:** os testes quebram com cada defeito injetado no derive:
  - a declaração sem os parâmetros;
  - o `ts_type` sem os argumentos;
  - o esquema por `$ref` em vez de inline;
  - limites aceitos;
  - `where` aceito.
- **Projeto gerado:** num projeto `fullstack`, `Listing<T>` e `CatalogProps { listing: Listing<Item> }` geraram `export interface Listing<T>` e `listing: Listing<Item>;` no `contracts.ts`. Um arquivo TypeScript fez estas checagens:
  - atribuiu `CatalogProps` e um `Listing<number>`, e o `tsc` aceitou;
  - tentou um item com `nome` no lugar de `name`, marcado com `@ts-expect-error`, e o `npm run typecheck` passou.

  Sem a marcação, o item errado falha: `error TS2353: Object literal may only specify known properties, and 'nome' does not exist in type 'Item'.` Restaurado o projeto, o `rors verify` passou.
