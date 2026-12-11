# 0359. Coluna JSON como campo de Record

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0004](0004-records-e-changesets.md), [ADR 0003](0003-fundacao-da-camada-de-dados.md), [docs/04 §4.2](../04-camada-de-dados.md)

## Contexto

A DSL de migrations já cria colunas `json` (`t.json("specs")`, `JSONB` no PostgreSQL e `TEXT` no SQLite), mas nenhum campo de Record conseguia ler ou gravar essas colunas. O ADR 0004 deixou o JSON para depois, porque o bind tipado por dialeto exigia a feature `json` do `sqlx`. O mantenedor aprovou essa feature em 2026-12-11. Ela não traz crate nova: o `serde_json` já estava na árvore.

## Decisão

1. **`rors::record::Json<T>` é um tipo de campo** para qualquer `T: Serialize + DeserializeOwned + Send + Sync + 'static`.
   - `Json<serde_json::Value>` guarda um documento livre.
   - `Option<Json<T>>` serve para uma coluna que aceita `NULL`.
   - O tipo implementa `Deref`, `DerefMut` e `From<T>`, e `into_inner()` devolve o valor convertido.
   - Ele se serializa como o próprio `T`.
2. **O valor vai ao banco com o tipo JSON do dialeto** (`sqlx::types::Json`), também o `NULL`.
   - No PostgreSQL, o parâmetro é `jsonb`, e não texto, que a coluna recusaria.
3. **Um `T` que o JSON não representa nem chega ao banco.** Exemplos: um `Serialize` que falha, ou um mapa com chaves que não são texto.
   - A conversão falha em `into_param` e vira `Param::Unencodable`.
   - `fetch_optional`, `fetch_all` e `execute` recusam a consulta antes de enviá-la, com a mensagem "valor JSON não serializável".
   - Nada é gravado em seu lugar.
4. **Um JSON gravado que não corresponde a `T` é erro de leitura** (`RORS-DB-003`, com `tabela.coluna` no contexto), como qualquer divergência de tipo.
5. **As comparações do query builder comparam o documento inteiro.**
   - No PostgreSQL, pela igualdade de `jsonb`.
   - No SQLite, pelo texto gravado.
   - Consultas dentro do documento ficam com o `Sql` escrito à mão.
6. **A feature entra só no `rors-record`** (`features = ["time", "json"]`), e o `serde_json` passa de dependência de desenvolvimento a dependência normal do crate.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só `serde_json::Value` como campo | Empurra a conversão para cada action; o tipo próprio é o caso comum |
| Gravar o JSON como texto nos dois dialetos | O PostgreSQL recusa texto numa coluna `jsonb` sem cast no SQL |
| Gravar `NULL` quando a serialização falha | Perde dado em silêncio; falha aberta |
| Operadores de caminho JSON no query builder (`->`, `@>`) | Cada dialeto tem a sua sintaxe; fica para um incremento próprio |

## Consequências

- **Positivas:**
  - colunas `json` criadas pela DSL passam a ser lidas e gravadas com tipo, nos dois dialetos.
- **Negativas e riscos:**
  - no SQLite, comparar documentos depende do texto gravado: o mesmo JSON escrito com outra ordem de chaves não é igual;
  - `rors::record::Json` tem o mesmo nome do `Json` de resposta do prelude; quem usa os dois no mesmo módulo importa um com o caminho completo.
- **Migração e compatibilidade:**
  - aditiva: `Kind::Json`, `Param::Json` e `Param::Unencodable` são variantes novas de tipos `#[doc(hidden)]`;
  - nenhuma crate nova na árvore (feature `json` do `sqlx`).

## Verificação

- **Teste de integração em `crates/rors/tests/records.rs`:** `a_json_column_round_trips_a_typed_value_and_refuses_what_does_not_fit` roda no SQLite e no PostgreSQL. Ele cobre:
  - a ida e volta de um tipo próprio e de um documento livre;
  - o `NULL` da coluna anulável;
  - a comparação do documento inteiro;
  - a recusa de um valor que o JSON não representa, sem nada gravado;
  - o `RORS-DB-003` de um JSON fora do formato.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - sem a recusa do valor não serializável;
  - com o `NULL` enviado como texto;
  - com o JSON enviado como texto;
  - com a leitura que aceita um JSON fora do formato.

## Fora deste incremento

- O tipo `json` nos geradores (`rors g model`, `rors g resource`) (chegou no [ADR 0365](0365-tipo-json-nos-geradores.md)).
- Operadores de caminho e de contenção no query builder.
