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

Depois de cada migration, `rors db migrate` regenera `db/schema.rs`. Esse arquivo é a base da verificação em compilação **sem precisar de um banco ativo no CI** (diferente do modo online do SQLx).

```rust
// db/schema.rs: GERADO, não editar
rors::schema! {
    products (id: Uuid) {
        name        -> Varchar(120),
        slug        -> Varchar(140) [unique],
        price       -> Decimal(12, 2),
        stock       -> Integer [default = 0],
        published   -> Bool [default = false],
        category_id -> Uuid [references categories(id)],
        created_at  -> Timestamptz,
        updated_at  -> Timestamptz,
    }
}
```

Design planejado para o M2.4, junto do `sql!`, que precisa do schema completo para validar SQL livre. No M2.3, as colunas tipadas do query builder vêm do `#[derive(Record)]` ([ADR 0005](decisoes/0005-query-builder-e-colunas-tipadas.md)). A chave primária é `Id<T>` sobre `i64`; UUIDv7 fica como opção futura ([ADR 0004](decisoes/0004-records-e-changesets.md)).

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

- **Gerado pelo `#[derive(Record)]`:** `find`, `find_by`, `all`, `page`, `count`, `create`, `update(&mut self, ...)`, `delete(self, ...)` e `query`, além do apelido `<Struct>Id` e do módulo de colunas tipadas (§4.4). `#[record(table = "...")]` e o campo `id` são obrigatórios. Os métodos são inerentes, então esses nomes e os previstos para os próximos marcos (`reload`, `exists`, `preload`) ficam reservados no struct.
- **Listagem:** `all` lê a tabela inteira; use-o só em tabelas pequenas e que o cliente não consiga fazer crescer. Para o resto, `page(número, tamanho)` (ordem de `id`, tamanho entre 1 e `MAX_PAGE_SIZE` = 1000).
- **Executor explícito:** `&db`, `&ctx.db()` ou `&mut tx`. A mesma chamada funciona dentro de uma transação.
- **Tipos de campo:** `bool`, `i16`, `i32`, `i64`, `f32`, `f64`, `String`, `Vec<u8>`, `Timestamp`, `Date`, `Id<T>` e `Option<T>` deles. O tipo precisa corresponder ao da coluna (`integer` → `i32`, `big_integer`/`references` → `i64` ou `Id<T>`, `float` → `f64`); divergência é `RORS-DB-003` com `tabela.coluna` na mensagem. `Timestamp` (UTC, microssegundos, RFC 3339 no JSON) e `Date` (`AAAA-MM-DD`) são tipos do RoRs, entre os anos 0000 e 9999; valores fora disso são recusados na leitura (`400`/`422` na entrada, `RORS-DB-003` vindo do banco).
- **Changesets:** lista branca dos campos gravados. Os campos precisam existir no Record com o mesmo tipo, o que é conferido na compilação; `#[changeset(skip)]` marca campos que não são colunas. Validações: `not_blank`, `email` (formato ASCII da RFC 5321; domínio internacionalizado na forma `xn--`), `length(min, max)` (em caracteres), `range(min, max)` e `custom = função`. Em `Option<T>`, valem só para `Some`. `changeset.validate()` roda sem banco. `prepare` só roda com a flag no atributo (`#[changeset(for = X, prepare)]`).
- **Erros automáticos com `?`:** `RORS-DB-012` vira `404`, sem o nome da tabela na resposta. Validação e violação de unicidade viram `422` (`RORS-VAL-001`) com os erros por campo ("já está em uso"). Referência a um registro inexistente vira `422` com "não existe" no PostgreSQL, que informa a coluna. Só colunas gravadas pelo changeset (ou apontadas por `errors_on`) viram erro de campo; nos demais casos, a unicidade vira `409` (`RORS-DB-013`) e a chave estrangeira (inclusive excluir um registro ainda referenciado) vira `409` (`RORS-DB-014`). A leitura da coluna não depende do idioma do servidor.
- **Enumeração:** "já está em uso" revela que o valor existe. Em cadastro e recuperação de senha, trate o erro na action (`match` em `DbError`) e responda igual nos dois casos; o módulo de autenticação fará isso por padrão.

