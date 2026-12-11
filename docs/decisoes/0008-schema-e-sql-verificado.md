# 0008. `db/schema.rs` e SQL verificado com `sql!` (M2.6)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0003](0003-fundacao-da-camada-de-dados.md), [ADR 0005](0005-query-builder-e-colunas-tipadas.md), [ADR 0006](0006-associacoes.md), [docs/04](../04-camada-de-dados.md), [docs/09](../09-seguranca.md)

## Contexto

Os níveis 1 e 2 da camada de dados (Records e query builder) estão prontos. Falta o nível 3 do documento 04: SQL livre para relatórios, CTEs e funções de janela, com valores sempre como parâmetros e tabelas e colunas verificadas na compilação, **sem banco ativo no CI**. Hoje o escape hatch é o `sqlx` cru (`Db::as_sqlite`), sem verificação e com um código por dialeto.

A verificação precisa de uma fonte de verdade do schema. As migrations aceitam SQL cru (`m.sql`), então o schema real só é conhecido por introspecção do banco (ADR 0005). Uma macro procedural também não enxerga o resultado de outras macros: ela só pode ler arquivos.

## Decisão

1. **`db/schema.rs` é gerado por introspecção.**
   - `db migrate` e `db rollback` regeneram o arquivo só no ambiente `development`, quando o projeto tem `db/migrations/` (código-fonte presente). Migrar staging ou produção, mesmo a partir de um checkout, nunca sobrescreve o arquivo versionado. A chave `database.dump_schema` (padrão `true`) desliga. As migrations já foram aplicadas quando o arquivo é gravado: uma falha de escrita vira aviso (`RORS-DB-018`), sem mudar o código de saída.
   - `db schema` regenera sob demanda; `db schema --check` compara o arquivo com o banco e falha com `RORS-DB-019` se divergirem (para o CI, depois de `db migrate`).
   - O conteúdo é determinístico: tabelas em ordem alfabética, colunas na ordem do banco, sem data. Ficam de fora a tabela `rors_schema_migrations` e as internas do SQLite.
   - O banco é entrada não confiável: o arquivo é compilado como Rust, então tabelas, colunas e referências fora de `[a-z_][a-z0-9_]*` ficam de fora, com aviso no log. Quem lê o arquivo (`sql!`) recusa qualquer item além do `schema!`. Palavras-chave do Rust (`type`, `ref`) são nomes válidos.
   - Formato, lido pela macro `rors::schema!`:

     ```rust
     // GERADO por `db migrate` a partir do banco (sqlite). Não edite: rode `rors db schema`.
     rors::schema! {
         categories {
             id -> BigInt [primary_key],
             name -> Text [unique],
             parent_id -> BigInt [null, references categories(id)],
         }
     }
     ```

   - Tipos lógicos, os mesmos nos dois dialetos quando o banco permite distinguir: `SmallInt`, `Integer`, `BigInt`, `Float`, `Decimal(p, s)`, `Bool`, `Text`, `Varchar(n)`, `Date`, `Timestamp`, `Uuid`, `Json`, `Binary` e `Other("tipo")` para o que não tiver equivalente. No SQLite, `INTEGER` sem mais informação vira `BigInt` (é o que o SQLite guarda) e os tipos seguem o nome declarado.
   - Modificadores: `primary_key`, `null`, `unique` (índice único de uma coluna) e `references tabela(coluna)`.
2. **`rors::schema! { … }` expande para `pub const SCHEMA: rors::record::Schema`**, uma descrição estática. O projeto inclui o arquivo como módulo (`#[path = "../db/schema.rs"] pub mod schema;`): a sintaxe é conferida pelo compilador, e `SCHEMA.check::<R>()` confere em teste que as colunas de um Record existem.
3. **`sql!("…")` lê `db/schema.rs` do crate que o chama** (`CARGO_MANIFEST_DIR`) e valida na compilação:
   - uma única instrução `SELECT` (com `WITH`), `INSERT`, `UPDATE` ou `DELETE`. DDL vai em migrations; várias instruções são recusadas;
   - as tabelas existem no schema (ou são CTEs da própria consulta);
   - as colunas qualificadas (`p.name`) existem na tabela do apelido, e as não qualificadas existem em alguma tabela da consulta ou são apelidos da projeção. Com subconsultas derivadas ou CTEs, só as qualificadas por tabela do schema são conferidas;
   - `{expressão}` vira parâmetro (`$n` no PostgreSQL, `?` no SQLite), nunca texto; `{{` e `}}` são chaves literais. Em comentários as chaves ficam como estão; dentro de strings e identificadores entre aspas (inclusive `E'…'` e `$$…$$`), `{nome}` é erro (`'%{q}%'` buscaria o texto, não o valor) e `{{nome}}` é o texto literal. A expressão precisa ser um valor de um tipo de campo (`FieldType`, `&str`, `&[u8]`, `Option<&str>`), então não dá para injetar SQL;
   - o tipo do parâmetro é conferido quando ele é comparado a uma coluna (`col = {x}`, `col IN ({a}, {b})`), atribuído (`SET col = {x}`) ou inserido (`INSERT INTO t (col) VALUES ({x})`): `Text` aceita `String`/`&str`, `Integer`/`BigInt` aceitam inteiros e `Id<T>`, e assim por diante; `Option<T>` é aceito onde `T` é;
   - o arquivo entra como dependência da compilação (`include_bytes!`), então mudar o schema recompila as consultas.
   - `sql!(unchecked: "…")` pula a validação de tabelas e colunas, mantendo os parâmetros, a instrução única e a restrição a DML.
   - Apelidos não têm escopo na validação: o mesmo apelido para tabelas diferentes (em CTEs ou subconsultas) e CTEs com o nome de uma tabela deixam de ser conferidos, em vez de serem conferidos contra a tabela errada.
