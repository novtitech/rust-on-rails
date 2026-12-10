# 0074. JSON Schema dos contratos (base do OpenAPI 3.1)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0016](0016-contratos-typescript.md), [ADR 0044](0044-generate-api.md), [ADR 0072](0072-paginacao-por-cursor.md), [docs/05](../05-frontend.md), [docs/07](../07-cli.md), [docs/08 §8.4](../08-sistema-web.md#84-apis-rest)

## Contexto

O M5.7 do roadmap (docs/13) prevê OpenAPI 3.1 para as APIs geradas, ao lado da paginação por cursor (ADR 0072) e dos tokens (ADR 0073). Um documento OpenAPI precisa de duas coisas: o esquema de cada tipo trocado pela API e, para cada operação, os tipos de entrada e de saída.

Os tipos já são descritos para o TypeScript pelo `#[derive(Contract)]` (ADR 0016), que lê os mesmos atributos `serde` que decidem o JSON. Escrever os esquemas à mão ou com outro derive duplicaria essa leitura, e os dois lados poderiam divergir.

## Decisão

Esta é a etapa 1 do OpenAPI: o JSON Schema de cada contrato. As operações vêm na etapa 2.

1. **`TsType::json_schema()`** devolve o JSON Schema (dialeto 2020-12, o do OpenAPI 3.1) do tipo. O padrão é `{}` (aceita qualquer valor), para que um `TsType` escrito à mão continue compilando.
   - Os tipos do Rust já têm esquema: inteiros com `format` `int32`/`int64` (e `minimum: 0` sem sinal), `f32`/`f64` como `number` aceitando `null` (o `serde_json` escreve `NaN` como `null`), `String`, `bool`, `Vec`, mapas (`additionalProperties`), tuplas e arrays fixos (`prefixItems`), `Option`, `Box`, `Arc`, `serde_json::Value` (`{}`).
   - `Option<T>` aceita `null`: `"type": [T, "null"]` quando `T` tem um `type` simples; senão `anyOf` com `{"type": "null"}`.
   - Do `rors-record`: `Id` (`int64`), `Timestamp` (`date-time`), `Date` (`date`), `Paginated<T>` e `CursorPage<T>`.
2. **`Contract::schema()`** devolve o esquema completo do tipo nomeado; o `json_schema()` dele é só `{"$ref": "#/components/schemas/<Nome>"}`.
3. **`#[derive(Contract)]`** gera os dois a partir dos mesmos atributos `serde` que montam a declaração TypeScript (`rename`, `rename_all`, `skip`, `transparent`, `skip_serializing_if`); o que o derive já recusa (`flatten`, enums com dados, genéricos) continua sendo erro de compilação (os enums com dados chegaram depois, com `oneOf`, no [ADR 0270](0270-enums-com-dados-nos-contratos.md), e o `flatten`, com `allOf`, no [ADR 0271](0271-flatten-nos-contratos.md); os genéricos, com o esquema inline em cada uso, no [ADR 0272](0272-genericos-nos-contratos.md)).
   - Struct com campos: `object` com `properties` e `required`. Só um campo com `skip_serializing_if` fica fora de `required`, porque pode faltar no JSON; um `Option` sem ele sempre aparece, com `null`.
   - Enum sem dados: `string` com `enum`; enum vazio: `{"not": {}}`.
   - O `///` do tipo e de cada campo vira `description`.
4. **`ContractDef`** ganha o campo `schema: fn() -> Value`, e **`rors_contract::schema::components(defs)`** monta o objeto `components.schemas` com todos os contratos, com o mesmo erro `RORS-CONTRACT-001` do TypeScript para dois tipos com o mesmo nome.
5. Os blocos usados pelo derive (`integer`, `nullable`, `array`, `tuple`, `reference`, `string_enum`, `object`, `Property`, `describe`) ficam em `rors_contract::schema`, também chamado por `rors::__private::contract::schema`.

**Etapa 2:** o documento OpenAPI 3.1 com as operações está no [ADR 0075](0075-documento-openapi.md).

## Alternativas consideradas

- **Crate `schemars`.** Exige outro derive em cada tipo e lê os atributos `serde` por conta própria. O `#[derive(Contract)]` já faz essa leitura, e uma só leitura garante que o TypeScript e o esquema concordem.
- **Gerar o esquema a partir da declaração TypeScript.** O TypeScript não guarda o que o esquema precisa (formatos de inteiro, mínimo zero, `date-time`).
- **`nullable: true` do OpenAPI 3.0.** O 3.1 usa o JSON Schema 2020-12, onde `null` é um tipo.

## Consequências

- Mudança incompatível: `Contract::schema()` é obrigatório e `ContractDef` ganhou um campo. Quem implementa `Contract` ou monta `ContractDef` à mão precisa acrescentá-los; quem usa o derive não muda nada.
- As chaves de cada objeto saem em ordem alfabética (o `serde_json` não guarda a ordem de inserção); o JSON Schema não depende da ordem.
- Um `TsType` escrito à mão sem `json_schema` aparece como `{}` (qualquer valor) até ganhar o seu.