Ainda não disponível: associações (`belongs_to`, `has_many`, `Assoc<T>`), `Money`, soft delete, auditoria e múltiplos bancos. Esses atributos dão erro de compilação que indica o marco.

### Design completo (planejado)

```rust
#[derive(Record, Debug, Clone, Serialize, Contract)]
#[record(
    table = "products",
    belongs_to(Category),
    has_many(Review),
    has_many(Tag, through = "product_tags"),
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
    pub category_id: CategoryId,
    #[record(assoc)] pub category: Assoc<Category>,   // NotLoaded até preload
    #[record(assoc)] pub reviews: Assoc<Vec<Review>>,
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
p.delete(&mut tx).await?;                                    // soft delete se #[record(soft_delete)]
let n = Product::count(&db).await?;
```

**Decisões de design:**

1. **O executor é sempre explícito** (`&db`, `&tx`, `ctx.db().reader()`). Não existe conexão global, então transações e testes são triviais e não há surpresa de "qual conexão estou usando".
2. **Associações não carregam sozinhas.** `p.category.get()?` em uma associação não carregada retorna um erro claro. Para carregar, ou se faz `.preload(Product::category)` na query, ou se chama `p.category(&db).await?` (lazy explícito, com `await` visível). O detector de N+1 alerta em dev quando um lazy load acontece dentro de um loop.
3. **Não há callbacks.** Normalização e valores derivados ficam nos **changesets**. Efeitos colaterais ficam em **eventos** e **jobs**.

### Changesets (inspirados no Ecto)

`prepare` é um método `fn prepare(&mut self)` do próprio changeset, e essa é a forma definitiva ([ADR 0004](decisoes/0004-records-e-changesets.md)): colunas derivadas são campos `#[serde(skip)]` preenchidos nele. O que depende do `db/schema.rs` (M2.3) são `Money` e as validações com banco.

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

Hoje (M2.3), um escopo é uma função comum que devolve `QueryOf<Self>` ou `Expr<Self>` (§4.4). A macro `#[scopes]`, que encadeia escopos como métodos, está planejada:

```rust
#[scopes]
impl Product {
    pub fn published(q: QueryOf<Self>) -> QueryOf<Self> { q.filter(products::published.eq(true)) }
    pub fn in_stock(q: QueryOf<Self>) -> QueryOf<Self> { q.filter(products::stock.gt(0)) }
    pub fn search(q: QueryOf<Self>, term: &str) -> QueryOf<Self> {
        q.filter(products::name.ilike(format!("%{term}%")))  // bind seguro, ilike traduzido por dialeto
    }
}

Product::query().published().in_stock().search("tênis").all(&db).await?;
```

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
| `NULL` | `col.is_null()`, `col.is_not_null()` (só em colunas `Option<T>`) |
| Texto | `col.contains(t)`, `col.starts_with(t)`, `col.icontains(t)` (sem curingas; `%` e `_` são literais) |
| Combinação | `a.and(b)`, `a.or(b)`, `a.not()`; `.filter(..)` repetido soma com `AND` |
| Ordem | `.order(col.asc())`, `.order(col.desc())`; o `id` sempre desempata; `NULL` por último em `asc` e primeiro em `desc`, nos dois bancos |
| Execução | `.all`, `.first` (`Option`), `.count`, `.exists`, `.limit(n)`, `.offset(n)` |
| Exclusão | `.delete_all` (devolve as linhas apagadas; sem filtro, `RORS-DB-016`), `.delete_all_rows` (a tabela inteira, explícito) |
| Paginação | `.paginate(página, tamanho)` → `Paginated<T>`: `{"items", "page", "per_page", "total", "total_pages"}`, tamanho entre 1 e 1000; `Paginated::new` monta o mesmo envelope fora do banco |
| Busca única | `Record::find_by(expr, &db)` → o Record ou `404` (`RORS-DB-012`); `query().filter(..).first(..)` para `Option` |