4. **Execução.** `sql!` devolve `rors::record::Sql`, com `fetch_all::<T>`, `fetch_one::<T>` (sem linha, `RORS-DB-012` → `404`), `fetch_optional::<T>`, `fetch_scalar::<T>` (primeira coluna) e `execute` (linhas afetadas), sobre o mesmo [`Executor`] dos Records (`&db`, `&mut tx`). `T` implementa `FromRow`: todo Record implementa, e `#[derive(Row)]` gera para structs de resultado (campos lidos pelo nome da coluna, os mesmos tipos de campo dos Records).
5. **Códigos novos.** Compilação: `RORS-SQL-001` (schema ausente ou ilegível), `RORS-SQL-002` (SQL inválido), `RORS-SQL-003` (instrução não permitida), `RORS-SQL-004` (tabela desconhecida), `RORS-SQL-005` (coluna desconhecida), `RORS-SQL-006` (parâmetro `{}` inválido) e `RORS-SQL-007` (tipo do parâmetro incompatível com a coluna). Execução: `RORS-DB-018` (falha ao gravar `db/schema.rs`) e `RORS-DB-019` (schema divergente).
6. **Fora deste incremento:** validação online (`rors check sql`, que chegou depois, sem cache, pelo [ADR 0068](0068-check-sql.md)), verificação do tipo das colunas do resultado contra o struct na compilação (hoje a leitura falha em execução com `RORS-DB-003`, como nos Records), verificação dos Records no `#[derive(Record)]` contra o schema, `Money`/`Decimal`/`Uuid`/`Json` como tipos de campo e o lint de migrations que usa o schema.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Modo online do `sqlx` (`query!`) | Exige banco ativo ou cache por dialeto no CI; o documento 04 quer verificação offline e o RoRs fala dois dialetos com o mesmo código |
| Gerar o schema reexecutando a DSL das migrations | `m.sql` e `m.irreversible_sql` tornam o resultado desconhecido; a introspecção é a verdade |
| Parser de SQL próprio | Muito código para um subconjunto pior; `sqlparser` (Apache DataFusion) é mantido e usado amplamente |
| Verificar Records no derive contra o schema | Um `generate model` seguido de `cargo test` falharia até alguém rodar `db migrate`; fica para quando o gerador migrar o banco |
| Schema com tipos por dialeto (`Varchar`, `Timestamptz`) | O mesmo código roda nos dois dialetos (testes em SQLite, produção em PostgreSQL); tipos lógicos bastam para validar parâmetros |

## Consequências

- **Positivas:**
  - SQL livre sem concatenação, com o mesmo executor, transações e erros dos Records;
  - erro de tabela, coluna ou tipo de parâmetro aparece no `cargo check`, com o span da consulta e o código `RORS-SQL-*`;
  - o CI não precisa de banco para compilar consultas; `db schema --check` detecta o arquivo desatualizado.
- **Negativas e riscos:**
  - nova dependência de compilação no `rors-macros`: `sqlparser` (sem features padrão, só `std`). Ela não entra no binário da aplicação;
  - o schema reflete o banco de desenvolvimento: quem esquece `db migrate` vê `RORS-SQL-004` na nova tabela, com a instrução de rodá-lo;
  - a verificação de colunas não qualificadas é por consulta, não por escopo: numa subconsulta, uma coluna de outra tabela da mesma consulta passa;
  - no SQLite, `Text`/`Json` e `Integer`/`BigInt` não se distinguem pela introspecção, então a checagem de tipo é mais branda que no PostgreSQL.
- **Migração e compatibilidade:**
  - `DatabaseAdmin` ganha o método `schema`, com implementação padrão que responde "não suportado": implementações externas continuam compilando;
  - projetos existentes ganham `db/schema.rs` no próximo `db migrate`; para usar `sql!` não é preciso incluí-lo como módulo. `rors new` passa a criar o arquivo vazio e o módulo `schema`.
