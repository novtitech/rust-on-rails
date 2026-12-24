# 4. Camada de dados: `rors-record`

## 4.1 O problema

| Ferramenta | Ponto forte | Ponto fraco |
|------------|-------------|-------------|
| **Active Record (Rails)** | Ergonomia incomparável: `Product.where(...).includes(:category)` | Sem tipos, N+1 silencioso, callbacks, conexão global |
| **Diesel** | Query builder verificado em compilação, muito rápido | Curva de aprendizado alta, erros de tipo enormes, async limitado (via `diesel-async`), associações verbosas |
| **SQLx** | SQL puro verificado contra o banco real, async nativo | Sem query builder, sem associações, queries dinâmicas viram concatenação de strings |
| **SeaORM** | Dinâmico, async, boa ergonomia | Menos verificação em compilação, mais alocações |

## 4.2 A solução: três níveis sobre um único núcleo

```mermaid
flowchart TB
    N1["Nível 1: Active Record<br/><code>Product::find(id, &db)</code>"] --> CORE
    N2["Nível 2: Query Builder tipado<br/><code>Product::query().filter(products::price.gt(x))</code>"] --> CORE
    N3["Nível 3: SQL verificado<br/><code>sql!(&quot;SELECT ...&quot;)</code>"] --> CORE
    CORE["Núcleo comum<br/>Executor (&db / &tx) · tipos de coluna · decodificação sem cópia<br/>cache de prepared statements · telemetria · detector de N+1"]
    CORE --> DIALECT{Dialeto}
    DIALECT --> PG[(PostgreSQL<br/>sqlx)]
    DIALECT --> MY[(MySQL / MariaDB<br/>sqlx)]
    DIALECT --> SL[(SQLite<br/>sqlx)]
    DIALECT --> MS[(SQL Server<br/>tiberius)]
```

**Os três níveis compartilham:** os mesmos structs de resultado, as mesmas transações, o mesmo pool, os mesmos spans de telemetria e o mesmo schema (`db/schema.rs`). Dá para combinar níveis na mesma transação sem conversão.

### Fonte de verdade: o schema gerado

Disponível desde o M2.6 ([ADR 0008](decisoes/0008-schema-e-sql-verificado.md)). Depois de cada `rors db migrate` ou `rors db rollback`, o RoRs lê o schema do banco por introspecção e regenera `db/schema.rs`. Esse arquivo é a base da verificação do `sql!` na compilação **sem precisar de um banco ativo no CI** (diferente do modo online do SQLx). Este é o `db/schema.rs` do `examples/hello`:

```rust
// GERADO por `db migrate` a partir do banco (sqlite). Não edite: rode `rors db schema`.
// Lido por `sql!` na compilação; incluído como módulo, define `SCHEMA` (ADR 0008).
rors::schema! {
    categories {
        id -> BigInt [primary_key],
        name -> Text [unique],
        slug -> Text [unique],
        description -> Text [null],
        created_at -> Timestamp,
        updated_at -> Timestamp,
        parent_id -> BigInt [null, references categories(id)],
    }
    // …
}
```

- **Tipos lógicos**, os mesmos nos dois dialetos quando o banco permite distinguir: `SmallInt`, `Integer`, `BigInt`, `Float`, `Decimal(p, s)`, `Bool`, `Text`, `Varchar(n)`, `Date`, `Timestamp`, `Uuid`, `Json`, `Binary` e `Other("tipo")`. No SQLite, `INTEGER` vira `BigInt` e `Text`/`Json` não se distinguem.
- **Modificadores:** `primary_key`, `null`, `unique` (índice único de uma coluna) e `references tabela(coluna)`.
- **Determinístico:** tabelas em ordem alfabética, colunas na ordem do banco, sem data. A tabela `rors_schema_migrations` fica de fora.
- **Quando é gravado:** só no ambiente `development`, com `db/migrations/` presente e `database.dump_schema` ligado (padrão). Migrar staging ou produção nunca sobrescreve o arquivo; uma falha ao gravá-lo vira aviso (`RORS-DB-018`), porque as migrations já foram aplicadas.
- **Nomes seguros:** o arquivo é compilado como Rust, então tabelas, colunas e referências fora de `[a-z_][a-z0-9_]*` (criadas com `m.sql`, por exemplo) ficam de fora, com aviso no log. `rors db schema` regenera sob demanda, e `rors db schema --check` falha com `RORS-DB-019` se o arquivo divergir do banco (use no CI depois de `db migrate`).
- **Como módulo:** `#[path = "../db/schema.rs"] pub mod schema;` (o `rors new` já inclui) define `schema::SCHEMA`. Em testes, `SCHEMA.check::<Category>()` confere que a tabela e as colunas do Record existem.
- As colunas tipadas do query builder continuam vindo do `#[derive(Record)]` ([ADR 0005](decisoes/0005-query-builder-e-colunas-tipadas.md)); conferir os Records contra o schema na compilação está planejado. A chave primária é `Id<T>` sobre `i64`; UUIDv7 como chave fica como opção futura ([ADR 0004](decisoes/0004-records-e-changesets.md)), e como campo existe: `rors::record::Uuid` ([ADR 0417](decisoes/0417-uuid-como-campo-de-record.md)).

## 4.3 Nível 1: Record (ergonomia do Active Record)

### Disponível hoje (M2.2)

Implementado no M2.2 ([ADR 0004](decisoes/0004-records-e-changesets.md)). O exemplo abaixo é a fatia `categories` de `examples/hello`:

```rust
// examples/hello/src/features/categories/records.rs
#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(table = "categories", timestamps)]
pub struct Category {
    pub id: CategoryId,                  // apelido gerado: Id<Category>
    pub name: String,
    pub slug: String,
    pub description: Option<String>,     // coluna que aceita NULL
    pub created_at: Timestamp,           // preenchidos pelo framework com `timestamps`
    pub updated_at: Timestamp,
}

#[derive(Changeset, Debug, Deserialize)]
#[changeset(for = Category, prepare)]
#[serde(deny_unknown_fields)]
pub struct CategoryForm {
    #[validate(not_blank, length(max = 60), custom = has_letters_or_digits)]
    pub name: String,
    #[validate(length(max = 500))]
    #[serde(default)]
    pub description: Option<String>,
    #[serde(skip)]
    #[changeset(errors_on = "name")]     // erros do slug (validação e unicidade) aparecem em `name`
    pub slug: String,
}

impl CategoryForm {
    fn prepare(&mut self) {               // roda antes das validações
        self.name = self.name.trim().to_owned();
        self.slug = slugify(&self.name);  // `crate::shared::slugify`
    }
}

fn has_letters_or_digits(name: &str) -> Result<(), String> { /* ... */ }
```

```rust
// examples/hello/src/features/categories/actions.rs
let category = Category::create(form, &ctx.db()).await?;          // 422 se inválido ou nome repetido
let category = Category::find(id, &ctx.db()).await?;              // 404 se não existe
let page = Category::page(1, 20, &ctx.db()).await?;               // ordem de id; tamanho até 1000
let mut category = Category::find(id, &db).await?;
category.update(form, &db).await?;     // grava só os campos do changeset; `category` vira a linha gravada
category.delete(&db).await?;           // consome o valor
```

- **Gerado pelo `#[derive(Record)]`:** `find`, `find_by`, `all`, `page`, `count`, `create`, `update(&mut self, ...)`, `reload(&mut self, ...)` ([ADR 0280](decisoes/0280-reload.md)), `exists(id, ...)`, `preload(self, ...)` ([ADR 0281](decisoes/0281-exists-e-preload.md)), `delete(self, ...)` e `query`, além do apelido `<Struct>Id`, do módulo de colunas tipadas (§4.4) e, para cada associação, do método de navegação e do descritor (§4.7). `#[record(table = "...")]` e o campo `id` são obrigatórios. Os métodos são inerentes, então esses nomes ficam reservados no struct.
- **Listagem:** `all` lê a tabela inteira; use-o só em tabelas pequenas e que o cliente não consiga fazer crescer. Para o resto, `page(número, tamanho)` (ordem de `id`, tamanho entre 1 e `MAX_PAGE_SIZE` = 1000).
- **Executor explícito:** `&db`, `&ctx.db()` ou `&mut tx`. A mesma chamada funciona dentro de uma transação.
- **Existe?** `Post::exists(id, &db).await?` devolve `bool` sem ler as colunas; a linha marcada por soft delete não existe ([ADR 0281](decisoes/0281-exists-e-preload.md)).
- **Reler:** `record.reload(&db).await?` troca o Record pela linha gravada agora, depois de um `update_all`, de um job ou de um `sql!`. É o `find` pela chave, com o soft delete; se a linha não existir mais, dá `RORS-DB-012` e o Record não muda ([ADR 0280](decisoes/0280-reload.md)).
- **Tipos de campo:** `bool`, `i16`, `i32`, `i64`, `f32`, `f64`, `String`, `Vec<u8>`, `Timestamp`, `Date`, `rors::record::Uuid` (coluna `uuid`; [ADR 0417](decisoes/0417-uuid-como-campo-de-record.md)), `Id<T>`, `rors::record::Json<T>` (coluna `json`; [ADR 0359](decisoes/0359-coluna-json-no-record.md); no contrato TypeScript e no JSON Schema, vale o de `T`, e os geradores o criam com `campo:json`, [ADR 0365](decisoes/0365-tipo-json-nos-geradores.md)), enums com `#[derive(DbEnum)]` e `Option<T>` deles. Em `Json<T>`, o valor é convertido com `serde`: um `T` que o JSON não representa recusa a consulta antes de ela chegar ao banco, um JSON gravado fora do formato de `T` é `RORS-DB-003`, e as comparações do query builder comparam o documento inteiro (igualdade de `jsonb` no PostgreSQL, o texto gravado no SQLite). O tipo precisa corresponder ao da coluna (`integer` → `i32`, `big_integer`/`references` → `i64` ou `Id<T>`, `float` → `f64`); divergência é `RORS-DB-003` com `tabela.coluna` na mensagem. `Timestamp` (UTC, microssegundos, RFC 3339 no JSON) e `Date` (`AAAA-MM-DD`) são tipos do RoRs, entre os anos 0000 e 9999; valores fora disso são recusados na leitura (`400`/`422` na entrada, `RORS-DB-003` vindo do banco). `Uuid` também: `Uuid::now_v7()` gera um valor ordenado pelo tempo, o texto é a forma canônica com hífens (a entrada só aceita `8-4-4-4-12`), e a coluna é `UUID` no PostgreSQL e os 16 bytes num `BLOB` no SQLite, na ordem do valor. É o identificador público que não revela a quantidade de linhas, como `t.uuid("public_id").unique()` com `find_by(tabela::public_id.eq(id))`; a chave primária continua `Id<T>`.
- **Enums ([ADR 0076](decisoes/0076-enums-gravados-como-texto.md)):** `#[derive(DbEnum)]` grava um enum sem dados como texto numa coluna `string`, cada variante com o seu nome em snake_case (`InReview` → `"in_review"`). Use também `#[serde(rename_all = "snake_case")]`, para o JSON ser igual ao banco (o derive recusa outros `rename`). Um valor gravado fora da lista é `RORS-DB-003`.

  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, DbEnum)]
  #[serde(rename_all = "snake_case")]
  pub enum TicketState {
      Open,
      InReview,
      Closed,
  }
  // campo `pub state: TicketState` no Record e no changeset; `tickets::state.eq(TicketState::InReview)`
  ```
- **Changesets:** lista branca dos campos gravados. Os campos precisam existir no Record com o mesmo tipo, o que é conferido na compilação; `#[changeset(skip)]` marca campos que não são colunas. Validações: `not_blank`, `email` (formato ASCII da RFC 5321; domínio internacionalizado na forma `xn--`), `length(min, max)` (em caracteres), `range(min, max)` e `custom = função`. Em `Option<T>`, valem só para `Some`. `changeset.validate()` roda sem banco. `prepare` só roda com a flag no atributo (`#[changeset(for = X, prepare)]`).
- **Erros automáticos com `?`:** `RORS-DB-012` vira `404`, sem o nome da tabela na resposta. Validação e violação de unicidade viram `422` (`RORS-VAL-001`) com os erros por campo ("já está em uso"). Referência a um registro inexistente vira `422` com "não existe" no PostgreSQL, que informa a coluna. Só colunas gravadas pelo changeset (ou apontadas por `errors_on`) viram erro de campo; nos demais casos, a unicidade vira `409` (`RORS-DB-013`) e a chave estrangeira (inclusive excluir um registro ainda referenciado) vira `409` (`RORS-DB-014`). A leitura da coluna não depende do idioma do servidor.
- **Enumeração:** "já está em uso" revela que o valor existe. Em cadastro e recuperação de senha, trate o erro na action (`match` em `DbError`) e responda igual nos dois casos; o módulo de autenticação fará isso por padrão.

As associações (`belongs_to`, `has_one`, `has_many`) estão disponíveis desde o M2.4 (§4.7). Ainda não disponível: `Money` e múltiplos bancos. Esses atributos dão erro de compilação que diz que ainda não estão disponíveis.

- **Soft delete** ([ADR 0148](decisoes/0148-soft-delete.md)): `#[record(soft_delete)]` exige o campo `deleted_at: Option<Timestamp>` (na migration, `t.timestamp("deleted_at").nullable()`). `delete` e `delete_all` marcam `deleted_at` em vez de apagar, e as linhas marcadas somem de `find`, `all`, `page`, `count`, do query builder e das associações (navegação, `with`, `join_load`, `has`, `exists`, e no `through` a junção e o alvo). `Book::query().with_deleted()` inclui as apagadas e `.only_deleted()` traz só elas; `book.restore(&db)` desfaz, `book.hard_delete(&db)` e `query.hard_delete_all(&db)` apagam de verdade. Índices únicos continuam valendo para as linhas apagadas, e um `belongs_to` cujo alvo foi apagado se comporta como alvo ausente (`RORS-DB-012`). SQL escrito com `sql!` não recebe o filtro.

  ```rust
  #[derive(Record, Debug, Clone)]
  #[record(table = "books", soft_delete, belongs_to(Shelf))]
  pub struct Book {
      pub id: BookId,
      pub shelf_id: ShelfId,
      pub title: String,
      pub deleted_at: Option<Timestamp>,
  }

  book.clone().delete(&db).await?;                                // UPDATE … SET deleted_at
  let lixeira = Book::query().only_deleted().all(&db).await?;
  let book = lixeira[0].clone().restore(&db).await?;
  ```

