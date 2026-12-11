# 0076. Enums gravados como texto: `#[derive(DbEnum)]` e o campo `enum{…}`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0004](0004-records-e-changesets.md), [ADR 0007](0007-geradores-de-dados.md), [ADR 0016](0016-contratos-typescript.md), [docs/04](../04-camada-de-dados.md), [docs/07](../07-cli.md#rors-generate-model-product)

## Contexto

O docs/07 prevê o tipo de campo `enum{a,b,c}` nos geradores ("gera enum Rust + tipo no banco"). Até aqui, o gerador recusava o tipo e sugeria `string` validado no changeset: o compilador não conferia os valores, e o TypeScript recebia `string`.

Os tipos de campo de um Record são um conjunto fechado pela trait selada `FieldType` (ADR 0004): o código gerado não tem `#[cfg]` de dialeto, e toda leitura e todo bind ficam no `rors-record`. Um enum do app precisa entrar nesse conjunto sem abrir a trait para qualquer tipo.

## Decisão

1. **`rors::record::DbEnum`** (trait e derive, também no prelude) grava um enum sem dados como texto: cada variante é o seu nome em snake_case (`InReview` → `"in_review"`).
   - O trait tem `VALUES`, `as_str` e `from_db_str`. O derive o implementa e também implementa `FieldType` e `ToParam` pelo caminho oculto `rors::__private::record::enum_field`, que reexporta o selo: o conjunto continua fechado, agora com "enums com `#[derive(DbEnum)]`".
   - O enum vira campo de Record e de changeset (`Option<T>` também) e operando do query builder (`tickets::state.eq(TicketState::InReview)`).
   - Um texto gravado fora da lista é erro de leitura `RORS-DB-003` com `tabela.coluna`, que lista os valores aceitos (nunca o valor lido).
   - O JSON precisa ser igual ao banco: o derive aceita só `#[serde(rename_all = "snake_case")]` no enum e nenhum `rename`/`alias` nas variantes; os outros são erro de compilação. Enums com dados, genéricos e enums vazios também.
2. **A coluna é `string`.** O banco não ganha um tipo `ENUM` nem `CHECK`: acrescentar uma variante não exige migration, e o valor é conferido na entrada (serde) e na leitura (derive).
3. **O gerador aceita `nome:enum{a,b}`** em `model`, `resource` e `scaffold`:
   - Os valores são snake_case, sem repetir, de 1 a 64, e precisam voltar iguais do nome da variante (`item_2` → `Item2` → `item2` é recusado).
   - O enum se chama `<Record><Campo>` (`TicketState`), porque os contratos TypeScript têm nomes globais; fica em `records.rs`, antes do Record, com `Serialize`, `Deserialize`, `DbEnum` e, no scaffold, `Contract` (o TypeScript recebe a união dos valores).
   - `default=<valor>` precisa ser um dos valores. A factory usa a primeira variante; o teste gerado manda o primeiro valor; o formulário do scaffold usa um `<select>`.
   - A fatia reexporta o enum (`pub use records::{…, TicketState}`), e o `rors g api` o relê de `records.rs` para o corpo de exemplo e os imports.
   - Sem aspas, o shell expande `enum{a,b}` em `enuma enumb`; o gerador reconhece esse caso e pede as aspas.
4. **Planejado:** `enum{…}` numa migration de colunas (`rors g migration AddStatusToProducts status:enum{…}`), que hoje é recusado com a dica de escrever o enum à mão; `decimal`, `money`, `uuid` e `json`, que pedem dependências novas.

## Alternativas consideradas

- **Tipo `ENUM` do PostgreSQL ou `CHECK`.** Toda variante nova vira migration (e, no PostgreSQL, `ALTER TYPE … ADD VALUE` fora de transação); o SQLite não tem `ENUM`. O texto conferido na entrada e na leitura cobre o caso comum sem esse custo.
- **Gravar o índice da variante (inteiro).** Reordenar as variantes mudaria o significado dos dados, e o banco fica ilegível em consultas à mão.
- **Abrir a trait `FieldType`.** Qualquer tipo poderia virar campo com uma leitura que o `rors-record` não controla, contra o ADR 0004.
- **Ler `rename_all` e `rename` do serde.** Duas grafias para a mesma variante (JSON e banco) seriam possíveis, e os dados gravados dependeriam de um atributo de serialização; o derive fixa snake_case e recusa o resto.

## Consequências

- O compilador confere os valores nos dois lados: um `match` sobre o enum é exaustivo no Rust, e o TypeScript recebe a união.
- Renomear uma variante muda o texto gravado: exige uma migration de dados (`m.sql(up, down)`).
- O conjunto de tipos do ADR 0004 passa a incluir os enums com `#[derive(DbEnum)]`.
