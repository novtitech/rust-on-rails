# 0271. `#[serde(flatten)]` nos contratos TypeScript

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0016](0016-contratos-typescript.md), [ADR 0074](0074-json-schema-dos-contratos.md), [ADR 0270](0270-enums-com-dados-nos-contratos.md)

## Contexto

O `#[serde(flatten)]` junta os campos de um tipo aos do objeto de fora. É o jeito de reaproveitar um grupo de campos em várias props, como uma auditoria (`created_by`, `updated_by`) ou um bloco de estoque, sem aninhar o JSON. O `#[derive(Contract)]` recusava o atributo com `RORS-CONTRACT-005`, e o projeto precisava repetir os campos em cada struct.

## Decisão

1. **Uma struct com campos nomeados aceita `#[serde(flatten)]`.** A declaração passa a ser uma interseção dos próprios campos com cada tipo achatado:

   ```ts
   export type AuditedProduct = {
     productName: string;
   } & Audit & Stock;
   ```

   - Sem campo próprio, a declaração é só a interseção: `export type AuditOnly = Audit;`.
   - Sem `flatten`, nada muda: continua `export interface`.
   - O `rename_all` da struct vale para os próprios campos. Os campos achatados saem como o tipo de dentro os escreve, igual ao serde.
2. **O JSON Schema é um `allOf`:** o objeto com os próprios campos e o esquema (em geral `$ref`) de cada tipo achatado.
3. **Ficam recusados, com `RORS-CONTRACT-005` e uma mensagem que diz o motivo:**
   - `flatten` num `Option<T>`: os campos somem quando é `None`, e a interseção diria que sempre existem (aceito no ADR 0296, com uma união);
   - `flatten` num mapa (`HashMap`, `BTreeMap`, `IndexMap`): `{ id: number } & Record<string, string>` é um tipo que nenhum objeto satisfaz no TypeScript;
   - `flatten` com `skip_serializing_if`, pelo mesmo motivo do `Option`;
   - `flatten` numa tupla, num newtype ou num campo de variante de enum.

   Um campo com `flatten` e `skip` é só pulado.
4. **A conferência do tipo é pelo nome** (o último segmento do caminho: `Option`, `HashMap`…). Um apelido (`type Mapa = HashMap<..>`) passa pela conferência. Nesse caso, o `tsc` acusa o tipo impossível no primeiro uso.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `export interface A extends Audit, Stock { .. }` | `extends` exige que o tipo de dentro seja um objeto com nome. Um enum achatado (uma união) não pode ser estendido, e a interseção serve para os dois |
| Copiar os campos do tipo de dentro na declaração | O derive só vê a struct de fora: os campos de `Audit` estão em outro item, e a declaração teria de ser montada em tempo de execução, perdendo a referência ao contrato `Audit` |
| `Partial<T>` para o `Option<T>` achatado | Diria que cada campo pode faltar sozinho. No JSON, ou todos aparecem ou nenhum; o tipo certo é uma união, que fica para quando houver um caso de uso |

## Consequências

- **Positivas:** grupos de campos repetidos viram um contrato só, referenciado nas props que o usam. Mudar a auditoria muda todas as props no TypeScript.
- **Negativas:**
  - A declaração com `flatten` é um `type` em vez de `interface`. Um `interface X extends AuditedProduct` no frontend continua válido, porque a interseção é um objeto.
  - O detector de quebras do `openapi.json` (ADR 0181) não olha dentro de `allOf`.
- **Fora deste incremento:**
  - genéricos (chegaram no ADR 0272);
  - `flatten` num `Option` (chegou no ADR 0296) ou num mapa.

## Verificação

- **Teste em `examples/hello/tests/contracts.rs`:** `flattened_fields_join_the_outer_object` cobre:
  - a declaração com campos próprios e dois tipos achatados, e a declaração sem campo próprio;
  - o JSON do serde (`productName` ao lado de `created_by`, `updated_by` e `quantity`);
  - o `allOf` com os dois `$ref`.
- **Teste em `rors-macros/src/contract.rs`:** `unsupported_shapes_are_compile_errors_with_a_code` confere o caso aceito, o `flatten` com `skip` e as seis recusas, cada uma com o próprio motivo.
- **Provas de falha:** os testes quebram com cada defeito injetado no derive:
  - o campo achatado também como campo comum;
  - o `allOf` sem os tipos achatados;
  - sem a recusa do `Option`;
  - sem a recusa dos mapas;
  - o objeto vazio na declaração sem campo próprio;
  - o atributo `flatten` não reconhecido.
- **Projeto gerado:** num projeto `fullstack`, um `AuditedProduct` com `#[serde(flatten)] audit: Audit` gerou:
  ```ts
  export type AuditedProduct = {
    name: string;
  } & Audit;
  ```
  O `tsc` aceitou o JSON achatado (`{ name: "Café", created_by: "ana" }`). Sem o campo de `Audit`, o objeto falha: `error TS2322: Type '{ name: string; }' is not assignable to type 'AuditedProduct'.` Restaurado o projeto, o `rors verify` passou.