- **Auditoria** ([ADR 0348](decisoes/0348-auditoria-de-records.md)): com `#[record(audited)]`, `create`, `update`, `delete`, `hard_delete` e `restore` gravam uma linha em `rors_audits` na mesma transação da mudança, com a tabela, a chave, a ação, os nomes das colunas gravadas e o ator. Os valores não são gravados: a trilha não guarda senhas nem dados pessoais. A tabela vem de `rors::record::create_audits_table(m)` numa migration. O ator é o de `audit::with_actor("user:42", futuro)` em volta da mudança; sem ele, o `subject` de quem está logado na sessão da requisição ([ADR 0352](decisoes/0352-ator-da-auditoria-pela-sessao.md)), também depois de um `login` na mesma action; fora dos dois, nulo. Até 256 bytes, o limite do `subject` (`RORS-DB-042`). Com o pool, a operação abre a sua própria transação; com `&mut tx`, usa a do chamador. Se a linha da auditoria não for gravada, a mudança também não vale (`RORS-DB-043`). `audit::trail::<Memo>(id, &db)` devolve a trilha da linha. As operações em massa (`insert_all`, `update_all`, `delete_all`, `hard_delete_all`) gravam uma linha por linha tocada, com as chaves do `RETURNING`, e a escrita aninhada grava a linha do Record de fora e as de dentro ([ADR 0349](decisoes/0349-auditoria-das-operacoes-em-massa.md)). O `upsert` grava `create` ou `update`, conforme incluiu ou alterou a linha ([ADR 0353](decisoes/0353-auditoria-do-upsert.md)). O `sql!` não é auditado.

  ```rust
  #[derive(Record, Debug, Clone, PartialEq)]
  #[record(table = "memos", soft_delete, audited)]
  pub struct Memo {
      pub id: MemoId,
      pub title: String,
      pub body: String,
      pub deleted_at: Option<Timestamp>,
  }

  let memo = audit::with_actor("user:7", Memo::create(NewMemo { title: "Ata".into(), body: "texto".into() }, &db)).await?;
  let trail = audit::trail::<Memo>(memo.id, &db).await?;  // [Create, colunas ["title", "body"], ator "user:7"]
  ```

### Design completo (planejado)

```rust
#[derive(Record, Debug, Clone, Serialize, Contract)]
#[record(
    table = "products",
    belongs_to(Category),
    has_many(Review),
    has_many(Tag, through = ProductTag),     // §4.7, ADR 0081
    timestamps,
    audited,
)]
pub struct Product {
    pub id: ProductId,             // newtype gerado: Id<Product>. Impossível misturar com OrderId
    pub name: String,
    pub slug: String,
    pub price: Money,              // rust_decimal + moeda
    pub stock: i32,
    pub published: bool,
    pub category_id: CategoryId,   // associação: método `p.category(&db)`, não campo (§4.7)
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
```

```rust
let p = Product::find(id, &db).await?;                       // Result<Product>, NotFound → 404 automático
let p = Product::find_by(products::slug.eq("camiseta"), &db).await?;
let all = Product::all(&db).await?;
let mut p = Product::create(form, &mut tx).await?;           // form: changeset validado
p.update(StockChange { stock: p.stock - 1 }, &mut tx).await?; // update parcial: outro changeset (ADR 0004)
p.delete(&mut tx).await?;                                    // soft delete se #[record(soft_delete)] (disponível, ADR 0148)
let n = Product::count(&db).await?;
```

**Decisões de design:**

1. **O executor é sempre explícito** (`&db`, `&tx`, `ctx.db().reader()`). Não existe conexão global, então transações e testes são triviais e não há surpresa de "qual conexão estou usando".
2. **Associações não carregam sozinhas.** A associação é um método, não um campo: `p.category(&db).await?` vai ao banco com `await` visível, e `.with(products::category)` carrega para a lista inteira com o tipo provando o carregamento (§4.7 a §4.9, [ADR 0006](decisoes/0006-associacoes.md)).
3. **Não há callbacks.** Normalização e valores derivados ficam nos **changesets**. Efeitos colaterais ficam em **eventos** e **jobs**.

### Changesets (inspirados no Ecto)

`prepare` é um método `fn prepare(&mut self)` do próprio changeset, e essa é a forma definitiva ([ADR 0004](decisoes/0004-records-e-changesets.md)): colunas derivadas são campos `#[serde(skip)]` preenchidos nele. `Money` e as validações que consultam o banco estão planejados para depois do M2.6.

```rust
#[derive(Changeset, Deserialize, Contract)]
#[changeset(for = Product, prepare)]
pub struct ProductForm {
    #[validate(length(min = 3, max = 120))]
    pub name: String,
    #[validate(range(min = 0))]
    pub price: Money,
    #[validate(range(min = 0))]
    pub stock: i32,
    pub category_id: CategoryId,
    #[serde(skip)]
    #[changeset(errors_on = "name")]
    pub slug: String,
}

impl ProductForm {
    // Transformações determinísticas: substituem before_validation / before_save
    fn prepare(&mut self) {
        self.slug = slugify(&self.name);
    }
}
```

Validações que dependem do banco (`unique`, `exists`) são declaradas no changeset e executadas na mesma transação. Violação de constraint do banco é traduzida para o erro de validação correspondente, o que evita race conditions.

### Escopos

Um escopo é uma função que recebe e devolve `QueryOf<Self>` (§4.4). Com `#[scopes]` no `impl` do Record ([ADR 0079](decisoes/0079-escopos-encadeaveis.md)), cada escopo vira também um método de `QueryOf<Record>`, pela trait `<Record>Scopes` gerada ao lado. O exemplo vem de `crates/rors/tests/records.rs`:

```rust
#[scopes]
impl Ticket {
    pub fn in_state(q: QueryOf<Self>, state: TicketState) -> QueryOf<Self> {
        q.filter(tickets::state.eq(state))
    }

    pub fn never_reopened(q: QueryOf<Self>) -> QueryOf<Self> {
        q.filter(tickets::previous.is_null())
    }
}

let found = Ticket::query().in_state(TicketState::Open).never_reopened().all(&db).await?;
```

- Fora do módulo do Record, importe a trait (`use crate::features::support::TicketScopes;`), como qualquer trait de extensão. Ela está no mesmo módulo do `impl`, então a fatia a reexporta no `mod.rs` junto com o Record.
- As funções continuam chamáveis como antes (`Ticket::in_state(Ticket::query(), ..)`), e as que não recebem `QueryOf<Self>` ficam como estão.
- Uma função que recebe `QueryOf<Self>` e devolve outra coisa, ou é `async`, é erro de compilação: o escopo só monta a consulta, quem executa é `all`, `first`, `count` ou `paginate`.
- Filtros prontos para reaproveitar em vários escopos continuam sendo funções que devolvem `Expr<Self>`.

## 4.4 Nível 2: Query Builder tipado (segurança do Diesel)

### Disponível hoje (M2.3)

Implementado no M2.3 ([ADR 0005](decisoes/0005-query-builder-e-colunas-tipadas.md)). O `#[derive(Record)]` gera, ao lado do struct, um módulo com o nome da tabela e uma coluna tipada por campo (`categories::name: TypedColumn<Category, String>`). O exemplo é a fatia `categories` de `examples/hello`:

```rust
// examples/hello/src/features/categories/actions.rs
let mut query = Category::query().order(categories::name.asc());
if let Some(term) = params.q.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
    query = query.filter(categories::name.icontains(term));   // filtro dinâmico, mesmo tipo
}
let page = query.paginate(params.page.unwrap_or(1), per_page, &ctx.db()).await?;   // Paginated<Category>

let category = Category::find_by(categories::slug.eq(&slug), &ctx.db()).await?;    // 404 se nada casar
```

| Recurso | Sintaxe |
|---------|---------|
| Comparação | `col.eq(v)`, `ne`, `gt`, `ge`, `lt`, `le`, `between(min, max)` |
| Lista | `col.eq_any(valores)` (vazia é falsa; acima do limite do banco, `RORS-DB-015`) |
| Subconsulta | `col.in_query(Outra::query().filter(..), outras::coluna)`: `IN (SELECT …)` com os filtros da outra consulta, colunas do mesmo tipo; `NULL` nunca está no conjunto ([ADR 0094](decisoes/0094-in-query.md)) |
| `NULL` | `col.is_null()`, `col.is_not_null()` (só em colunas `Option<T>`) |
| Texto | `col.contains(t)`, `col.starts_with(t)`, `col.icontains(t)` (sem curingas; `%` e `_` são literais) |
| Combinação | `a.and(b)`, `a.or(b)`, `a.not()`; `.filter(..)` repetido soma com `AND` |
| Ordem | `.order(col.asc())`, `.order(col.desc())`, ou vários numa tupla, `.order((a.desc(), b.asc()))`, também no join com as duas tabelas ([ADR 0290](decisoes/0290-ordem-por-tupla.md)) e depois do `select`, com agregações ([ADR 0291](decisoes/0291-tupla-na-ordem-depois-do-select.md)), e na janela, `order_by((..))` ([ADR 0292](decisoes/0292-tupla-na-ordem-da-janela.md)); o `id` sempre desempata; `NULL` por último em `asc` e primeiro em `desc`, nos dois bancos |
| Execução | `.all`, `.first` (`Option`), `.count`, `.exists`, `.limit(n)`, `.offset(n)` |
| Projeção | `.select(col)` → `Vec<T>` e `.select((a, b))` (até 4) → `Vec<(A, B)>`, no tipo das colunas, com `.all` e `.first`; filtros, ordem e limites valem ([ADR 0090](decisoes/0090-projecoes-tipadas.md)) |
| Agrupamento | `.select((col, count_star(), count(c), count_distinct(c), sum(c), avg(c), min(c), max(c))).group_by(col)` → uma linha por grupo, em ordem do grupo; coluna solta fora do grupo (na projeção ou na ordem) é `RORS-DB-031` ([ADR 0091](decisoes/0091-group-by.md)); `.having(count_star().gt(10))` filtra os grupos (`eq`, `ne`, `gt`, `ge`, `lt`, `le`, somadas com `AND`) ([ADR 0092](decisoes/0092-having.md)), e `and`, `or` e `not` combinam as condições, cada combinação entre parênteses e com o limite de profundidade dos filtros (`RORS-DB-017`) ([ADR 0279](decisoes/0279-or-e-not-no-having.md)); `.order(count_star().desc())` depois do `select` ordena pela agregação, e `.order(col.asc())` ali também aceita colunas, na sequência das chamadas e depois da ordem pedida antes do `select`; ordem por agregação sem grupo nem agregação na projeção é `RORS-DB-031` ([ADR 0278](decisoes/0278-ordem-por-agregacao.md)) |
| Janela | `.select((col, row_number().over(partition_by(col).order(col.desc())), count_star().over(partition_by(col))))`, com `rank()`, `dense_rank()` e qualquer agregação com `.over(..)` (`order_by(col)` para uma janela sem partição) → `i64` nas funções de posição e o tipo da agregação nas demais; as linhas não são agrupadas, e o `row_number` desempata pelo `id`; janela com agregação comum, `group_by` ou `having` é recusada (`RORS-DB-031`) ([ADR 0108](decisoes/0108-funcoes-de-janela.md)) |
| Agregação | `.count_distinct(col, &db)` (`i64`, sem `NULL`; [ADR 0093](decisoes/0093-count-distinct.md)), `.sum(col, &db)` (`i64` em colunas inteiras, `f64` nas fracionárias), `.avg(col, &db)` (`f64`), `.min(col, &db)` e `.max(col, &db)` (no tipo da coluna); `None` sem linhas, `NULL` ignorado; os filtros valem, ordem e limite não ([ADR 0086](decisoes/0086-agregacoes-simples.md)) |
| Alteração em massa | `.update_all([col.set(v), col.increment(n), col.decrement(n)], &db)` num só `UPDATE`, devolve as linhas alteradas; sem filtro, `RORS-DB-028`; `.update_all_rows` (a tabela inteira, explícito); sem atribuições, coluna repetida ou `id`, `RORS-DB-029` ([ADR 0085](decisoes/0085-update-all.md)) |
| Exclusão | `.delete_all` (devolve as linhas apagadas; sem filtro, `RORS-DB-016`), `.delete_all_rows` (a tabela inteira, explícito) |
| Paginação | `.paginate(página, tamanho)` → `Paginated<T>`: `{"items", "page", "per_page", "total", "total_pages"}`, tamanho entre 1 e 1000; `Paginated::new` monta o mesmo envelope fora do banco |
| Paginação por cursor | `.cursor_page(after, tamanho)` → `CursorPage<T>`: `{"items", "limit", "next_cursor"}`, na ordem do `id`, sem total nem `OFFSET` ([ADR 0072](decisoes/0072-paginacao-por-cursor.md)); cursor inválido é `422` (`RORS-DB-026`), e uma consulta com `order` é recusada (`RORS-DB-027`) |
| Cursor por outra coluna | `.cursor_page_by(products::created_at, Sort::Desc, after, tamanho)` → `CursorPage<T>`, na ordem da coluna e, no empate, do `id` ([ADR 0105](decisoes/0105-cursor-por-outra-coluna.md)); a coluna é de texto, inteiro, `Timestamp`, `Date` ou `Id`, sem `Option`, e o cursor leva a coluna, a direção, o valor dela e o `id` da última linha (`created_at.d.<valor>_<id>`); cursor inválido ou de outra coluna ou direção é `422` (`RORS-DB-026`, [ADR 0193](decisoes/0193-ordenacao-e-paginacao-na-query-tipada.md)), e uma consulta com `order` é recusada (`RORS-DB-036`) |
| Ordem decidida na requisição | `products::name.by(sort)`, com `sort` um `Sort::Asc` ou `Sort::Desc` (o mesmo que `.asc()`/`.desc()`), para a ordenação do cliente lida pelo extrator `Sorting` ([ADR 0179](decisoes/0179-ordenacao-pedida-pelo-cliente.md)) |
| Inclusão em massa | `Record::insert_all(changesets, &db)` → `Vec<Record>` na ordem dada: valida todos antes (erros por posição, `"2.email"`), um `INSERT` por lote de até 1000 linhas e, com o pool, numa transação própria (tudo ou nada) ([ADR 0089](decisoes/0089-insert-all.md)) |
| Upsert | `Record::upsert(changeset).on_conflict(col ou (a, b)).save(&db)`, com `.update(col ou (a, b))` opcional: `INSERT … ON CONFLICT … DO UPDATE` num só comando, com o changeset validado; `RORS-DB-030` para chave ausente ou fora do changeset ([ADR 0088](decisoes/0088-upsert.md)) |
| Lotes | `.batches(tamanho)` → `Batches<T>`; `while let Some(lote) = lotes.next(&db).await? { … }` percorre na ordem do `id`, sem `OFFSET`, até `tamanho` linhas por consulta (entre 1 e 1000); ordem e limite da consulta não contam ([ADR 0087](decisoes/0087-lotes.md)) |
| Busca única | `Record::find_by(expr, &db)` → o Record ou `404` (`RORS-DB-012`); `query().filter(..).first(..)` para `Option` |
| Trava | `.for_update()` trava as linhas lidas até o fim da transação; `.skip_locked()` pula as que outra transação travou. Só com `&mut tx` (no pool, `RORS-DB-032`); `FOR UPDATE [SKIP LOCKED]` no PostgreSQL; o SQLite serializa as escritas no banco inteiro e omite a cláusula ([ADR 0097](decisoes/0097-for-update.md)) |
| Plano | `.explain(&db)` → `String`: o plano que o banco escolheria para o `all`, sem executar (`EXPLAIN QUERY PLAN` no SQLite, `EXPLAIN` no PostgreSQL); o texto é do banco, para ler em desenvolvimento ([ADR 0096](decisoes/0096-explain.md)). `.explain_analyze(&db)` **executa** a consulta e mostra o que aconteceu: `EXPLAIN ANALYZE` no PostgreSQL, com tempo e linhas reais de cada passo; no SQLite, o plano seguido de `execução: <n> linhas em <t> ms` ([ADR 0161](decisoes/0161-explain-analyze.md)) |