- **Tipos verificados na compilação:** o operando tem o tipo da coluna (`&str` vale em colunas de texto; referências, como `eq_any(&ids)`, também). Numa coluna `Option<T>`, `eq` recebe `T`, e `= NULL` não compila. Uma condição de `Product` não entra numa consulta de `Category`.
- **`QueryOf<R>`:** é o tipo da consulta (no prelude). Um escopo é uma função `fn publicados() -> QueryOf<Self>`. O nome evita conflito com o extrator `Query`.
- **Limites:** `or` e `filter` em laço não aumentam a profundidade da condição; alternar `and`, `or` e `not` aumenta, e acima de 32 níveis a consulta falha com `RORS-DB-017`. `limit(n)` não tem teto: para valores vindos do cliente, use `paginate`.
- **Mesmo comportamento nos dois bancos:** `contains` e `starts_with` diferenciam maiúsculas no SQLite e no PostgreSQL. `icontains` compara em minúsculas; no SQLite, só para letras ASCII. Essas buscas não usam índice. No SQLite, `Timestamp` e o `DEFAULT` de `t.timestamps()` são gravados com largura fixa, para comparar em ordem cronológica.
- **Módulo de colunas:** o nome é o da tabela. Para dois Records da mesma tabela no mesmo módulo, use `#[record(columns = "outro_nome")]`. Os tipos dos campos são resolvidos com `use super::*`, então escreva-os importados ou com caminho absoluto.
- **Duas consultas no `paginate`:** total e página. Numa transação (`&mut tx`), os dois ficam consistentes.

Ainda não disponível: joins, projeções em tupla (`select`), `group_by` e agregações (M2.4, com as associações), upsert, `update_all`, paginação por cursor, `stream` e `explain`.

### Design completo (planejado)

```rust
let rows = Product::query()
    .join(Product::category)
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

Para relatórios, CTEs, window functions e recursos específicos do banco:

```rust
#[derive(Row, Serialize, Contract)]
pub struct TopSeller { pub id: ProductId, pub name: String, pub sold: i64 }

let top: Vec<TopSeller> = sql!(
    "SELECT p.id, p.name, SUM(oi.quantity) AS sold
       FROM products p
       JOIN order_items oi ON oi.product_id = p.id
      WHERE oi.created_at > {since}
      GROUP BY p.id, p.name
      ORDER BY sold DESC
      LIMIT {limit}"
).fetch_all(&db).await?;
```

- `{since}` e `{limit}` viram **binds**, nunca interpolação de string.
- A macro valida tabelas, colunas e tipos contra o `db/schema.rs`. Para recursos que o parser não cobre (funções exóticas), `sql!(unchecked: "...")` usa a validação online do banco durante `rors check sql`, com cache em `.rors/queries/` para o CI offline.
- O resultado é mapeado para um struct `Row`, que pode ser exatamente o mesmo usado nos níveis 1 e 2.

## 4.6 Query Builder: referência completa

| Necessidade | Sintaxe | SQL gerado (PostgreSQL) |
|-------------|---------|-------------------------|
| Filtros | `.filter(products::stock.gt(0).and(products::published.eq(true)))` | `WHERE stock > $1 AND published = $2` |
| OR / NOT | `.filter(products::stock.eq(0).or(products::published.not()))` | `WHERE stock = $1 OR NOT published` |
| IN / subquery | `.filter(products::category_id.eq_any(Category::query().featured().select(categories::id)))` | `WHERE category_id IN (SELECT id …)` |
| NULL | `.filter(products::deleted_at.is_null())` | `WHERE deleted_at IS NULL` |
| Agregações | `.group_by(products::category_id).select((products::category_id, count_star(), avg(products::price)))` | `GROUP BY … ` → `Vec<(CategoryId, i64, Option<Decimal>)>` |
| HAVING | `.having(count_star().gt(10))` | `HAVING COUNT(*) > $1` |
| EXISTS | `.filter(exists(Review::query().filter(reviews::product_id.eq(products::id))))` | subquery correlacionada |
| CTE | `with_cte("top", |q| …).from("top")` | `WITH top AS (…)` |
| Window | `.select((products::name, row_number().over(partition_by(products::category_id).order(products::price.desc()))))` | `ROW_NUMBER() OVER (…)` |
| Locking | `.for_update().skip_locked()` | `FOR UPDATE SKIP LOCKED` (ou equivalente por dialeto) |
| Paginação por offset | `.paginate(page, 24)` | `LIMIT/OFFSET` + contagem opcional |
| Paginação por cursor | `.cursor_after(products::created_at, cursor, 24)` | keyset pagination (estável para APIs) |
| Streaming | `.stream(&db)` → `impl Stream<Item = Result<Product>>` | cursor do servidor, memória constante |
| Lotes | `.find_in_batches(1000, |batch| async { … })` | iteração por chave primária |
| Insert em massa | `Product::insert_all(forms, &tx)` | `INSERT … VALUES (…),(…)` em chunks por limite de binds |
| Upsert | `Product::upsert(form).on_conflict(products::slug).update([products::price])` | `ON CONFLICT … DO UPDATE` / `MERGE` |
| Update em massa | `Product::query().filter(…).update_all(|c| c.published(false), &tx)` | `UPDATE … WHERE …` (validações não rodam e o tipo `BulkUpdate` deixa isso explícito) |
| Explain | `.explain(&db)` (dev) | `EXPLAIN ANALYZE` mostrado no painel `/_rors` |

## 4.7 Relacionamentos

As associações são declaradas no `#[record(...)]` e geram três coisas: o **método de navegação** (lazy explícito), o **descritor** usado no eager loading (`Product::category`) e o **join tipado** usado no query builder (`.join(Product::category)`).

