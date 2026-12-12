# 0365. Tipo `json` nos geradores

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0359](0359-coluna-json-no-record.md), [ADR 0044](0044-generate-api.md), [ADR 0074](0074-json-schema-dos-contratos.md), [docs/07 §7.5](../07-cli.md)

## Contexto

O ADR 0359 criou o campo `rors::record::Json<T>` e deixou de fora o tipo `json` nos geradores. O `rors g model … specs:json` respondia que o tipo "ainda não está disponível" e sugeria `text`. Ao gerar à mão um `Resource` com um campo `Json<T>`, apareceu outro problema: o `#[derive(Contract)]` não compilava, porque o `Json<T>` do Record não implementava `TsType`. A API gerada deriva `Contract` em todo `Resource`.

## Decisão

1. **`campo:json` gera um valor JSON qualquer:**
   - o campo é `rors::record::Json<rors::serde_json::Value>`, e a migration chama `t.json("campo")` (`JSONB` no PostgreSQL, `TEXT` no SQLite);
   - o caminho é completo porque o `Json` do prelude é o extrator da web;
   - `:null` vale; `default=` é recusado, como em `binary` e `date`;
   - vale em `model`, `resource`, `migration` (`AddXToY`) e nas factories;
   - o corpo de exemplo dos testes gerados é `{"chave": "valor"}`.
2. **`T` é `serde_json::Value`**, não um tipo da aplicação. O gerador não sabe a forma dos dados; a aplicação troca o `Value` pelo próprio tipo quando quiser.
3. **O `scaffold` recusa `json`** antes de gravar, como já recusa `binary`. Não há um campo de formulário que edite um JSON livre sem um editor próprio. A mensagem aponta o `rors generate resource`.
4. **O `rors g api` aceita o campo `Json<serde_json::Value>` de um Record existente**, nas grafias `Json<Value>`, `Json<serde_json::Value>` e `rors::record::Json<…>`. Outro `T` continua recusado, porque o teste gerado não sabe preenchê-lo.
5. **`Json<T>` implementa `TsType` pelo valor de dentro.** O contrato TypeScript e o JSON Schema são os de `T` (`unknown` e `{}` para `Value`), como o serde escreve o campo.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gerar um struct para o JSON (`specs:json{SpecsData}`) | O gerador não conhece os campos; o struct vazio só adiaria a escolha |
| Um `textarea` com o JSON no scaffold | Cada tecla deixa o JSON inválido no meio da edição; precisa de um editor e de validação próprios |
| Importar `rors::record::Json` no arquivo gerado | Colide com o `Json` do prelude, usado pelas actions do mesmo arquivo |

## Consequências

- **Positivas:**
  - uma coluna JSON sai do gerador, com teste, factory e API;
  - um `Resource` com `Json<T>` deriva `Contract`.
- **Negativas e riscos:**
  - o contrato de um `Json<Value>` é `unknown`: o frontend precisa conferir o valor;
  - o scaffold continua sem o tipo.
- **Migração e compatibilidade:** aditiva. O `json` deixa de ser um tipo "planejado" na lista dos geradores.

## Verificação

- **Testes unitários:**
  - em `crates/rors-cli/src/data/tests.rs`:
    - `fields_map_to_columns_and_rust_types` confere o tipo e a coluna;
    - `field_mistakes_say_how_to_fix_them` confere a recusa do `default=`;
    - `sample_json_covers_every_kind` confere o corpo de exemplo;
    - `scaffold_needs_a_frontend_and_form_friendly_fields` confere a recusa no scaffold;
    - `api_fills_a_json_field_of_a_generated_record_with_an_object`;
  - em `crates/rors-record/src/contract.rs`: `a_json_column_is_described_by_the_value_inside`.
- **Projeto gerado:**
  - um projeto `rors new --preset api` com `rors g resource Gadget name:string specs:json notes:json:null` e depois `rors g api Gadget`;
  - o `cargo test`, o `cargo clippy -D warnings` e o `rors verify` passam nele.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o `rors g api` sem o mapeamento de volta;
  - o tipo Rust sem o caminho completo;
  - o `TsType` com outro tipo.

## Fora deste incremento

- O tipo `json` no scaffold.
- Um `T` da aplicação escolhido no gerador.