- **Tipos verificados na compilação:** o operando tem o tipo da coluna (`&str` vale em colunas de texto; referências, como `eq_any(&ids)`, também). Numa coluna `Option<T>`, `eq` recebe `T`, e `= NULL` não compila. Uma condição de `Product` não entra numa consulta de `Category`.
- **`QueryOf<R>`:** é o tipo da consulta (no prelude). Um escopo é uma função `fn publicados() -> QueryOf<Self>`. O nome evita conflito com o extrator `Query`.
- **Limites:** `or` e `filter` em laço não aumentam a profundidade da condição; alternar `and`, `or` e `not` aumenta, e acima de 32 níveis a consulta falha com `RORS-DB-017`. `limit(n)` não tem teto: para valores vindos do cliente, use `paginate`.
- **Mesmo comportamento nos dois bancos:** `contains` e `starts_with` diferenciam maiúsculas no SQLite e no PostgreSQL. `icontains` compara em minúsculas; no SQLite, só para letras ASCII. Essas buscas não usam índice. No SQLite, `Timestamp` e o `DEFAULT` de `t.timestamps()` são gravados com largura fixa, para comparar em ordem cronológica.
- **Módulo de colunas:** o nome é o da tabela. Para dois Records da mesma tabela no mesmo módulo, use `#[record(columns = "outro_nome")]`. Os tipos dos campos são resolvidos com `use super::*`, então escreva-os importados ou com caminho absoluto.
- **Duas consultas no `paginate`:** total e página. Numa transação (`&mut tx`), os dois ficam consistentes.
- **Upsert:** a chave de `on_conflict` precisa ser um índice único (ou a chave primária) com todas as colunas gravadas pelo changeset; sem índice, o banco recusa (`RORS-DB-003`). Na alteração, mudam os campos do changeset fora da chave (ou só os de `.update(..)`) e o `updated_at`; o `created_at` fica. Outra coluna única violada é `422`, como no `create`.

```rust
// crates/rors/tests/records.rs
let second = Author::upsert(again).on_conflict(authors::email).save(&db).await.unwrap();
let p1 = Post::upsert(post()).on_conflict((posts::author_id, posts::title)).save(&db).await.unwrap();
```
- **Projeções:** `select` lê só as colunas pedidas, sem montar o Record: listas para um `<select>`, exportações e chaves para outra consulta. Uma coluna de outro Record não compila.

```rust
// crates/rors/tests/records.rs
let rows: Vec<(AuthorId, Option<i32>, f64)> = Author::query()
    .order(authors::score.desc())
    .limit(2)
    .offset(1)
    .select((authors::id, authors::age, authors::score))
    .all(&db)
    .await
    .unwrap();
```
- **Agrupamento:** as funções `count_star`, `sum`, `avg`, `min` e `max` ficam em `rors::record` (fora do prelude) e entram na tupla do `select` ao lado das colunas. O SQLite aceitaria uma coluna solta fora do `GROUP BY` e devolveria um valor qualquer do grupo; o PostgreSQL recusaria. Para valer o mesmo nos dois, o RoRs recusa antes (`RORS-DB-031`).

```rust
// crates/rors/tests/records.rs
use rors::record::{avg, count_star, sum};
let by_active: Vec<(bool, i64, Option<i64>, Option<f64>)> = Author::query()
    .order(authors::active.desc())
    .select((authors::active, count_star(), sum(authors::age), avg(authors::score)))
    .group_by(authors::active)
    .all(&db)
    .await
    .unwrap();
```
- **Agregações tipadas:** `sum` e `avg` só existem em colunas numéricas (trait `Numeric`); `min` e `max` em números, texto, `Timestamp`, `Date` e `Id<T>` (trait `Ordered`), não em `bool` nem bytes. A soma de inteiros vira `i64` nos dois bancos (`CAST(SUM(..) AS BIGINT)`); no PostgreSQL, uma soma acima de `i64` é erro (`RORS-DB-003`), não um valor truncado.
- **`update_all` não passa pelo changeset:** sem validações, sem `prepare` e sem tocar `updated_at` (inclua `col.set(Timestamp::now())` se quiser). `set` recebe o tipo da coluna (numa `Option<T>`, `None` grava `NULL`); `increment` e `decrement` só existem em colunas numéricas e somam no próprio SQL (`"views" = "views" + ?`), então incrementos concorrentes não se perdem. Uma restrição violada é `409` (`RORS-DB-013`/`014`), e nada muda.

```rust
// crates/rors/tests/records.rs
let changed = Author::query()
    .filter(authors::active.eq(true))
    .update_all(
        [authors::score.increment(1.5), authors::age.increment(1), authors::bio.set(Some("ativo".to_owned()))],
        &db,
    )
    .await
    .unwrap();
```

**Join** ([ADR 0155](decisoes/0155-join-tipado.md)): `query.join(posts::author)` junta cada Record ao alvo de um `belongs_to` com `INNER JOIN` e devolve um `Joined<Post, Author>`. Depois dele, `filter`, `order` e `select` aceitam colunas das duas tabelas:

```rust
// crates/rors/tests/records.rs
let rows = Post::query()
    .filter(posts::title.ne("SQL"))
    .join(posts::author)
    .filter(authors::name.contains("Souza"))
    .order(authors::name.desc())
    .order(posts::title.asc())
    .select((posts::title, authors::name))      // Vec<(String, String)>
    .all(&db)
    .await
    .unwrap();
```

- Sem `select`, o `all` devolve os pares `(Post, Author)`. Também há `first`, `count`, `limit` e `offset`. A ordem termina no `id` da tabela da consulta.
- **Por `has_many`** ([ADR 0282](decisoes/0282-join-por-has-many.md)): `Author::query().join(authors::posts)` dá um par `(Author, Post)` por post, com tudo o que vale no join por `belongs_to`. Autores sem posts ficam de fora. O `scope` da associação filtra as linhas ligadas (`join(authors::drafts)`), o `order` dela não vale, e o `id` da ligada desempata depois do da consulta.
- **Por `has_one`** ([ADR 0287](decisoes/0287-join-por-has-one.md)): `Author::query().join(authors::latest_post)` dá um par por autor, com a linha que a associação escolhe: a primeira no `order` e no `scope` dela, a mesma do `with` e do `join_load`. Autores sem a linha ficam de fora. Um filtro na tabela ligada vale depois da escolha: `.filter(posts::title.ne("Tokio"))` tira o autor cuja linha é `Tokio`, sem trocar pela seguinte; para escolher entre as que passam, o filtro vai no `scope` da associação.
- **Por `many_to_many`** ([ADR 0288](decisoes/0288-join-por-many-to-many.md)): `Reader::query().join(readers::wishlist)` dá um par por alvo ligado na tabela de junção, com `"j"."id" IN (SELECT <alvo> FROM <junção> WHERE <fk> = "p"."id")`. Cada alvo entra uma vez, mesmo com a ligação repetida; quem não tem alvo fica de fora, e o `id` do alvo desempata. As colunas da junção não entram no `select` nem no `filter`.
- **Por `has_many(.., through = ..)`** ([ADR 0289](decisoes/0289-join-por-has-many-through.md)): `Reader::query().join(readers::books)` funciona como o `many_to_many`, pelo Record de junção (`Loan`). Uma linha de junção apagada por soft delete não liga mais, e o mesmo alvo com várias linhas de junção entra uma vez.
- Cada lado vira uma subconsulta com os próprios filtros e o soft delete, então os nomes das colunas nunca ficam ambíguos. A ordem, o `limit` e o `offset` pedidos antes do `join` passam para ele.
- Records sem alvo ficam de fora: chave nula, ou alvo apagado por soft delete. Para mantê-los, com o alvo opcional, use o `join_load` (§4.9).
- O lado de cada item sai do tipo do Record dele. Num join da tabela com ela mesma (`nodes::parent`), o compilador não tem como saber, e o lado vem explícito: `.filter::<OnJoined>(..)`, `.order::<OnBase>(..)` e `.select::<(OnBase, OnJoined), _>(..)`.
- A projeção aceita colunas e agregações, em tuplas de até 4.
- `sum`, `avg`, `min`, `max` e `count_distinct` aceitam uma coluna de qualquer das duas tabelas, uma linha por par: `joined.sum(authors::age, &db)` soma a idade de um autor uma vez por post dele. Ordem, limite e deslocamento não contam, como no `count` ([ADR 0274](decisoes/0274-agregacoes-no-join.md)).
- `paginate(page, per_page, &db)` no join e na projeção devolve o `Paginated` de sempre, com o total dos pares filtrados e o tamanho entre 1 e `MAX_PAGE_SIZE` ([ADR 0275](decisoes/0275-paginate-no-join.md)).
- A projeção aceita agregações (`count_star`, `count`, `count_distinct`, `sum`, `avg`, `min`, `max`) sobre colunas de qualquer das duas tabelas, e `group_by` agrupa por uma coluna ou tupla delas, com as regras do `group_by` sem join (`RORS-DB-031`; [ADR 0276](decisoes/0276-group-by-no-join.md)). O `count_star` recebe o lado no tipo, `count_star::<Post>()`. O `paginate` agrupado conta os grupos:

  ```rust
  // crates/rors/tests/records.rs
  let rows = Post::query()
      .join(posts::author)
      .select((authors::name, count_star::<Post>(), max(posts::title)))
      .group_by(authors::name)                     // Vec<(String, i64, Option<String>)>
      .all(&db)
      .await
      .unwrap();
  ```
- `having(condição)` filtra os grupos por uma agregação de qualquer das duas tabelas, com o mesmo `Having` do `having` sem join (`sum(authors::age).ge(30)`), somando com `AND` às anteriores ([ADR 0277](decisoes/0277-having-no-join.md)). Com `or` e `not` ([ADR 0279](decisoes/0279-or-e-not-no-having.md)), uma combinação junta agregações da mesma tabela; as de tabelas diferentes somam com `AND`, em chamadas separadas. Sem `group_by` nem agregação na projeção, dá `RORS-DB-031`.
- `order` depois do `select` aceita uma coluna ou uma agregação de qualquer das duas tabelas (`count_star::<Post>().desc()`), na sequência das chamadas e depois da ordem do join ([ADR 0278](decisoes/0278-ordem-por-agregacao.md)).
- **Segundo join** ([ADR 0343](decisoes/0343-segundo-join.md)): `Post::query().join(posts::author).join(posts::tags)` devolve um `Joined2<Post, Author, Tag>`, com um trio `(Post, Author, Tag)` por linha. A segunda associação é do Record da consulta, de qualquer tipo aceito pelo `join`. `filter` e `order` aceitam as três tabelas, e `OnSecond` marca o lado do segundo join quando a tabela se repete (`.filter::<OnSecond>(..)`). Também existem `limit`, `offset`, `all`, `first`, `count` e `paginate`, este com as regras do join simples ([ADR 0344](decisoes/0344-paginate-no-segundo-join.md)). `select((posts::title, authors::name, tags::name))` lê só as colunas pedidas das três tabelas, com `all`, `first` e `paginate` ([ADR 0345](decisoes/0345-select-no-segundo-join.md)); na mesma tabela repetida, o lado vem explícito (`.select::<(OnJoined, OnSecond), _>(..)`). Agregações, `group_by` e `having` ainda não existem no `Joined2`, nem um terceiro join ou um join a partir da tabela ligada.

Ainda não disponível: `stream`. O plano de cada consulta de uma requisição está no painel `/_rors` ([ADR 0171](decisoes/0171-plano-no-painel.md)).