| Tipo | Declaração | Banco | Navegação |
|------|------------|-------|-----------|
| **belongs_to** | `belongs_to(Category)` | `products.category_id` com FK | `Assoc<Category>` |
| **belongs_to opcional** | `belongs_to(Brand, optional)` | coluna `NULL`-ável | `Assoc<Option<Brand>>` |
| **has_one** | `has_one(Inventory)` | `inventories.product_id UNIQUE` | `Assoc<Option<Inventory>>` |
| **has_many** | `has_many(Review)` | `reviews.product_id` | `Assoc<Vec<Review>>` |
| **has_many through** | `has_many(Tag, through = ProductTag)` | tabela de junção com Record próprio | `Assoc<Vec<Tag>>` |
| **many_to_many simples** | `many_to_many(Tag, join_table = "product_tags")` | tabela de junção sem Record | `Assoc<Vec<Tag>>` |
| **Autorreferência** | `belongs_to(Category, as = "parent", fk = "parent_id")` + `has_many(Category, as = "children", fk = "parent_id")` | árvore | `Assoc<Option<Category>>` / `Assoc<Vec<Category>>` |
| **Polimórfica** | `belongs_to_poly(commentable: [Product, Order])` | `commentable_type` + `commentable_id` | `Assoc<Commentable>` (**enum gerado**, então o `match` é exaustivo) |
| **Ordenada / filtrada** | `has_many(Review, scope = "approved", order = "created_at desc")` | — | `Assoc<Vec<Review>>` |

Decisões que diferem do Rails:

- **Integridade no banco, não no ORM.** `dependent: :destroy` não existe. `rors g model` gera FK com `ON DELETE` explícito (`cascade`, `restrict`, `set_null`). Quando a exclusão precisa de efeito colateral (apagar o arquivo no S3, por exemplo), isso vira um **evento** `ProductDeleted`.
- **Polimorfismo tipado.** Em vez de uma string com nome de classe, o RoRs gera `enum Commentable { Product(Product), Order(Order) }`. Adicionar um novo tipo quebra a compilação em todos os `match`, o que é o desejado.
- **Sem `counter_cache` por callback.** Contadores usam colunas atualizadas no mesmo comando SQL (`.increment(products::reviews_count)`) ou uma view materializada.
- **Escrita aninhada é explícita.** `accepts_nested_attributes_for` vira um changeset composto (`OrderForm { items: Vec<OrderItemForm> }`) com `insert_all` dentro da transação.

