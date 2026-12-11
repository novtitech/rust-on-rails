# 0368. `rors db lint` confere o tipo da coluna nova do `dual_write`

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0351](0351-lint-do-dual-write.md), [ADR 0350](0350-dual-write-no-expand-contract.md), [ADR 0043](0043-lint-de-migrations.md), [docs/04](../04-camada-de-dados.md)

## Contexto

O [ADR 0351](0351-lint-do-dual-write.md) faz o `rors db lint` acusar um `dual_write` cuja coluna nova nenhuma migration cria. A coluna pode existir com o tipo errado: o campo `stock: i32` grava em `quantity`, criada como `string`. No PostgreSQL, o banco recusa cada escrita. No SQLite, ele converte o valor sem avisar. Um campo `i64` gravado numa coluna `integer` só falha quando um valor passa de 32 bits, talvez meses depois do deploy. O ADR 0351 deixou essa conferência para depois.

## Decisão

1. **Nova regra `dual_write_column_type`.** Ao calcular as colunas do fim das migrations, o lint guarda também o tipo do DSL de cada uma. Uma renomeação mantém o tipo. Para cada `dual_write` cuja coluna nova existe, o lint compara o tipo Rust do campo com o tipo da coluna.
2. **Famílias de tipo.** O tipo do campo, sem `Option<..>`, cai numa família pelo último segmento do caminho:
   - texto (`String`);
   - inteiro de 32 bits (`i32`, `i16`, `u16`…) e de 64 bits (`i64`, `Id`, `<Nome>Id`);
   - ponto flutuante;
   - booleano;
   - data;
   - instante;
   - bytes (`Vec<u8>`);
   - JSON (`Json<..>`).

   Um tipo que o lint não reconhece (newtype próprio, enum, `Decimal`) fica de fora. O lint não sabe como ele é gravado e não acusa um erro falso.
3. **Severidade:**
   - família diferente (`i32` em `string`) é **erro**, porque toda escrita falha ou é convertida;
   - inteiro de 64 bits em coluna `integer` é **aviso**, porque só os valores grandes falham.

   A mensagem cita o campo e o tipo dele, a coluna e o tipo dela, e a correção sugerida é a chamada do DSL com o tipo certo (`t.integer`, `t.bigint`, `t.string`…).
4. **Sem `m.allow(..)`, como o `dual_write_column_missing`.** O aviso não falha o lint; o erro falha o `rors db lint`, a etapa de migrations do `rors verify` e o `rors build`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Exigir o tipo idêntico (`i32` só em `integer`) | `i32` numa coluna `bigint` é seguro, e é o caso comum de quem alarga a coluna no expand |
| Tratar tipos desconhecidos como erro | Newtypes e enums são gravados por `Encode` próprio; o erro seria falso e bloquearia o `verify` |
| Conferir no boot, contra o banco | O mesmo motivo do ADR 0351: o lint acha o problema antes do deploy |

## Consequências

- **Positivas:**
  - a fase "expand" passa a conferir a coluna nova por inteiro: existência e tipo.
- **Negativas e riscos:**
  - o mapa de famílias é uma tabela que acompanha os tipos aceitos pelo `#[derive(Record)]`. Um tipo novo fica de fora até entrar nela.
- **Migração e compatibilidade:**
  - aditiva. Só aparece em Records com `dual_write` cuja coluna tem tipo incompatível.
- **Fora deste incremento:**
  - conferir o tipo de colunas criadas por `m.sql`;
  - o `#[deprecated_column]` da fase "switch" (chegou no ADR 0369).

## Verificação

- **Teste unitário em `crates/rors-record/src/migration/lint.rs`:** `a_dual_write_column_needs_the_type_of_the_field` cobre:
  - o tipo compatível, sem achado;
  - a família diferente, como erro, com a mensagem e a correção;
  - o `i64` em `integer`, como aviso;
  - a renomeação, que mantém o tipo da coluna.
- **Teste de ponta a ponta em `crates/rors/tests/records.rs`:** `db_lint_reports_a_dual_write_whose_new_column_no_migration_creates` acrescenta uma migration que cria `quantity` como `string`. O lint do Record `Bin` (`stock: i32`) acusa um único `dual_write_column_type`, como erro.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o estreitamento tratado como compatível;
  - a renomeação que perde o tipo;
  - a família diferente ignorada;
  - a regra desligada no `Migrator::lint()`.