### Design completo (planejado)

```rust
let rows = Product::query()
    .join(products::category)
    .filter(products::price.between(Money::brl(50), Money::brl(300)))
    .filter(categories::slug.eq_any(["calcados", "roupas"]))
    .select((products::id, products::name, categories::name))   // tupla tipada: (ProductId, String, String)
    .order((products::price.desc(), products::name.asc()))
    .limit(20)
    .all(&db)
    .await?;
```

- `products::price.gt("abc")` **não compila**: os tipos de coluna vêm do schema.
- Construir queries dinâmicas é natural (`if let Some(x) = f.min { q = q.filter(...) }`), sem a explosão de tipos do Diesel: o builder usa *type erasure* controlado no corpo da query e mantém os tipos estáticos na projeção (`select`).
- Capacidades por dialeto são verificadas por trait bound. `.returning(...)` exige `D: SupportsReturning`, que está implementado para PostgreSQL, SQLite e MariaDB, e para SQL Server via `OUTPUT`. Em MySQL, o builder usa `LAST_INSERT_ID()` de forma transparente quando possível, ou gera erro de compilação com sugestão.

## 4.5 Nível 3: `sql!` (flexibilidade do SQLx)

Disponível desde o M2.6 ([ADR 0008](decisoes/0008-schema-e-sql-verificado.md)). Para relatórios, CTEs, funções de janela e recursos específicos do banco. O exemplo é a action `categories.stats` de `examples/hello`:

```rust
#[derive(Row, Debug, Serialize)]
pub struct CategoryStats {
    pub name: String,
    pub slug: String,
    pub children: i64,
}

let rows: Vec<CategoryStats> = sql!(
    "SELECT c.name, c.slug, COUNT(s.id) AS children
       FROM categories c
       LEFT JOIN categories s ON s.parent_id = c.id
      GROUP BY c.id, c.name, c.slug
     HAVING COUNT(s.id) >= {min}
      ORDER BY children DESC, c.name
      LIMIT {limit}"
)
.fetch_all(&ctx.db())
.await?;
```

- `{min}` e `{limit}` viram **parâmetros** (`$n` no PostgreSQL, `?` no SQLite), nunca texto. O valor precisa ser de um tipo de campo (`String`, inteiros, `f64`, `bool`, `Timestamp`, `Date`, `Id<T>`, `Option<T>`), `&str` ou `&[u8]`: não existe valor que gere SQL. `{{` e `}}` são chaves literais. Dentro de uma string SQL, `{nome}` é erro (`LIKE '%{q}%'` buscaria o texto `{q}`): passe o valor inteiro, `LIKE {padrao}` com `padrao = format!("%{q}%")`. Marcadores `?` e `$1` escritos à mão são recusados.
- A macro aceita **uma** instrução `SELECT` (com `WITH`), `INSERT`, `UPDATE` ou `DELETE`. DDL vai em migrations.
- **Validação na compilação** contra `db/schema.rs`: tabelas, apelidos e colunas qualificadas (`c.name`) e não qualificadas, com sugestão do nome mais próximo. Quando um parâmetro é comparado a uma coluna (`=`, `<>`, `<`, `IN (…)`, `BETWEEN`), gravado (`SET col = {x}`) ou inserido (`INSERT INTO t (col) VALUES ({x})`), o tipo dele é conferido contra o da coluna: `name = {n}` com `n: i64` não compila (`RORS-SQL-007`). Colunas `Decimal`, `Uuid` e `Other` ainda não têm tipo de campo e aceitam o parâmetro sem conferência.
- Com subconsultas derivadas ou CTEs, as colunas não qualificadas que não estão no schema são aceitas (podem vir da subconsulta); as qualificadas por tabela do schema continuam conferidas.
- `sql!(unchecked: "…")` pula a validação contra o schema, mantendo os parâmetros e a regra de uma única instrução DML. `rors check sql` prepara no banco, sem executar, cada consulta `sql!` do app (também as `unchecked`) e falha com `RORS-SQL-008` se o banco recusar alguma ([ADR 0068](decisoes/0068-check-sql.md)): pega o que só o banco sabe, como funções do dialeto e um `db/schema.rs` atrás do banco. Rode no CI depois do `db migrate`.
- **Execução:** `fetch_all::<T>`, `fetch_one::<T>` (sem linha, `RORS-DB-012` → `404`), `fetch_optional::<T>`, `fetch_scalar::<T>` (primeira coluna) e `execute` (linhas afetadas), com `&db` ou `&mut tx`, como os Records. Unicidade e chave estrangeira violadas viram `409` (`RORS-DB-013`/`RORS-DB-014`).
- O resultado é lido por `FromRow`: todo Record implementa (`SELECT * FROM categories` → `Vec<Category>`), e `#[derive(Row)]` gera para structs de resultado, campo a campo pelo nome da coluna. A verificação do struct contra as colunas do resultado acontece na leitura (`RORS-DB-003`, com o struct e a coluna), como nos Records.
- Uma tabela nova só pode ser consultada depois de `rors db migrate`: até lá ela não está em `db/schema.rs` (`RORS-SQL-004`, com a instrução de migrar).

| Código | Situação (erro de compilação) |
|--------|-------------------------------|
| `RORS-SQL-001` | `db/schema.rs` ausente, ilegível ou inválido |
| `RORS-SQL-002` | SQL que o parser não entende |
| `RORS-SQL-003` | mais de uma instrução, ou instrução que não é `SELECT`/`INSERT`/`UPDATE`/`DELETE` |
| `RORS-SQL-004` | tabela ou apelido desconhecido |
| `RORS-SQL-005` | coluna desconhecida |
| `RORS-SQL-006` | parâmetro `{}` vazio, chave sem par ou expressão Rust inválida |
| `RORS-SQL-007` | valor que não pode ser parâmetro, ou de tipo incompatível com a coluna |
| `RORS-SQL-008` | o banco recusou preparar uma consulta `sql!` no `rors check sql` (tabela ou coluna que não existe nele, função ou tipo que ele não conhece) |

## 4.6 Query Builder: referência completa

| Necessidade | Sintaxe | SQL gerado (PostgreSQL) |
|-------------|---------|-------------------------|
| Filtros | `.filter(products::stock.gt(0).and(products::published.eq(true)))` | `WHERE stock > $1 AND published = $2` |
| OR / NOT | `.filter(products::stock.eq(0).or(products::published.not()))` | `WHERE stock = $1 OR NOT published` |
| IN / subquery | `.filter(products::category_id.in_query(Category::query().featured(), categories::id))` (existe: §4.4, [ADR 0094](decisoes/0094-in-query.md)) | `WHERE category_id IN (SELECT id …)` |
| NULL | `.filter(products::deleted_at.is_null())` | `WHERE deleted_at IS NULL` |
| Agregações | `.select((products::category_id, count_star(), avg(products::price))).group_by(products::category_id)` (existe: §4.4, [ADR 0091](decisoes/0091-group-by.md)) | `GROUP BY … ` → `Vec<(CategoryId, i64, Option<f64>)>` |
| HAVING | `.having(count_star().gt(10))`, também com `.or(..)`, `.and(..)` e `.not()` (existe: §4.4, [ADRs 0092](decisoes/0092-having.md) e [0279](decisoes/0279-or-e-not-no-having.md)) | `HAVING COUNT(*) > $1`; `HAVING (COUNT(*) = $1 OR COUNT(*) >= $2)` |
| Ordem por agregação | `.order(count_star().desc())` depois do `select` (existe: §4.4, [ADR 0278](decisoes/0278-ordem-por-agregacao.md)) | `ORDER BY COUNT(*) DESC NULLS FIRST` |
| EXISTS | `.filter(products::reviews.has(reviews::rating.ge(4)))` com associação, ou `.filter(products::id.in_query(Review::query().filter(..), reviews::product_id))` sem ela; não há `exists(..)` à parte ([ADR 0098](decisoes/0098-exists-por-has-e-in-query.md)) | `id IN (SELECT product_id …)`, equivalente ao `EXISTS` correlacionado |
| CTE | `with_cte("top", |q| …).from("top")` | `WITH top AS (…)` |
| Window | `.select((products::name, row_number().over(partition_by(products::category_id).order(products::price.desc()))))` (existe: §4.4, [ADR 0108](decisoes/0108-funcoes-de-janela.md)) | `ROW_NUMBER() OVER (…)` |
| Locking | `.for_update()` ou `.skip_locked()` (existe: §4.4, [ADR 0097](decisoes/0097-for-update.md)) | `FOR UPDATE [SKIP LOCKED]` no PostgreSQL; no SQLite, a trava do banco inteiro |
| Paginação por offset | `.paginate(page, 24)` (existe: §4.4) | `LIMIT/OFFSET` + contagem |
| Paginação por cursor | `.cursor_page(after, 24)` pelo `id` (existe: §4.4, [ADR 0072](decisoes/0072-paginacao-por-cursor.md)) ou `.cursor_page_by(products::created_at, Sort::Desc, after, 24)` por outra coluna (existe: §4.4, [ADR 0105](decisoes/0105-cursor-por-outra-coluna.md)) | keyset pagination (estável para APIs) |
| Streaming | `.stream(&db)` → `impl Stream<Item = Result<Product>>` | cursor do servidor, memória constante |
| Lotes | `.batches(1000)` e `lotes.next(&db)` (existe: §4.4, [ADR 0087](decisoes/0087-lotes.md)) | iteração por chave primária |
| Insert em massa | `Product::insert_all(forms, &tx)` (existe: §4.4, [ADR 0089](decisoes/0089-insert-all.md)) | `INSERT … VALUES (…),(…)` em lotes pelo limite de parâmetros |
| Upsert | `Product::upsert(form).on_conflict(products::slug).update(products::price).save(&db)` (existe: §4.4, [ADR 0088](decisoes/0088-upsert.md)) | `ON CONFLICT … DO UPDATE` |
| Update em massa | `Product::query().filter(…).update_all([products::published.set(false)], &tx)` (existe: §4.4, [ADR 0085](decisoes/0085-update-all.md)) | `UPDATE … WHERE …` (validações não rodam) |
| Explain | `.explain(&db)` e `.explain_analyze(&db)` (§4.4, ADRs [0096](decisoes/0096-explain.md) e [0161](decisoes/0161-explain-analyze.md)); no painel `/_rors`, o link "plano" de cada consulta gravada ([ADR 0171](decisoes/0171-plano-no-painel.md)) | `EXPLAIN` / `EXPLAIN QUERY PLAN` |

## 4.7 Relacionamentos

### Disponível hoje (M2.4)

Implementado no M2.4 ([ADR 0006](decisoes/0006-associacoes.md)). As associações são declaradas no `#[record(...)]` e geram duas coisas:

- o **método de navegação** no Record, com `await` visível;
- o **descritor** no módulo de colunas (`categories::parent`), usado no carregamento antecipado (§4.9) e no filtro pela associação.

O exemplo é a fatia `categories` de `examples/hello`, uma árvore (autorreferência):

```rust
// examples/hello/src/features/categories/records.rs
#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(
    table = "categories",
    timestamps,
    belongs_to(Category, name = "parent", fk = "parent_id"),
    has_many(Category, name = "children", fk = "parent_id")
)]
pub struct Category {
    pub id: CategoryId,
    pub name: String,
    pub slug: String,
    pub description: Option<String>,
    pub parent_id: Option<CategoryId>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
```

| Declaração | Chave estrangeira | Navegação gerada |
|------------|-------------------|------------------|
| `belongs_to(Author)` | campo `author_id: AuthorId` deste Record | `post.author(&db).await? -> Author` |
| `belongs_to(Author)` com `author_id: Option<AuthorId>` | idem, aceita `NULL` | `sample.author(&db).await? -> Option<Author>` |
| `has_many(Post)` | campo `author_id` de `Post` | `author.posts() -> QueryOf<Post>` |
| `has_one(Sample)` | campo `author_id` de `Sample` | `author.sample(&db).await? -> Option<Sample>` |

- **Nomes padrão:** `belongs_to` e `has_one` usam o nome do tipo em snake_case; `has_many` usa o plural em inglês (`Category` → `categories`). A chave de `belongs_to` é `<nome>_id`; a de `has_many` e `has_one` é `<este Record em snake_case>_id`. `name = "..."` e `fk = "..."` mudam os padrões: autorreferência, duas chaves para a mesma tabela e plurais irregulares (`name = "people"`).
- **Opcionalidade pelo tipo:** `belongs_to` é opcional quando a chave é `Option<Id<...>>`. Não existe a opção `optional`.
- **Conferido na compilação:** a chave de `belongs_to` precisa ser campo deste Record com tipo `Id<Alvo>` ou `Option<Id<Alvo>>`. A de `has_many` e `has_one` precisa ser campo do outro Record com tipo `Id<Este>` ou `Option<Id<Este>>`. O outro lado não precisa declarar a associação inversa.
- **Alvo:** escreva o nome do Record importado com `use` ou um caminho `crate::...`. `self::` e `super::` são recusados, porque o descritor vive no módulo de colunas.
- **Nomes reservados:** uma associação não pode ter o nome de um campo, de outra associação, de um método gerado (`find`, `query`, `find_by`, `all`, `page`, `count`, `create`, `update`, `reload`, `exists`, `preload`, `delete`, `id`) nem dos métodos de `With` (`record`, `loaded`, `into_parts`).
- **Muitos-para-muitos por um Record de junção** ([ADR 0081](decisoes/0081-has-many-through.md)): `has_many(Tag, through = Tagging)` usa as chaves de `Tagging` que apontam para este Record (`fk`, padrão `<este Record>_id`) e para o alvo (`target_fk`, padrão `<alvo>_id`), ambas conferidas na compilação. Geram a navegação `post.tags() -> QueryOf<Tag>` (cada alvo uma vez), o filtro `posts::tags.has(..)`/`exists()` e o `.with(posts::tags)`, que carrega os alvos na ordem das linhas de junção em duas consultas. Ligar e desligar são `Tagging::create(..)` e `tagging.delete(..)`. O exemplo vem de `crates/rors/tests/records.rs`:

```rust
#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(table = "posts", belongs_to(Author), has_many(Tag, through = Tagging))]
pub struct Post { pub id: PostId, pub author_id: AuthorId, pub title: String }

#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "taggings")]
pub struct Tagging { pub id: TaggingId, pub post_id: PostId, pub tag_id: TagId }

let tags = first.tags().order(tags::name.asc()).all(&db).await?;
let with_web = Post::query().filter(posts::tags.has(tags::name.eq("web"))).all(&db).await?;
let rows = Post::query().with(posts::tags).all(&db).await?;
```

- **Muitos-para-muitos por tabela de junção sem Record** ([ADR 0150](decisoes/0150-many-to-many.md)): `many_to_many(Book, name = "wishlist", join_table = "wishes")` usa as chaves `fk` (padrão `<este Record>_id`) e `target_fk` (padrão `<alvo>_id`) da tabela, validadas como nomes SQL. Geram a mesma leitura do `through` (`reader.wishlist() -> QueryOf<Book>` na ordem de `id`, `readers::wishlist.has(..)`/`exists()` e `.with(readers::wishlist)`) e a escrita no descritor: `readers::wishlist.link(reader.id, book.id, &db)` (`INSERT … ON CONFLICT DO NOTHING`, `false` se já estavam ligados) e `unlink(..)` (`false` se não estavam). Um id inexistente dá `RORS-DB-014` pela chave estrangeira. Num Record com tenant, `link` e `unlink` conferem antes que o lado está no escopo: o de outro tenant é `404` (`RORS-DB-012`) e, sem escopo, `RORS-DB-044` ([ADR 0407](decisoes/0407-vinculos-many-to-many-no-tenant.md)). Crie o índice único do par na migration (`m.add_unique_index("wishes", &["reader_id", "book_id"])`). Colunas extras na junção pedem o `through`.

- **Escopo e ordem da associação** ([ADR 0082](decisoes/0082-escopo-e-ordem-de-associacoes.md)): `has_many` e `has_one` aceitam `scope = "nome"` (a função `fn nome(q: QueryOf<Alvo>) -> QueryOf<Alvo>` do alvo) e `order = "coluna [asc|desc], .."`. Os dois valem na navegação, no `.with(..)` e, só o escopo, em `has`/`exists`. O `has_one` devolve a primeira linha nessa ordem. Do `crates/rors/tests/records.rs`:

```rust
#[record(
    table = "authors",
    has_many(Post),
    has_many(Post, name = "drafts", scope = "drafts", order = "title desc"),
    has_one(Post, name = "latest_post", order = "id desc")
)]
pub struct Author { /* .. */ }

impl Post {
    pub fn drafts(q: QueryOf<Self>) -> QueryOf<Self> {
        q.filter(posts::title.starts_with("Rascunho"))
    }
}

let drafts = ana.drafts().all(&db).await?;                       // escopo e ordem
let latest = ana.latest_post(&db).await?;                        // Option<Post>
let rows = Author::query().with((authors::drafts, authors::latest_post)).all(&db).await?;
```

  Duas associações com o mesmo alvo disparam o `clippy::duplicated_attributes` (falso positivo): silencie com `#[expect(clippy::duplicated_attributes, reason = "…")]` no struct.
- **Integridade no banco, não no ORM.** Não existe `dependent: :destroy`: a exclusão segue o `ON DELETE` da chave estrangeira (`t.references(..).on_delete(OnDelete::SetNull)` na migration). Quando a linha de um `belongs_to` obrigatório não existe mais (banco sem a FK), a navegação e o `with` devolvem `RORS-DB-012` (`404`).

### Associação polimórfica

`belongs_to_poly(nome: [A, B])` aponta para um de vários Records ([ADR 0154](decisoes/0154-belongs-to-poly.md)). O struct tem as colunas `<nome>_type` (`String`, com a `TABLE` do alvo) e `<nome>_id` (`i64`); a macro confere os dois tipos. Ela gera:

- o **enum** dos alvos, com o nome em CamelCase (`subject` vira `Subject`), uma variante por alvo e `key()`, para o `match` exaustivo;
- a **navegação** `note.subject(&db).await?`, que devolve o enum. Um `<nome>_type` que não é de nenhum alvo, ou um alvo que não existe mais, dá `RORS-DB-012` (`404`);
- o **descritor** `notes::subject`, com `is(id)` (filtro pelo par tipo e id; o alvo precisa estar na lista, senão não compila), `of_type::<T>()` (só o tipo) e `key(&alvo)`, o par para preencher o changeset.

```rust
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "notes", belongs_to_poly(subject: [Author, Post]))]
pub struct Note {
    pub id: NoteId,
    pub subject_type: String,
    pub subject_id: i64,
    pub body: String,
}

let (subject_type, subject_id) = notes::subject.key(&ana);
let note = Note::create(NewNote { subject_type, subject_id, body: "sobre a Ana".into() }, &db).await?;
match note.subject(&db).await? {
    Subject::Author(author) => { /* .. */ }
    Subject::Post(post) => { /* .. */ }
}
let about_ana = Note::query().filter(notes::subject.is(ana.id)).all(&db).await?;
```

Não há chave estrangeira no banco (a coluna aponta para tabelas diferentes): a integridade fica com a aplicação, e o índice em (`<nome>_type`, `<nome>_id`) fica com a migration.

### Escrita aninhada

No lugar do `accepts_nested_attributes_for`, um changeset composto ([ADR 0158](decisoes/0158-changeset-aninhado.md)). Um campo `#[changeset(nested)]` guarda outro changeset, um `Option` ou um `Vec` deles. Esse campo:

- fica fora das colunas gravadas;
- tem o `prepare` dos changesets de dentro chamado antes do `prepare` de fora, que já os vê preparados;
- é validado junto com o de fora, com os erros no `422` sob o nome do campo e a posição: `posts.1.title`, `pinned.title`. As regras do próprio campo também valem, como `length(max = 3)` na lista.

Com `nested(foreign_key = <campo>)`, o `Record::create_nested` grava tudo num passo só ([ADR 0162](decisoes/0162-gravacao-aninhada.md)). O exemplo é o teste `create_nested_writes_the_outer_and_inner_changesets_in_one_transaction`:

```rust
// crates/rors/tests/records.rs
#[derive(Changeset, Debug)]
#[changeset(for = Author, prepare)]
pub struct AuthorWithPosts {
    #[validate(not_blank)]
    pub name: String,
    // …
    #[changeset(nested(foreign_key = author_id))]
    #[validate(length(max = 3))]
    pub posts: Vec<PostDraft>,
    #[changeset(nested(foreign_key = author_id))]
    pub pinned: Option<PostDraft>,
}

let bia = Author::create_nested(form("bia@exemplo.com", vec![draft("  Go "), draft("SQL")], Some(draft("Fixo"))), &db)
    .await
    .unwrap();
```

- Prepara e valida o conjunto, grava o autor e depois os posts com o `author_id` dele, campo a campo, na ordem da struct.
- No pool, abre a própria transação; com `&mut tx`, grava nela. Um post recusado pelo banco (título repetido no mesmo autor) desfaz o autor também, com o erro sob o campo (`pinned.title`).
- Devolve o autor; os posts são lidos por `bia.posts()`.
- A chave é um campo `Id` do Record de fora no changeset de dentro: o valor com que ele chega (`AuthorId::new(0)` no teste) é sobrescrito.
- Só compila quando todo campo `nested` declara a `foreign_key`: um campo de dentro nunca fica para trás em silêncio.
- Um changeset de dentro com os próprios campos `nested` (com `foreign_key`) também é gravado, um a um, com os de dentro dele, em quantos níveis houver, na mesma transação ([ADR 0273](decisoes/0273-gravacao-aninhada-em-niveis.md)). O exemplo é o teste `create_nested_writes_every_level_with_the_key_of_the_level_above`: autor, posts e as etiquetas de cada post.

Para editar, `record.update_nested(changeset, &db)` altera o de fora e **troca** os de dentro dele pelos do changeset, na mesma transação ([ADR 0210](decisoes/0210-update-nested.md)). O exemplo é o teste `update_nested_replaces_only_the_inner_rows_of_the_record`:

```rust
// crates/rors/tests/records.rs
bia.update_nested(form("Bia Lima", "bia@exemplo.com", vec![draft(" SQL "), draft("Zig")], Some(draft("Novo"))), &db)
    .await
    .unwrap();
let posts = bia.posts().order(posts::id.asc()).all(&db).await.unwrap();
assert_eq!(titles(posts), ["SQL", "Zig", "Novo"], "preparados, na ordem dos campos");
assert_eq!(titles(caio.posts().all(&db).await.unwrap()), ["Go"], "só as linhas de `bia`");
```

- Apaga só as linhas de dentro do próprio registro, pela chave, nunca por `id`s vindos do formulário; depois inclui as novas. Cada tabela é apagada uma vez, antes das inclusões: `posts` e `pinned`, na mesma tabela, não se apagam.
- Um campo vazio apaga os de dentro dele; num Record com `soft_delete`, as antigas são marcadas.
- Os de dentro ganham `id`s novos: se outra tabela aponta para eles, a gravação é desfeita com `RORS-DB-014` (`409`).
- Em qualquer erro (`422` com o campo, `404` se o de fora sumiu), nada é gravado e `self` não muda.

Sem a `foreign_key`, a gravação continua explícita: o de fora primeiro, depois os de dentro com a chave dele, na mesma transação. O exemplo é o teste `nested_changesets_are_prepared_and_validated_with_the_outer_one`:

```rust
// crates/rors/tests/records.rs

whole.validate().unwrap();                          // o autor e os posts, antes de gravar
let mut tx = db.begin().await.unwrap();
let posts = std::mem::take(&mut whole.posts);
let author = Author::create(whole, &mut tx).await.unwrap();
let posts = posts.into_iter().map(|p| PostDraft { author_id: author.id, ..p });
let posts = Post::insert_all(posts, &mut tx).await.unwrap();
tx.commit().await.unwrap();
```

O `validate` não chama o `prepare`: valide o que chega antes da normalização, ou deixe o `create` e o `insert_all` validarem cada parte já preparada.

### Ainda planejado

O `has_many(.., through = ..)`, as opções `scope` e `order`, o `many_to_many` ([ADR 0150](decisoes/0150-many-to-many.md)), o `belongs_to_poly`, o join tipado do query builder (§4.4, [ADR 0155](decisoes/0155-join-tipado.md)) e a escrita aninhada (acima), também num passo só com o `create_nested` ([ADR 0162](decisoes/0162-gravacao-aninhada.md)) e o `update_nested` ([ADR 0210](decisoes/0210-update-nested.md)), já existem. Estão previstos:

- **Sem `counter_cache` por callback:** contadores usam colunas atualizadas no mesmo comando SQL (`update_all([products::reviews_count.increment(1)], ..)`, que já existe: §4.4) ou uma view materializada;
- **Casar os changesets de dentro por `id`** na gravação aninhada (o `_destroy` do Rails), se a troca do `update_nested` não bastar.

## 4.8 Navegação (explícita e visível)

No Rails, `product.category` dispara uma query de forma invisível. No RoRs, a associação é um **método**, não um campo: o struct continua só com colunas, e toda ida ao banco tem um `.await` visível ou um `QueryOf` que o chamador executa.

```rust
// crates/rors/tests/records.rs
assert_eq!(&first.author(&db).await.unwrap(), ana);
// `has_many` é uma consulta: aceita filtro, ordem e contagem
let latest = ana.posts().order(posts::title.desc()).first(&db).await.unwrap().unwrap();
assert_eq!(ana.posts().filter(posts::title.contains("Seg")).count(&db).await.unwrap(), 1);

// dentro de uma transação, com o mesmo executor
let mut tx = db.begin().await.unwrap();
assert_eq!(first.author(&mut tx).await.unwrap().name, "Ana Souza");
```

```rust
// examples/hello/src/features/categories/actions.rs: filhas de uma categoria, paginadas
let category = Category::find(id, &db).await?;
let page = category.children().order(categories::name.asc()).paginate(page, per_page, &db).await?;
```

- `has_one` com mais de uma linha devolve a primeira em ordem de `id`. Para garantir uma só, crie o índice único na chave (`UNIQUE`).
- Como não há leitura implícita, não há N+1 escondido: chamar `post.author(&db)` dentro de um laço é visivelmente uma consulta por volta. Use `with` (§4.9). Por isso o `strict_loading` previsto antes do M2.4 deixou de ser necessário.
- **Detector de N+1** ([ADR 0036](decisoes/0036-consultas-por-requisicao-e-n-mais-1.md)): o mesmo `SELECT` repetido `database.n_plus_one_threshold` vezes (padrão `5`) numa requisição é um provável N+1 (`RORS-DB-020`). Com `database.n_plus_one = "auto"` (padrão), em `development` vira um aviso no log (`rors.n_plus_one`) e uma marca no painel `/_rors`, e em `test` a requisição responde `500` com o SQL e as vezes, o que quebra o teste de ponta a ponta. Nos demais ambientes não mede nada. `warn`, `raise` e `off` fixam o modo. Só o SQL com os marcadores é guardado, nunca os valores. Consultas em tasks criadas com `tokio::spawn` e em jobs ficam fora.

**Filtro pela associação**, com subconsulta e sem join:

```rust
// examples/hello: as filhas da categoria com o slug dado
query = query.filter(categories::parent.has(categories::slug.eq(slug)));
```

| Expressão | SQL |
|-----------|-----|
| `posts::author.has(cond)` | `("author_id" IS NOT NULL AND "author_id" IN (SELECT "id" FROM "authors" WHERE cond))` |
| `posts::author.exists()` | idem, sem `WHERE` |
| `authors::posts.has(cond)` | `"id" IN (SELECT "author_id" FROM "posts" WHERE "author_id" IS NOT NULL AND (cond))` |
| `authors::posts.exists()` | idem, só com o `IS NOT NULL` |