## 4.8 Lazy loading (explícito e visível)

No Rails, `product.category` dispara uma query de forma invisível. No RoRs, toda ida ao banco tem um `.await` visível no código:

```rust
let product = Product::find(id, &db).await?;

// 1. Navegação lazy: retorna o valor e não altera o record
let category: Category = product.category(&db).await?;

// 2. Carregar no próprio record (exige &mut): as próximas leituras não vão ao banco
let mut product = product;
product.load(Product::category, &db).await?;
let name = &product.category.get()?.name;          // Ok: já está carregado
```

**Proteções contra N+1:**

| Modo | Comportamento | Padrão |
|------|---------------|--------|
| `strict_loading = "error"` | Lazy load sobre um record que veio de uma coleção retorna erro, com a sugestão do `preload` correto | **test** |
| `strict_loading = "warn"` | Executa, mas registra o N+1 no painel `/_rors` com a linha do código e a sugestão | **development** |
| `strict_loading = "off"` | Executa normalmente, e a métrica `rors_db_n_plus_one_total` continua sendo emitida | **production** |
| `.lazy_batch()` | Records carregados na mesma query compartilham um *load group*. No primeiro lazy load, o framework carrega a associação **de todos de uma vez** (1 query em vez de N) | opt-in por query |

```rust
// Com lazy_batch: 2 queries no total, mesmo acessando dentro do loop
let products = Product::query().published().lazy_batch().all(&db).await?;
for p in &products {
    let c = p.category(&db).await?;   // a 1ª chamada carrega as categorias de todos os produtos
}
```

## 4.9 Eager loading (com garantia em compilação quando necessário)

Há duas estratégias, que o desenvolvedor escolhe pelo nome do método:

| Método | Estratégia | Quando usar |
|--------|------------|-------------|
| `.preload(assoc)` | Query separada com `WHERE fk IN (…)` | **Padrão.** Coleções (`has_many`) e grafos profundos, porque evita a explosão cartesiana |
| `.join_load(assoc)` | `LEFT JOIN` na mesma query | `belongs_to` e `has_one`, ou quando se filtra pela associação |
| `.preload(assoc.filter(…).order(…).limit_per(n))` | Preload filtrado, com limite por pai (window function) | "Os 3 reviews mais recentes de cada produto" |
| `.preload(Product::category.then(Category::parent))` | Preload aninhado | Grafos profundos |

```rust
// Grafo completo em 3 queries, independente do número de produtos
let products = Product::query()
    .published()
    .join_load(Product::category)
    .preload(Product::reviews.filter(reviews::approved.eq(true)).order(reviews::created_at.desc()).limit_per(3))
    .preload(Product::tags)
    .all(&db)
    .await?;

for p in &products {
    println!("{} ({})", p.name, p.category.get()?.name);  // sem query
}
```

**Garantia em compilação.** Com `Assoc<T>`, um acesso a uma associação não carregada é detectado em tempo de execução, com erro claro. Para os caminhos críticos, o método `.with(...)` muda o **tipo de retorno**, e o compilador passa a garantir que os dados existem:

```rust
let rows: Vec<With<Product, (Category, Vec<Review>)>> = Product::query()
    .with((Product::category, Product::reviews))
    .all(&db)
    .await?;

for row in &rows {
    let cat: &Category = row.category();        // sem Result: o tipo prova que foi carregado
    let reviews: &[Review] = row.reviews();
}
```

**Eager loading para GraphQL e Bridge.** O mesmo mecanismo alimenta o `DataLoader` automático do módulo GraphQL (§[8.6](08-sistema-web.md)): associações pedidas por vários resolvers na mesma requisição são agrupadas em uma única query por associação.

## 4.10 Transações, multi-banco e multi-tenant