- `.not()` funciona como esperado: `authors::posts.exists().not()` são os autores sem posts, e `samples::author.exists().not()` inclui as amostras de chave nula.
- As condições se aninham (`authors::posts.has(posts::author.has(..))`) e contam na profundidade (`RORS-DB-017`) e nos parâmetros (`RORS-DB-015`) da consulta.

## 4.9 Carregamento antecipado com `with`

`with` carrega associações para todos os Records da consulta, com uma consulta `IN (...)` por associação: N Records custam 1 + uma consulta por associação, e não 1 + N. É a última chamada antes de `all`, `first` ou `paginate`, e muda o **tipo de retorno**: o compilador garante que os dados foram carregados.

```rust
// examples/hello/src/features/categories/actions.rs: cada categoria com a mãe
let page = query.with(categories::parent).paginate(params.page.unwrap_or(1), per_page, &ctx.db()).await?;
Ok(Json(page.map(|row| {
    let (category, parent) = row.into_parts();
    CategoryWithParent { category, parent }
})))
```

```rust
// crates/rors/tests/records.rs: várias associações numa tupla, até quatro
let row = Node::query()
    .filter(nodes::name.eq("a"))
    .with((nodes::parent, nodes::children, nodes::parent))
    .first(&db)
    .await
    .unwrap()
    .unwrap();
let (parent, children, again) = row.loaded();
```

- `With<R, L>` dá acesso ao Record por `Deref` (`row.name`), ao carregado por `loaded()` e separa os dois com `into_parts()`.
- O carregado é `T` (`belongs_to` obrigatório), `Option<T>` (`belongs_to` opcional e `has_one`) ou `Vec<T>` (`has_many`, em ordem de `id`).
- As chaves vão em blocos de 10 000, abaixo do limite de parâmetros dos dois bancos.
- O alvo de `belongs_to` precisa ser `Clone`, porque vários Records podem apontar para a mesma linha.
- **Aninhado** ([ADR 0099](decisoes/0099-preload-aninhado.md)): `.with(posts::author.then(authors::posts))` carrega também as associações dos Records carregados, com uma consulta a mais por nível. O segundo nível pode ser uma tupla (`.then((authors::posts, authors::sample))`) ou outro `then`. O carregado vira `With<T, _>`, no mesmo formato (`T`, `Option<T>` ou `Vec<T>`). Um alvo repetido (o mesmo autor de vários posts) é carregado uma vez e copiado, então o alvo e o que ele carrega precisam ser `Clone`.
- **Records já lidos** ([ADR 0281](decisoes/0281-exists-e-preload.md)): `author.preload((authors::posts, authors::sample), &db)` carrega as associações de um Record que veio de um `find`, de um `find_by` ou de um `sql!` e devolve o mesmo `With`. Para uma lista, `rors::record::preload(records, posts::author, &db)` faz uma consulta por associação, não uma por Record, e mantém a ordem recebida.
- `With` não implementa `Serialize`: a action monta o próprio DTO a partir de `into_parts()`, e o formato da API não depende de como os dados foram carregados.
- **Cuidado com `has_many`:** sem `limit_per`, o `with` carrega **todas** as linhas associadas de cada Record. `limit` e `paginate` limitam os Records, não as linhas associadas. Para uma coleção que o cliente pode fazer crescer (comentários de um post popular), mostre as primeiras com `limit_per` e navegue pelo resto com `paginate` (§4.8).
- **Limite por Record** ([ADR 0100](decisoes/0100-limit-per.md)): `.with(authors::posts.limit_per(3))` carrega no máximo 3 linhas de cada Record, as primeiras na ordem da associação (`order = ".."`, depois o `id`) e só as do escopo, numa consulta só (`ROW_NUMBER() OVER (PARTITION BY …)`). Funciona numa tupla e antes de um `then`. O `has_one` usa o mesmo mecanismo e traz do banco só a primeira linha de cada Record.
- **Filtrado** ([ADR 0106](decisoes/0106-preload-filtrado.md)): `.with(authors::posts.filter(posts::title.starts_with("Rascunho")).order(posts::title.desc()).limit_per(3))` carrega só as linhas associadas que passam no filtro, além do escopo da associação, numa consulta só. `filter` encadeia com `AND`, `order` substitui o `order = ".."` declarado (o `id` continua desempatando) e `limit_per` limita por Record. Os Records da consulta principal não são filtrados: um autor sem linha que passa fica com a lista vazia (para filtrar os autores, use `has`). Vale para `has_many`, numa tupla e antes de um `then`.
- **Por join** ([ADR 0107](decisoes/0107-join-load.md)): `Post::query().join_load(posts::author).all(&db)` traz o alvo de um `belongs_to` no mesmo `SELECT`, com `LEFT JOIN`, e devolve o mesmo `With<Post, Author>` do `with` (`With<_, Option<T>>` com a chave opcional). Filtros, ordem, limites, `first`, `paginate` e `for_update` valem para a consulta principal, que vira uma subconsulta. Compensa quando cada Record aponta para um alvo diferente; com muitos Records apontando para poucos alvos, o `with` traz cada alvo uma vez só. Uma associação por consulta, sem `then`.
- **`has_one` por join** ([ADR 0115](decisoes/0115-join-load-has-one.md)): `Author::query().join_load(authors::latest_post).all(&db)` traz a linha do `has_one` no mesmo `SELECT` e devolve `With<Author, Option<Post>>`. É a mesma linha do `with`: a primeira na ordem da associação (`order = ".."`, depois o `id`), entre as do `scope`, escolhida por uma subconsulta correlacionada no `ON` (`"j"."id" = (SELECT "id" … LIMIT 1)`). Um índice na chave estrangeira mantém essa subconsulta barata.
- **Join e `with` juntos** ([ADR 0116](decisoes/0116-join-load-com-with.md)): `Author::query().join_load(authors::latest_post).with((authors::drafts, authors::sample)).all(&db)` faz o join e depois carrega as associações do `with` para os mesmos Records, uma consulta a mais por associação. `loaded()` devolve `(alvo do join, carregado pelo with)`, aqui `(Option<Post>, (Vec<Post>, Option<Sample>))`. `first` e `paginate` limitam os Records antes do `with`.

**Eager loading para GraphQL e Bridge (planejado).** O mesmo mecanismo vai alimentar o `DataLoader` automático do módulo GraphQL (§[8.6](08-sistema-web.md)): associações pedidas por vários resolvers na mesma requisição são agrupadas em uma única query por associação.

## 4.10 Transações, multi-banco e multi-tenant

```rust
let mut tx = ctx.db().begin().await?;           // ou .begin_with(Isolation::Serializable)
Order::create(form, &mut tx).await?;
tx.commit().await?;                             // drop sem commit = rollback automático (RAII)
```

Para o caso comum, `db.transaction(async |tx| { … })` confirma quando o bloco devolve `Ok` e, quando devolve `Err`, desfaz e espera o rollback terminar antes de devolver o erro, que é o do próprio bloco (`AppError` serve). Prefira-o a um `begin` com `?` no meio: a transação descartada também é desfeita, mas o `sqlx` deixa o rollback para depois, e até lá ela segura as travas. No SQLite em memória dos testes, a requisição seguinte podia receber `database table is locked`. As escritas que abrem a própria transação (as auditadas, `create_all`, `upsert` e as aninhadas) fazem o mesmo ([ADR 0451](decisoes/0451-transacao-com-rollback-esperado.md)):

```rust
let order = ctx.db().transaction(async |tx| {
    let order = Order::create(form, &mut *tx).await?;
    Stock::update(item_id, change, &mut *tx).await?;
    Ok::<_, AppError>(order)
}).await?;
```

`begin_with(Isolation::…)` e `transaction_with(Isolation::…, async |tx| { … })` abrem a transação no nível pedido (`ReadCommitted`, `RepeatableRead` ou `Serializable`). No PostgreSQL, começam com `BEGIN ISOLATION LEVEL …`; com `Serializable`, o `commit` pode falhar com `could not serialize access`, e a operação precisa ser repetida. No SQLite, toda transação já é serializável, e o pedido não muda nada. `tx.savepoint(async |tx| { … })` roda o bloco num savepoint: com `Err`, desfaz só o que ele gravou (`ROLLBACK TO SAVEPOINT`) e a transação continua utilizável, que é o jeito de seguir no PostgreSQL depois de um comando recusado. Savepoints podem ser aninhados ([ADR 0452](decisoes/0452-isolamento-e-savepoints.md)):

```rust
db.transaction(async |tx| {
    let order = Order::create(form, &mut *tx).await?;
    // Um cupom repetido não derruba o pedido.
    let applied = tx.savepoint(async |tx| Coupon::create(coupon, &mut *tx).await).await.is_ok();
    Ok::<_, AppError>((order, applied))
}).await?;
```

Quando o banco desfaz a transação por conflito com outra que rodava ao mesmo tempo, o erro é `RORS-DB-047`, e a action responde `409` com uma mensagem sem detalhes do banco. No PostgreSQL, são o `could not serialize access` (`40001`) e o *deadlock* (`40P01`); no SQLite, o banco ocupado (`SQLITE_BUSY`) depois da espera de 5 s do `sqlx`. Antes, eram `RORS-DB-003` e `500`. Esse conflito se resolve repetindo a transação inteira, e `transaction_with_retry(Isolation::…, tentativas, async |tx| { … })` faz isso sozinho. Ela roda o bloco numa transação nova a cada tentativa, até o número pedido (`0` vale como `1`), com uma espera aleatória entre elas que cresce de 10 ms até 160 ms, e devolve na hora qualquer outro erro. O bloco é `AsyncFnMut`, porque pode rodar mais de uma vez; o que ele faz fora do banco (e-mail, outro serviço) se repete junto, então deixe isso para depois do `Ok` ou para a fila de jobs. O erro do bloco precisa dizer o próprio código (`rors::ErrorCode`): o `DbError`, o `AppError` e todo erro que envolve um deles como `#[source]` já dizem ([ADR 0455](decisoes/0455-repeticao-da-transacao-em-conflito.md)):

```rust
let order = db.transaction_with_retry(Isolation::Serializable, 3, async |tx| {
    let mut stock = Stock::find(item, &mut *tx).await?;
    stock.update(Reserve { quantity: stock.quantity - 1 }, &mut *tx).await?;
    Order::create(new_order, &mut *tx).await
}).await?;
```

A conexão fica na seção `[database]` da configuração em camadas ([ADR 0003](decisoes/0003-fundacao-da-camada-de-dados.md)), e não num arquivo separado. Implementado desde o M2.1:

```toml
# rors.toml ou config/<env>.toml
[database]
url = "sqlite://db/development.sqlite3"   # em produção: RORS__DATABASE__URL

[database.pool]
max_connections = 10
min_connections = 0
acquire_timeout = "3s"
idle_timeout = "10m"
```

- `database.url` é **sensível**: aparece mascarada (`postgres://app:****@db/loja`) em `config show`, `config explain`, logs e mensagens de erro. Prefira a variável de ambiente a gravá-la num arquivo versionado.
- Sem `url`, a aplicação não tem banco; chamar `.database()` sem `url` é erro de boot (`RORS-DB-001`). Em produção, deixe `url = ""` em `config/production.toml` para que a ausência da variável falhe fechado.
- Caminhos SQLite relativos partem da raiz do projeto; o arquivo e o diretório são criados se não existirem. `sqlite::memory:` dá um banco isolado por pool (útil em `config/test.toml`).

- **TLS:** fora de `development` e `test`, PostgreSQL remoto exige `sslmode=verify-full` ou `verify-ca` na URL (também vale `PGSSLMODE`); sem isso, o boot falha com `RORS-DB-011`. Socket Unix e `localhost` são aceitos. Para assumir o risco explicitamente: `database.allow_insecure_tls = true`.

**Réplica de leitura** ([ADR 0157](decisoes/0157-replica-de-leitura.md)): `database.reader_url` (sensível, como a `url`; defina por `RORS__DATABASE__READER_URL`) aponta para uma réplica do mesmo banco. `db.reader()` (e `ctx.db().reader()`) devolve o pool dela, ou o próprio primário quando a chave está vazia (o padrão). Assim o código escrito para a réplica funciona igual sem ela:

```rust
let products = Product::query().order(products::name.asc()).all(ctx.db().reader()).await?;
```

- A escolha é explícita, por consulta: não há roteamento automático. Leia da réplica o que tolera alguns segundos de atraso (listas, relatórios), e do primário o que a mesma requisição acabou de gravar.
- **Sticky reads** ([ADR 0207](decisoes/0207-sticky-reads.md)): numa requisição que não é `GET`, `HEAD` ou `OPTIONS`, o `reader()` devolve o primário. A resposta leva o cookie `__Host-rors_primary`, com o instante até o qual as leituras do mesmo cliente continuam no primário: `database.sticky_reads`, padrão `5s`, até `5m`. Quem cria e logo mostra lê o que criou, e os demais clientes continuam na réplica. `0s` desliga, e sem `reader_url` nada muda (nem o cookie). Um cookie editado para além do prazo é ignorado. Um cliente sem cookies (uma API) só tem a aderência dentro da própria requisição de escrita, e tasks criadas com `tokio::spawn` ficam fora dela.
- A réplica usa o mesmo `[database.pool]` e as mesmas exigências de TLS (`RORS-DB-011` fora de `development` e `test`). Precisa ser do mesmo banco que o primário, senão o boot falha com `RORS-DB-001`. O `ping` do `/ready` confere as duas.
- Escrever na réplica falha no próprio banco. Transações (`db.begin()`) e migrations usam sempre o primário.

Planejado (incrementos seguintes do M2): bancos adicionais. O formato será decidido em ADR antes da implementação, sem misturar nomes de bancos com as chaves `url` e `pool` de `[database]` (por exemplo, `[databases.<nome>]`). Também está planejado o roteamento automático de leituras para a réplica, sem o `reader()` (docs/03 §3.8); os *sticky reads* já existem.

```rust
#[derive(Record)]
#[record(table = "invoices", database = "analytics")]
pub struct LegacyInvoice { ... }
```

**Multi-tenancy:**
- **Por linha** (implementado, [ADR 0387](decisoes/0387-multi-tenant-por-linha.md)): `#[record(tenant = "account_id")]` aplica o filtro automaticamente a toda consulta e escrita feita dentro de `rors::record::tenant::with_tenant(id, ..)`:
  - métodos gerados, query builder, escritas em massa e o outro lado de joins, `with` e navegação;
  - `create` e `insert_all` preenchem a coluna; o `upsert` não altera a linha de outro tenant;
  - fora do escopo, a consulta é erro `RORS-DB-044` (falha fechada); um tenant diferente do escopo numa escrita é `RORS-DB-045`;
  - `tenant::across_tenants(..)` atravessa os tenants de forma explícita.

  ```rust
  #[derive(Record)]
  #[record(table = "tickets", tenant = "account_id")]
  pub struct Ticket { pub id: TicketId, pub account_id: AccountId, pub title: String }

  let tickets = tenant::with_tenant(account.id, Ticket::all(&db)).await?;
  ```

  O tenant da requisição vem do `ResolveTenant` do app, ligado com `.tenant::<AccountTenant>()` ([ADR 0389](decisoes/0389-tenant-da-requisicao.md)). Ele roda dentro da sessão (lê o usuário logado), e a action roda no escopo do id que ele devolve; `Ok(None)` deixa a action sem escopo, e um erro vira a resposta. Para o tenant pelo subdomínio, o resolvedor chama `rors::tenant_subdomain(ctx, parts)?`, que devolve o rótulo único antes do domínio de `app.url` (`acme` em `acme.loja.com`, `None` em `loja.com`, num host de fora ou em `a.b.loja.com`), lido do `Host` e nunca do `X-Forwarded-Host`; com `app.url` vazia ou com um IP, é `500` `RORS-WEB-013` ([ADR 0403](decisoes/0403-tenant-pelo-subdominio.md)). O app troca o slug pelo id e confere se o usuário logado pertence ao tenant; o `rors generate tenant` gera isso pronto, com as tabelas `organizations` e `memberships` e o resolvedor `OrganizationTenant` ([ADR 0404](decisoes/0404-generate-tenant.md)), e o `rors generate model <Record> .. --tenant` cria o Record de uma organização, com a coluna, o atributo, os índices únicos com a organização e o teste no escopo ([ADR 0405](decisoes/0405-model-com-tenant.md)). Um job enfileirado no escopo leva o tenant e roda nele no worker, com a coluna de `rors::jobs::add_job_tenant(m)` ([ADR 0390](decisoes/0390-tenant-nos-jobs.md)). O `<app> check tenant [--json]` lista os Records com tenant e o resolvedor ligado, e avisa (`RORS-DB-046`, sai com `0`) quando há Records com tenant sem `.tenant::<T>()` ([ADR 0391](decisoes/0391-check-tenant.md)). O `sql!` não é filtrado. Uma regra de `[[security.rate_limit.rules]]` com `key = ["tenant"]` limita cada tenant que ele resolve ([ADR 0419](decisoes/0419-rate-limit-por-tenant.md)).
- **Por schema** (PostgreSQL): o middleware ajusta o `search_path` por requisição.
- **Por banco:** um pool por tenant com roteamento pelo middleware.

## 4.11 Migrations

Implementado no M2.1 ([ADR 0003](decisoes/0003-fundacao-da-camada-de-dados.md)), com a feature `sqlite` e/ou `postgres` do crate `rors`:

```rust
// db/migrations/m20261205120000_create_products.rs
// (declarado em db/migrations/mod.rs, que src/lib.rs inclui com #[path = "../db/migrations/mod.rs"])
use rors::prelude::*;

#[migration("20261205120000_create_products")]
fn create_products(m: &mut Migration) {
    m.create_table("products", |t| {                     // ganha `id` autoincremental (t.without_id() para não)
        t.string("name");                                // colunas são NOT NULL por padrão
        t.string("slug").limit(80).unique();             // VARCHAR(80) no PostgreSQL (padrão 255)
        t.decimal("price", 12, 2);
        t.integer("stock").default(0);
        t.boolean("published").default(false);
        t.references("category_id", "categories").on_delete(OnDelete::Cascade);
        t.text("notes").nullable();
        t.timestamps();                                  // created_at e updated_at com CURRENT_TIMESTAMP
    });
    m.add_index("products", &["published", "name"]);
}

// na composição da aplicação
pub fn app() -> rors::AppBuilder {
    rors::App::builder().root(rors::project_root!()).database()   // ctx.db() nas actions
}
```

- **Registro:** `#[migration("AAAAMMDDhhmmss_nome")]` valida o identificador na compilação e registra a função em tempo de link (como `#[action]`). As migrations ficam embutidas no binário; a ordem é a da versão.
- **Reversível por construção:** a mesma função serve para aplicar e desfazer. `create_table`, `alter_table` (adiciona colunas), `rename_table`, `rename_column`, `add_index`/`add_unique_index` e `m.sql(up, down)` sabem a sua inversa. `drop_table`, `drop_column` e `m.irreversible_sql(up)` tornam a migration irreversível: o rollback dela falha com `RORS-DB-006` sem alterar nada.
- **SQL de um dialeto** ([ADR 0095](decisoes/0095-sql-por-dialeto.md)): `m.sql_for(Dialect::Postgres, up, down)` roda só naquele banco, na aplicação e no rollback; nos outros é ignorado. Serve para extensões, índices de expressão e tipos próprios, em par com outro `sql_for` quando o outro banco tem alternativa.
- **Tipos:** `string`, `text`, `integer`, `big_integer`, `boolean`, `float`, `decimal(p, s)`, `date`, `timestamp`, `uuid`, `json`, `binary` e `references(coluna, tabela)`, traduzidos para cada dialeto (`JSONB`, `TIMESTAMPTZ` e `UUID` no PostgreSQL; `TEXT`, `TIMESTAMP` e `BLOB` no SQLite).
- **Validação antes de executar:** identificadores precisam ser `snake_case` (até 63 caracteres) e são sempre citados; coluna `NOT NULL` adicionada sem `default` a uma tabela existente é recusada. Todo o SQL do lote é gerado antes da primeira instrução (`RORS-DB-009`).
- **Execução:** uma transação por migration, registrada em `rors_schema_migrations`. Migrations concorrentes são serializadas (`BEGIN IMMEDIATE` no SQLite, *advisory lock* no PostgreSQL). Se uma falha, só ela é desfeita (`RORS-DB-007`); as anteriores do lote ficam aplicadas.
- **Espera por lock** ([ADR 0339](decisoes/0339-lock-timeout-nas-migrations.md)): no PostgreSQL, cada migration roda com `SET LOCAL lock_timeout` de `database.migration_lock_timeout` (padrão `10s`, até `10m`; `0s` desliga). Um `ALTER TABLE` que espera a transação de outra conexão faz toda consulta seguinte na tabela esperar atrás dele; com o prazo, a migration desiste, é desfeita (`RORS-DB-040`) e roda de novo quando a tabela estiver livre. `Migrator::with_lock_timeout(Duration)` troca o prazo fora do app. No SQLite, não se aplica.
- **SQLite em WAL** ([ADR 0473](decisoes/0473-sqlite-em-wal.md)): os bancos SQLite em arquivo abrem com `PRAGMA journal_mode = WAL` em cada conexão, e quem lê não espera quem escreve. No journal de reversão, uma conexão que leu o schema antes de uma migration não conseguia conferi-lo enquanto outra escrevia e respondia `no such table` para a tabela nova. `database.sqlite_journal_mode = "delete"` volta ao journal de reversão, para um banco num sistema de arquivos de rede, onde o WAL não funciona. O banco ganha os arquivos `-wal` e `-shm` ao lado dele.
- **Lint** ([ADR 0043](decisoes/0043-lint-de-migrations.md)): `rors db lint [--json]` confere as migrations sem abrir conexão. São erro (`RORS-DB-021`) uma definição que o `db migrate` recusaria e um `m.allow(..)` sem motivo. São aviso, numa tabela criada em migration anterior, renomear ou apagar tabela ou coluna (a release anterior ainda roda durante o deploy) e criar índice (bloqueia as escritas no PostgreSQL). Também é aviso o `ALTER TABLE .. SET NOT NULL` escrito à mão em `m.sql(..)`, que trava a tabela no PostgreSQL enquanto confere as linhas ([ADR 0420](decisoes/0420-lint-de-set-not-null.md)); a correção sugerida é o `CHECK (coluna IS NOT NULL) NOT VALID`, validado numa migration e seguido do `SET NOT NULL` noutra. E também a troca de tipo escrita à mão (`ALTER COLUMN .. TYPE`), que em geral reescreve a tabela travada ([ADR 0421](decisoes/0421-lint-de-alter-column-type.md)); a correção é o expand/contract com `dual_write`. E o `ADD COLUMN` escrito à mão com padrão volátil (`gen_random_uuid()`), `serial`, `IDENTITY` ou `GENERATED .. STORED`, que preenche cada linha existente reescrevendo a tabela ([ADR 0425](decisoes/0425-lint-de-add-column-que-reescreve.md)); a correção é a coluna anulável preenchida em lotes por uma migration de dados. Uma migration revisada aceita o risco com `m.allow(rors::record::Lint::DropColumn, "motivo")`, que aparece no relatório e não muda o SQL. O `rors verify` (e com ele o `rors build`) roda o lint na etapa `migrations`.
- **Índice na coluna** ([ADR 0156](decisoes/0156-indice-na-coluna.md)): `t.references("author_id", "authors").index()` cria `idx_<tabela>_<coluna>` logo depois da coluna, como um `add_index` na mesma migration, e o rollback apaga o índice antes da coluna ou da tabela. Numa coluna `unique`, não cria outro índice. Índices de várias colunas continuam com o `add_index`. Numa tabela que já existe (`alter_table`), o lint aponta o risco de bloquear escritas, como no `add_index`.
- **Índice sem bloquear escritas** ([ADR 0101](decisoes/0101-indice-concorrente.md)): `m.add_index_concurrently(tabela, &[colunas])` (e `add_unique_index_concurrently`) é `CREATE INDEX CONCURRENTLY` no PostgreSQL, fora de transação, com o mesmo *advisory lock* que serializa os migrators (que agora o pegam por tentativas, sem esperar dentro de uma transação aberta, porque o índice concorrente espera essas transações terminarem); o lint não o aponta como risco. Por rodar fora de transação, fica sozinho na migration (com outros índices concorrentes); misturado a outras operações, é recusado (`RORS-DB-009`). Se a criação falha (um índice único com valores repetidos, por exemplo), o índice inválido que o PostgreSQL deixa é apagado antes do erro (`RORS-DB-007`), e a migration continua pendente. Se o processo morrer no meio, o índice inválido fica: apague-o com `DROP INDEX CONCURRENTLY` antes de rodar de novo. No SQLite, é um índice comum.
- **Record que lê o que foi apagado** ([ADR 0102](decisoes/0102-lint-de-records.md)): o `rors db lint` aplica as migrations em ordem, só pelas operações, e cruza o resultado com os Records do binário. Um Record que ainda lê uma coluna ou tabela que alguma migration apaga ou renomeia (sem recriar depois) é erro (`record_reads_removed_column`), na migration que apagou: toda consulta desse Record falharia. O caminho é o expand/contract: tirar o campo do Record num deploy e apagar a coluna no seguinte. SQL escrito à mão (`m.sql`) não entra na conta.
- **Coluna do tenant** ([ADR 0393](decisoes/0393-indice-do-tenant-no-db-lint.md)): com as mesmas colunas, o lint confere cada Record com `#[record(tenant = "..")]`. Sem a coluna nas migrations, é erro (`tenant_column_missing`): toda consulta do Record falharia. Sem um índice que comece por ela (`add_index` com a coluna em primeiro, `.index()` ou `.unique()`), é aviso (`tenant_column_without_index`): toda consulta filtra pelo tenant e varreria a tabela. A coluna que aceita `NULL` também é aviso (`tenant_column_nullable`, [ADR 0394](decisoes/0394-coluna-do-tenant-obrigatoria.md)): uma linha sem tenant não aparece para nenhum tenant. Um índice único que não inclui a coluna do tenant também é aviso (`tenant_global_unique_index`, [ADR 0395](decisoes/0395-indice-unico-por-tenant.md)): o mesmo valor não pode existir em dois tenants, e o erro de unicidade revela a um tenant que outro já o usa. A correção é o índice único que começa pelo tenant, como `(account_id, code)`. Tabelas que o DSL não criou e colunas citadas em `m.sql` ficam de fora.
- **`sql!` que cita o que foi apagado** ([ADR 0159](decisoes/0159-lint-de-sql-com-coluna-apagada.md)): com as mesmas tabelas e colunas apagadas, o lint confere o texto das consultas `sql!` do binário. Uma consulta que cita a tabela apagada, ou a tabela e a coluna apagada dela, como identificadores fora de textos e comentários, vira o aviso `sql_reads_removed_column`, com o arquivo e a linha do `sql!`. É aviso, não erro: o SQL não é interpretado, e uma coluna de mesmo nome noutra tabela da consulta também casa. O `rors check sql` confere a consulta contra o banco migrado.
- **Comandos:** `rors db migrate`, `rors db rollback [--steps N]`, `rors db redo [--steps N]`, `rors db status [--json]`, `rors db schema [--check] [--json]` e `rors db lint [--json]`, também disponíveis no binário da aplicação (`./app db migrate`). Migration aplicada no banco e ausente do código bloqueia `migrate` e `rollback` (`RORS-DB-008`).
- **Ciclo de vida** ([ADR 0053](decisoes/0053-ciclo-de-vida-do-banco.md)): `db create` e `db drop` criam e apagam o banco da URL. No SQLite, é o arquivo, mais os `-wal`, `-shm` e `-journal` no `drop`. No PostgreSQL, é `CREATE`/`DROP DATABASE` pelo banco de manutenção `postgres`, e o usuário precisa de `CREATEDB`. `db seed` roda a função registrada com `.seeds(seeds::run)`; ela recebe o `Ctx` e deve ser idempotente. `db setup` é create + migrate + seed, e `db reset` é drop + setup. `drop` e `reset` só rodam em `development` ou `test`, num build de depuração e com o banco nesta máquina (SQLite, ou PostgreSQL por socket ou loopback). Nos demais casos, falham com `RORS-DB-022`, a menos que `RORS__DATABASE__ALLOW_DROP=true` seja definida para aquela execução. Gravada em arquivo, a chave é recusada.