```rust
let tx = ctx.db().begin().await?;                 // ou .begin_with(Isolation::Serializable)
let sp = tx.savepoint().await?;                 // savepoints aninhados
sp.rollback().await?;
tx.commit().await?;                             // drop sem commit = rollback automático (RAII)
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

Planejado (incrementos seguintes do M2): réplicas de leitura e bancos adicionais. O formato será decidido em ADR antes da implementação, sem misturar nomes de bancos com as chaves `url` e `pool` de `[database]` (por exemplo, `[databases.<nome>]`).

```rust
#[derive(Record)]
#[record(table = "invoices", database = "analytics")]
pub struct LegacyInvoice { ... }
```

**Multi-tenancy:**
- **Por linha:** `#[record(tenant = "account_id")]` aplica o filtro automaticamente a toda query feita com um `Ctx` que tem tenant. Uma query sem tenant em um record tenant-scoped é erro em tempo de execução, e `rors check` também acusa.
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
        t.string("slug").unique();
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
- **Tipos:** `string`, `text`, `integer`, `big_integer`, `boolean`, `float`, `decimal(p, s)`, `date`, `timestamp`, `uuid`, `json`, `binary` e `references(coluna, tabela)`, traduzidos para cada dialeto (`JSONB`, `TIMESTAMPTZ` e `UUID` no PostgreSQL; `TEXT`, `TIMESTAMP` e `BLOB` no SQLite).
- **Validação antes de executar:** identificadores precisam ser `snake_case` (até 63 caracteres) e são sempre citados; coluna `NOT NULL` adicionada sem `default` a uma tabela existente é recusada. Todo o SQL do lote é gerado antes da primeira instrução (`RORS-DB-009`).
- **Execução:** uma transação por migration, registrada em `rors_schema_migrations`. Migrations concorrentes são serializadas (`BEGIN IMMEDIATE` no SQLite, *advisory lock* no PostgreSQL). Se uma falha, só ela é desfeita (`RORS-DB-007`); as anteriores do lote ficam aplicadas.
- **Comandos:** `rors db migrate`, `rors db rollback [--steps N]` e `rors db status [--json]`, também disponíveis no binário da aplicação (`./app db migrate`). Migration aplicada no banco e ausente do código bloqueia `migrate` e `rollback` (`RORS-DB-008`).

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
| `RORS-VAL-001` | changeset inválido, valor já em uso numa coluna única ou referência inexistente (`422`, com erros por campo) |

Planejado para os próximos incrementos:

- chave primária UUIDv7 configurável em `[conventions]`, `t.string(...).limit(n)` e índices declarados na coluna;
- `m.sql_for(Dialect::Postgres, "...")` para trechos específicos de um dialeto;
- `rors generate migration` e a regeneração de `db/schema.rs` depois de cada `db migrate` (M2.3/M2.4).
- **Lint de migrations** (`rors db lint`, executado também no `rors build`):
  - índice sem `CONCURRENTLY` em tabela grande no PostgreSQL;
  - `NOT NULL` sem default em tabela com dados;
  - renomear coluna em uso (sugere a estratégia expand/contract);
  - remoção de coluna ainda referenciada no código (verificada contra o schema e os Records).
- As migrations são **embutidas no binário**, e `./app db migrate` roda no release, sem precisar de toolchain no servidor.

**Migrations de dados** ficam separadas das de schema (`db/data_migrations/`). Elas rodam em lotes (`find_in_batches`), podem ser retomadas após falha e não bloqueiam o deploy (`rors g data_migration BackfillProductSlugs`).

**Zero downtime (expand/contract).** Mudanças destrutivas são divididas em fases que o gerador produz e o lint verifica:

| Fase | Deploy | Exemplo: renomear `stock` → `quantity` |
|------|--------|----------------------------------------|
| 1. Expand | N | Cria `quantity`. O Record escreve nas duas colunas (`#[record(dual_write(stock))]`) |
| 2. Migrate | N | Data migration copia `stock` → `quantity` em lotes |
| 3. Switch | N+1 | O código passa a ler `quantity`, e `stock` fica marcado como `#[deprecated_column]` |
| 4. Contract | N+2 | Remove `stock`. O lint bloqueia se ainda houver referência no código |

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