| Código | Situação |
|--------|----------|
| `RORS-DB-001` | `database.url` ausente ou inválida |
| `RORS-DB-002` | dialeto não suportado ou não compilado (feature desligada) |
| `RORS-DB-003` | falha de conexão ou consulta |
| `RORS-DB-004` | versão de migration duplicada |
| `RORS-DB-005` | identificador de migration fora do formato |
| `RORS-DB-006` | rollback de migration irreversível |
| `RORS-DB-007` | migration falhou (e foi desfeita) |
| `RORS-DB-008` | migration aplicada ausente do código |
| `RORS-DB-009` | definição inválida na DSL |
| `RORS-DB-010` | comando `db` ou `ctx.db()` numa aplicação sem `.database()` |
| `RORS-DB-011` | PostgreSQL remoto sem TLS verificado fora de `development`/`test` |
| `RORS-DB-012` | registro não encontrado por `find` ou `find_by` (`404` numa action) |
| `RORS-DB-013` | violação de unicidade sem coluna identificável ou fora do changeset (`409`) |
| `RORS-DB-014` | chave estrangeira violada sem campo do changeset, ou exclusão de registro ainda referenciado (`409`) |
| `RORS-DB-015` | consulta com mais parâmetros do que o banco aceita (lista grande em `eq_any`) |
| `RORS-DB-016` | `delete_all` numa consulta sem filtro (use `delete_all_rows` para a tabela inteira) |
| `RORS-DB-017` | condição com mais de 32 níveis de aninhamento |
| `RORS-DB-018` | falha ao gravar `db/schema.rs` |
| `RORS-DB-019` | `db/schema.rs` diverge do banco (`db schema --check`) ou de um Record (`SCHEMA.check`) |
| `RORS-DB-021` | `db lint`: definição de migration que o `db migrate` recusaria, ou `m.allow(..)` sem motivo |
| `RORS-DB-022` | `db drop` ou `db reset` fora de `development`/`test`, num build de release ou com banco remoto, sem `RORS__DATABASE__ALLOW_DROP=true` |
| `RORS-DB-023` | `db create` ou `db drop` não conseguiu criar ou apagar o banco (banco em memória, URL sem nome, sem `CREATEDB`, conexões abertas) |
| `RORS-DB-024` | A função de seeds devolveu erro |
| `RORS-DB-026` | Cursor de `cursor_page` ou `cursor_page_by` que não veio de um `next_cursor` da mesma paginação (`422` no campo `cursor`) |
| `RORS-DB-027` | `cursor_page` numa consulta com `order` (a ordem do cursor é a do `id`) |
| `RORS-DB-028` | `update_all` numa consulta sem filtro (use `update_all_rows` para a tabela inteira) |
| `RORS-DB-029` | `update_all` sem atribuições, com a mesma coluna duas vezes ou atribuindo o `id` |
| `RORS-DB-030` | `upsert` sem `on_conflict`, com chave fora do changeset, ou `update` com coluna da chave ou fora do changeset |
| `RORS-DB-031` | consulta agrupada com coluna solta (na projeção ou na ordem) fora do `group_by`, ou `having` ou ordem por agregação sem grupo nem agregação |
| `RORS-DB-032` | consulta com `for_update` ou `skip_locked` executada no pool, fora de uma transação |
| `RORS-DB-033` | lote de uma migration de dados que falhou; só ele foi desfeito, e o `db data` seguinte retoma do mesmo cursor |
| `RORS-DB-034` | migration de dados que devolveu `DataStep::Next` com um cursor que não cresce |
| `RORS-DB-035` | migration de dados gerada e ainda não escrita |
| `RORS-DB-036` | `cursor_page_by` numa consulta com `order` (a ordem é a da coluna do cursor e do `id`) |
| `RORS-DB-041` | lote de uma migration de dados que esperou um lock além de `database.migration_lock_timeout`; só ele foi desfeito, e o `db data` seguinte retoma do mesmo cursor |
| `RORS-DB-047` | transação desfeita pelo banco por conflito com outra simultânea (`40001`, `40P01`, `SQLITE_BUSY`); `409`, e `transaction_with_retry` repete |
| `RORS-VAL-001` | changeset inválido, valor já em uso numa coluna única ou referência inexistente (`422`, com erros por campo) |

Planejado para os próximos incrementos:

- chave primária UUIDv7 configurável em `[conventions]`;
- `change_column` na DSL (o `SET NOT NULL` e a troca de tipo escritos à mão já são conferidos pelo lint: [ADRs 0420](decisoes/0420-lint-de-set-not-null.md) e [0421](decisoes/0421-lint-de-alter-column-type.md)).

**Migrations de dados** ([ADR 0103](decisoes/0103-migrations-de-dados.md)) ficam separadas das de schema: o `db migrate` não as roda, e o deploy não espera por elas. Cada uma é uma função que processa **um lote** e diz onde parou; `rors db data` a chama até ela terminar, um lote por transação, que também grava o cursor em `rors_data_migrations`. Um lote vale uma vez só, e uma falha desfaz só ele (`RORS-DB-033`): a próxima execução retoma do mesmo cursor. O exemplo é o teste `data_migrations_run_in_resumable_batches_exactly_once`:

```rust
// crates/rors/tests/records.rs
#[rors::data_migration("20261208120000_score_authors")]
async fn score_authors(tx: &mut rors::record::Tx, after: Option<i64>) -> Result<rors::record::DataStep, DbError> {
    let batch = Author::query()
        .filter(authors::id.gt(Id::new(after.unwrap_or(0))))
        .order(authors::id.asc())
        .limit(2)
        .all(&mut *tx)
        .await?;
    let Some(last) = batch.last().map(|a| a.id) else { return Ok(rors::record::DataStep::Done) };
    let ids: Vec<_> = batch.iter().map(|a| a.id).collect();
    Author::query().filter(authors::id.eq_any(ids)).update_all([authors::score.increment(10.0)], &mut *tx).await?;
    Ok(rors::record::DataStep::Next(last.get()))
}
```

- O cursor (`DataStep::Next(n)`) precisa crescer a cada lote; um cursor que não avança é erro (`RORS-DB-034`), não um laço infinito.
- No PostgreSQL, a linha de progresso fica travada durante o lote, então dois processos não rodam o mesmo lote.
- No PostgreSQL, cada lote espera por um lock no máximo `database.migration_lock_timeout` (padrão `10s`; `0s` desliga), contado depois da trava da linha de progresso ([ADR 0341](decisoes/0341-lock-timeout-nas-migrations-de-dados.md)). Se uma transação da aplicação segura uma linha do lote além do prazo, só o lote é desfeito (`RORS-DB-041`) e o próximo `db data` retoma do mesmo cursor. `DataMigrator::with_lock_timeout(Duration)` troca o prazo fora do app.
- `rors db data status [--json]` mostra o cursor de cada uma.
- `rors g data_migration BackfillProductSlugs` cria o arquivo em `db/data_migrations/` e liga o módulo ([ADR 0104](decisoes/0104-generate-data-migration.md)); até ser escrita, a função devolve `RORS-DB-035`, e o `db data` para nela sem marcá-la como concluída.

**Zero downtime (expand/contract).** Mudanças destrutivas são divididas em fases que o gerador produz e o lint verifica. As fases 1 e 2 de uma renomeação saem de `rors g rename_column Product stock quantity` ([ADR 0413](decisoes/0413-generate-rename-column.md)), e a 3 sai do mesmo comando com `--phase switch` ([ADR 0415](decisoes/0415-fase-switch-do-rename-column.md)):

| Fase | Deploy | Exemplo: renomear `stock` → `quantity` |
|------|--------|----------------------------------------|
| 1. Expand | N | Cria `quantity`. O Record escreve nas duas colunas (`#[record(dual_write(stock = "quantity"))]`, existe: [ADR 0350](decisoes/0350-dual-write-no-expand-contract.md)) |
| 2. Migrate | N | Data migration copia `stock` → `quantity` em lotes |
| 3. Switch | N+1 | O campo passa a se chamar `quantity`, e o `dual_write` se inverte (`dual_write(quantity = "stock")`): o Record lê a coluna nova e continua gravando `stock`, que a versão N ainda lê durante a troca blue/green |
| 4. Contract | N+2 | O Record troca o `dual_write` pela marca `#[record(deprecated_column = "stock")]` (existe: [ADR 0369](decisoes/0369-deprecated-column.md)) e, quando nenhuma versão em produção gravar `stock`, a coluna sai. O lint bloqueia se ainda houver referência no código; com a marca, o aviso de `drop_column` sai aceito, com o Record no motivo ([ADR 0412](decisoes/0412-contract-aceito-pela-marca.md)) |

Com `dual_write`, `create`, `update`, `insert_all`, `update_all` e `upsert` gravam o valor do campo também na coluna nova; num `update_all` com `increment`, a coluna nova recebe `campo + n`, o que acerta também as linhas de antes do expand, em que ela ainda é nula. O `sql!` não passa pelo Record e não grava a coluna nova. O `rors db lint` acusa como erro (`dual_write_column_missing`) um `dual_write` cuja coluna nova nenhuma migration cria, ou que uma migration seguinte renomeia ou apaga; tabelas que o DSL não criou e colunas citadas em `m.sql` ficam de fora ([ADR 0351](decisoes/0351-lint-do-dual-write.md)). Ele também compara o tipo do campo com o da coluna nova: família diferente (um `i32` gravado numa coluna `string`) é erro (`dual_write_column_type`), um `i64` numa coluna `integer` é aviso, e tipos que ele não reconhece, como newtypes e enums, ficam de fora ([ADR 0368](decisoes/0368-tipo-da-coluna-do-dual-write.md)). A fase 2 é uma migration de dados (`rors g data_migration`), e a 4 é conferida pelo lint de Records ([ADR 0102](decisoes/0102-lint-de-records.md)). Na fase 4, a marca `deprecated_column` diz que o Record deixou a coluna de propósito: a macro recusa marcar uma coluna que ainda é campo ou destino de `dual_write`, e o `rors db lint` acusa como erro a coluna marcada que é `NOT NULL` e sem padrão (`deprecated_column_required`, toda inserção do Record falharia) e a que nenhuma migration criou (`deprecated_column_unknown`); a coluna já apagada ou renomeada fica quieta ([ADR 0369](decisoes/0369-deprecated-column.md)). Uma consulta `sql!` que ainda cita a tabela e a coluna marcada ganha aviso (`sql_reads_deprecated_column`), já no deploy da marca, antes da migration que apaga a coluna ([ADR 0370](decisoes/0370-sql-com-coluna-marcada.md)).

## 4.12 Matriz de suporte

| Recurso | PostgreSQL | MySQL 8+ | MariaDB 10.6+ | SQLite 3.35+ | SQL Server 2019+ |
|---------|:-:|:-:|:-:|:-:|:-:|
| Driver base | sqlx | sqlx | sqlx | sqlx | tiberius |
| Níveis 1, 2 e 3 | ✅ | ✅ | ✅ | ✅ | ✅ |
| `RETURNING` | ✅ | emulado | ✅ | ✅ | via `OUTPUT` |
| Upsert | `ON CONFLICT` | `ON DUPLICATE KEY` | `ON DUPLICATE KEY` | `ON CONFLICT` | `MERGE` |
| JSON tipado | `jsonb` | `json` | `json` | `json` (texto) | `nvarchar` + `OPENJSON` |
| Jobs `SKIP LOCKED` | ✅ | ✅ | ✅ | lock de escrita (processo único) | `READPAST` |
| Pub/sub para Cable | `LISTEN/NOTIFY` | polling/Redis | polling/Redis | em processo | polling/Redis |
| Réplicas de leitura | ✅ | ✅ | ✅ | ❌ | ✅ |
| Multi-tenant por schema | ✅ | por banco | por banco | por arquivo | ✅ |

Cada dialeto é uma *feature flag* (`rors = { features = ["postgres"] }`), então só os drivers usados são compilados.

## 4.13 Além do relacional: NoSQL, event store e mensageria

Os bancos relacionais são a fonte de verdade padrão, mas o RoRs suporta os outros modelos de armazenamento como módulos de primeira classe, cada um com a API que respeita as garantias reais do banco:

| Banco | Módulo | Fase | Detalhes |
|-------|--------|------|----------|
| **Redis / Valkey** | `rors-kv` | **1.0** | [15.3](15-nosql-e-event-store.md#153-redis-rors-kv) |
| **PostgreSQL como event store** | `rors-es` | **1.0** | [15.7](15-nosql-e-event-store.md#157-event-store-e-event-sourcing-rors-es) |
| **MongoDB** | `rors-document` | 2.0 | [15.4](15-nosql-e-event-store.md#154-mongodb-rors-document) |
| **Cassandra / ScyllaDB** | `rors-wide` | 2.0 | [15.5](15-nosql-e-event-store.md#155-cassandra-e-scylladb-rors-wide) |
| **ClickHouse** | `rors-analytics` | 2.0 | [15.6](15-nosql-e-event-store.md#156-clickhouse-rors-analytics) |
| **KurrentDB (EventStoreDB)** | `rors-es` | 2.0 | [15.7](15-nosql-e-event-store.md#157-event-store-e-event-sourcing-rors-es) |
| OpenSearch, Meilisearch, DynamoDB, Cosmos DB, Qdrant | vários | 2.0–3.0 | [15.2](15-nosql-e-event-store.md#152-matriz-geral-de-armazenamento) |

Brokers de mensagens (RabbitMQ, Kafka, NATS, Redis Streams, SQS/SNS, Azure Service Bus, Google Pub/Sub, Pulsar, MQTT) estão em [Mensageria](16-mensageria.md).
