//! Contrato do `#[derive(Record)]` e do `#[derive(Changeset)]` (M2.2, ADR 0004), do query
//! builder com colunas tipadas (M2.3, ADR 0005) e das associações (M2.4, ADR 0006).
//!
//! Os mesmos cenários rodam no SQLite (sempre) e no PostgreSQL (quando
//! `RORS_TEST_POSTGRES_URL` está definida; o CI tem um job com o serviço). No PostgreSQL,
//! cada cenário roda num schema próprio e descartável.

#![expect(clippy::unwrap_used, clippy::panic, reason = "auxiliares de teste: falhar cedo é a asserção")]

use std::future::Future;
use std::time::Duration;

use rors::__private::MigrationDef;
use rors::config::DatabaseSection;
use rors::prelude::*;
use rors::record::{Date, Db, DbError, Dialect, Id, MAX_PAGE_SIZE, Migrator, Timestamp};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------------------------
// Records e changesets de teste
// ---------------------------------------------------------------------------------------------

#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[expect(
    clippy::duplicated_attributes,
    reason = "falso positivo do clippy: duas associações com o mesmo alvo (`Post`) são declarações diferentes"
)]
#[record(
    table = "authors",
    timestamps,
    has_many(Post),
    has_one(Sample),
    has_many(Post, name = "drafts", scope = "drafts", order = "title desc"),
    has_one(Post, name = "latest_post", order = "id desc"),
    has_one(Post, name = "first_draft", scope = "drafts")
)]
pub struct Author {
    pub id: AuthorId,
    pub name: String,
    pub email: String,
    pub bio: Option<String>,
    pub age: Option<i32>,
    pub score: f64,
    pub active: bool,
    pub born_on: Option<Date>,
    pub avatar: Option<Vec<u8>>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

fn not_reserved(name: &str) -> Result<(), String> {
    if name.eq_ignore_ascii_case("admin") { Err("é um nome reservado".into()) } else { Ok(()) }
}

#[derive(Changeset, Debug, Clone, Deserialize)]
#[changeset(for = Author, prepare)]
#[serde(deny_unknown_fields)]
pub struct NewAuthor {
    #[validate(not_blank, length(max = 60), custom = not_reserved)]
    pub name: String,
    #[validate(email)]
    pub email: String,
    #[validate(length(min = 3, max = 500))]
    pub bio: Option<String>,
    #[validate(range(min = 0, max = 150))]
    pub age: Option<i32>,
    #[validate(range(min = 0.0, max = 10.0))]
    pub score: f64,
    pub active: bool,
    pub born_on: Option<Date>,
    pub avatar: Option<Vec<u8>>,
    /// Não é coluna: só existe na entrada.
    #[changeset(skip)]
    #[serde(default)]
    pub accept_terms: bool,
}

impl NewAuthor {
    fn prepare(&mut self) {
        self.name = self.name.trim().to_owned();
        self.email = self.email.trim().to_lowercase();
    }
}

/// Escrita aninhada (ADR 0158): o autor e os posts dele num formulário só.
#[derive(Changeset, Debug)]
#[changeset(for = Author, prepare)]
pub struct AuthorWithPosts {
    #[validate(not_blank)]
    pub name: String,
    pub email: String,
    pub score: f64,
    pub active: bool,
    #[changeset(nested(foreign_key = author_id))]
    #[validate(length(max = 3))]
    pub posts: Vec<PostDraft>,
    #[changeset(nested(foreign_key = author_id))]
    pub pinned: Option<PostDraft>,
}

impl AuthorWithPosts {
    /// Roda depois do `prepare` dos posts: o título já vem sem espaços.
    fn prepare(&mut self) {
        if self.name.is_empty() {
            self.name = self.posts.first().map(|p| format!("Autor de {}", p.title)).unwrap_or_default();
        }
    }
}

#[derive(Changeset, Debug)]
#[changeset(for = Post, prepare)]
pub struct PostDraft {
    pub author_id: AuthorId,
    #[validate(not_blank, length(max = 20))]
    pub title: String,
}

impl PostDraft {
    fn prepare(&mut self) {
        self.title = self.title.trim().to_owned();
    }
}

/// Escrita aninhada em dois níveis (ADR 0273): o autor, os posts e as etiquetas de cada post.
#[derive(Changeset, Debug)]
#[changeset(for = Author)]
pub struct AuthorWithTaggedPosts {
    pub name: String,
    pub email: String,
    pub score: f64,
    pub active: bool,
    #[changeset(nested(foreign_key = author_id))]
    pub posts: Vec<PostWithTags>,
}

#[derive(Changeset, Debug)]
#[changeset(for = Post, prepare)]
pub struct PostWithTags {
    pub author_id: AuthorId,
    #[validate(not_blank)]
    pub title: String,
    #[changeset(nested(foreign_key = post_id))]
    pub taggings: Vec<NewTagging>,
}

impl PostWithTags {
    fn prepare(&mut self) {
        self.title = self.title.trim().to_owned();
    }
}

/// Atualização parcial: outro changeset, com menos campos.
#[derive(Changeset, Debug)]
#[changeset(for = Author)]
pub struct Rename {
    #[validate(not_blank)]
    pub name: String,
}

#[derive(Record, Debug, Clone, PartialEq, Serialize)]
#[record(
    table = "posts",
    belongs_to(Author),
    has_many(Tag, through = Tagging),
    has_many(Tag, name = "labels", through = Tagging, fk = "post_id", target_fk = "tag_id")
)]
pub struct Post {
    pub id: PostId,
    pub author_id: AuthorId,
    pub title: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = Post)]
pub struct NewPost {
    pub author_id: AuthorId,
    #[validate(length(min = 1, max = 200))]
    pub title: String,
}

#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "tags")]
pub struct Tag {
    pub id: TagId,
    pub name: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = Tag)]
pub struct NewTag {
    pub name: String,
}

/// Junção `posts` ↔ `tags`.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "taggings")]
pub struct Tagging {
    pub id: TaggingId,
    pub post_id: PostId,
    pub tag_id: TagId,
}

#[derive(Changeset, Debug)]
#[changeset(for = Tagging)]
pub struct NewTagging {
    pub post_id: PostId,
    pub tag_id: TagId,
}

impl Post {
    /// Escopo usado por `authors::drafts`: títulos que começam com "Rascunho".
    pub fn drafts(q: QueryOf<Self>) -> QueryOf<Self> {
        q.filter(posts::title.starts_with("Rascunho"))
    }
}

/// Atualização que não grava nada: só campos que não são colunas.
#[derive(Changeset, Debug)]
#[changeset(for = Post)]
pub struct Noop {
    #[changeset(skip)]
    pub note: String,
}

/// Atualização de um Record sem timestamps.
#[derive(Changeset, Debug)]
#[changeset(for = Post)]
pub struct Retitle {
    pub title: String,
}

/// Uma coluna opcional de cada tipo, para NULL tipado nos dois dialetos.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "samples", belongs_to(Author))]
pub struct Sample {
    pub id: SampleId,
    pub flag: Option<bool>,
    pub small: Option<i32>,
    pub big: Option<i64>,
    pub ratio: Option<f64>,
    pub label: Option<String>,
    pub at: Option<Timestamp>,
    pub day: Option<Date>,
    pub author_id: Option<AuthorId>,
}

#[derive(Changeset, Debug, Clone)]
#[changeset(for = Sample)]
pub struct NewSample {
    pub flag: Option<bool>,
    pub small: Option<i32>,
    pub big: Option<i64>,
    pub ratio: Option<f64>,
    pub label: Option<String>,
    pub at: Option<Timestamp>,
    pub day: Option<Date>,
    pub author_id: Option<AuthorId>,
}

/// Lê `authors.name` como número: o tipo não corresponde ao da coluna. Segundo Record da
/// mesma tabela no módulo: as colunas tipadas vão para outro módulo.
#[derive(Record, Debug)]
#[record(table = "authors", columns = "wrong_authors")]
pub struct WrongAuthor {
    pub id: Id<WrongAuthor>,
    pub name: i64,
}

/// Árvore: autorreferência com nomes e chave explícitos.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(
    table = "nodes",
    belongs_to(Node, name = "parent", fk = "parent_id"),
    has_many(Node, name = "children", fk = "parent_id")
)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub parent_id: Option<NodeId>,
}

#[derive(Changeset, Debug)]
#[changeset(for = Node)]
pub struct NewNode {
    pub name: String,
    pub parent_id: Option<NodeId>,
}

/// Enum gravado como texto (ADR 0076).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, rors::record::DbEnum)]
#[serde(rename_all = "snake_case")]
pub enum TicketState {
    Open,
    InReview,
    Closed,
}

#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "tickets")]
pub struct Ticket {
    pub id: TicketId,
    pub state: TicketState,
    pub previous: Option<TicketState>,
}

#[rors::record::scopes]
impl Ticket {
    /// Os que estão no estado `state`.
    pub fn in_state(q: QueryOf<Self>, state: TicketState) -> QueryOf<Self> {
        q.filter(tickets::state.eq(state))
    }

    pub fn never_reopened(q: QueryOf<Self>) -> QueryOf<Self> {
        q.filter(tickets::previous.is_null())
    }

    pub fn newest_first(q: QueryOf<Self>) -> QueryOf<Self> {
        q.order(tickets::id.desc())
    }

    /// Fica como está: não recebe `QueryOf<Self>`.
    pub fn label(&self) -> &'static str {
        rors::record::DbEnum::as_str(&self.state)
    }
}

#[derive(Changeset, Debug, Deserialize)]
#[changeset(for = Ticket)]
#[serde(deny_unknown_fields)]
pub struct NewTicket {
    pub state: TicketState,
    pub previous: Option<TicketState>,
}

/// Soft delete (ADR 0148): as duas pontas de uma associação.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "shelves", soft_delete, has_many(Book))]
pub struct Shelf {
    pub id: ShelfId,
    pub name: String,
    pub deleted_at: Option<Timestamp>,
}

#[derive(Changeset, Debug)]
#[changeset(for = Shelf)]
pub struct NewShelf {
    pub name: String,
}

#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "books", soft_delete, belongs_to(Shelf))]
pub struct Book {
    pub id: BookId,
    pub shelf_id: ShelfId,
    pub title: String,
    pub deleted_at: Option<Timestamp>,
}

#[derive(Changeset, Debug)]
#[changeset(for = Book)]
pub struct NewBook {
    pub shelf_id: ShelfId,
    pub title: String,
}

/// Associação polimórfica (ADR 0154): uma nota sobre um autor ou um post.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "notes", belongs_to_poly(subject: [Author, Post]))]
pub struct Note {
    pub id: NoteId,
    pub subject_type: String,
    pub subject_id: i64,
    pub body: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = Note)]
pub struct NewNote {
    pub subject_type: String,
    pub subject_id: i64,
    pub body: String,
}

/// Soft delete numa junção: `readers` ↔ `books` por `loans`.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(
    table = "readers",
    has_many(Book, through = Loan),
    many_to_many(Book, name = "wishlist", join_table = "wishes")
)]
pub struct Reader {
    pub id: ReaderId,
    pub name: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = Reader)]
pub struct NewReader {
    pub name: String,
}

#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "loans", soft_delete)]
pub struct Loan {
    pub id: LoanId,
    pub reader_id: ReaderId,
    pub book_id: BookId,
    pub deleted_at: Option<Timestamp>,
}

#[derive(Changeset, Debug)]
#[changeset(for = Loan)]
pub struct NewLoan {
    pub reader_id: ReaderId,
    pub book_id: BookId,
}

/// Auditoria (ADR 0348): cada mudança grava uma linha em `rors_audits`.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "memos", soft_delete, audited)]
pub struct Memo {
    pub id: MemoId,
    pub title: String,
    pub body: String,
    pub deleted_at: Option<Timestamp>,
}

#[derive(Changeset, Debug)]
#[changeset(for = Memo)]
pub struct NewMemo {
    pub title: String,
    pub body: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = Memo)]
pub struct RenameMemo {
    pub title: String,
}

/// Escrita aninhada num Record auditado (ADR 0349): a ata e os itens dela.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "memo_items", audited)]
pub struct MemoItem {
    pub id: MemoItemId,
    pub memo_id: MemoId,
    pub text: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = MemoItem)]
pub struct NewMemoItem {
    pub memo_id: MemoId,
    pub text: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = Memo)]
pub struct MemoWithItems {
    pub title: String,
    pub body: String,
    #[changeset(nested(foreign_key = memo_id))]
    pub items: Vec<NewMemoItem>,
}

/// Colunas UUID (ADR 0417): uma obrigatória e única, outra anulável.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "tokens")]
pub struct Token {
    pub id: TokenId,
    pub public_id: rors::record::Uuid,
    pub parent: Option<rors::record::Uuid>,
}

#[derive(Changeset, Debug)]
#[changeset(for = Token)]
pub struct NewToken {
    pub public_id: rors::record::Uuid,
    pub parent: Option<rors::record::Uuid>,
}

/// A mesma tabela lida como texto, para gravar no `BLOB` do SQLite um valor que não é UUID.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "tokens", columns = "raw_tokens")]
pub struct RawToken {
    pub id: RawTokenId,
    pub public_id: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = RawToken)]
pub struct NewRawToken {
    pub public_id: String,
}

/// Coluna JSON (ADR 0359): um tipo próprio e um documento livre opcional.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Specs {
    pub weight: u32,
    pub tags: Vec<String>,
    /// Chaves que não são texto: o JSON não as representa e a gravação é recusada.
    pub layout: Option<std::collections::BTreeMap<(u8, u8), u8>>,
}

#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "gadgets")]
pub struct Gadget {
    pub id: GadgetId,
    pub specs: rors::record::Json<Specs>,
    pub extra: Option<rors::record::Json<serde_json::Value>>,
}

#[derive(Changeset, Debug)]
#[changeset(for = Gadget)]
pub struct NewGadget {
    pub specs: rors::record::Json<Specs>,
    pub extra: Option<rors::record::Json<serde_json::Value>>,
}

/// A mesma tabela lida como documento livre, para gravar um JSON fora do formato de `Specs`.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "gadgets", columns = "loose_gadgets")]
pub struct LooseGadget {
    pub id: LooseGadgetId,
    pub specs: rors::record::Json<serde_json::Value>,
    pub extra: Option<rors::record::Json<serde_json::Value>>,
}

#[derive(Changeset, Debug)]
#[changeset(for = LooseGadget)]
pub struct NewLooseGadget {
    pub specs: rors::record::Json<serde_json::Value>,
}

/// Expand/contract (ADR 0350): o Record ainda lê `stock` e grava o mesmo valor em `quantity`.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "bins", dual_write(stock = "quantity"), audited)]
pub struct Bin {
    pub id: BinId,
    pub label: String,
    pub stock: i32,
}

#[derive(Changeset, Debug)]
#[changeset(for = Bin)]
pub struct NewBin {
    pub label: String,
    pub stock: i32,
}

#[derive(Changeset, Debug)]
#[changeset(for = Bin)]
pub struct Restock {
    pub stock: i32,
}

/// A mesma tabela vista pelo código do deploy seguinte, que já lê a coluna nova.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "bins", columns = "bins_next")]
pub struct BinNext {
    pub id: BinNextId,
    pub label: String,
    pub stock: i32,
    pub quantity: Option<i32>,
}

/// Uma linha gravada antes do expand: `quantity` ainda nula.
#[derive(Changeset, Debug)]
#[changeset(for = BinNext)]
pub struct OldBin {
    pub label: String,
    pub stock: i32,
}

/// A mesma tabela vista pelo código da fase "switch" (ADR 0369): lê só `quantity` e marca `stock`,
/// que ainda é NOT NULL no schema dos testes.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "bins", columns = "bins_switched", deprecated_column = "stock")]
pub struct BinSwitched {
    pub id: BinSwitchedId,
    pub label: String,
    pub quantity: Option<i32>,
}

#[derive(Changeset, Debug)]
#[changeset(for = BinSwitched)]
pub struct SwitchedBin {
    pub label: String,
    pub quantity: Option<i32>,
}

/// Multi-tenant por linha (ADR 0387): `issues` e `remarks` são separados por `account_id`.
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "orgs")]
pub struct Org {
    pub id: OrgId,
    pub name: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = Org)]
pub struct NewOrg {
    pub name: String,
}

#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "issues", tenant = "account_id", has_many(Remark), many_to_many(Label, join_table = "issue_labels"))]
pub struct Issue {
    pub id: IssueId,
    pub account_id: OrgId,
    pub code: String,
    pub title: String,
}

/// Sem a coluna do tenant: a inclusão usa o do escopo.
#[derive(Changeset, Debug)]
#[changeset(for = Issue)]
pub struct NewIssue {
    pub code: String,
    pub title: String,
}

/// Com a coluna do tenant: precisa ser a do escopo.
#[derive(Changeset, Debug)]
#[changeset(for = Issue)]
pub struct IssueIn {
    pub account_id: OrgId,
    pub code: String,
    pub title: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = Issue)]
pub struct RetitleIssue {
    pub title: String,
}

#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "remarks", tenant = "account_id", belongs_to(Issue))]
pub struct Remark {
    pub id: RemarkId,
    pub account_id: OrgId,
    pub issue_id: IssueId,
    pub body: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = Remark)]
pub struct NewRemark {
    pub issue_id: IssueId,
    pub body: String,
}

/// Etiqueta de um tenant, ligada aos tickets pela junção `issue_labels` (ADR 0407).
#[derive(Record, Debug, Clone, PartialEq)]
#[record(table = "labels", tenant = "account_id")]
pub struct Label {
    pub id: LabelId,
    pub account_id: OrgId,
    pub name: String,
}

#[derive(Changeset, Debug)]
#[changeset(for = Label)]
pub struct NewLabel {
    pub name: String,
}

fn schema(m: &mut Migration) {
    m.create_table("orgs", |t| {
        t.string("name");
    });
    m.create_table("issues", |t| {
        t.references("account_id", "orgs");
        t.string("code").unique();
        t.string("title");
    });
    m.create_table("remarks", |t| {
        t.references("issue_id", "issues");
        t.references("account_id", "orgs");
        t.string("body");
    });
    m.create_table("labels", |t| {
        t.references("account_id", "orgs");
        t.string("name");
    });
    m.add_index("labels", &["account_id"]);
    m.create_table("issue_labels", |t| {
        t.references("issue_id", "issues");
        t.references("label_id", "labels");
    });
    m.add_unique_index("issue_labels", &["issue_id", "label_id"]);
    m.create_table("bins", |t| {
        t.string("label").unique();
        t.integer("stock");
        t.integer("quantity").nullable();
    });
    rors::record::create_audits_table(m);
    m.create_table("gadgets", |t| {
        t.json("specs");
        t.json("extra").nullable();
    });
    m.create_table("tokens", |t| {
        t.uuid("public_id").unique();
        t.uuid("parent").nullable();
    });
    m.create_table("memos", |t| {
        t.string("title");
        t.text("body");
        t.timestamp("deleted_at").nullable();
    });
    m.create_table("memo_items", |t| {
        t.references("memo_id", "memos");
        t.string("text");
    });
    m.create_table("authors", |t| {
        t.string("name");
        t.string("email").unique();
        t.text("bio").nullable();
        t.integer("age").nullable();
        t.float("score");
        t.boolean("active");
        t.date("born_on").nullable();
        t.binary("avatar").nullable();
        t.timestamps();
    });
    m.create_table("posts", |t| {
        t.references("author_id", "authors");
        t.string("title");
    });
    m.add_unique_index("posts", &["author_id", "title"]);
    m.create_table("samples", |t| {
        t.boolean("flag").nullable();
        t.integer("small").nullable();
        t.big_integer("big").nullable();
        t.float("ratio").nullable();
        t.text("label").nullable();
        t.timestamp("at").nullable();
        t.date("day").nullable();
        t.references("author_id", "authors").nullable();
    });
    m.create_table("nodes", |t| {
        t.string("name");
        t.references("parent_id", "nodes").nullable();
    });
    m.create_table("tags", |t| {
        t.string("name");
    });
    m.create_table("taggings", |t| {
        t.references("post_id", "posts");
        t.references("tag_id", "tags");
    });
    m.create_table("tickets", |t| {
        t.string("state").limit(20);
        t.string("previous").limit(20).nullable();
    });
    m.create_table("shelves", |t| {
        t.string("name");
        t.timestamp("deleted_at").nullable();
    });
    m.create_table("books", |t| {
        t.references("shelf_id", "shelves");
        t.string("title");
        t.timestamp("deleted_at").nullable();
    });
    m.create_table("notes", |t| {
        t.string("subject_type").limit(63);
        t.big_integer("subject_id");
        t.string("body");
    });
    m.add_index("notes", &["subject_type", "subject_id"]);
    m.create_table("readers", |t| {
        t.string("name");
    });
    m.create_table("loans", |t| {
        t.references("reader_id", "readers");
        t.references("book_id", "books");
        t.timestamp("deleted_at").nullable();
    });
    m.create_table("wishes", |t| {
        t.references("reader_id", "readers");
        t.references("book_id", "books");
    });
    m.add_unique_index("wishes", &["reader_id", "book_id"]);
}

const SCHEMA: MigrationDef = MigrationDef { version: 20261205100000, name: "schema", file: file!(), define: schema };

fn ana() -> NewAuthor {
    NewAuthor {
        name: "  Ana Souza ".into(),
        email: "Ana@Exemplo.COM".into(),
        bio: None,
        age: Some(34),
        score: 7.5,
        active: true,
        born_on: Date::from_ymd(1991, 3, 14),
        avatar: Some(vec![0, 159, 146, 150, 255]),
        accept_terms: true,
    }
}

fn author(name: &str, email: &str) -> NewAuthor {
    NewAuthor { name: name.into(), email: email.into(), bio: None, avatar: None, born_on: None, age: None, ..ana() }
}

// ---------------------------------------------------------------------------------------------
// Bancos de teste
// ---------------------------------------------------------------------------------------------

struct TestDb {
    db: Db,
    _guard: Option<tempfile::TempDir>,
    _schema: Option<DropSchema>,
}

/// Apaga o schema de teste ao sair, também quando o teste entra em pânico. Roda numa thread com
/// runtime próprio (o `Drop` não pode esperar), e sem isso cada execução deixava um schema no
/// banco de testes até esgotar a memória compartilhada do PostgreSQL.
struct DropSchema {
    base: String,
    schema: String,
}

impl Drop for DropSchema {
    fn drop(&mut self) {
        let (base, schema) = (self.base.clone(), self.schema.clone());
        let dropped = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
            rt.block_on(async {
                let section = DatabaseSection { url: base, ..Default::default() };
                let admin = Db::connect_lazy(&section, std::path::Path::new(".")).ok()?;
                // Um lock preso (transação esquecida por um teste) não pode travar a saída.
                #[cfg(feature = "postgres")]
                let done = {
                    let sql = format!("SET lock_timeout = '5s'; DROP SCHEMA IF EXISTS \"{schema}\" CASCADE");
                    rors::record::sqlx::raw_sql(rors::record::sqlx::AssertSqlSafe(sql))
                        .execute(admin.as_postgres()?)
                        .await
                        .ok()
                        .map(drop)
                };
                // Sem a feature `postgres`, não há schema para apagar.
                #[cfg(not(feature = "postgres"))]
                let done = {
                    drop(schema);
                    Some(())
                };
                admin.close().await;
                done
            })
        })
        .join();
        // Falhar ao apagar não pode derrubar o teste (nem um pânico em andamento): só avisa.
        if !matches!(dropped, Ok(Some(_))) {
            eprintln!("aviso: o schema de teste `{}` não foi apagado", self.schema);
        }
    }
}

async fn sqlite() -> TestDb {
    let dir = tempfile::tempdir().unwrap();
    let section = DatabaseSection { url: "sqlite://test.sqlite3".into(), ..Default::default() };
    let db = Db::connect_lazy(&section, dir.path()).unwrap();
    TestDb { db, _guard: Some(dir), _schema: None }
}

#[cfg(not(feature = "postgres"))]
async fn postgres(_scenario: &str) -> Option<TestDb> {
    assert!(
        std::env::var_os("RORS_TEST_REQUIRE_POSTGRES").is_none(),
        "RORS_TEST_REQUIRE_POSTGRES está definida, mas a feature `postgres` do `rors` está desligada"
    );
    None
}

#[cfg(feature = "postgres")]
async fn postgres(scenario: &str) -> Option<TestDb> {
    let Some(base) = std::env::var("RORS_TEST_POSTGRES_URL").ok().filter(|u| !u.is_empty()) else {
        assert!(
            std::env::var_os("RORS_TEST_REQUIRE_POSTGRES").is_none(),
            "RORS_TEST_REQUIRE_POSTGRES está definida, mas RORS_TEST_POSTGRES_URL não"
        );
        return None;
    };
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let schema = format!("rors_r_{scenario}_{}_{nanos}", std::process::id());

    let admin =
        Db::connect_lazy(&DatabaseSection { url: base.clone(), ..Default::default() }, std::path::Path::new("."))
            .unwrap();
    let pool = admin.as_postgres().unwrap();
    rors::record::sqlx::raw_sql(rors::record::sqlx::AssertSqlSafe(format!("CREATE SCHEMA \"{schema}\"")))
        .execute(pool)
        .await
        .unwrap();
    admin.close().await;

    let separator = if base.contains('?') { '&' } else { '?' };
    let url = format!("{base}{separator}options=-c%20search_path%3D{schema}");
    let db = Db::connect_lazy(&DatabaseSection { url, ..Default::default() }, std::path::Path::new(".")).unwrap();
    Some(TestDb { db, _guard: None, _schema: Some(DropSchema { base, schema }) })
}

/// Executa o cenário, já com o schema migrado, no SQLite e, se configurado, no PostgreSQL.
async fn both<F, Fut>(name: &str, scenario: F)
where
    F: Fn(Db) -> Fut,
    Fut: Future<Output = ()>,
{
    let mut dbs = vec![sqlite().await];
    match postgres(name).await {
        Some(pg) => dbs.push(pg),
        None => eprintln!("PostgreSQL pulado em `{name}`: defina RORS_TEST_POSTGRES_URL para rodar"),
    }
    for test_db in dbs {
        Migrator::with_migrations(test_db.db.clone(), [SCHEMA]).unwrap().migrate().await.unwrap();
        scenario(test_db.db.clone()).await;
        // Conexões devolvidas e transações desfeitas antes de o `DropSchema` apagar o schema.
        test_db.db.close().await;
    }
}

fn fields(err: &DbError) -> rors::FieldErrors {
    err.field_errors().cloned().unwrap_or_else(|| panic!("esperava erro de validação, veio: {err}"))
}

// ---------------------------------------------------------------------------------------------
// Cenários
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn create_prepares_validates_and_returns_the_stored_row() {
    both("create", |db| async move {
        let before = Timestamp::now();
        let a = Author::create(ana(), &db).await.unwrap();
        assert!(a.id.get() > 0);
        assert_eq!(a.name, "Ana Souza", "prepare normaliza antes de gravar");
        assert_eq!(a.email, "ana@exemplo.com");
        assert_eq!((a.age, a.score, a.active), (Some(34), 7.5, true));
        assert_eq!(a.born_on, Date::from_ymd(1991, 3, 14));
        assert_eq!(a.avatar.as_deref(), Some(&[0, 159, 146, 150, 255][..]));
        assert_eq!(a.bio, None);
        assert!(a.created_at >= before.checked_sub(Duration::from_secs(1)).unwrap(), "{:?} < {before:?}", a.created_at);
        assert_eq!(a.created_at, a.updated_at);

        assert_eq!(Author::find(a.id, &db).await.unwrap(), a);
        assert_eq!(Author::count(&db).await.unwrap(), 1);
        assert_eq!(Author::all(&db).await.unwrap(), vec![a]);
    })
    .await;
}

#[tokio::test]
async fn missing_rows_are_not_found_errors_that_become_404() {
    both("missing", |db| async move {
        let err = Author::find(Id::new(999), &db).await.unwrap_err();
        assert!(matches!(err, DbError::NotFound { .. }), "{err}");
        let text = err.to_string();
        assert!(text.starts_with("[RORS-DB-012]") && text.contains("authors") && text.contains("999"), "{text}");

        let app = AppError::from(err);
        assert_eq!((app.status(), app.code()), (StatusCode::NOT_FOUND, "RORS-DB-012"));
    })
    .await;
}

#[tokio::test]
async fn invalid_changesets_are_rejected_before_touching_the_database() {
    both("invalid", |db| async move {
        let bad = NewAuthor {
            name: "   ".into(),
            email: "sem-arroba".into(),
            bio: Some("oi".into()),
            age: Some(200),
            score: -1.0,
            ..ana()
        };
        let err = Author::create(bad, &db).await.unwrap_err();
        let f = fields(&err);
        assert_eq!(f["name"], ["não pode ficar em branco"]);
        assert_eq!(f["email"], ["não é um e-mail válido"]);
        assert_eq!(f["bio"], ["deve ter entre 3 e 500 caracteres"]);
        assert_eq!(f["age"], ["deve estar entre 0 e 150"]);
        assert_eq!(f["score"], ["deve estar entre 0 e 10"]);
        assert!(err.to_string().starts_with("[RORS-VAL-001]"), "{err}");

        let reserved = Author::create(author("admin", "x@exemplo.com"), &db).await.unwrap_err();
        assert_eq!(fields(&reserved)["name"], ["é um nome reservado"]);

        let app = AppError::from(err);
        assert_eq!((app.status(), app.code()), (StatusCode::UNPROCESSABLE_ENTITY, "RORS-VAL-001"));
        assert_eq!(Author::count(&db).await.unwrap(), 0, "nada foi gravado");
    })
    .await;
}

#[tokio::test]
async fn validate_can_run_without_the_database() {
    assert!(ana().validate().is_ok());
    let err = author("", "a@b.co").validate().unwrap_err();
    assert_eq!(fields(&err).keys().collect::<Vec<_>>(), ["name"]);
}

#[tokio::test]
async fn unique_violations_become_field_errors() {
    both("unique", |db| async move {
        Author::create(author("Ana", "ana@exemplo.com"), &db).await.unwrap();
        let err = Author::create(author("Outra Ana", "ANA@exemplo.com"), &db).await.unwrap_err();
        assert_eq!(fields(&err)["email"], ["já está em uso"], "{err}");
        assert_eq!(AppError::from(err).status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(Author::count(&db).await.unwrap(), 1);
    })
    .await;
}

/// `Tx::savepoint` desfaz só o que o bloco gravou quando ele falha, e a transação segue: no
/// PostgreSQL, sem o savepoint, a inclusão recusada deixaria a transação abortada (ADR 0452).
#[tokio::test]
async fn a_savepoint_undoes_only_its_own_writes_and_keeps_the_transaction_usable() {
    both("savepoint", |db| async move {
        let applied = db
            .transaction(async |tx| {
                Author::create(author("Ana", "ana@exemplo.com"), &mut *tx).await?;
                let duplicate = tx
                    .savepoint(async |tx| {
                        Author::create(author("Carla", "carla@exemplo.com"), &mut *tx).await?;
                        Author::create(author("Outra Ana", "ANA@exemplo.com"), &mut *tx).await
                    })
                    .await;
                assert!(duplicate.is_err(), "o e-mail repetido é recusado");
                // Aninhado: o de dentro falha, o de fora mantém o que gravou.
                tx.savepoint(async |tx| {
                    Author::create(author("Bia", "bia@exemplo.com"), &mut *tx).await?;
                    let inner =
                        tx.savepoint(async |tx| Author::create(author("Ana 3", "ana@exemplo.com"), &mut *tx).await);
                    assert!(inner.await.is_err());
                    Ok::<_, DbError>(())
                })
                .await?;
                Author::create(author("Dani", "dani@exemplo.com"), &mut *tx).await?;
                Ok::<_, DbError>(true)
            })
            .await
            .unwrap();
        assert!(applied);
        let mut names: Vec<String> = Author::all(&db).await.unwrap().into_iter().map(|a| a.name).collect();
        names.sort();
        assert_eq!(names, ["Ana", "Bia", "Dani"], "a Carla saiu com o savepoint que falhou");
    })
    .await;
}

/// `begin_with` e `transaction_with` abrem a transação no nível pedido; no SQLite, que já é
/// serializável, o pedido não muda nada (ADR 0452).
#[tokio::test]
async fn transactions_start_with_the_requested_isolation() {
    use rors::record::Isolation;
    both("isolation", |db| async move {
        #[cfg_attr(not(feature = "postgres"), expect(unused_variables, reason = "só o PostgreSQL confere o nível"))]
        for (isolation, expected) in [
            (Isolation::Serializable, "serializable"),
            (Isolation::RepeatableRead, "repeatable read"),
            (Isolation::ReadCommitted, "read committed"),
        ] {
            let mut tx = db.begin_with(isolation).await.unwrap();
            #[cfg(feature = "postgres")]
            if let Some(pg) = tx.as_postgres() {
                let level: String =
                    rors::record::sqlx::query_scalar("SHOW transaction_isolation").fetch_one(&mut **pg).await.unwrap();
                assert_eq!(level, expected);
            }
            Author::create(author("Ana", "ana@exemplo.com"), &mut tx).await.unwrap();
            tx.rollback().await.unwrap();
        }
        let created = db
            .transaction_with(Isolation::Serializable, async |tx| Author::create(ana(), &mut *tx).await)
            .await
            .unwrap();
        assert_eq!(Author::find(created.id, &db).await.unwrap(), created);
    })
    .await;
}

/// Provoca o conflito que o banco resolve desfazendo a transação (`RORS-DB-047`, ADR 0455). No
/// PostgreSQL, outra conexão altera e confirma a linha que a transação já leu; no SQLite, outra
/// conexão segura o banco (`BEGIN EXCLUSIVE`) e a transação desiste depois de 20 ms.
struct Conflict {
    db: Db,
    lock: Option<rors::record::sqlx::pool::PoolConnection<rors::record::sqlx::Sqlite>>,
}

impl Conflict {
    async fn new(db: &Db) -> Self {
        Self { db: db.clone(), lock: None }
    }

    /// Antes da primeira leitura de `tx`: no SQLite, tranca o banco.
    async fn arm(&mut self, tx: &mut rors::record::Tx) {
        use rors::record::sqlx;
        if let Some(sqlite) = self.db.as_sqlite() {
            if self.lock.is_none() {
                let mut lock = sqlite.acquire().await.unwrap();
                sqlx::raw_sql("BEGIN EXCLUSIVE").execute(&mut *lock).await.unwrap();
                self.lock = Some(lock);
            }
            sqlx::raw_sql("PRAGMA busy_timeout = 20").execute(&mut **tx.as_sqlite().unwrap()).await.unwrap();
        }
    }

    /// Depois de `tx` ler `id`: no PostgreSQL, outra conexão altera a linha e confirma.
    #[cfg_attr(not(feature = "postgres"), expect(unused_variables, reason = "só o PostgreSQL altera a linha"))]
    async fn strike(&self, id: AuthorId) {
        #[cfg(feature = "postgres")]
        if self.db.as_postgres().is_some() {
            let mut other = Author::find(id, &self.db).await.unwrap();
            other.update(Rename { name: "Outra conexão".into() }, &self.db).await.unwrap();
        }
    }

    /// Desfaz a trava do SQLite.
    async fn release(&mut self) {
        if let Some(mut lock) = self.lock.take() {
            rors::record::sqlx::raw_sql("ROLLBACK").execute(&mut *lock).await.unwrap();
        }
    }
}

/// `transaction_with_retry` repete a transação inteira depois do conflito que o banco desfaz
/// (`RORS-DB-047`), até o número de tentativas, e a última tentativa grava (ADR 0455).
#[tokio::test]
async fn transaction_with_retry_repeats_the_whole_transaction_after_a_conflict() {
    use rors::record::Isolation;
    both("retry", |db| async move {
        let ana = Author::create(ana(), &db).await.unwrap();
        let mut conflict = Conflict::new(&db).await;
        let mut tries = 0;
        let renamed = db
            .transaction_with_retry(Isolation::Serializable, 3, async |tx| {
                tries += 1;
                if tries == 1 {
                    conflict.arm(tx).await;
                } else {
                    conflict.release().await;
                }
                let mut current = Author::find(ana.id, &mut *tx).await?;
                if tries == 1 {
                    conflict.strike(ana.id).await;
                }
                current.update(Rename { name: format!("Ana {tries}") }, &mut *tx).await?;
                Ok::<_, DbError>(current)
            })
            .await
            .unwrap();
        assert_eq!((tries, renamed.name.as_str()), (2, "Ana 2"), "a segunda tentativa grava");
        assert_eq!(Author::find(ana.id, &db).await.unwrap().name, "Ana 2");

        // Conflito em toda tentativa: desiste na última, com `RORS-DB-047`, e nada fica gravado.
        let mut tries = 0;
        let err = db
            .transaction_with_retry(Isolation::Serializable, 2, async |tx| {
                tries += 1;
                conflict.arm(tx).await;
                let mut current = Author::find(ana.id, &mut *tx).await?;
                conflict.strike(ana.id).await;
                current.update(Rename { name: "Nunca".into() }, &mut *tx).await?;
                Ok::<_, DbError>(current)
            })
            .await
            .unwrap_err();
        conflict.release().await;
        assert_eq!(tries, 2);
        assert!(matches!(err, DbError::SerializationFailure { .. }), "{err}");
        assert!(err.to_string().starts_with("[RORS-DB-047]"), "{err}");
        assert_ne!(Author::find(ana.id, &db).await.unwrap().name, "Nunca");
    })
    .await;
}

/// Pelo `?`, o conflito chega ao `AppError` como `409` com `RORS-DB-047`, que também é repetido;
/// os outros erros voltam na primeira tentativa (ADR 0455).
#[tokio::test]
async fn transaction_with_retry_repeats_only_conflicts_and_they_become_409() {
    use rors::record::Isolation;
    both("retry_app", |db| async move {
        let ana = Author::create(ana(), &db).await.unwrap();
        let mut conflict = Conflict::new(&db).await;
        let mut tries = 0;
        let err = db
            .transaction_with_retry(Isolation::Serializable, 2, async |tx| {
                tries += 1;
                conflict.arm(tx).await;
                let mut current = Author::find(ana.id, &mut *tx).await?;
                conflict.strike(ana.id).await;
                current.update(Rename { name: "Nunca".into() }, &mut *tx).await?;
                Ok::<_, AppError>(())
            })
            .await
            .unwrap_err();
        conflict.release().await;
        assert_eq!(tries, 2, "o `AppError` do conflito também é repetido");
        assert_eq!((err.status(), err.code()), (rors::axum::http::StatusCode::CONFLICT, "RORS-DB-047"));
        assert!(!err.detail().contains("serialize") && !err.detail().contains("locked"), "{}", err.detail());

        // Um erro de validação não é conflito: volta na primeira tentativa.
        let mut tries = 0;
        let err = db
            .transaction_with_retry(Isolation::Serializable, 5, async |tx| {
                tries += 1;
                Author::create(author("Outra", "ana@exemplo.com"), &mut *tx).await?;
                Ok::<_, AppError>(())
            })
            .await
            .unwrap_err();
        assert_eq!((tries, err.code()), (1, "RORS-VAL-001"));
        // `0` tentativas vale como uma.
        let mut tries = 0;
        db.transaction_with_retry(Isolation::ReadCommitted, 0, async |_tx| {
            tries += 1;
            Ok::<_, DbError>(())
        })
        .await
        .unwrap();
        assert_eq!(tries, 1);
    })
    .await;
}

#[tokio::test]
async fn update_applies_only_the_changeset_fields_and_touches_updated_at() {
    both("update", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;

        let mut renamed = a.clone();
        renamed.update(Rename { name: "Ana Lima".into() }, &db).await.unwrap();
        assert_eq!(renamed.name, "Ana Lima");
        assert_eq!((renamed.id, &renamed.email, renamed.created_at), (a.id, &a.email, a.created_at));
        assert!(renamed.updated_at > a.updated_at, "{} <= {}", renamed.updated_at, a.updated_at);
        assert_eq!(Author::find(a.id, &db).await.unwrap(), renamed);

        // erro: o valor em memória não muda
        let before = renamed.clone();
        let err = renamed.update(Rename { name: " ".into() }, &db).await.unwrap_err();
        assert!(fields(&err).contains_key("name"));
        assert_eq!(renamed, before);
    })
    .await;
}

#[tokio::test]
async fn delete_removes_the_row_once() {
    both("delete", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        let id = a.id;
        a.clone().delete(&db).await.unwrap();
        assert!(matches!(Author::find(id, &db).await, Err(DbError::NotFound { .. })));
        assert!(matches!(a.clone().delete(&db).await, Err(DbError::NotFound { .. })));
        let mut a = a;
        assert!(matches!(a.update(Rename { name: "X".into() }, &db).await, Err(DbError::NotFound { .. })));
    })
    .await;
}

#[tokio::test]
async fn soft_delete_hides_the_row_until_it_is_restored_or_hard_deleted() {
    both("soft_delete", |db| async move {
        let kept = Shelf::create(NewShelf { name: "Ficção".into() }, &db).await.unwrap();
        let gone = Shelf::create(NewShelf { name: "Poesia".into() }, &db).await.unwrap();
        let id = gone.id;
        gone.clone().delete(&db).await.unwrap();

        // Some de todas as leituras padrão.
        assert!(matches!(Shelf::find(id, &db).await, Err(DbError::NotFound { .. })));
        assert_eq!(Shelf::all(&db).await.unwrap(), std::slice::from_ref(&kept));
        assert_eq!(Shelf::page(1, 10, &db).await.unwrap(), std::slice::from_ref(&kept));
        assert_eq!(Shelf::count(&db).await.unwrap(), 1);
        assert!(matches!(Shelf::find_by(shelves::name.eq("Poesia"), &db).await, Err(DbError::NotFound { .. })));
        assert!(!Shelf::query().filter(shelves::id.eq(id)).exists(&db).await.unwrap());
        // Apagar de novo: não existe mais para o app.
        assert!(matches!(gone.clone().delete(&db).await, Err(DbError::NotFound { .. })));

        // Continua no banco, com `deleted_at`.
        assert_eq!(Shelf::query().with_deleted().count(&db).await.unwrap(), 2);
        let deleted = Shelf::query().only_deleted().all(&db).await.unwrap();
        assert_eq!(deleted.len(), 1);
        assert_eq!(deleted[0].id, id);
        assert!(deleted[0].deleted_at.is_some());

        // `update_all` não toca as apagadas.
        let changed =
            Shelf::query().filter(shelves::name.contains("o")).update_all([shelves::name.set("X")], &db).await;
        assert_eq!(changed.unwrap(), 1);

        // Restaurada, volta a aparecer; restaurar de novo é 404.
        let restored = deleted[0].clone().restore(&db).await.unwrap();
        assert_eq!(restored.deleted_at, None);
        assert_eq!(Shelf::find(id, &db).await.unwrap().name, "Poesia");
        assert!(matches!(restored.clone().restore(&db).await, Err(DbError::NotFound { .. })));

        // `hard_delete` apaga de vez.
        restored.hard_delete(&db).await.unwrap();
        assert_eq!(Shelf::query().with_deleted().count(&db).await.unwrap(), 1);
    })
    .await;
}

#[tokio::test]
async fn an_audited_record_leaves_a_trail_of_who_changed_which_columns_and_when() {
    use rors::record::audit::{self, AuditAction};
    both("audited", |db| async move {
        let before = Timestamp::now();
        let memo =
            audit::with_actor("user:7", Memo::create(NewMemo { title: "Ata".into(), body: "texto".into() }, &db))
                .await
                .unwrap();
        let id = memo.id;
        let mut memo = memo;
        memo.update(RenameMemo { title: "Ata final".into() }, &db).await.unwrap();
        memo.clone().delete(&db).await.unwrap();
        let memo =
            audit::with_actor("admin:1", Memo::query().only_deleted().all(&db)).await.unwrap().remove(0).restore(&db);
        let memo = audit::with_actor("admin:1", memo).await.unwrap();
        audit::with_actor("admin:1", memo.hard_delete(&db)).await.unwrap();

        let trail = audit::trail::<Memo>(id, &db).await.unwrap();
        let summary: Vec<(AuditAction, Vec<String>, Option<&str>)> =
            trail.iter().map(|e| (e.action, e.columns.clone(), e.actor.as_deref())).collect();
        assert_eq!(
            summary,
            [
                (AuditAction::Create, vec!["title".to_owned(), "body".to_owned()], Some("user:7")),
                (AuditAction::Update, vec!["title".to_owned()], None),
                (AuditAction::Delete, vec![], None),
                (AuditAction::Restore, vec![], Some("admin:1")),
                (AuditAction::HardDelete, vec![], Some("admin:1")),
            ]
        );
        assert!(trail.iter().all(|e| e.at >= before), "cada linha tem a hora da mudança");

        // Na transação do chamador: o rollback leva a mudança e a auditoria juntas.
        let mut tx = db.begin().await.unwrap();
        let undone = Memo::create(NewMemo { title: "Rascunho".into(), body: "x".into() }, &mut tx).await.unwrap();
        tx.rollback().await.unwrap();
        assert!(audit::trail::<Memo>(undone.id, &db).await.unwrap().is_empty());

        // Um ator do tamanho do maior `subject` de sessão cabe na coluna (ADR 0352).
        let widest = "u".repeat(audit::MAX_ACTOR_BYTES);
        let fits =
            audit::with_actor(widest.clone(), Memo::create(NewMemo { title: "Largo".into(), body: "x".into() }, &db))
                .await
                .unwrap();
        let fits_trail = audit::trail::<Memo>(fits.id, &db).await.unwrap();
        assert_eq!(fits_trail.first().and_then(|e| e.actor.as_deref()), Some(widest.as_str()));
        fits.hard_delete(&db).await.unwrap();

        // Sem a auditoria, nada vale: o ator inválido desfaz a inclusão (no pool, a transação é
        // aberta pela própria operação).
        let long = "u".repeat(audit::MAX_ACTOR_BYTES + 1);
        let err = audit::with_actor(long, Memo::create(NewMemo { title: "Longo".into(), body: "x".into() }, &db))
            .await
            .unwrap_err();
        assert!(matches!(err, DbError::AuditActor { .. }), "{err}");
        assert!(err.to_string().starts_with("[RORS-DB-042]"), "{err}");
        assert_eq!(Memo::query().with_deleted().count(&db).await.unwrap(), 0, "a inclusão foi desfeita");

        // Um Record sem `audited` não grava nada.
        let shelf = Shelf::create(NewShelf { name: "Sem trilha".into() }, &db).await.unwrap();
        let shelf_id = shelf.id;
        shelf.delete(&db).await.unwrap();
        assert!(audit::trail::<Shelf>(shelf_id, &db).await.unwrap().is_empty());
    })
    .await;
}

#[tokio::test]
async fn bulk_writes_on_an_audited_record_leave_one_trail_line_per_row() {
    use rors::record::audit::{self, AuditAction};
    both("audited_bulk", |db| async move {
        let created = audit::with_actor(
            "import:1",
            Memo::insert_all((0..3).map(|i| NewMemo { title: format!("Memo {i}"), body: "x".into() }), &db),
        )
        .await
        .unwrap();
        let ids: Vec<MemoId> = created.iter().map(|m| m.id).collect();
        let first = ids[0];
        let (renamed, gone, rest) = (ids[1], ids[2], &ids[..2]);

        let changed = Memo::query()
            .filter(memos::id.ne(first))
            .update_all([memos::title.set("Revisado"), memos::body.set("y")], &db)
            .await
            .unwrap();
        assert_eq!(changed, 2);
        assert_eq!(Memo::query().filter(memos::id.eq(gone)).delete_all(&db).await.unwrap(), 1);
        assert_eq!(Memo::query().only_deleted().filter(memos::id.eq(gone)).hard_delete_all(&db).await.unwrap(), 1);

        let actions = |trail: Vec<audit::AuditEntry>| -> Vec<(AuditAction, Vec<String>, Option<String>)> {
            trail.into_iter().map(|e| (e.action, e.columns, e.actor)).collect()
        };
        let created_line =
            (AuditAction::Create, vec!["title".to_owned(), "body".to_owned()], Some("import:1".to_owned()));
        let updated_line = (AuditAction::Update, vec!["title".to_owned(), "body".to_owned()], None);
        assert_eq!(actions(audit::trail::<Memo>(first, &db).await.unwrap()), std::slice::from_ref(&created_line));
        assert_eq!(
            actions(audit::trail::<Memo>(renamed, &db).await.unwrap()),
            [created_line.clone(), updated_line.clone()]
        );
        assert_eq!(
            actions(audit::trail::<Memo>(gone, &db).await.unwrap()),
            [created_line, updated_line, (AuditAction::Delete, vec![], None), (AuditAction::HardDelete, vec![], None),]
        );
        assert_eq!(Memo::count(&db).await.unwrap(), rest.len() as i64);

        // Mais linhas que um comando da trilha comporta (100): todas ficam registradas.
        let many = Memo::insert_all((0..150).map(|i| NewMemo { title: format!("M{i}"), body: "z".into() }), &db)
            .await
            .unwrap();
        let wiped = Memo::query().filter(memos::body.eq("z")).delete_all(&db).await.unwrap();
        assert_eq!(wiped, 150);
        for memo in [&many[0], &many[99], &many[100], &many[149]] {
            let trail = actions(audit::trail::<Memo>(memo.id, &db).await.unwrap());
            assert_eq!(trail.iter().map(|t| t.0).collect::<Vec<_>>(), [AuditAction::Create, AuditAction::Delete]);
        }

        // Escrita aninhada: o de fora e cada item de dentro deixam a sua linha.
        let item = |text: &str| NewMemoItem { memo_id: MemoId::new(0), text: text.into() };
        let form = |items| MemoWithItems { title: "Com itens".into(), body: "b".into(), items };
        let mut nested = Memo::create_nested(form(vec![item("a"), item("b")]), &db).await.unwrap();
        let items = MemoItem::query().filter(memo_items::memo_id.eq(nested.id)).all(&db).await.unwrap();
        assert_eq!(items.len(), 2);
        let create = |columns: &[&str]| (AuditAction::Create, columns.iter().map(|c| (*c).to_owned()).collect(), None);
        assert_eq!(actions(audit::trail::<Memo>(nested.id, &db).await.unwrap()), [create(&["title", "body"])]);
        for item in &items {
            assert_eq!(actions(audit::trail::<MemoItem>(item.id, &db).await.unwrap()), [create(&["memo_id", "text"])]);
        }
        nested.update_nested(form(vec![item("c")]), &db).await.unwrap();
        let updated = (AuditAction::Update, vec!["title".to_owned(), "body".to_owned()], None);
        assert_eq!(actions(audit::trail::<Memo>(nested.id, &db).await.unwrap()), [create(&["title", "body"]), updated]);
        for item in &items {
            let trail = actions(audit::trail::<MemoItem>(item.id, &db).await.unwrap());
            assert_eq!(
                trail.last().map(|t| t.0),
                Some(AuditAction::Delete),
                "o item trocado sai da trilha como apagado"
            );
        }

        // Sem a trilha, nada vale: o ator inválido desfaz a alteração em massa.
        let long = "u".repeat(audit::MAX_ACTOR_BYTES + 1);
        let err = audit::with_actor(
            long,
            Memo::query().filter(memos::id.eq(first)).update_all([memos::title.set("Nunca")], &db),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-042]"), "{err}");
        assert_eq!(Memo::find(first, &db).await.unwrap().title, "Memo 0");
    })
    .await;
}

#[tokio::test]
async fn dual_write_keeps_the_new_column_equal_to_the_field_on_every_write() {
    both("dual_write", |db| async move {
        let quantity = |id: BinId| {
            let db = db.clone();
            async move { BinNext::find(Id::new(id.get()), &db).await.unwrap().quantity }
        };
        let mut a = Bin::create(NewBin { label: "a".into(), stock: 5 }, &db).await.unwrap();
        assert_eq!(quantity(a.id).await, Some(5), "create");
        a.update(Restock { stock: 7 }, &db).await.unwrap();
        assert_eq!(quantity(a.id).await, Some(7), "update");

        let many =
            Bin::insert_all([NewBin { label: "b".into(), stock: 1 }, NewBin { label: "c".into(), stock: 2 }], &db)
                .await
                .unwrap();
        assert_eq!((quantity(many[0].id).await, quantity(many[1].id).await), (Some(1), Some(2)), "insert_all");

        Bin::query().filter(bins::label.eq("b")).update_all([bins::stock.set(10)], &db).await.unwrap();
        assert_eq!(quantity(many[0].id).await, Some(10), "update_all com set");
        let old = BinNext::create(OldBin { label: "antiga".into(), stock: 20 }, &db).await.unwrap();
        assert_eq!(old.quantity, None, "linha de antes do expand");
        Bin::query().filter(bins::label.ne("b")).update_all([bins::stock.increment(3)], &db).await.unwrap();
        assert_eq!((quantity(a.id).await, quantity(many[1].id).await), (Some(10), Some(5)), "update_all com increment");
        let old = BinNext::find(old.id, &db).await.unwrap();
        assert_eq!((old.stock, old.quantity), (23, Some(23)), "o incremento parte do campo, não da coluna nova nula");

        let up = Bin::upsert(NewBin { label: "c".into(), stock: 40 }).on_conflict(bins::label).save(&db).await.unwrap();
        assert_eq!(quantity(up.id).await, Some(40), "upsert que altera");
        let up = Bin::upsert(NewBin { label: "c".into(), stock: 41 })
            .on_conflict(bins::label)
            .update(bins::stock)
            .save(&db)
            .await
            .unwrap();
        assert_eq!(quantity(up.id).await, Some(41), "upsert com `update(stock)`");
        let new = Bin::upsert(NewBin { label: "d".into(), stock: 9 }).on_conflict(bins::label).save(&db).await.unwrap();
        assert_eq!(quantity(new.id).await, Some(9), "upsert que inclui");

        // A trilha lista os campos do Record, não a coluna nova.
        let trail = rors::record::audit::trail::<Bin>(many[0].id, &db).await.unwrap();
        assert_eq!(
            trail.iter().map(|e| e.columns.clone()).collect::<Vec<_>>(),
            [vec!["label", "stock"], vec!["stock"]]
        );
    })
    .await;
}

#[tokio::test]
async fn an_audited_upsert_leaves_a_create_or_an_update_line_depending_on_what_it_did() {
    both("upsert_audit", |db| async move {
        use rors::record::audit::{self, AuditAction};
        let lines = |id: BinId| {
            let db = db.clone();
            async move {
                audit::trail::<Bin>(id, &db)
                    .await
                    .unwrap()
                    .into_iter()
                    .map(|e| (e.action, e.columns, e.actor))
                    .collect::<Vec<_>>()
            }
        };
        let upsert = |stock: i32| Bin::upsert(NewBin { label: "u".into(), stock }).on_conflict(bins::label);

        let created = audit::with_actor("ana", upsert(1).save(&db)).await.unwrap();
        let updated = audit::with_actor("bia", upsert(2).save(&db)).await.unwrap();
        assert_eq!(updated.id, created.id, "a mesma linha");
        assert_eq!(
            lines(created.id).await,
            [
                (AuditAction::Create, vec!["label".to_owned(), "stock".to_owned()], Some("ana".to_owned())),
                (AuditAction::Update, vec!["stock".to_owned()], Some("bia".to_owned())),
            ],
            "a inclusão lista os campos do changeset; a alteração, só os do `SET` (sem a chave e sem `quantity`)"
        );

        // Na transação do chamador, o rollback leva o upsert e a trilha juntos.
        let mut tx = db.begin().await.unwrap();
        let undone =
            Bin::upsert(NewBin { label: "v".into(), stock: 3 }).on_conflict(bins::label).save(&mut tx).await.unwrap();
        Bin::upsert(NewBin { label: "v".into(), stock: 6 }).on_conflict(bins::label).save(&mut tx).await.unwrap();
        let inside: Vec<AuditAction> =
            audit::trail::<Bin>(undone.id, &mut tx).await.unwrap().into_iter().map(|e| e.action).collect();
        assert_eq!(inside, [AuditAction::Create, AuditAction::Update], "incluída e alterada na mesma transação");
        upsert(4).save(&mut tx).await.unwrap();
        tx.rollback().await.unwrap();
        assert!(lines(undone.id).await.is_empty());
        assert_eq!(lines(created.id).await.len(), 2, "a alteração desfeita não deixa linha");

        // Sem a auditoria, nada vale: o ator inválido desfaz a inclusão do upsert.
        let long = "u".repeat(audit::MAX_ACTOR_BYTES + 1);
        let err = audit::with_actor(
            long,
            Bin::upsert(NewBin { label: "w".into(), stock: 5 }).on_conflict(bins::label).save(&db),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-042]"), "{err}");
        assert_eq!(Bin::query().filter(bins::label.eq("w")).count(&db).await.unwrap(), 0);
    })
    .await;
}

#[tokio::test]
async fn a_json_column_round_trips_a_typed_value_and_refuses_what_does_not_fit() {
    both("json_column", |db| async move {
        use rors::record::Json;
        let specs = |weight| Specs { weight, tags: vec!["leve".into(), "azul".into()], layout: None };
        let saved = Gadget::create(NewGadget { specs: Json(specs(3)), extra: None }, &db).await.unwrap();
        assert_eq!(Gadget::find(saved.id, &db).await.unwrap(), saved, "o tipo próprio volta igual");
        assert_eq!(saved.specs.weight, 3, "`Json<T>` dá acesso direto ao valor");
        assert_eq!(saved.extra, None, "a coluna anulável guarda `NULL`");

        let doc = serde_json::json!({"cor": "azul", "medidas": [1, 2.5, null], "ativo": true});
        let other =
            Gadget::create(NewGadget { specs: Json(specs(7)), extra: Some(Json(doc.clone())) }, &db).await.unwrap();
        let read = Gadget::find(other.id, &db).await.unwrap();
        assert_eq!(read.extra, Some(Json(doc)), "o documento livre volta com os mesmos valores");

        // A comparação do query builder vale para o documento inteiro.
        let found = Gadget::query().filter(gadgets::specs.eq(Json(specs(7)))).all(&db).await.unwrap();
        assert_eq!(found.iter().map(|g| g.id).collect::<Vec<_>>(), [other.id]);

        // Um `T` que o JSON não representa nem chega ao banco.
        let mut broken = specs(1);
        broken.layout = Some([((1, 2), 3)].into_iter().collect());
        let err = Gadget::create(NewGadget { specs: Json(broken), extra: None }, &db).await.unwrap_err();
        assert!(err.to_string().contains("JSON não serializável"), "{err}");
        assert_eq!(Gadget::query().count(&db).await.unwrap(), 2, "nada gravado");

        // Um JSON gravado fora do formato do campo é erro de leitura com a coluna no contexto.
        let loose = LooseGadget::create(NewLooseGadget { specs: Json(serde_json::json!({"weight": "pesado"})) }, &db)
            .await
            .unwrap();
        let err = Gadget::find(Id::new(loose.id.get()), &db).await.unwrap_err();
        let message = err.to_string();
        assert!(message.starts_with("[RORS-DB-003]") && message.contains("gadgets.specs"), "{message}");
    })
    .await;
}

#[tokio::test]
async fn a_uuid_column_round_trips_and_is_compared_in_the_canonical_form() {
    both("uuid_column", |db| async move {
        use rors::record::Uuid;
        let first: Uuid = "0190B3C4-5D6E-7F80-9A1B-2C3D4E5F6A7B".parse().unwrap();
        let saved = Token::create(NewToken { public_id: first, parent: None }, &db).await.unwrap();
        assert_eq!(Token::find(saved.id, &db).await.unwrap(), saved, "o UUID volta igual");
        assert_eq!(saved.parent, None, "a coluna anulável guarda `NULL`");

        let child = Token::create(NewToken { public_id: Uuid::now_v7(), parent: Some(first) }, &db).await.unwrap();
        let found = Token::query().filter(tokens::parent.eq(first)).all(&db).await.unwrap();
        assert_eq!(found.iter().map(|t| t.id).collect::<Vec<_>>(), [child.id], "a comparação usa o mesmo valor");
        let by_id = Token::find_by(tokens::public_id.eq(first), &db).await.unwrap();
        assert_eq!(by_id.id, saved.id);
        let roots = Token::query().filter(tokens::parent.is_null()).count(&db).await.unwrap();
        assert_eq!(roots, 1);
        assert!(first < child.public_id, "0190… (2024) vem antes de um v7 de agora");

        // A ordem do banco é a do valor: a versão 7 segue o tempo, nos dois dialetos.
        let later = Token::create(NewToken { public_id: Uuid::now_v7(), parent: None }, &db).await.unwrap();
        let ordered = Token::query().order(tokens::public_id.desc()).first(&db).await.unwrap().unwrap();
        assert_eq!(ordered.id, later.id, "o mais novo vem primeiro");
        // `sql!` aceita o `Uuid` como parâmetro.
        let n = rors::sql!(unchecked: "SELECT COUNT(*) FROM tokens WHERE parent = {first}")
            .fetch_scalar::<i64>(&db)
            .await
            .unwrap();
        assert_eq!(n, 1);
        // A chave única vale para o valor, não para a grafia.
        let err = Token::create(NewToken { public_id: first, parent: None }, &db).await.unwrap_err();
        assert!(err.to_string().contains("public_id: já está em uso"), "{err}");
    })
    .await;
}

#[tokio::test]
async fn a_uuid_column_with_something_else_is_a_read_error_in_sqlite() {
    let test_db = sqlite().await;
    let db = test_db.db.clone();
    Migrator::with_migrations(db.clone(), [SCHEMA]).unwrap().migrate().await.unwrap();
    let raw = RawToken::create(NewRawToken { public_id: "não-é-uuid".into() }, &db).await.unwrap();
    let err = Token::find(Id::new(raw.id.get()), &db).await.unwrap_err();
    let message = err.to_string();
    assert!(message.starts_with("[RORS-DB-003]") && message.contains("tokens.public_id"), "{message}");
}

#[tokio::test]
async fn db_lint_warns_about_a_tenant_column_without_an_index() {
    let test_db = sqlite().await;
    let db = test_db.db.clone();
    let tenants = |migrator: Migrator| -> Vec<String> {
        let mut found: Vec<String> = migrator
            .lint()
            .into_iter()
            .filter(|f| f.rule == "tenant_column_without_index")
            .inspect(|f| assert_eq!(f.severity, rors::record::LintSeverity::Warning, "{f:?}"))
            .map(|f| f.message)
            .collect();
        found.sort();
        found
    };
    let found = tenants(Migrator::with_migrations(db.clone(), [SCHEMA]).unwrap());
    assert_eq!(found.len(), 2, "`issues` e `remarks` sem índice em `account_id`: {found:?}");
    assert!(found[0].contains("`Issue`") && found[0].contains("`issues.account_id`"), "{found:?}");
    fn index_issues(m: &mut Migration) {
        m.add_index_concurrently("issues", &["account_id"]);
    }
    let def = MigrationDef { version: 20261212100000, name: "index_issues", file: file!(), define: index_issues };
    let found = tenants(Migrator::with_migrations(db.clone(), [SCHEMA, def]).unwrap());
    assert_eq!(found.len(), 1, "com o índice, só `remarks`: {found:?}");
    assert!(found[0].contains("`remarks.account_id`"), "{found:?}");
}

#[tokio::test]
async fn db_lint_warns_about_a_unique_index_that_spans_every_tenant() {
    let test_db = sqlite().await;
    let found: Vec<String> = Migrator::with_migrations(test_db.db.clone(), [SCHEMA])
        .unwrap()
        .lint()
        .into_iter()
        .filter(|f| f.rule == "tenant_global_unique_index")
        .inspect(|f| assert_eq!(f.severity, rors::record::LintSeverity::Warning, "{f:?}"))
        .map(|f| f.message)
        .collect();
    assert_eq!(found.len(), 1, "só `issues.code` é único sem o tenant: {found:?}");
    assert!(found[0].contains("`Issue`") && found[0].contains("(code)"), "{found:?}");
}

#[tokio::test]
async fn db_lint_reports_a_dual_write_whose_new_column_no_migration_creates() {
    let test_db = sqlite().await;
    let db = test_db.db.clone();
    let rules = |migrator: Migrator| -> Vec<(String, String)> {
        migrator
            .lint()
            .into_iter()
            .filter(|f| f.rule == "dual_write_column_missing")
            .map(|f| (f.migration, f.message))
            .collect()
    };
    assert!(rules(Migrator::with_migrations(db.clone(), [SCHEMA]).unwrap()).is_empty(), "o schema cria `quantity`");
    fn without_quantity(m: &mut Migration) {
        m.create_table("bins", |t| {
            t.string("label");
            t.integer("stock");
        });
    }
    let def = MigrationDef { version: 20261205100000, name: "bins", file: file!(), define: without_quantity };
    let found = rules(Migrator::with_migrations(db.clone(), [def]).unwrap());
    assert_eq!(found.len(), 1, "{found:?}");
    let (migration, message) = &found[0];
    assert_eq!(migration, "20261205100000_bins");
    assert!(message.contains("`Bin`") && message.contains("`bins.quantity`"), "{message}");

    // Com a coluna nova de outro tipo, o achado é o do tipo (ADR 0368).
    fn quantity_as_text(m: &mut Migration) {
        m.create_table("bins", |t| {
            t.string("label");
            t.integer("stock");
            t.string("quantity").nullable();
        });
    }
    let def = MigrationDef { version: 20261211200000, name: "bins_text", file: file!(), define: quantity_as_text };
    let typed: Vec<(String, rors::record::LintSeverity, String)> = Migrator::with_migrations(db.clone(), [def])
        .unwrap()
        .lint()
        .into_iter()
        .filter(|f| f.rule.starts_with("dual_write_"))
        .map(|f| (f.rule, f.severity, f.message))
        .collect();
    assert_eq!(typed.len(), 1, "{typed:?}");
    let (rule, severity, message) = &typed[0];
    assert_eq!((rule.as_str(), *severity), ("dual_write_column_type", rors::record::LintSeverity::Error));
    assert!(message.contains("grava `stock` (`i32`)") && message.contains("que é `string`"), "{message}");
    db.close().await;
}

#[tokio::test]
async fn db_lint_reports_a_deprecated_column_that_still_rejects_inserts_without_it() {
    let test_db = sqlite().await;
    let db = test_db.db.clone();
    let deprecated = |migrator: Migrator| -> Vec<(String, rors::record::LintSeverity, String)> {
        migrator
            .lint()
            .into_iter()
            .filter(|f| f.rule.starts_with("deprecated_column_"))
            .map(|f| (f.rule, f.severity, f.message))
            .collect()
    };
    // No schema dos testes, `stock` é NOT NULL e sem padrão: o lint acusa, e o banco confirma.
    let found = deprecated(Migrator::with_migrations(db.clone(), [SCHEMA]).unwrap());
    assert_eq!(found.len(), 1, "{found:?}");
    let (rule, severity, message) = &found[0];
    assert_eq!((rule.as_str(), *severity), ("deprecated_column_required", rors::record::LintSeverity::Error));
    assert!(message.contains("`BinSwitched`") && message.contains("`bins.stock`"), "{message}");
    let insert = BinSwitched::create(SwitchedBin { label: "nova".into(), quantity: Some(3) }, &db).await;
    assert!(insert.is_err(), "o banco recusa a linha sem `stock`: {insert:?}");

    // Com `stock` anulável, a inserção passa e o lint fica quieto.
    fn stock_nullable(m: &mut Migration) {
        m.create_table("bins", |t| {
            t.string("label");
            t.integer("stock").nullable();
            t.integer("quantity").nullable();
        });
    }
    let def = MigrationDef { version: 20261211150000, name: "bins_nullable", file: file!(), define: stock_nullable };
    assert!(deprecated(Migrator::with_migrations(db.clone(), [def]).unwrap()).is_empty());

    // Com `stock` nunca criada, a marca é erro de digitação.
    fn without_stock(m: &mut Migration) {
        m.create_table("bins", |t| {
            t.string("label");
            t.integer("quantity").nullable();
        });
    }
    let def =
        MigrationDef { version: 20261211150001, name: "bins_without_stock", file: file!(), define: without_stock };
    let found = deprecated(Migrator::with_migrations(db.clone(), [def]).unwrap());
    assert_eq!(found.iter().map(|(r, ..)| r.as_str()).collect::<Vec<_>>(), ["deprecated_column_unknown"]);
    db.close().await;
}

#[tokio::test]
async fn a_missing_audits_table_fails_the_change_instead_of_skipping_the_trail() {
    let test_db = sqlite().await;
    let db = test_db.db.clone();
    fn only_memos(m: &mut Migration) {
        m.create_table("memos", |t| {
            t.string("title");
            t.text("body");
            t.timestamp("deleted_at").nullable();
        });
    }
    let def = MigrationDef { version: 20261205100000, name: "only_memos", file: file!(), define: only_memos };
    Migrator::with_migrations(db.clone(), [def]).unwrap().migrate().await.unwrap();
    let err = Memo::create(NewMemo { title: "Ata".into(), body: "x".into() }, &db).await.unwrap_err();
    assert!(err.to_string().starts_with("[RORS-DB-043] a auditoria de `memos` não foi gravada"), "{err}");
    assert!(err.to_string().contains("rors::record::create_audits_table(m)"), "{err}");
    assert_eq!(Memo::count(&db).await.unwrap(), 0, "sem a trilha, a inclusão foi desfeita");
    db.close().await;
}

#[tokio::test]
async fn soft_delete_applies_to_bulk_deletes_and_associations() {
    both("soft_delete_assoc", |db| async move {
        let open = Shelf::create(NewShelf { name: "Aberta".into() }, &db).await.unwrap();
        let closed = Shelf::create(NewShelf { name: "Fechada".into() }, &db).await.unwrap();
        let book = |shelf: ShelfId, title: &str| NewBook { shelf_id: shelf, title: title.into() };
        let a = Book::create(book(open.id, "A"), &db).await.unwrap();
        Book::create(book(open.id, "B"), &db).await.unwrap();
        Book::create(book(closed.id, "C"), &db).await.unwrap();

        // `delete_all` marca, só uma vez.
        assert_eq!(Book::query().filter(books::title.eq("B")).delete_all(&db).await.unwrap(), 1);
        assert_eq!(Book::query().with_deleted().filter(books::title.eq("B")).delete_all(&db).await.unwrap(), 0);
        assert_eq!(Book::query().with_deleted().count(&db).await.unwrap(), 3);

        // `has_many`: a navegação e os filtros ignoram os filhos apagados.
        assert_eq!(open.books().all(&db).await.unwrap(), std::slice::from_ref(&a));
        let with_b = Shelf::query().filter(shelves::books.has(books::title.eq("B"))).count(&db).await.unwrap();
        assert_eq!(with_b, 0);

        // `belongs_to`: livros de estante apagada não passam em `has` nem em `exists`.
        closed.clone().delete(&db).await.unwrap();
        let in_live_shelf = Book::query().filter(books::shelf.exists()).all(&db).await.unwrap();
        assert_eq!(in_live_shelf, std::slice::from_ref(&a));
        let named = Book::query().filter(books::shelf.has(shelves::name.eq("Fechada"))).count(&db).await.unwrap();
        assert_eq!(named, 0);
        // Navegar até a estante apagada (direto, com `with` ou `join_load`) é alvo ausente.
        let c = Book::query().filter(books::title.eq("C")).first(&db).await.unwrap().unwrap();
        assert!(matches!(c.shelf(&db).await, Err(DbError::NotFound { .. })));
        let only_c = || Book::query().filter(books::title.eq("C"));
        assert!(matches!(only_c().with(books::shelf).all(&db).await, Err(DbError::NotFound { .. })));
        assert!(matches!(only_c().join_load(books::shelf).all(&db).await, Err(DbError::NotFound { .. })));
        let live = Book::query().filter(books::title.eq("A")).join_load(books::shelf).all(&db).await.unwrap();
        assert_eq!(live[0].loaded(), &open);

        // `hard_delete_all` apaga de vez (exige filtro, como `delete_all`).
        assert!(matches!(
            Book::query().only_deleted().hard_delete_all(&db).await,
            Err(DbError::UnfilteredDelete { .. })
        ));
        let purged = Book::query().only_deleted().filter(books::title.eq("B")).hard_delete_all(&db).await.unwrap();
        assert_eq!(purged, 1);
        assert_eq!(Book::query().with_deleted().count(&db).await.unwrap(), 2);
    })
    .await;
}

#[tokio::test]
async fn soft_delete_applies_to_the_join_and_the_target_of_has_many_through() {
    both("soft_delete_through", |db| async move {
        let shelf = Shelf::create(NewShelf { name: "Geral".into() }, &db).await.unwrap();
        let book = |title: &str| NewBook { shelf_id: shelf.id, title: title.into() };
        let a = Book::create(book("A"), &db).await.unwrap();
        let b = Book::create(book("B"), &db).await.unwrap();
        let c = Book::create(book("C"), &db).await.unwrap();
        let reader = Reader::create(NewReader { name: "Rui".into() }, &db).await.unwrap();
        let mut loans = Vec::new();
        for book in [&a, &b, &c] {
            loans.push(Loan::create(NewLoan { reader_id: reader.id, book_id: book.id }, &db).await.unwrap());
        }
        let borrowed = |title: &'static str| Reader::query().filter(readers::books.has(books::title.eq(title)));

        // Empréstimo devolvido (junção apagada) e livro apagado (alvo) deixam de contar.
        loans[1].clone().delete(&db).await.unwrap();
        c.clone().delete(&db).await.unwrap();
        assert_eq!(borrowed("A").count(&db).await.unwrap(), 1);
        assert_eq!(borrowed("B").count(&db).await.unwrap(), 0);
        assert_eq!(borrowed("C").count(&db).await.unwrap(), 0);
        assert_eq!(reader.books().all(&db).await.unwrap(), std::slice::from_ref(&a));
        let loaded = Reader::query().with(readers::books).all(&db).await.unwrap();
        assert_eq!(loaded[0].loaded(), std::slice::from_ref(&a));

        // Sem empréstimo ativo, `exists` não passa.
        loans[0].clone().delete(&db).await.unwrap();
        loans[2].clone().delete(&db).await.unwrap();
        assert_eq!(Reader::query().filter(readers::books.exists()).count(&db).await.unwrap(), 0);
    })
    .await;
}

#[tokio::test]
async fn many_to_many_links_navigates_filters_and_loads_by_a_join_table() {
    both("many_to_many", |db| async move {
        let shelf = Shelf::create(NewShelf { name: "Geral".into() }, &db).await.unwrap();
        let book = |title: &str| NewBook { shelf_id: shelf.id, title: title.into() };
        let a = Book::create(book("A"), &db).await.unwrap();
        let b = Book::create(book("B"), &db).await.unwrap();
        let rui = Reader::create(NewReader { name: "Rui".into() }, &db).await.unwrap();
        let eva = Reader::create(NewReader { name: "Eva".into() }, &db).await.unwrap();

        // Ligar: `false` quando já estavam ligados; alvo inexistente é 409 pela FK.
        assert!(readers::wishlist.link(rui.id, b.id, &db).await.unwrap());
        assert!(readers::wishlist.link(rui.id, a.id, &db).await.unwrap());
        assert!(!readers::wishlist.link(rui.id, a.id, &db).await.unwrap());
        let err = readers::wishlist.link(rui.id, Id::new(9_999), &db).await.unwrap_err();
        assert!(matches!(err, DbError::Conflict { .. }) && err.to_string().contains("RORS-DB-014"), "{err}");

        // Navegação na ordem de `id`, cada alvo uma vez.
        assert_eq!(rui.wishlist().all(&db).await.unwrap(), [a.clone(), b.clone()]);
        assert!(eva.wishlist().all(&db).await.unwrap().is_empty());

        // Filtros.
        let with_b = Reader::query().filter(readers::wishlist.has(books::title.eq("B"))).all(&db).await.unwrap();
        assert_eq!(with_b, std::slice::from_ref(&rui));
        let none = Reader::query().filter(readers::wishlist.exists().not()).all(&db).await.unwrap();
        assert_eq!(none, std::slice::from_ref(&eva));

        // Carregamento antecipado, também em cadeia.
        let rows = Reader::query().with(readers::wishlist.then(books::shelf)).all(&db).await.unwrap();
        let shape: Vec<(&str, Vec<&str>)> =
            rows.iter().map(|r| (r.name.as_str(), r.loaded().iter().map(|w| w.title.as_str()).collect())).collect();
        assert_eq!(shape, [("Rui", vec!["A", "B"]), ("Eva", vec![])]);
        assert_eq!(rows[0].loaded()[0].loaded(), &shelf);

        // O alvo apagado (soft delete) some da navegação, do `with` e dos filtros.
        b.clone().delete(&db).await.unwrap();
        assert_eq!(rui.wishlist().all(&db).await.unwrap(), std::slice::from_ref(&a));
        let rows = Reader::query().with(readers::wishlist).all(&db).await.unwrap();
        assert_eq!(rows[0].loaded(), std::slice::from_ref(&a));
        assert_eq!(Reader::query().filter(readers::wishlist.has(books::title.eq("B"))).count(&db).await.unwrap(), 0);

        // Desligar: `false` quando não estavam ligados.
        assert!(readers::wishlist.unlink(rui.id, a.id, &db).await.unwrap());
        assert!(!readers::wishlist.unlink(rui.id, a.id, &db).await.unwrap());
        assert_eq!(Reader::query().filter(readers::wishlist.exists()).count(&db).await.unwrap(), 0);
    })
    .await;
}

#[tokio::test]
async fn join_by_has_many_through_pairs_each_record_with_each_target_once() {
    both("join_through", |db| async move {
        let shelf = Shelf::create(NewShelf { name: "Geral".into() }, &db).await.unwrap();
        let book = |title: &str| NewBook { shelf_id: shelf.id, title: title.into() };
        let (a, b, c) = (
            Book::create(book("A"), &db).await.unwrap(),
            Book::create(book("B"), &db).await.unwrap(),
            Book::create(book("C"), &db).await.unwrap(),
        );
        let rui = Reader::create(NewReader { name: "Rui".into() }, &db).await.unwrap();
        let eva = Reader::create(NewReader { name: "Eva".into() }, &db).await.unwrap();
        let mut loans = Vec::new();
        // O Rui pegou o A duas vezes: o par sai uma vez só.
        for (reader, book) in [(&rui, &c), (&rui, &a), (&rui, &a), (&eva, &b)] {
            loans.push(Loan::create(NewLoan { reader_id: reader.id, book_id: book.id }, &db).await.unwrap());
        }
        let pairs = |rows: Vec<(Reader, Book)>| {
            rows.into_iter().map(|(r, b)| format!("{}/{}", r.name, b.title)).collect::<Vec<_>>()
        };
        let all = Reader::query().join(readers::books).all(&db).await.unwrap();
        assert_eq!(pairs(all), ["Rui/A", "Rui/C", "Eva/B"]);
        let titles = Reader::query()
            .join(readers::books)
            .filter(readers::name.eq("Rui"))
            .order(books::title.desc())
            .select(books::title)
            .all(&db)
            .await
            .unwrap();
        assert_eq!(titles, ["C", "A"]);

        // Empréstimo devolvido (junção apagada) não liga mais; o alvo apagado sai.
        loans[3].clone().delete(&db).await.unwrap();
        c.delete(&db).await.unwrap();
        let all = Reader::query().join(readers::books).all(&db).await.unwrap();
        assert_eq!(pairs(all), ["Rui/A"]);
    })
    .await;
}

/// ADR 0343: dois joins a partir da tabela da consulta dão trios, com filtros e ordem nas três
/// tabelas; um Record sem alvo em qualquer dos joins fica de fora.
#[tokio::test]
async fn a_second_join_gives_trios_filtered_and_ordered_by_the_three_tables() {
    use rors::record::{OnJoined, OnSecond};
    both("join_two", |db| async move {
        let crew = people(&db).await;
        let (ana, bia) = (&crew[0], &crew[1]);
        let post = |author: &Author, title: &str| NewPost { author_id: author.id, title: title.into() };
        let rust = Post::create(post(ana, "Rust"), &db).await.unwrap();
        let sql = Post::create(post(ana, "SQL"), &db).await.unwrap();
        let go = Post::create(post(bia, "Go"), &db).await.unwrap();
        Post::create(post(bia, "Sem tag"), &db).await.unwrap();
        let web = Tag::create(NewTag { name: "web".into() }, &db).await.unwrap();
        let data = Tag::create(NewTag { name: "dados".into() }, &db).await.unwrap();
        for (p, t) in [(&rust, &web), (&sql, &web), (&sql, &data), (&go, &data)] {
            Tagging::create(NewTagging { post_id: p.id, tag_id: t.id }, &db).await.unwrap();
        }
        let trios = |rows: Vec<(Post, Author, Tag)>| {
            rows.into_iter().map(|(p, a, t)| format!("{}/{}/{}", p.title, &a.name[..3], t.name)).collect::<Vec<_>>()
        };
        let query = || Post::query().join(posts::author).join(posts::tags);

        // Um trio por tag de cada post, na ordem do post e, no empate, da tag; o post sem tag sai.
        assert_eq!(
            trios(query().all(&db).await.unwrap()),
            ["Rust/Ana/web", "SQL/Ana/web", "SQL/Ana/dados", "Go/Bia/dados"]
        );
        assert_eq!(query().count(&db).await.unwrap(), 4);

        // Filtros e ordem em cada uma das três tabelas.
        let tagged = query().filter(tags::name.eq("dados")).all(&db).await.unwrap();
        assert_eq!(trios(tagged), ["SQL/Ana/dados", "Go/Bia/dados"]);
        let by_bia = query().filter(authors::name.eq("Bia Lima")).all(&db).await.unwrap();
        assert_eq!(trios(by_bia), ["Go/Bia/dados"]);
        let titled = query().filter(posts::title.eq("SQL")).order(tags::name.asc()).all(&db).await.unwrap();
        assert_eq!(trios(titled), ["SQL/Ana/dados", "SQL/Ana/web"]);
        let newest_author = query().order(authors::name.desc()).first(&db).await.unwrap().map(|(p, ..)| p.title);
        assert_eq!(newest_author.as_deref(), Some("Go"));
        let window = query().limit(2).offset(1).all(&db).await.unwrap();
        assert_eq!(trios(window), ["SQL/Ana/web", "SQL/Ana/dados"]);
        assert_eq!(query().filter(tags::name.eq("nenhuma")).count(&db).await.unwrap(), 0);

        // ADR 0344: páginas dos trios com o total; o `limit` pedido antes não conta, e o tamanho
        // fica entre 1 e o máximo.
        let page = query().limit(1).paginate(1, 3, &db).await.unwrap();
        let first_three = ["Rust/Ana/web", "SQL/Ana/web", "SQL/Ana/dados"].map(str::to_owned).to_vec();
        assert_eq!((trios(page.items), page.page, page.per_page, page.total), (first_three, 1, 3, 4));
        let page = query().paginate(2, 3, &db).await.unwrap();
        assert_eq!((trios(page.items), page.page, page.total), (vec!["Go/Bia/dados".to_owned()], 2, 4));
        let page = query().paginate(0, 0, &db).await.unwrap();
        assert_eq!((trios(page.items), page.page, page.per_page), (vec!["Rust/Ana/web".to_owned()], 1, 1));
        let page = query().filter(tags::name.eq("web")).paginate(1, 10, &db).await.unwrap();
        assert_eq!((trios(page.items), page.total), (vec!["Rust/Ana/web".to_owned(), "SQL/Ana/web".to_owned()], 2));

        // ADR 0345: só as colunas pedidas, de qualquer das três tabelas.
        let rows = query()
            .filter(tags::name.eq("dados"))
            .select((posts::title, authors::name, tags::name))
            .all(&db)
            .await
            .unwrap();
        let expected = [("SQL", "Ana Souza", "dados"), ("Go", "Bia Lima", "dados")]
            .map(|(p, a, t)| (p.to_owned(), a.to_owned(), t.to_owned()));
        assert_eq!(rows, expected);
        assert_eq!(query().select(tags::name).all(&db).await.unwrap(), ["web", "web", "dados", "dados"]);
        let title = query().order(authors::name.desc()).select(posts::title).first(&db).await.unwrap();
        assert_eq!(title.as_deref(), Some("Go"));
        let page = query().select(posts::title).paginate(2, 3, &db).await.unwrap();
        assert_eq!((page.items, page.total), (vec!["Go".to_owned()], 4));

        // A mesma tabela nos dois joins: o lado vem explícito.
        let shelf = Shelf::create(NewShelf { name: "Geral".into() }, &db).await.unwrap();
        let book = |title: &str| NewBook { shelf_id: shelf.id, title: title.into() };
        let (a, b) = (Book::create(book("A"), &db).await.unwrap(), Book::create(book("B"), &db).await.unwrap());
        let rui = Reader::create(NewReader { name: "Rui".into() }, &db).await.unwrap();
        Loan::create(NewLoan { reader_id: rui.id, book_id: a.id }, &db).await.unwrap();
        for wished in [&a, &b] {
            readers::wishlist.link(rui.id, wished.id, &db).await.unwrap();
        }
        let rows = Reader::query()
            .join(readers::books)
            .join(readers::wishlist)
            .filter::<OnSecond>(books::title.ne("A"))
            .filter::<OnJoined>(books::title.eq("A"))
            .all(&db)
            .await
            .unwrap();
        let rows: Vec<_> = rows.into_iter().map(|(r, lent, wished)| (r.name, lent.title, wished.title)).collect();
        assert_eq!(rows, [("Rui".to_owned(), "A".to_owned(), "B".to_owned())]);
        let titles = Reader::query()
            .join(readers::books)
            .join(readers::wishlist)
            .select::<(OnJoined, OnSecond), _>((books::title, books::title))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(titles, [("A".to_owned(), "A".to_owned()), ("A".to_owned(), "B".to_owned())]);
    })
    .await;
}

#[tokio::test]
async fn join_by_many_to_many_pairs_each_record_with_each_linked_target() {
    use rors::record::count_star;
    both("join_many_to_many", |db| async move {
        let shelf = Shelf::create(NewShelf { name: "Geral".into() }, &db).await.unwrap();
        let book = |title: &str| NewBook { shelf_id: shelf.id, title: title.into() };
        let (a, b, c) = (
            Book::create(book("A"), &db).await.unwrap(),
            Book::create(book("B"), &db).await.unwrap(),
            Book::create(book("C"), &db).await.unwrap(),
        );
        let rui = Reader::create(NewReader { name: "Rui".into() }, &db).await.unwrap();
        let eva = Reader::create(NewReader { name: "Eva".into() }, &db).await.unwrap();
        Reader::create(NewReader { name: "Ivo".into() }, &db).await.unwrap();
        for (reader, book) in [(&rui, &c), (&rui, &a), (&eva, &b)] {
            readers::wishlist.link(reader.id, book.id, &db).await.unwrap();
        }
        let pairs = |rows: Vec<(Reader, Book)>| {
            rows.into_iter().map(|(r, b)| format!("{}/{}", r.name, b.title)).collect::<Vec<_>>()
        };

        // Um par por alvo ligado, na ordem do Record e, no empate, do alvo; quem não tem fica de fora.
        let all = Reader::query().join(readers::wishlist).all(&db).await.unwrap();
        assert_eq!(pairs(all), ["Rui/A", "Rui/C", "Eva/B"]);

        // Filtros nas duas tabelas, contagem, páginas e agrupamento.
        let filtered = Reader::query().join(readers::wishlist).filter(books::title.ne("A")).all(&db).await.unwrap();
        assert_eq!(pairs(filtered), ["Rui/C", "Eva/B"]);
        let page = Reader::query().join(readers::wishlist).paginate(2, 2, &db).await.unwrap();
        assert_eq!((pairs(page.items), page.total), (vec!["Eva/B".to_owned()], 3));
        let per_reader = Reader::query()
            .join(readers::wishlist)
            .select((readers::name, count_star::<Book>()))
            .group_by(readers::name)
            .order(readers::name.asc())
            .all(&db)
            .await
            .unwrap();
        assert_eq!(per_reader, [("Eva".to_owned(), 1), ("Rui".to_owned(), 2)]);

        // O alvo apagado (soft delete) sai do join.
        c.delete(&db).await.unwrap();
        let all = Reader::query().join(readers::wishlist).all(&db).await.unwrap();
        assert_eq!(pairs(all), ["Rui/A", "Eva/B"]);
    })
    .await;
}

#[tokio::test]
async fn belongs_to_poly_navigates_filters_and_keys_by_the_type_and_id_pair() {
    both("poly", |db| async move {
        let ana = Author::create(ana(), &db).await.unwrap();
        let hello = Post::create(NewPost { author_id: ana.id, title: "Olá".into() }, &db).await.unwrap();
        let note = |(subject_type, subject_id): (String, i64), body: &str| NewNote {
            subject_type,
            subject_id,
            body: body.into(),
        };
        let on_ana = Note::create(note(notes::subject.key(&ana), "sobre a Ana"), &db).await.unwrap();
        let on_post = Note::create(note(notes::subject.key(&hello), "sobre o post"), &db).await.unwrap();
        assert_eq!((on_ana.subject_type.as_str(), on_ana.subject_id), ("authors", ana.id.get()));

        // Navegação: o enum gerado, com o `match` exaustivo.
        match on_ana.subject(&db).await.unwrap() {
            Subject::Author(found) => assert_eq!(found, ana),
            Subject::Post(other) => panic!("esperava o autor: {other:?}"),
        }
        let subject = on_post.subject(&db).await.unwrap();
        assert!(matches!(&subject, Subject::Post(p) if p.id == hello.id));
        assert_eq!(subject.key(), ("posts", hello.id.get()));

        // Filtros pelo par e só pelo tipo.
        assert_eq!(
            Note::query().filter(notes::subject.is(ana.id)).all(&db).await.unwrap(),
            std::slice::from_ref(&on_ana)
        );
        assert_eq!(
            Note::query().filter(notes::subject.of_type::<Post>()).all(&db).await.unwrap(),
            std::slice::from_ref(&on_post)
        );

        // Tipo que não é de nenhum alvo, ou alvo que sumiu: 404.
        let stray = Note::create(note(("planetas".into(), 1), "?"), &db).await.unwrap();
        assert!(matches!(stray.subject(&db).await, Err(DbError::NotFound { id: Some(1), .. })));
        let gone = Note::create(note(("authors".into(), 9_999), "?"), &db).await.unwrap();
        assert!(matches!(gone.subject(&db).await, Err(DbError::NotFound { .. })));
    })
    .await;
}

/// Quem lê os posts: um autor vê os próprios, e a moderação vê todos (ADR 0373).
enum PostReader {
    Author(AuthorId),
    Moderation,
}

struct PostPolicy;

impl Policy<Post> for PostPolicy {
    type Subject = PostReader;

    fn scope(reader: &PostReader, query: QueryOf<Post>) -> QueryOf<Post> {
        match reader {
            PostReader::Author(id) => query.filter(posts::author_id.eq(*id)),
            PostReader::Moderation => query,
        }
    }
}

/// Composição: a moderação de um autor aplica a `PostPolicy` desse autor dentro do próprio
/// `scope`, que não pode se perder (ADR 0373).
struct AuthorModeration;

impl Policy<Post> for AuthorModeration {
    type Subject = AuthorId;

    fn scope(author: &AuthorId, query: QueryOf<Post>) -> QueryOf<Post> {
        query.scoped::<PostPolicy>(&PostReader::Author(*author))
    }
}

/// Um escopo que só mostra as estantes apagadas: o `only_deleted()` também não pode se perder.
struct Archive;

impl Policy<Shelf> for Archive {
    type Subject = ();

    fn scope((): &(), query: QueryOf<Shelf>) -> QueryOf<Shelf> {
        query.only_deleted()
    }
}

#[tokio::test]
async fn a_policy_scope_limits_reads_and_bulk_writes_to_what_the_subject_may_see() {
    both("policy_scope", |db| async move {
        let people = people(&db).await;
        let (ana, bia) = (&people[0], &people[1]);
        let mut ids = Vec::new();
        for (author, title) in [(ana, "Rust"), (bia, "Axum"), (ana, "SQL")] {
            ids.push(Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap().id);
        }
        let as_ana = PostReader::Author(ana.id);
        let scoped = || Post::query().scoped::<PostPolicy>(&as_ana);

        // Leituras: só os da Ana, também com filtro, contagem e join.
        let titles: Vec<String> =
            scoped().order(posts::id.asc()).all(&db).await.unwrap().into_iter().map(|p| p.title).collect();
        assert_eq!(titles, ["Rust", "SQL"]);
        assert_eq!(scoped().filter(posts::title.eq("Axum")).count(&db).await.unwrap(), 0, "o filtro soma ao escopo");
        assert_eq!(scoped().join(posts::author).count(&db).await.unwrap(), 2);
        assert_eq!(Post::query().scoped::<PostPolicy>(&PostReader::Moderation).count(&db).await.unwrap(), 3);
        // Uma policy que aplica outra dentro do `scope` mantém o escopo dela.
        assert_eq!(Post::query().scoped::<AuthorModeration>(&ana.id).count(&db).await.unwrap(), 2);
        Shelf::create(NewShelf { name: "Ficção".into() }, &db).await.unwrap();
        let gone = Shelf::create(NewShelf { name: "Poesia".into() }, &db).await.unwrap();
        gone.delete(&db).await.unwrap();
        let archived = Shelf::query().with_deleted().scoped::<Archive>(&()).all(&db).await.unwrap();
        assert_eq!(archived.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Poesia"]);

        // Numa subconsulta (`in_query`), o escopo vai junto: só a Ana tem posts visíveis a ela.
        let authors = Author::query().filter(authors::id.in_query(scoped(), posts::author_id)).all(&db).await.unwrap();
        assert_eq!(authors.iter().map(|a| a.id).collect::<Vec<_>>(), [ana.id]);

        // O post da Bia some como um id que não existe: o mesmo 404, sem revelar que existe.
        assert_eq!(scoped().find(ids[0], &db).await.unwrap().title, "Rust");
        let hidden = scoped().find(ids[1], &db).await.unwrap_err();
        let missing = scoped().find(Id::new(999_999), &db).await.unwrap_err();
        assert!(matches!(hidden, DbError::NotFound { .. }) && matches!(missing, DbError::NotFound { .. }));
        let (hidden, missing) = (AppError::from(hidden), AppError::from(missing));
        assert_eq!((hidden.status(), hidden.code()), (StatusCode::NOT_FOUND, "RORS-DB-012"));
        assert_eq!((hidden.status(), hidden.code()), (missing.status(), missing.code()));

        // `*_rows` ignoram os filtros, mas não o escopo.
        let changed = scoped()
            .filter(posts::title.eq("nenhum"))
            .update_all_rows([posts::author_id.set(ana.id)], &db)
            .await
            .unwrap();
        assert_eq!(changed, 2);
        assert_eq!(Post::find(ids[1], &db).await.unwrap().author_id, bia.id, "o post da Bia não muda");
        assert_eq!(scoped().delete_all_rows(&db).await.unwrap(), 2);
        assert_eq!(Post::query().count(&db).await.unwrap(), 1, "só o post da Bia fica");
    })
    .await;
}

#[tokio::test]
async fn many_to_many_links_only_records_of_the_tenant_in_scope() {
    use rors::record::tenant::with_tenant;

    both("tenant_links", |db| async move {
        let a = Org::create(NewOrg { name: "A".into() }, &db).await.unwrap();
        let b = Org::create(NewOrg { name: "B".into() }, &db).await.unwrap();
        let issue = |code: &str| NewIssue { code: code.into(), title: "x".into() };
        let label = |name: &str| NewLabel { name: name.into() };
        let ta = with_tenant(a.id, Issue::create(issue("A-1"), &db)).await.unwrap();
        let la = with_tenant(a.id, Label::create(label("urgente"), &db)).await.unwrap();
        let tb = with_tenant(b.id, Issue::create(issue("B-1"), &db)).await.unwrap();
        let lb = with_tenant(b.id, Label::create(label("rede"), &db)).await.unwrap();

        // Sem escopo, erro em vez de um vínculo sem conferência (ADR 0407).
        let err = issues::labels.link(ta.id, la.id, &db).await.unwrap_err();
        assert!(matches!(err, DbError::TenantMissing { .. }), "{err}");

        with_tenant(a.id, async {
            assert!(issues::labels.link(ta.id, la.id, &db).await.unwrap());
            // O alvo ou a origem de outro tenant: o mesmo 404 de um id que não existe.
            for err in [
                issues::labels.link(ta.id, lb.id, &db).await.unwrap_err(),
                issues::labels.link(tb.id, la.id, &db).await.unwrap_err(),
                issues::labels.unlink(tb.id, lb.id, &db).await.unwrap_err(),
            ] {
                assert!(matches!(err, DbError::NotFound { .. }), "{err}");
                assert_eq!(AppError::from(err).code(), "RORS-DB-012");
            }
            assert!(issues::labels.unlink(ta.id, la.id, &db).await.unwrap());
        })
        .await;

        with_tenant(b.id, async {
            assert!(issues::labels.link(tb.id, lb.id, &db).await.unwrap());
            assert_eq!(tb.labels().all(&db).await.unwrap(), std::slice::from_ref(&lb));
        })
        .await;
        // Nenhum vínculo atravessou os tenants: a junção só tem o do tenant B.
        let links: i64 = rors::sql!(unchecked: "SELECT COUNT(*) FROM issue_labels").fetch_scalar(&db).await.unwrap();
        assert_eq!(links, 1);
    })
    .await;
}

#[tokio::test]
async fn a_tenant_record_reads_and_writes_only_the_rows_of_the_tenant_in_scope() {
    use rors::record::tenant::{across_tenants, with_tenant};

    both("tenant", |db| async move {
        let a = Org::create(NewOrg { name: "A".into() }, &db).await.unwrap();
        let b = Org::create(NewOrg { name: "B".into() }, &db).await.unwrap();
        let new = |code: &str, title: &str| NewIssue { code: code.into(), title: title.into() };

        // Sem escopo, erro em vez das linhas de todos os tenants (ADR 0387).
        let err = Issue::all(&db).await.unwrap_err();
        assert!(matches!(err, DbError::TenantMissing { table: "issues", column: "account_id" }), "{err}");
        assert!(err.to_string().starts_with("[RORS-DB-044]"), "{err}");
        assert!(matches!(Issue::query().count(&db).await, Err(DbError::TenantMissing { .. })));
        assert!(matches!(Issue::create(new("X", "x"), &db).await, Err(DbError::TenantMissing { .. })));

        // A inclusão leva o tenant do escopo; outro tenant explícito é recusado.
        let ta = with_tenant(a.id, Issue::create(new("A-1", "Impressora"), &db)).await.unwrap();
        assert_eq!(ta.account_id, a.id);
        let tb = with_tenant(b.id, Issue::create(new("B-1", "Rede"), &db)).await.unwrap();
        let wrong = IssueIn { account_id: b.id, code: "A-2".into(), title: "x".into() };
        let wrong = with_tenant(a.id, Issue::create(wrong, &db)).await.unwrap_err();
        assert!(matches!(wrong, DbError::TenantMismatch { .. }) && wrong.to_string().starts_with("[RORS-DB-045]"));
        let own = IssueIn { account_id: a.id, code: "A-2".into(), title: "explícito".into() };
        assert_eq!(with_tenant(a.id, Issue::create(own, &db)).await.unwrap().account_id, a.id);
        with_tenant(a.id, Remark::create(NewRemark { issue_id: ta.id, body: "oi".into() }, &db)).await.unwrap();
        with_tenant(b.id, Remark::create(NewRemark { issue_id: tb.id, body: "olá".into() }, &db)).await.unwrap();

        with_tenant(a.id, async {
            // Leituras pelos métodos gerados e pelo query builder.
            let codes = |list: Vec<Issue>| list.into_iter().map(|t| t.code).collect::<Vec<_>>();
            assert_eq!(codes(Issue::all(&db).await.unwrap()), ["A-1", "A-2"]);
            assert_eq!(Issue::count(&db).await.unwrap(), 2);
            assert_eq!(codes(Issue::page(1, 10, &db).await.unwrap()), ["A-1", "A-2"]);
            assert_eq!(Issue::query().filter(issues::code.contains("1")).count(&db).await.unwrap(), 1);
            assert!(matches!(Issue::find(tb.id, &db).await, Err(DbError::NotFound { .. })), "outro tenant: 404");
            assert!(!Issue::exists(tb.id, &db).await.unwrap());
            // Join, `with`, navegação e subconsulta: o outro lado também é do tenant.
            assert_eq!(Remark::query().join(remarks::issue).count(&db).await.unwrap(), 1);
            let loaded = Issue::query().with(issues::remarks).all(&db).await.unwrap();
            assert_eq!(loaded.iter().map(|t| t.loaded().len()).sum::<usize>(), 1);
            assert_eq!(ta.remarks().count(&db).await.unwrap(), 1);
            assert_eq!(tb.remarks().count(&db).await.unwrap(), 0, "a partir do de outro tenant, nada");
            let with_remarks = Issue::query()
                .filter(issues::id.in_query(Remark::query(), remarks::issue_id))
                .count(&db)
                .await
                .unwrap();
            assert_eq!(with_remarks, 1);
            // Uma resposta que aponta para o ticket de outro tenant: o alvo conta como ausente.
            Remark::create(NewRemark { issue_id: tb.id, body: "cruzada".into() }, &db).await.unwrap();
            let crossed = || Remark::query().filter(remarks::body.eq("cruzada"));
            assert!(matches!(crossed().with(remarks::issue).all(&db).await, Err(DbError::NotFound { .. })));
            assert!(matches!(crossed().join_load(remarks::issue).all(&db).await, Err(DbError::NotFound { .. })));
            assert_eq!(crossed().filter(remarks::issue.exists()).count(&db).await.unwrap(), 0);
            assert_eq!(crossed().filter(remarks::issue.has(issues::code.eq("B-1"))).count(&db).await.unwrap(), 0);
            crossed().delete_all(&db).await.unwrap();

            // Escritas por id no de outro tenant: o mesmo 404 de um id que não existe.
            let mut other = tb.clone();
            assert!(matches!(
                other.update(RetitleIssue { title: "x".into() }, &db).await,
                Err(DbError::NotFound { .. })
            ));
            assert!(matches!(tb.clone().delete(&db).await, Err(DbError::NotFound { .. })));
            let mut mine = ta.clone();
            mine.update(RetitleIssue { title: "Impressora 2".into() }, &db).await.unwrap();
            assert_eq!(mine.title, "Impressora 2");

            // Escritas em massa: só as linhas do tenant; a coluna do tenant não muda de dono.
            let all = || Issue::query().filter(issues::title.ne(""));
            assert_eq!(all().update_all([issues::title.set("Todos")], &db).await.unwrap(), 2);
            let moved = all().update_all([issues::account_id.set(b.id)], &db).await.unwrap_err();
            assert!(matches!(moved, DbError::TenantMismatch { .. }), "{moved}");

            // `upsert`: a chave de outro tenant não é tocada; a própria, sim.
            let taken = Issue::upsert(new("B-1", "tomado")).on_conflict(issues::code).save(&db).await.unwrap_err();
            assert!(matches!(taken, DbError::TenantMismatch { .. }), "{taken}");
            let up = Issue::upsert(new("A-1", "De novo")).on_conflict(issues::code).save(&db).await.unwrap();
            assert_eq!((up.id, up.title.as_str(), up.account_id), (ta.id, "De novo", a.id));

            let many = Issue::insert_all([new("A-3", "t"), new("A-4", "t")], &db).await.unwrap();
            assert!(many.iter().all(|t| t.account_id == a.id));
            assert_eq!(Issue::query().filter(issues::title.eq("t")).delete_all(&db).await.unwrap(), 2);
        })
        .await;

        // O ticket do B não mudou; atravessar tenants é explícito.
        assert_eq!(with_tenant(b.id, Issue::all(&db)).await.unwrap(), std::slice::from_ref(&tb));
        assert_eq!(across_tenants(Issue::count(&db)).await.unwrap(), 3);
    })
    .await;
}

#[tokio::test]
async fn join_filters_orders_and_projects_columns_of_both_tables() {
    both("join", |db| async move {
        let people = people(&db).await;
        let (ana, bia, caio) = (&people[0], &people[1], &people[2]);
        for (author, title) in [(ana, "Rust"), (bia, "Axum"), (ana, "SQL"), (caio, "Zig")] {
            Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap();
        }

        // Filtro nas duas tabelas, ordem pela tabela ligada e projeção com colunas das duas.
        let rows = Post::query()
            .filter(posts::title.ne("SQL"))
            .join(posts::author)
            .filter(authors::name.contains("Souza"))
            .order(authors::name.desc())
            .order(posts::title.asc())
            .select((posts::title, authors::name))
            .all(&db)
            .await
            .unwrap();
        let expected = [("Zig", "Caio Souza"), ("Rust", "Ana Souza")];
        assert_eq!(rows, expected.map(|(t, n)| (t.to_owned(), n.to_owned())));

        // Sem projeção: os pares. A ordem e o limite pedidos antes do join continuam valendo.
        let pairs = Post::query().order(posts::title.asc()).limit(2).join(posts::author).all(&db).await.unwrap();
        let pairs: Vec<(&str, &str)> = pairs.iter().map(|(p, a)| (p.title.as_str(), a.name.as_str())).collect();
        assert_eq!(pairs, [("Axum", "Bia Lima"), ("Rust", "Ana Souza")]);

        let joined = Post::query().join(posts::author).filter(authors::id.eq(ana.id));
        assert_eq!(joined.clone().count(&db).await.unwrap(), 2);
        let (post, author) = joined.clone().order(posts::title.desc()).first(&db).await.unwrap().unwrap();
        assert_eq!((post.title.as_str(), &author), ("SQL", ana));
        let emails = joined.offset(1).select(authors::email).all(&db).await.unwrap();
        assert_eq!(emails, ["ana@exemplo.com"]);
        let sql = format!("{:?}", Post::query().join(posts::author));
        assert!(sql.contains("INNER JOIN (SELECT"), "{sql}");
    })
    .await;
}

#[tokio::test]
async fn join_aggregates_columns_of_either_table_over_the_matching_pairs() {
    both("join_aggregates", |db| async move {
        let people = people(&db).await;
        let (ana, bia, caio) = (&people[0], &people[1], &people[2]);
        // Ana (34 anos, 7,5 pontos) tem dois posts; Bia (sem idade, 9) e Caio (20, 5), um cada.
        for (author, title) in [(ana, "Rust"), (bia, "Axum"), (ana, "SQL"), (caio, "Zig")] {
            Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap();
        }
        let joined = Post::query().join(posts::author);

        // Uma linha por par: a Ana conta duas vezes; a idade nula da Bia fica de fora.
        assert_eq!(joined.sum(authors::age, &db).await.unwrap(), Some(88));
        assert_eq!(joined.avg(authors::score, &db).await.unwrap(), Some(7.25));
        assert_eq!(joined.count_distinct(authors::id, &db).await.unwrap(), 3);
        assert_eq!(joined.count_distinct(authors::age, &db).await.unwrap(), 2, "`NULL` não conta");
        assert_eq!(joined.min(posts::title, &db).await.unwrap(), Some("Axum".to_owned()));
        assert_eq!(joined.max(authors::age, &db).await.unwrap(), Some(34), "a coluna anulável vira o tipo de base");

        // Os filtros das duas tabelas valem; sem pares, `None` (e `0` no `count_distinct`).
        let souza = joined.clone().filter(authors::name.contains("Souza")).filter(posts::title.ne("Zig"));
        assert_eq!(souza.sum(authors::score, &db).await.unwrap(), Some(15.0));
        assert_eq!(souza.max(posts::title, &db).await.unwrap(), Some("SQL".to_owned()));
        let none = joined.clone().filter(posts::title.eq("nenhum"));
        assert_eq!(none.sum(authors::age, &db).await.unwrap(), None);
        assert_eq!(none.min(authors::name, &db).await.unwrap(), None);
        assert_eq!(none.count_distinct(authors::id, &db).await.unwrap(), 0);

        // Como no `count` e nas agregações sem join, ordem, limite e deslocamento não contam,
        // nem os pedidos antes do `join` (que passam para ele).
        let limited = Post::query().order(posts::title.asc()).limit(2).join(posts::author).offset(1);
        assert_eq!(limited.sum(authors::score, &db).await.unwrap(), Some(29.0));
        assert_eq!(limited.clone().count(&db).await.unwrap(), 4);
    })
    .await;
}

#[tokio::test]
async fn join_paginates_pairs_and_projections_with_the_total() {
    both("join_paginate", |db| async move {
        let people = people(&db).await;
        let (ana, bia, caio) = (&people[0], &people[1], &people[2]);
        for (author, title) in [(ana, "Rust"), (bia, "Axum"), (ana, "SQL"), (caio, "Zig")] {
            Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap();
        }
        let by_title = || Post::query().join(posts::author).order(posts::title.asc());
        let titles = |page: &rors::record::Paginated<(Post, Author)>| {
            page.items.iter().map(|(p, _)| p.title.clone()).collect::<Vec<_>>()
        };

        let first = by_title().paginate(1, 3, &db).await.unwrap();
        assert_eq!(titles(&first), ["Axum", "Rust", "SQL"]);
        assert_eq!((first.page, first.per_page, first.total, first.total_pages), (1, 3, 4, 2));
        assert_eq!(first.items[0].1, *bia, "cada post com o próprio autor");
        let second = by_title().paginate(2, 3, &db).await.unwrap();
        assert_eq!(titles(&second), ["Zig"]);
        assert!(by_title().paginate(3, 3, &db).await.unwrap().items.is_empty());

        // Página 0 vira 1, tamanho 0 vira 1; o limite e o deslocamento pedidos antes não contam.
        let clamped =
            Post::query().order(posts::title.asc()).limit(1).offset(2).join(posts::author).paginate(0, 0, &db);
        let clamped = clamped.await.unwrap();
        assert_eq!(
            (titles(&clamped), clamped.page, clamped.per_page, clamped.total),
            (vec!["Axum".to_owned()], 1, 1, 4)
        );

        // Projeção com filtro na tabela ligada: o total conta só os pares filtrados.
        let names = by_title()
            .filter(authors::name.contains("Souza"))
            .select((posts::title, authors::name))
            .paginate(2, 2, &db)
            .await
            .unwrap();
        assert_eq!(names.items, [("Zig".to_owned(), "Caio Souza".to_owned())]);
        assert_eq!((names.total, names.total_pages), (3, 2));
    })
    .await;
}

#[tokio::test]
async fn join_groups_by_columns_of_either_table_with_aggregates_in_the_projection() {
    use rors::record::{count, count_star, max, sum};
    both("join_group", |db| async move {
        let people = people(&db).await;
        let (ana, bia, caio) = (&people[0], &people[1], &people[2]);
        for (author, title) in [(ana, "Rust"), (bia, "Axum"), (ana, "SQL"), (caio, "Zig")] {
            Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap();
        }
        let joined = || Post::query().join(posts::author);

        // Um grupo por autor, em ordem do grupo; as agregações valem sobre os pares de cada um.
        let rows = joined()
            .select((authors::name, count_star::<Post>(), max(posts::title)))
            .group_by(authors::name)
            .all(&db)
            .await
            .unwrap();
        let rows: Vec<(&str, i64, Option<&str>)> =
            rows.iter().map(|(n, c, t)| (n.as_str(), *c, t.as_deref())).collect();
        assert_eq!(
            rows,
            [("Ana Souza", 2, Some("SQL")), ("Bia Lima", 1, Some("Axum")), ("Caio Souza", 1, Some("Zig"))]
        );

        // A coluna da agregação leva o lado: `id` existe nas duas tabelas e não fica ambígua.
        let counts = joined()
            .order(authors::id.desc())
            .select((authors::id, count(posts::id)))
            .group_by(authors::id)
            .all(&db)
            .await
            .unwrap();
        assert_eq!(counts, [(caio.id, 1), (bia.id, 1), (ana.id, 2)]);

        // Agregação sobre a tabela ligada, agrupando pela da consulta, com filtro e limite.
        let ages = joined()
            .filter(authors::name.contains("Souza"))
            .limit(2)
            .select((posts::title, sum(authors::age)))
            .group_by(posts::title)
            .all(&db)
            .await
            .unwrap();
        let ages: Vec<(&str, Option<i64>)> = ages.iter().map(|(t, a)| (t.as_str(), *a)).collect();
        assert_eq!(ages, [("Rust", Some(34)), ("SQL", Some(34))]);

        // Sem `group_by`, só agregações: uma linha sobre todos os pares.
        let total = joined().select((count_star::<Post>(), sum(authors::age), count(authors::id))).first(&db).await;
        assert_eq!(total.unwrap(), Some((4, Some(88), 4)));

        // O `paginate` conta os grupos, não os pares.
        let page = joined().select((authors::name, count_star::<Post>())).group_by(authors::name).paginate(1, 2, &db);
        let page = page.await.unwrap();
        assert_eq!((page.items.len(), page.total, page.total_pages), (2, 3, 2));

        // Coluna solta fora do grupo, na projeção ou na ordem: RORS-DB-031.
        let loose = joined().select((posts::title, count_star::<Post>())).group_by(authors::name).all(&db).await;
        let message = loose.unwrap_err().to_string();
        assert!(message.contains("RORS-DB-031") && message.contains("`posts.title`"), "{message}");
        let ordered = joined()
            .order(posts::title.asc())
            .select((authors::name, count_star::<Post>()))
            .group_by(authors::name)
            .all(&db)
            .await;
        let message = ordered.unwrap_err().to_string();
        assert!(message.contains("RORS-DB-031") && message.contains("a ordem usa `posts.title`"), "{message}");
    })
    .await;
}

#[tokio::test]
async fn join_having_keeps_the_groups_whose_aggregate_of_either_table_passes() {
    use rors::record::{count, count_star, sum};
    both("join_having", |db| async move {
        let people = people(&db).await;
        let (ana, bia, caio) = (&people[0], &people[1], &people[2]);
        for (author, title) in [(ana, "Rust"), (bia, "Axum"), (ana, "SQL"), (caio, "Zig")] {
            Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap();
        }
        let by_author = || Post::query().join(posts::author).select((authors::name, count_star::<Post>()));
        let names = |rows: Vec<(String, i64)>| rows.into_iter().map(|(n, c)| format!("{n}:{c}")).collect::<Vec<_>>();

        // Sobre a tabela da consulta: só quem tem mais de um post.
        let rows = by_author().group_by(authors::name).having(count_star::<Post>().gt(1)).all(&db).await.unwrap();
        assert_eq!(names(rows), ["Ana Souza:2"]);

        // Sobre a tabela ligada, com o valor como parâmetro depois dos filtros; a idade nula
        // da Bia não passa.
        let rows = Post::query()
            .join(posts::author)
            .filter(posts::title.ne("Zig"))
            .select((authors::name, count_star::<Post>()))
            .group_by(authors::name)
            .having(sum(authors::age).ge(30))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(names(rows), ["Ana Souza:2"]);

        // Várias condições somam com `AND`; a coluna da agregação leva o lado, e `id` não fica
        // ambíguo.
        let rows = by_author()
            .group_by(authors::name)
            .having(count(authors::id).ge(1))
            .having(sum(authors::age).lt(50))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(names(rows), ["Caio Souza:1"]);

        // Combinada com `or` (agregações da mesma tabela), cada uma leva o lado: `id` não fica
        // ambíguo.
        let rows = by_author()
            .group_by(authors::name)
            .having(rors::record::max(authors::id).eq(bia.id).or(count(authors::id).ge(2)))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(names(rows), ["Ana Souza:2", "Bia Lima:1"]);

        // O `paginate` conta só os grupos que passam.
        let page = by_author().group_by(authors::name).having(count_star::<Post>().eq(1)).paginate(1, 1, &db);
        let page = page.await.unwrap();
        assert_eq!((names(page.items), page.total), (vec!["Bia Lima:1".to_owned()], 2));

        // Sem `group_by` nem agregação, o `having` não tem grupo: RORS-DB-031.
        let loose =
            Post::query().join(posts::author).select(authors::name).having(count_star::<Post>().gt(1)).all(&db).await;
        let message = loose.unwrap_err().to_string();
        assert!(message.contains("RORS-DB-031") && message.contains("`having` sem `group_by`"), "{message}");
    })
    .await;
}

#[tokio::test]
async fn join_select_orders_by_aggregates_and_columns_of_either_table() {
    use rors::record::{count_star, max};
    both("join_order", |db| async move {
        let people = people(&db).await;
        let (ana, bia, caio) = (&people[0], &people[1], &people[2]);
        for (author, title) in [(ana, "Rust"), (bia, "Axum"), (ana, "SQL"), (caio, "Zig")] {
            Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap();
        }
        let joined = || Post::query().join(posts::author);

        // Por uma agregação da tabela da consulta e, no empate, por uma coluna da ligada.
        let rows = joined()
            .select((authors::name, count_star::<Post>()))
            .group_by(authors::name)
            .order(count_star::<Post>().desc())
            .order(authors::name.desc())
            .all(&db)
            .await
            .unwrap();
        let rows: Vec<String> = rows.into_iter().map(|(n, c)| format!("{n}:{c}")).collect();
        assert_eq!(rows, ["Ana Souza:2", "Caio Souza:1", "Bia Lima:1"]);

        // Por uma agregação da tabela ligada: `id` existe nas duas e não fica ambíguo.
        let titles = joined()
            .select((posts::title, max(authors::id)))
            .group_by(posts::title)
            .order(max(authors::id).desc())
            .order(posts::title.asc())
            .all(&db)
            .await
            .unwrap();
        let titles: Vec<&str> = titles.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(titles, ["Zig", "Axum", "Rust", "SQL"]);

        // Sem agrupamento, colunas das duas tabelas, também no `paginate`.
        let pairs =
            || joined().select((posts::title, authors::name)).order(authors::name.asc()).order(posts::title.desc());
        let all = pairs().all(&db).await.unwrap();
        let all: Vec<&str> = all.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(all, ["SQL", "Rust", "Axum", "Zig"]);
        let page = pairs().paginate(2, 2, &db).await.unwrap();
        let page: Vec<&str> = page.items.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(page, ["Axum", "Zig"]);

        // Ordem por agregação sem grupo, ou por coluna fora dele: RORS-DB-031.
        let err = joined().select(posts::title).order(count_star::<Post>().desc()).all(&db).await.unwrap_err();
        assert!(err.to_string().contains("RORS-DB-031") && err.to_string().contains("ordem por agregação"), "{err}");
        let err = joined()
            .select((authors::name, count_star::<Post>()))
            .group_by(authors::name)
            .order(posts::title.asc())
            .all(&db)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("a ordem usa `posts.title`"), "{err}");
    })
    .await;
}

#[tokio::test]
async fn join_by_has_many_pairs_each_record_with_each_associated_row() {
    use rors::record::count_star;
    both("join_has_many", |db| async move {
        let people = people(&db).await;
        let (ana, bia) = (&people[0], &people[1]);
        for (author, title) in [(ana, "Rust"), (bia, "Axum"), (ana, "Rascunho A"), (bia, "Rascunho B")] {
            Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap();
        }
        let pairs = |rows: Vec<(Author, Post)>| {
            rows.into_iter().map(|(a, p)| format!("{}/{}", a.name, p.title)).collect::<Vec<_>>()
        };

        // Um par por post, na ordem do autor e, no empate, do post; quem não tem post fica de fora.
        let all = Author::query().join(authors::posts).all(&db).await.unwrap();
        assert_eq!(pairs(all), ["Ana Souza/Rust", "Ana Souza/Rascunho A", "Bia Lima/Axum", "Bia Lima/Rascunho B"]);
        assert_eq!(Author::query().join(authors::posts).count(&db).await.unwrap(), 4);

        // O `scope` da associação filtra as linhas ligadas; o `order` dela não vale no join.
        let drafts = Author::query().join(authors::drafts).all(&db).await.unwrap();
        assert_eq!(pairs(drafts), ["Ana Souza/Rascunho A", "Bia Lima/Rascunho B"]);

        // Filtros das duas tabelas, ordem por coluna da ligada e páginas estáveis.
        let filtered = Author::query()
            .filter(authors::name.contains("Bia"))
            .join(authors::posts)
            .filter(posts::title.ne("Axum"))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(pairs(filtered), ["Bia Lima/Rascunho B"]);
        let page = Author::query().join(authors::posts).paginate(2, 1, &db).await.unwrap();
        assert_eq!((pairs(page.items), page.total), (vec!["Ana Souza/Rascunho A".to_owned()], 4));
        let titles = Author::query()
            .join(authors::posts)
            .order(posts::title.desc())
            .select(posts::title)
            .all(&db)
            .await
            .unwrap();
        assert_eq!(titles, ["Rust", "Rascunho B", "Rascunho A", "Axum"]);

        // Agrupado pelo autor, conta os posts de cada um.
        let per_author = Author::query()
            .join(authors::posts)
            .filter(posts::title.ne("Axum"))
            .select((authors::name, count_star::<Post>()))
            .group_by(authors::name)
            .all(&db)
            .await
            .unwrap();
        let per_author: Vec<(&str, i64)> = per_author.iter().map(|(n, c)| (n.as_str(), *c)).collect();
        assert_eq!(per_author, [("Ana Souza", 2), ("Bia Lima", 1)]);
    })
    .await;
}

#[tokio::test]
async fn order_takes_a_tuple_of_criteria_in_its_order() {
    use rors::record::{count_star, order_by, partition_by, row_number};
    both("order_tuple", |db| async move {
        let people = people(&db).await;
        // `active` decrescente, depois `score` crescente: (Caio 5.0, Ana 7.5) e (100% 1.0, Bia 9.0).
        let ordered = Author::query().order((authors::active.desc(), authors::score.asc())).all(&db).await.unwrap();
        assert_eq!(names(&ordered), ["Caio Souza", "Ana Souza", "100%_real", "Bia Lima"]);
        // Um critério solto antes da tupla vem primeiro, como numa chamada a mais.
        let more = Author::query()
            .order(authors::active.asc())
            .order((authors::name.desc(), authors::score.asc()))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(names(&more), ["Bia Lima", "100%_real", "Caio Souza", "Ana Souza"]);

        // No join, a tupla mistura as tabelas, na ordem dela.
        for (author, title) in [(&people[0], "B"), (&people[2], "A"), (&people[0], "A")] {
            Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap();
        }
        let rows = Post::query()
            .join(posts::author)
            .order((posts::title.asc(), authors::name.desc()))
            .select((posts::title, authors::name))
            .all(&db)
            .await
            .unwrap();
        let rows: Vec<(&str, &str)> = rows.iter().map(|(t, n)| (t.as_str(), n.as_str())).collect();
        assert_eq!(rows, [("A", "Caio Souza"), ("A", "Ana Souza"), ("B", "Ana Souza")]);

        // Depois do `select` (ADR 0291): colunas e agregações numa tupla.
        let selected = Author::query()
            .select(authors::name)
            .order((authors::active.desc(), authors::score.asc()))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(selected, ["Caio Souza", "Ana Souza", "100%_real", "Bia Lima"]);
        let per_author = Post::query()
            .join(posts::author)
            .select((authors::name, count_star::<Post>()))
            .group_by(authors::name)
            .order((count_star::<Post>().asc(), authors::name.asc()))
            .all(&db)
            .await
            .unwrap();
        let per_author: Vec<(&str, i64)> = per_author.iter().map(|(n, c)| (n.as_str(), *c)).collect();
        assert_eq!(per_author, [("Caio Souza", 1), ("Ana Souza", 2)], "não é a ordem do grupo");

        // Na janela (ADR 0292): `order_by(..)` e `partition_by(..).order(..)` com tupla.
        let numbered = Author::query()
            .select((
                authors::name,
                row_number().over(order_by((authors::active.desc(), authors::score.asc()))),
                // Na partição, `active` empata sempre: quem decide é o segundo critério.
                row_number().over(partition_by(authors::active).order((authors::active.asc(), authors::name.desc()))),
            ))
            .order(authors::name.asc())
            .all(&db)
            .await
            .unwrap();
        let numbered: Vec<(&str, i64, i64)> = numbered.iter().map(|(n, a, b)| (n.as_str(), *a, *b)).collect();
        assert_eq!(numbered, [("100%_real", 3, 2), ("Ana Souza", 2, 2), ("Bia Lima", 4, 1), ("Caio Souza", 1, 1)]);
    })
    .await;
}

#[tokio::test]
async fn join_by_has_one_pairs_each_record_with_its_chosen_row() {
    both("join_has_one", |db| async move {
        let people = people(&db).await;
        let (ana, bia) = (&people[0], &people[1]);
        for (author, title) in [(ana, "Rust"), (bia, "Axum"), (ana, "Rascunho A"), (ana, "Rascunho C"), (bia, "Tokio")]
        {
            Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap();
        }
        let pairs = |rows: Vec<(Author, Post)>| {
            rows.into_iter().map(|(a, p)| format!("{}/{}", a.name, p.title)).collect::<Vec<_>>()
        };

        // Um par por Record, com a linha que o `has_one` escolhe: a última pelo `order = "id desc"`.
        let latest = Author::query().join(authors::latest_post).all(&db).await.unwrap();
        assert_eq!(pairs(latest), ["Ana Souza/Rascunho C", "Bia Lima/Tokio"]);
        assert_eq!(Author::query().join(authors::latest_post).count(&db).await.unwrap(), 2);

        // O `scope` escolhe entre as do escopo; quem não tem rascunho fica de fora.
        let draft = Author::query().join(authors::first_draft).all(&db).await.unwrap();
        assert_eq!(pairs(draft), ["Ana Souza/Rascunho A"]);

        // O filtro na ligada vale depois da escolha: não troca pela linha seguinte.
        let filtered = Author::query()
            .join(authors::latest_post)
            .filter(posts::title.ne("Tokio"))
            .select((authors::name, posts::title))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(filtered, [("Ana Souza".to_owned(), "Rascunho C".to_owned())]);
        let first = Author::query().join(authors::latest_post).order(posts::title.asc()).first(&db).await.unwrap();
        assert_eq!(pairs(first.into_iter().collect()), ["Ana Souza/Rascunho C"]);
    })
    .await;
}

#[tokio::test]
async fn join_on_the_same_table_takes_the_side_as_an_explicit_marker() {
    use rors::record::{OnBase, OnJoined};
    both("join_self", |db| async move {
        let root = Node::create(NewNode { name: "raiz".into(), parent_id: None }, &db).await.unwrap();
        let docs = Node::create(NewNode { name: "docs".into(), parent_id: Some(root.id) }, &db).await.unwrap();
        Node::create(NewNode { name: "src".into(), parent_id: Some(root.id) }, &db).await.unwrap();
        Node::create(NewNode { name: "adr".into(), parent_id: Some(docs.id) }, &db).await.unwrap();

        // Com `R == T`, o lado não sai do tipo: a marca vem explícita. A raiz não tem pai e
        // fica de fora do `INNER JOIN`.
        let rows = Node::query()
            .join(nodes::parent)
            .filter::<OnJoined>(nodes::name.eq("raiz"))
            .order::<OnBase>(nodes::name.desc())
            .select::<(OnBase, OnJoined), _>((nodes::name, nodes::name))
            .all(&db)
            .await
            .unwrap();
        let rows: Vec<(&str, &str)> = rows.iter().map(|(c, p)| (c.as_str(), p.as_str())).collect();
        assert_eq!(rows, [("src", "raiz"), ("docs", "raiz")]);
    })
    .await;
}

#[tokio::test]
async fn reload_rereads_the_row_and_keeps_self_when_it_is_gone() {
    both("reload", |db| async move {
        let people = people(&db).await;
        let mut ana = people[0].clone();

        // Outra escrita (aqui um `update_all`) muda a linha; o `reload` traz o que está gravado.
        let changed = Author::query()
            .filter(authors::id.eq(ana.id))
            .update_all([authors::age.increment(1), authors::name.set("Ana Lima")], &db)
            .await
            .unwrap();
        assert_eq!(changed, 1);
        assert_eq!(ana.name, "Ana Souza", "sem `reload`, o valor em memória é o antigo");
        ana.reload(&db).await.unwrap();
        assert_eq!((ana.name.as_str(), ana.age), ("Ana Lima", Some(35)));
        assert_eq!(ana, Author::find(ana.id, &db).await.unwrap());

        // Apagada por outra cópia: `RORS-DB-012`, e `self` não muda.
        let mut bia = people[1].clone();
        people[1].clone().delete(&db).await.unwrap();
        let err = bia.reload(&db).await.unwrap_err();
        assert!(err.to_string().contains("RORS-DB-012"), "{err}");
        assert_eq!(bia, people[1]);

        // Com soft delete, a linha marcada some do `reload` como do `find`.
        let mut shelf = Shelf::create(NewShelf { name: "Ficção".into() }, &db).await.unwrap();
        shelf.clone().delete(&db).await.unwrap();
        let err = shelf.reload(&db).await.unwrap_err();
        assert!(err.to_string().contains("RORS-DB-012"), "{err}");
        assert_eq!(shelf.name, "Ficção");
    })
    .await;
}

#[tokio::test]
async fn exists_and_preload_work_on_records_already_read() {
    both("exists_preload", |db| async move {
        let people = people(&db).await;
        let (ana, bia) = (&people[0], &people[1]);
        let rust = Post::create(NewPost { author_id: ana.id, title: "Rust".into() }, &db).await.unwrap();
        Post::create(NewPost { author_id: bia.id, title: "Axum".into() }, &db).await.unwrap();
        Post::create(NewPost { author_id: ana.id, title: "SQL".into() }, &db).await.unwrap();

        // `exists` pela chave, sem ler as colunas; a linha apagada, e a marcada por soft
        // delete, não existem.
        assert!(Author::exists(ana.id, &db).await.unwrap());
        let gone = people[3].id;
        people[3].clone().delete(&db).await.unwrap();
        assert!(!Author::exists(gone, &db).await.unwrap());
        let shelf = Shelf::create(NewShelf { name: "Ficção".into() }, &db).await.unwrap();
        assert!(Shelf::exists(shelf.id, &db).await.unwrap());
        shelf.clone().delete(&db).await.unwrap();
        assert!(!Shelf::exists(shelf.id, &db).await.unwrap());

        // `preload` num Record já lido: o mesmo `With` do `query().with(..)`.
        let loaded = ana.clone().preload((authors::posts, authors::sample), &db).await.unwrap();
        assert_eq!(loaded.record(), ana);
        let titles: Vec<&str> = loaded.loaded().0.iter().map(|p| p.title.as_str()).collect();
        assert_eq!((titles, loaded.loaded().1.is_none()), (vec!["Rust", "SQL"], true));
        let with_author = rust.clone().preload(posts::author, &db).await.unwrap();
        assert_eq!((with_author.record(), with_author.loaded()), (&rust, ana));
        let via_query = Author::query().filter(authors::id.eq(ana.id)).with((authors::posts, authors::sample));
        assert_eq!(via_query.first(&db).await.unwrap(), Some(loaded));

        // Numa lista lida por outro caminho, cada Record com o próprio alvo, na mesma ordem.
        let posts = Post::query().filter(posts::title.ne("SQL")).all(&db).await.unwrap();
        let rows = rors::record::preload(posts, posts::author, &db).await.unwrap();
        let pairs: Vec<(&str, &str)> = rows.iter().map(|r| (r.title.as_str(), r.loaded().name.as_str())).collect();
        assert_eq!(pairs, [("Rust", "Ana Souza"), ("Axum", "Bia Lima")]);
        assert!(rors::record::preload(Vec::<Post>::new(), posts::author, &db).await.unwrap().is_empty());
    })
    .await;
}

#[tokio::test]
async fn join_leaves_out_records_whose_target_was_soft_deleted() {
    both("join_soft", |db| async move {
        let kept = Shelf::create(NewShelf { name: "Ficção".into() }, &db).await.unwrap();
        let gone = Shelf::create(NewShelf { name: "Poesia".into() }, &db).await.unwrap();
        for (shelf, title) in [(&kept, "Duna"), (&gone, "Lira"), (&kept, "Solaris")] {
            Book::create(NewBook { shelf_id: shelf.id, title: title.into() }, &db).await.unwrap();
        }
        gone.delete(&db).await.unwrap();
        let titles = Book::query().join(books::shelf).select((books::title, shelves::name)).all(&db).await.unwrap();
        let titles: Vec<(&str, &str)> = titles.iter().map(|(t, n)| (t.as_str(), n.as_str())).collect();
        assert_eq!(titles, [("Duna", "Ficção"), ("Solaris", "Ficção")]);
        assert_eq!(Book::query().join(books::shelf).count(&db).await.unwrap(), 2);
    })
    .await;
}

#[tokio::test]
async fn nested_changesets_are_prepared_and_validated_with_the_outer_one() {
    both("nested", |db| async move {
        let draft = |title: &str| PostDraft { author_id: AuthorId::new(0), title: title.into() };
        let form = |posts: Vec<PostDraft>, pinned: Option<PostDraft>| AuthorWithPosts {
            name: String::new(),
            email: "ana@exemplo.com".into(),
            score: 1.0,
            active: true,
            posts,
            pinned,
        };

        // Os erros dos posts aparecem com o índice; nada é gravado.
        let bad = form(vec![draft(" Rust "), draft("   "), draft(&"x".repeat(30))], Some(draft("")));
        let Err(DbError::Validation(class)) = Author::create(bad, &db).await else { panic!("esperava 422") };
        let keys: Vec<&str> = class.fields.keys().map(String::as_str).collect();
        assert_eq!(keys, ["pinned.title", "posts.1.title", "posts.2.title"]);
        let too_many = form(vec![draft("a"), draft("b"), draft("c"), draft("d")], None);
        let Err(DbError::Validation(class)) = too_many.validate() else { panic!("esperava 422") };
        assert!(class.fields.contains_key("posts"), "{:?}", class.fields);
        assert_eq!(Author::count(&db).await.unwrap(), 0);

        // O `prepare` de fora roda depois dos de dentro e já os vê preparados.
        let named = Author::create(form(vec![draft("  Rust  ")], None), &db).await.unwrap();
        assert_eq!(named.name, "Autor de Rust");

        // O padrão: valida tudo, e grava o autor e os posts na mesma transação, com a chave
        // preenchida depois.
        let mut whole = form(vec![draft("  Go  "), draft("SQL")], None);
        whole.name = "Bia".into();
        whole.email = "bia@exemplo.com".into();
        whole.validate().unwrap();
        let mut tx = db.begin().await.unwrap();
        let posts = std::mem::take(&mut whole.posts);
        let author = Author::create(whole, &mut tx).await.unwrap();
        let posts = posts.into_iter().map(|p| PostDraft { author_id: author.id, ..p });
        let posts = Post::insert_all(posts, &mut tx).await.unwrap();
        tx.commit().await.unwrap();
        let titles: Vec<&str> = posts.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(titles, ["Go", "SQL"]);
        assert_eq!(author.posts().count(&db).await.unwrap(), 2);
    })
    .await;
}

#[tokio::test]
async fn create_nested_writes_the_outer_and_inner_changesets_in_one_transaction() {
    both("create_nested", |db| async move {
        // A chave dos posts chega sem valor: o `create_nested` a preenche com o `id` do autor.
        let draft = |title: &str| PostDraft { author_id: AuthorId::new(0), title: title.into() };
        let form = |email: &str, posts: Vec<PostDraft>, pinned: Option<PostDraft>| AuthorWithPosts {
            name: "Bia".into(),
            email: email.into(),
            score: 1.0,
            active: true,
            posts,
            pinned,
        };
        let titles = |posts: Vec<Post>| posts.into_iter().map(|p| p.title).collect::<Vec<_>>();

        let bia = Author::create_nested(
            form("bia@exemplo.com", vec![draft("  Go "), draft("SQL")], Some(draft("Fixo"))),
            &db,
        )
        .await
        .unwrap();
        let posts = bia.posts().order(posts::id.asc()).all(&db).await.unwrap();
        assert!(posts.iter().all(|p| p.author_id == bia.id), "{posts:?}");
        assert_eq!(titles(posts), ["Go", "SQL", "Fixo"], "preparados uma vez, na ordem dos campos");

        // Inválido: 422 com os erros dos posts sob o campo, e nada gravado.
        let Err(DbError::Validation(class)) =
            Author::create_nested(form("caio@exemplo.com", vec![draft("ok"), draft(" ")], None), &db).await
        else {
            panic!("esperava 422")
        };
        assert_eq!(class.fields.keys().map(String::as_str).collect::<Vec<_>>(), ["posts.1.title"]);

        // Um post recusado pelo banco (título repetido no mesmo autor) desfaz o autor também.
        let Err(DbError::Validation(class)) =
            Author::create_nested(form("caio@exemplo.com", vec![draft("Rust")], Some(draft("Rust"))), &db).await
        else {
            panic!("esperava 422 do índice único")
        };
        assert!(class.fields.keys().all(|k| k.starts_with("pinned.")), "o erro fica sob o campo: {:?}", class.fields);
        assert_eq!(Author::count(&db).await.unwrap(), 1, "o autor não ficou sem os posts");
        assert_eq!(Post::count(&db).await.unwrap(), 3);

        // Numa transação do chamador, grava nela: desfeita, some tudo.
        let mut tx = db.begin().await.unwrap();
        Author::create_nested(form("dani@exemplo.com", vec![draft("Zig")], None), &mut tx).await.unwrap();
        tx.rollback().await.unwrap();
        assert_eq!(Author::count(&db).await.unwrap(), 1);
        assert_eq!(Post::count(&db).await.unwrap(), 3);
    })
    .await;
}

#[tokio::test]
async fn create_nested_writes_every_level_with_the_key_of_the_level_above() {
    both("create_nested_levels", |db| async move {
        let rust = Tag::create(NewTag { name: "rust".into() }, &db).await.unwrap();
        let go = Tag::create(NewTag { name: "go".into() }, &db).await.unwrap();
        let tagging = |tag: &Tag| NewTagging { post_id: PostId::new(0), tag_id: tag.id };
        let post = |title: &str, taggings: Vec<NewTagging>| PostWithTags {
            author_id: AuthorId::new(0),
            title: title.into(),
            taggings,
        };
        let form = |email: &str, posts: Vec<PostWithTags>| AuthorWithTaggedPosts {
            name: "Bia".into(),
            email: email.into(),
            score: 1.0,
            active: true,
            posts,
        };

        let bia = Author::create_nested(
            form(
                "bia@exemplo.com",
                vec![post(" Rust e Go ", vec![tagging(&rust), tagging(&go)]), post("Só Go", vec![tagging(&go)])],
            ),
            &db,
        )
        .await
        .unwrap();
        let posts = bia.posts().order(posts::id.asc()).all(&db).await.unwrap();
        let titles: Vec<&str> = posts.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(titles, ["Rust e Go", "Só Go"], "o `prepare` do nível do meio rodou");
        let tags_of = |post: &Post| {
            let id = post.id;
            let db = db.clone();
            async move {
                let rows =
                    Tagging::query().filter(taggings::post_id.eq(id)).order(taggings::id.asc()).all(&db).await.unwrap();
                rows.into_iter().map(|t| t.tag_id).collect::<Vec<_>>()
            }
        };
        assert_eq!(tags_of(&posts[0]).await, [rust.id, go.id], "as etiquetas com a chave do próprio post");
        assert_eq!(tags_of(&posts[1]).await, [go.id]);

        // Inválido no nível do meio: 422 com o caminho inteiro, e nada gravado.
        let Err(DbError::Validation(class)) = Author::create_nested(
            form("caio@exemplo.com", vec![post("ok", Vec::new()), post(" ", vec![tagging(&go)])]),
            &db,
        )
        .await
        else {
            panic!("esperava 422")
        };
        assert_eq!(class.fields.keys().map(String::as_str).collect::<Vec<_>>(), ["posts.1.title"]);

        // Uma etiqueta recusada pelo banco (tag inexistente) desfaz o autor e os posts também.
        let ghost = NewTagging { post_id: PostId::new(0), tag_id: TagId::new(9_999) };
        let result = Author::create_nested(form("caio@exemplo.com", vec![post("Zig", vec![ghost])]), &db).await;
        assert!(result.is_err(), "a chave estrangeira recusa a tag: {result:?}");
        assert_eq!(Author::count(&db).await.unwrap(), 1);
        assert_eq!(Post::count(&db).await.unwrap(), 2);
        assert_eq!(Tagging::count(&db).await.unwrap(), 3);

        // `update_nested` troca os posts; com `Restrict` (o padrão), as etiquetas dos posts
        // antigos impedem apagá-los, e nada muda.
        let mut copy = bia.clone();
        let err = copy.update_nested(form("bia@exemplo.com", vec![post("Novo", Vec::new())]), &db).await.unwrap_err();
        assert!(err.to_string().contains("RORS-DB-014"), "o banco recusa apagar posts com etiquetas: {err}");
        assert_eq!(Post::count(&db).await.unwrap(), 2);
        assert_eq!(Tagging::count(&db).await.unwrap(), 3);
    })
    .await;
}

#[tokio::test]
async fn update_nested_replaces_only_the_inner_rows_of_the_record() {
    both("update_nested", |db| async move {
        let draft = |title: &str| PostDraft { author_id: AuthorId::new(0), title: title.into() };
        let form = |name: &str, email: &str, posts: Vec<PostDraft>, pinned: Option<PostDraft>| AuthorWithPosts {
            name: name.into(),
            email: email.into(),
            score: 1.0,
            active: true,
            posts,
            pinned,
        };
        let titles = |posts: Vec<Post>| posts.into_iter().map(|p| p.title).collect::<Vec<_>>();
        let mut bia = Author::create_nested(
            form("Bia", "bia@exemplo.com", vec![draft("Go"), draft("SQL")], Some(draft("Fixo"))),
            &db,
        )
        .await
        .unwrap();
        let caio = Author::create_nested(form("Caio", "caio@exemplo.com", vec![draft("Go")], None), &db).await.unwrap();

        // Os de dentro de `bia` são trocados, inclusive os do outro campo sobre a mesma tabela
        // (`pinned`), e os de `caio` ficam como estavam.
        bia.update_nested(
            form("Bia Lima", "bia@exemplo.com", vec![draft(" SQL "), draft("Zig")], Some(draft("Novo"))),
            &db,
        )
        .await
        .unwrap();
        assert_eq!(bia.name, "Bia Lima", "`self` passa a ser a linha gravada");
        let posts = bia.posts().order(posts::id.asc()).all(&db).await.unwrap();
        assert_eq!(titles(posts), ["SQL", "Zig", "Novo"], "preparados, na ordem dos campos");
        assert_eq!(titles(caio.posts().all(&db).await.unwrap()), ["Go"], "só as linhas de `bia`");

        // Inválido: 422 com o erro sob o campo, e nada muda (nem `self`).
        let Err(DbError::Validation(class)) =
            bia.update_nested(form("Outra", "bia@exemplo.com", vec![draft(" ")], None), &db).await
        else {
            panic!("esperava 422")
        };
        assert_eq!(class.fields.keys().map(String::as_str).collect::<Vec<_>>(), ["posts.0.title"]);
        assert_eq!(bia.name, "Bia Lima");

        // Recusado pelo banco (título repetido no mesmo autor): desfaz o de fora e a remoção.
        let Err(DbError::Validation(class)) =
            bia.update_nested(form("Outra", "bia@exemplo.com", vec![draft("Rust")], Some(draft("Rust"))), &db).await
        else {
            panic!("esperava 422 do índice único")
        };
        assert!(class.fields.keys().all(|k| k.starts_with("pinned.")), "{:?}", class.fields);
        assert_eq!(Author::find(bia.id, &db).await.unwrap().name, "Bia Lima");
        assert_eq!(bia.posts().count(&db).await.unwrap(), 3, "a remoção também foi desfeita");

        // Numa transação do chamador, grava nela: desfeita, volta tudo.
        let mut tx = db.begin().await.unwrap();
        let mut copy = bia.clone();
        copy.update_nested(form("Bia", "bia@exemplo.com", Vec::new(), None), &mut tx).await.unwrap();
        assert_eq!(copy.posts().count(&mut tx).await.unwrap(), 0, "campos vazios apagam os de dentro");
        tx.rollback().await.unwrap();
        assert_eq!(bia.posts().count(&db).await.unwrap(), 3);

        // A linha de fora sumiu: 404, e nada é incluído.
        let mut gone = caio.clone();
        Post::query().filter(posts::author_id.eq(caio.id)).delete_all(&db).await.unwrap();
        caio.delete(&db).await.unwrap();
        let err = gone.update_nested(form("Caio", "caio@exemplo.com", vec![draft("X")], None), &db).await.unwrap_err();
        assert!(matches!(err, DbError::NotFound { .. }), "{err:?}");
        assert_eq!(Post::count(&db).await.unwrap(), 3, "o post `X` não foi incluído");
    })
    .await;
}

#[tokio::test]
async fn records_work_inside_transactions() {
    both("tx", |db| async move {
        let mut tx = db.begin().await.unwrap();
        let a = Author::create(ana(), &mut tx).await.unwrap();
        assert_eq!(Author::find(a.id, &mut tx).await.unwrap().name, "Ana Souza");
        tx.rollback().await.unwrap();
        assert!(matches!(Author::find(a.id, &db).await, Err(DbError::NotFound { .. })));

        let mut tx = db.begin().await.unwrap();
        let a = Author::create(ana(), &mut tx).await.unwrap();
        let p = Post::create(NewPost { author_id: a.id, title: "Olá".into() }, &mut tx).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(Post::find(p.id, &db).await.unwrap().author_id, a.id);
    })
    .await;
}

#[tokio::test]
async fn pages_are_ordered_by_id_and_bounded() {
    both("page", |db| async move {
        for i in 0..5 {
            Author::create(author(&format!("Autor {i}"), &format!("a{i}@exemplo.com")), &db).await.unwrap();
        }
        let names = |v: Vec<Author>| v.into_iter().map(|a| a.name).collect::<Vec<_>>();
        assert_eq!(names(Author::page(1, 2, &db).await.unwrap()), ["Autor 0", "Autor 1"]);
        assert_eq!(names(Author::page(3, 2, &db).await.unwrap()), ["Autor 4"]);
        assert!(Author::page(4, 2, &db).await.unwrap().is_empty());
        // página 0 é a primeira; tamanho 0 vira 1; acima do máximo é limitado
        assert_eq!(names(Author::page(0, 0, &db).await.unwrap()), ["Autor 0"]);
        assert_eq!(Author::page(1, u32::MAX, &db).await.unwrap().len(), 5);
        assert_eq!(MAX_PAGE_SIZE, 1000);
    })
    .await;
}

#[tokio::test]
async fn a_db_enum_is_stored_as_snake_case_text_and_filters_by_variant() {
    use rors::record::DbEnum as _;
    assert_eq!(TicketState::VALUES, ["open", "in_review", "closed"]);
    assert_eq!(TicketState::InReview.as_str(), "in_review");
    assert_eq!(TicketState::from_db_str("closed"), Some(TicketState::Closed));
    assert_eq!(TicketState::from_db_str("Closed"), None);
    assert_eq!(serde_json::to_string(&TicketState::InReview).unwrap(), "\"in_review\"", "JSON igual ao banco");

    both("db_enum", |db| async move {
        let a = Ticket::create(NewTicket { state: TicketState::InReview, previous: Some(TicketState::Open) }, &db)
            .await
            .unwrap();
        Ticket::create(NewTicket { state: TicketState::Closed, previous: None }, &db).await.unwrap();
        assert_eq!(Ticket::find(a.id, &db).await.unwrap(), a);
        let in_review = Ticket::query().filter(tickets::state.eq(TicketState::InReview)).all(&db).await.unwrap();
        assert_eq!(in_review, std::slice::from_ref(&a));
        let never_open = Ticket::query().filter(tickets::previous.is_null()).all(&db).await.unwrap();
        assert_eq!(never_open.iter().map(|t| t.state).collect::<Vec<_>>(), [TicketState::Closed]);

        // Um valor fora da lista, gravado por fora, é erro de leitura que diz o que aceitar.
        let bogus = format!("UPDATE tickets SET state = 'bogus' WHERE id = {}", a.id.get());
        let update = rors::record::sqlx::raw_sql(rors::record::sqlx::AssertSqlSafe(bogus));
        match db.as_sqlite() {
            Some(pool) => {
                update.execute(pool).await.unwrap();
            }
            #[cfg(feature = "postgres")]
            None => {
                update.execute(db.as_postgres().unwrap()).await.unwrap();
            }
            #[cfg(not(feature = "postgres"))]
            None => panic!("dialeto sem suporte neste teste"),
        }
        let err = Ticket::find(a.id, &db).await.unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-003]") && err.contains("tickets.state"), "{err}");
    })
    .await;
}

#[tokio::test]
async fn with_filters_orders_and_limits_the_loaded_rows() {
    both("assoc_filtered", |db| async move {
        let ana = Author::create(ana(), &db).await.unwrap();
        let bia = Author::create(author("Bia", "bia@exemplo.com"), &db).await.unwrap();
        let post = |author: &Author, title: &str| NewPost { author_id: author.id, title: title.into() };
        for title in ["Rascunho A", "Publicado 1", "Rascunho B", "Publicado 2", "Rascunho C"] {
            Post::create(post(&ana, title), &db).await.unwrap();
        }
        Post::create(post(&bia, "Rascunho X"), &db).await.unwrap();
        fn titles(posts: &[Post]) -> Vec<&str> {
            posts.iter().map(|p| p.title.as_str()).collect()
        }
        let shape = |rows: &[rors::record::With<Author, Vec<Post>>]| -> Vec<Vec<String>> {
            rows.iter().map(|r| r.loaded().iter().map(|p| p.title.clone()).collect()).collect()
        };

        // só as linhas que passam no filtro, na ordem do `id`; os autores não são filtrados
        let rows = Author::query()
            .order(authors::id.asc())
            .with(authors::posts.filter(posts::title.starts_with("Publicado")))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(shape(&rows), [vec!["Publicado 1", "Publicado 2"], vec![]]);

        // filtros encadeados, ordem própria e limite por autor
        let rows = Author::query()
            .order(authors::id.asc())
            .with(
                authors::posts
                    .filter(posts::title.starts_with("Rascunho"))
                    .filter(posts::title.ne("Rascunho B"))
                    .order(posts::title.desc())
                    .limit_per(1),
            )
            .all(&db)
            .await
            .unwrap();
        assert_eq!(shape(&rows), [vec!["Rascunho C"], vec!["Rascunho X"]]);

        // o escopo da associação continua valendo, e a ordem pedida substitui a declarada
        let rows = Author::query()
            .filter(authors::id.eq(ana.id))
            .with(authors::drafts.filter(posts::title.ne("Rascunho A")).order(posts::title.asc()))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(titles(rows[0].loaded()), ["Rascunho B", "Rascunho C"]);

        // numa tupla e seguido de `then`
        let rows = Author::query()
            .filter(authors::id.eq(bia.id))
            .with((
                authors::posts.filter(posts::title.eq("Nada")),
                authors::posts.filter(posts::id.gt(Id::new(0))).then(posts::author),
            ))
            .all(&db)
            .await
            .unwrap();
        let (none, some) = rows[0].loaded();
        assert!(none.is_empty());
        assert_eq!((some[0].title.as_str(), some[0].loaded().name.as_str()), ("Rascunho X", "Bia"));
    })
    .await;
}

#[tokio::test]
async fn limit_per_loads_at_most_n_rows_for_each_record() {
    both("assoc_limit_per", |db| async move {
        let ana = Author::create(ana(), &db).await.unwrap();
        let bia = Author::create(author("Bia", "bia@exemplo.com"), &db).await.unwrap();
        Author::create(author("Caio", "caio@exemplo.com"), &db).await.unwrap();
        let post = |author: &Author, title: &str| NewPost { author_id: author.id, title: title.into() };
        for title in ["Rascunho A", "Publicado", "Rascunho B", "Rascunho C"] {
            Post::create(post(&ana, title), &db).await.unwrap();
        }
        Post::create(post(&bia, "Rascunho X"), &db).await.unwrap();
        fn titles(posts: &[Post]) -> Vec<&str> {
            posts.iter().map(|p| p.title.as_str()).collect()
        }

        // na ordem do `id`, no máximo 2 por autor; quem não tem nenhum fica com a lista vazia
        let rows = Author::query().order(authors::id.asc()).with(authors::posts.limit_per(2)).all(&db).await.unwrap();
        let shape: Vec<Vec<&str>> = rows.iter().map(|r| titles(r.loaded())).collect();
        assert_eq!(shape, [vec!["Rascunho A", "Publicado"], vec!["Rascunho X"], vec![]]);

        // com o escopo e a ordem da associação (`title desc`), e numa tupla
        let rows = Author::query()
            .order(authors::id.asc())
            .with((authors::drafts.limit_per(2), authors::latest_post))
            .all(&db)
            .await
            .unwrap();
        let (drafts, latest) = rows[0].loaded();
        assert_eq!(titles(drafts), ["Rascunho C", "Rascunho B"]);
        assert_eq!(latest.as_ref().map(|p| p.title.as_str()), Some("Rascunho C"));
        assert_eq!(titles(&rows[1].loaded().0), ["Rascunho X"]);

        // seguido de `then`
        let rows = Author::query()
            .filter(authors::id.eq(ana.id))
            .with(authors::posts.limit_per(1).then(posts::author))
            .all(&db)
            .await
            .unwrap();
        let first = &rows[0].loaded()[0];
        assert_eq!((first.title.as_str(), first.loaded().name.as_str()), ("Rascunho A", "Ana Souza"));
    })
    .await;
}

#[tokio::test]
async fn scope_and_order_shape_the_association_everywhere() {
    both("assoc_scope", |db| async move {
        let ana = Author::create(ana(), &db).await.unwrap();
        let bia = Author::create(author("Bia", "bia@exemplo.com"), &db).await.unwrap();
        let post = |author: &Author, title: &str| NewPost { author_id: author.id, title: title.into() };
        for title in ["Rascunho A", "Publicado", "Rascunho B"] {
            Post::create(post(&ana, title), &db).await.unwrap();
        }
        let only = Post::create(post(&bia, "Publicado"), &db).await.unwrap();
        let titles = |posts: &[Post]| posts.iter().map(|p| p.title.clone()).collect::<Vec<_>>();

        // Navegação: escopo e ordem da associação; a consulta ainda aceita mais filtros.
        assert_eq!(titles(&ana.drafts().all(&db).await.unwrap()), ["Rascunho B", "Rascunho A"]);
        assert_eq!(ana.drafts().filter(posts::title.contains("A")).count(&db).await.unwrap(), 1);
        assert_eq!(ana.latest_post(&db).await.unwrap().unwrap().title, "Rascunho B", "has_one com order");
        assert_eq!(bia.latest_post(&db).await.unwrap(), Some(only));

        // Filtro: só as linhas do escopo contam.
        let with_drafts = Author::query().filter(authors::drafts.exists()).all(&db).await.unwrap();
        assert_eq!(with_drafts.iter().map(|a| a.id).collect::<Vec<_>>(), [ana.id]);
        let b_drafts = Author::query().filter(authors::drafts.has(posts::title.contains(" B"))).count(&db);
        assert_eq!(b_drafts.await.unwrap(), 1);
        let bia_has_none = Author::query().filter(authors::drafts.exists().not()).all(&db).await.unwrap();
        assert_eq!(bia_has_none.iter().map(|a| a.id).collect::<Vec<_>>(), [bia.id]);

        // Carregamento antecipado: mesmo escopo e mesma ordem.
        let rows = Author::query()
            .order(authors::id.asc())
            .with((authors::drafts, authors::latest_post))
            .all(&db)
            .await
            .unwrap();
        let (drafts, latest) = rows[0].loaded();
        assert_eq!(titles(drafts), ["Rascunho B", "Rascunho A"]);
        assert_eq!(latest.as_ref().map(|p| p.title.as_str()), Some("Rascunho B"));
        let (drafts, latest) = rows[1].loaded();
        assert!(drafts.is_empty());
        assert_eq!(latest.as_ref().map(|p| p.title.as_str()), Some("Publicado"));
    })
    .await;
}

#[tokio::test]
async fn has_many_through_navigates_filters_and_loads_by_the_join_record() {
    both("through", |db| async move {
        let ana = Author::create(ana(), &db).await.unwrap();
        let post = |title: &str| NewPost { author_id: ana.id, title: title.into() };
        let first = Post::create(post("Primeiro"), &db).await.unwrap();
        let second = Post::create(post("Segundo"), &db).await.unwrap();
        let bare = Post::create(post("Sem tags"), &db).await.unwrap();
        let tag = |name: &str| NewTag { name: name.into() };
        let rust = Tag::create(tag("rust"), &db).await.unwrap();
        let web = Tag::create(tag("web"), &db).await.unwrap();
        Tag::create(tag("sem uso"), &db).await.unwrap();
        for (post, tag) in [(&first, &web), (&first, &rust), (&second, &rust), (&first, &rust)] {
            Tagging::create(NewTagging { post_id: post.id, tag_id: tag.id }, &db).await.unwrap();
        }

        // Navegação: uma consulta de `Tag`, cada alvo uma vez, que aceita filtro e ordem.
        let tags = first.tags().order(tags::name.asc()).all(&db).await.unwrap();
        assert_eq!(tags, [rust.clone(), web.clone()], "a junção repetida não duplica o alvo");
        assert_eq!(first.labels().count(&db).await.unwrap(), 2, "outro nome, mesmas chaves");
        assert!(bare.tags().all(&db).await.unwrap().is_empty());

        // Filtro pela associação.
        let with_web = Post::query().filter(posts::tags.has(tags::name.eq("web"))).all(&db).await.unwrap();
        assert_eq!(with_web, std::slice::from_ref(&first));
        let untagged = Post::query().filter(posts::tags.exists().not()).all(&db).await.unwrap();
        assert_eq!(untagged, std::slice::from_ref(&bare));

        // Carregamento antecipado: na ordem das linhas de junção, sem repetir.
        let rows = Post::query().order(posts::id.asc()).with(posts::tags).all(&db).await.unwrap();
        let loaded: Vec<(String, Vec<String>)> = rows
            .into_iter()
            .map(|row| {
                let (post, tags) = row.into_parts();
                (post.title, tags.into_iter().map(|t| t.name).collect())
            })
            .collect();
        assert_eq!(
            loaded,
            [
                ("Primeiro".to_owned(), vec!["web".to_owned(), "rust".to_owned()]),
                ("Segundo".to_owned(), vec!["rust".to_owned()]),
                ("Sem tags".to_owned(), vec![]),
            ]
        );
        assert_eq!(posts::tags.target_key(), "tag_id");
        assert_eq!(posts::tags.foreign_key(), "post_id");
    })
    .await;
}

#[tokio::test]
async fn scopes_chain_as_methods_of_the_query() {
    both("scopes", |db| async move {
        let open = Ticket::create(NewTicket { state: TicketState::Open, previous: None }, &db).await.unwrap();
        let reopened = Ticket::create(NewTicket { state: TicketState::Open, previous: Some(TicketState::Closed) }, &db)
            .await
            .unwrap();
        let closed = Ticket::create(NewTicket { state: TicketState::Closed, previous: None }, &db).await.unwrap();
        let found = Ticket::query().in_state(TicketState::Open).never_reopened().all(&db).await.unwrap();
        assert_eq!(found, std::slice::from_ref(&open));
        let newest = Ticket::query().never_reopened().newest_first().all(&db).await.unwrap();
        assert_eq!(newest, [closed.clone(), open.clone()]);
        // A função continua chamável como antes, e o resto do `impl` não muda.
        assert_eq!(Ticket::in_state(Ticket::query(), TicketState::Open).count(&db).await.unwrap(), 2);
        assert_eq!((reopened.label(), closed.label()), ("open", "closed"));
    })
    .await;
}

#[tokio::test]
async fn a_field_type_that_does_not_match_the_column_is_a_clear_error() {
    both("mismatch", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        let err = WrongAuthor::find(Id::new(a.id.get()), &db).await.unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-003]") && err.contains("authors.name"), "{err}");
    })
    .await;
}

#[tokio::test]
async fn every_field_type_round_trips_null_and_values() {
    both("nulls", |db| async move {
        let empty = NewSample {
            flag: None,
            small: None,
            big: None,
            ratio: None,
            label: None,
            at: None,
            day: None,
            author_id: None,
        };
        let none = Sample::create(empty, &db).await.unwrap();
        assert_eq!(Sample::find(none.id, &db).await.unwrap(), none);
        assert_eq!((none.flag, none.big, none.at, none.author_id), (None, None, None, None));

        let author = Author::create(ana(), &db).await.unwrap();
        let full = NewSample {
            flag: Some(false),
            small: Some(i32::MIN),
            big: Some(i64::MAX),
            ratio: Some(-0.125),
            label: Some("ção 🚀".into()),
            at: Some("1969-07-20T20:17:40.123456Z".parse().unwrap()),
            day: Date::from_ymd(1, 1, 1),
            author_id: Some(author.id),
        };
        let some = Sample::create(full.clone(), &db).await.unwrap();
        let found = Sample::find(some.id, &db).await.unwrap();
        assert_eq!(found, some);
        assert_eq!((found.flag, found.small, found.big, found.ratio), (full.flag, full.small, full.big, full.ratio));
        assert_eq!(
            (found.label, found.at, found.day, found.author_id),
            (full.label, full.at, full.day, full.author_id)
        );
    })
    .await;
}

#[tokio::test]
async fn composite_unique_violations_report_every_column() {
    both("composite", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        Post::create(NewPost { author_id: a.id, title: "Olá".into() }, &db).await.unwrap();
        let err = Post::create(NewPost { author_id: a.id, title: "Olá".into() }, &db).await.unwrap_err();
        assert_eq!(fields(&err).keys().collect::<Vec<_>>(), ["author_id", "title"], "{err}");

        // `Retitle` não grava `author_id`: nomear essa coluna exporia o schema, então é `409`
        let mut other = Post::create(NewPost { author_id: a.id, title: "Outro".into() }, &db).await.unwrap();
        let err = other.update(Retitle { title: "Olá".into() }, &db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-013]"), "{err}");
        assert_eq!(AppError::from(err).status(), StatusCode::CONFLICT);
    })
    .await;
}

#[tokio::test]
async fn foreign_key_violations_are_client_errors() {
    both("fk", |db| async move {
        let err = Post::create(NewPost { author_id: Id::new(999), title: "Órfão".into() }, &db).await.unwrap_err();
        match db.dialect() {
            // O PostgreSQL diz a coluna; o SQLite, não.
            Dialect::Postgres => assert_eq!(fields(&err)["author_id"], ["não existe"], "{err}"),
            _ => assert!(err.to_string().starts_with("[RORS-DB-014]"), "{err}"),
        }
        assert!(AppError::from(err).status().is_client_error());

        let a = Author::create(ana(), &db).await.unwrap();
        Post::create(NewPost { author_id: a.id, title: "Olá".into() }, &db).await.unwrap();
        let err = a.delete(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-014]"), "{err}");
        let app = AppError::from(err);
        assert_eq!((app.status(), app.code()), (StatusCode::CONFLICT, "RORS-DB-014"));
    })
    .await;
}

#[tokio::test]
async fn updates_without_columns_or_timestamps() {
    both("partial", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        let p = Post::create(NewPost { author_id: a.id, title: "Olá".into() }, &db).await.unwrap();

        let mut same = p.clone();
        same.update(Noop { note: "nada".into() }, &db).await.unwrap();
        assert_eq!(same, p, "nada para gravar: relê a linha");
        let mut retitled = p.clone();
        retitled.update(Retitle { title: "Oi".into() }, &db).await.unwrap();
        assert_eq!((retitled.id, retitled.author_id, retitled.title.as_str()), (p.id, a.id, "Oi"));

        let mut gone = Post { id: Id::new(999), ..p };
        assert!(matches!(gone.update(Noop { note: String::new() }, &db).await, Err(DbError::NotFound { .. })));
    })
    .await;
}

#[tokio::test]
async fn shared_pools_and_extreme_inputs() {
    both("extremes", |db| async move {
        let shared = std::sync::Arc::new(db.clone());
        let a = Author::create(ana(), &shared).await.unwrap();
        assert_eq!(Author::find(a.id, &shared).await.unwrap(), a);

        assert!(Author::page(u32::MAX, MAX_PAGE_SIZE, &db).await.unwrap().is_empty());
        for id in [0, -1, i64::MIN, i64::MAX] {
            assert!(matches!(Author::find(Id::new(id), &db).await, Err(DbError::NotFound { .. })), "{id}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_failed_write_inside_a_transaction_is_still_a_field_error() {
    both("txfail", |db| async move {
        let mut tx = db.begin().await.unwrap();
        Author::create(author("Ana", "ana@exemplo.com"), &mut tx).await.unwrap();
        let err = Author::create(author("Ana 2", "ana@exemplo.com"), &mut tx).await.unwrap_err();
        assert_eq!(fields(&err)["email"], ["já está em uso"]);
        tx.rollback().await.unwrap();
        assert_eq!(Author::count(&db).await.unwrap(), 0);
    })
    .await;
}

#[test]
fn ids_are_typed_and_serialize_as_numbers() {
    let id: AuthorId = Id::new(42);
    assert_eq!(id.get(), 42);
    assert_eq!(id.to_string(), "42");
    assert_eq!(rors::serde_json::to_string(&id).unwrap(), "42");
    let back: PostId = rors::serde_json::from_str("7").unwrap();
    assert_eq!(back, Id::new(7));
    assert_eq!("15".parse::<AuthorId>().unwrap().get(), 15);
    assert!("x".parse::<AuthorId>().is_err());
}

#[test]
fn record_metadata_comes_from_the_struct() {
    use rors::record::Record as _;
    assert_eq!(Author::TABLE, "authors");
    assert_eq!(
        Author::COLUMNS,
        ["id", "name", "email", "bio", "age", "score", "active", "born_on", "avatar", "created_at", "updated_at"]
    );
    assert_eq!(Post::TABLE, "posts");
}

// ---------------------------------------------------------------------------------------------
// Query builder (M2.3, ADR 0005)
// ---------------------------------------------------------------------------------------------

/// Ana (34, 7.5, ativa), Bia (sem idade, 9.0, inativa), Caio (20, 5.0, ativo) e "100%_real".
async fn people(db: &Db) -> Vec<Author> {
    let mut out = Vec::new();
    for (name, email, age, score, active) in [
        ("Ana Souza", "ana@exemplo.com", Some(34), 7.5, true),
        ("Bia Lima", "bia@exemplo.com", None, 9.0, false),
        ("Caio Souza", "caio@exemplo.com", Some(20), 5.0, true),
        ("100%_real", "real@exemplo.com", Some(40), 1.0, false),
    ] {
        let form = NewAuthor { age, score, active, ..author(name, email) };
        out.push(Author::create(form, db).await.unwrap());
    }
    out
}

fn names(authors: &[Author]) -> Vec<&str> {
    authors.iter().map(|a| a.name.as_str()).collect()
}

#[tokio::test]
async fn queries_filter_with_typed_columns() {
    both("filter", |db| async move {
        people(&db).await;
        let run = |q: QueryOf<Author>| {
            let db = db.clone();
            async move { q.all(&db).await.unwrap() }
        };

        assert_eq!(names(&run(Author::query().filter(authors::age.gt(30))).await), ["Ana Souza", "100%_real"]);
        assert_eq!(names(&run(Author::query().filter(authors::age.is_null())).await), ["Bia Lima"]);
        assert_eq!(
            names(&run(Author::query().filter(authors::age.is_not_null()).filter(authors::active.eq(true))).await),
            ["Ana Souza", "Caio Souza"]
        );
        let either = authors::score.ge(9.0).or(authors::name.eq("Caio Souza"));
        assert_eq!(names(&run(Author::query().filter(either)).await), ["Bia Lima", "Caio Souza"]);
        assert_eq!(
            names(&run(Author::query().filter(authors::active.eq(true).not())).await),
            ["Bia Lima", "100%_real"]
        );
        assert_eq!(
            names(&run(Author::query().filter(authors::score.between(5.0, 7.5))).await),
            ["Ana Souza", "Caio Souza"]
        );
        assert_eq!(
            names(&run(Author::query().filter(authors::age.lt(25).and(authors::score.le(5.0)))).await),
            ["Caio Souza"]
        );
        assert_eq!(names(&run(Author::query().filter(authors::email.ne("ana@exemplo.com"))).await).len(), 3);

        let emails = ["bia@exemplo.com".to_owned(), "caio@exemplo.com".to_owned()];
        assert_eq!(
            names(&run(Author::query().filter(authors::email.eq_any(emails))).await),
            ["Bia Lima", "Caio Souza"]
        );
        assert!(run(Author::query().filter(authors::email.eq_any(Vec::<String>::new()))).await.is_empty());
        let none = Author::query().filter(authors::email.eq_any(Vec::<String>::new()).not());
        assert_eq!(run(none).await.len(), 4, "NOT de lista vazia é verdadeiro");
    })
    .await;
}

#[tokio::test]
async fn text_search_treats_wildcards_literally_and_has_a_case_insensitive_variant() {
    both("text", |db| async move {
        people(&db).await;
        let found = |q: QueryOf<Author>| {
            let db = db.clone();
            async move { names(&q.all(&db).await.unwrap()).into_iter().map(str::to_owned).collect::<Vec<_>>() }
        };
        assert_eq!(found(Author::query().filter(authors::name.contains("Souza"))).await, ["Ana Souza", "Caio Souza"]);
        assert_eq!(found(Author::query().filter(authors::name.contains("souza"))).await, Vec::<String>::new());
        assert_eq!(found(Author::query().filter(authors::name.icontains("SOUZA"))).await, ["Ana Souza", "Caio Souza"]);
        assert_eq!(found(Author::query().filter(authors::name.starts_with("Caio"))).await, ["Caio Souza"]);
        assert_eq!(found(Author::query().filter(authors::name.starts_with("Souza"))).await, Vec::<String>::new());
        // `%` e `_` não são curingas
        assert_eq!(found(Author::query().filter(authors::name.contains("%_"))).await, ["100%_real"]);
        assert_eq!(found(Author::query().filter(authors::name.contains("_"))).await, ["100%_real"]);
        // coluna opcional: `Option<String>` aceita `&str` e ignora NULL
        assert!(found(Author::query().filter(authors::bio.contains("x"))).await.is_empty());
    })
    .await;
}

#[tokio::test]
async fn queries_order_limit_count_and_check_existence() {
    both("order", |db| async move {
        people(&db).await;
        let desc = Author::query().order(authors::name.desc()).all(&db).await.unwrap();
        assert_eq!(names(&desc), ["Caio Souza", "Bia Lima", "Ana Souza", "100%_real"]);
        let page = Author::query().order(authors::name.asc()).limit(2).offset(1).all(&db).await.unwrap();
        assert_eq!(names(&page), ["Ana Souza", "Bia Lima"]);
        // empate em `active`: o `id` desempata, então a ordem é estável
        let tied = Author::query().order(authors::active.desc()).all(&db).await.unwrap();
        assert_eq!(names(&tied), ["Ana Souza", "Caio Souza", "Bia Lima", "100%_real"]);

        let souzas = Author::query().filter(authors::name.contains("Souza"));
        assert_eq!(souzas.clone().count(&db).await.unwrap(), 2);
        assert!(souzas.clone().exists(&db).await.unwrap());
        assert_eq!(souzas.first(&db).await.unwrap().map(|a| a.name), Some("Ana Souza".into()));
        let nobody = Author::query().filter(authors::name.eq("Zé"));
        assert!(!nobody.clone().exists(&db).await.unwrap());
        assert_eq!(nobody.clone().count(&db).await.unwrap(), 0);
        assert_eq!(nobody.first(&db).await.unwrap(), None);
        assert_eq!(Author::query().count(&db).await.unwrap(), Author::count(&db).await.unwrap());
    })
    .await;
}

#[tokio::test]
async fn find_by_is_a_404_when_nothing_matches() {
    both("find_by", |db| async move {
        let all = people(&db).await;
        let bia = Author::find_by(authors::email.eq("bia@exemplo.com"), &db).await.unwrap();
        assert_eq!(bia, all[1]);

        let err = Author::find_by(authors::email.eq("ze@exemplo.com"), &db).await.unwrap_err();
        assert!(matches!(err, DbError::NotFound { id: None, .. }), "{err}");
        let app = AppError::from(err);
        assert_eq!((app.status(), app.code()), (StatusCode::NOT_FOUND, "RORS-DB-012"));
    })
    .await;
}

#[tokio::test]
async fn paginate_counts_the_total_and_bounds_the_page() {
    both("paginate", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        for n in 1..=5 {
            Post::create(NewPost { author_id: a.id, title: format!("Post {n}") }, &db).await.unwrap();
        }
        let page = Post::query().order(posts::title.desc()).paginate(2, 2, &db).await.unwrap();
        assert_eq!(page.items.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Post 3", "Post 2"]);
        assert_eq!((page.page, page.per_page, page.total, page.total_pages), (2, 2, 5, 3));
        assert!(page.has_next() && page.has_prev());

        let json = rors::serde_json::to_value(&page).unwrap();
        let keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["items", "page", "per_page", "total", "total_pages"]);

        // página 0 e tamanho 0 viram 1; tamanho enorme vira MAX_PAGE_SIZE; além do fim, vazio
        let first = Post::query().paginate(0, 0, &db).await.unwrap();
        assert_eq!((first.page, first.per_page, first.items.len(), first.total_pages), (1, 1, 1, 5));
        assert!(!first.has_prev());
        let beyond = Post::query().paginate(u32::MAX, u32::MAX, &db).await.unwrap();
        assert_eq!((beyond.per_page, beyond.total, beyond.items.len()), (MAX_PAGE_SIZE, 5, 0));
        assert!(!beyond.has_next());

        let filtered = Post::query().filter(posts::title.eq("Nada")).paginate(1, 10, &db).await.unwrap();
        assert_eq!((filtered.total, filtered.total_pages, filtered.items.len()), (0, 0, 0));

        // o mesmo executor serve às duas consultas, inclusive uma transação
        let mut tx = db.begin().await.unwrap();
        Post::create(NewPost { author_id: a.id, title: "Post 6".into() }, &mut tx).await.unwrap();
        let in_tx = Post::query().paginate(1, 10, &mut tx).await.unwrap();
        assert_eq!((in_tx.total, in_tx.items.len()), (6, 6));
        tx.rollback().await.unwrap();

        let titles = page.map(|p| p.title);
        assert_eq!((titles.items, titles.total), (vec!["Post 3".to_owned(), "Post 2".to_owned()], 5));
    })
    .await;
}

#[tokio::test]
async fn cursor_page_walks_the_rows_by_id_without_repeating_or_skipping() {
    both("cursor_page", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        for n in 1..=5 {
            Post::create(NewPost { author_id: a.id, title: format!("Post {n}") }, &db).await.unwrap();
        }
        let first = Post::query().cursor_page(None, 2, &db).await.unwrap();
        assert_eq!(first.items.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Post 1", "Post 2"]);
        assert_eq!(first.limit, 2);
        let cursor = first.next_cursor.clone().expect("há mais linhas");

        // apagar uma linha já vista não faz outra se repetir nem sumir na página seguinte
        let removed = Post::query().filter(posts::title.eq("Post 1")).delete_all(&db).await.unwrap();
        assert_eq!(removed, 1);
        let second = Post::query().cursor_page(Some(&cursor), 2, &db).await.unwrap();
        assert_eq!(second.items.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Post 3", "Post 4"]);
        let last = Post::query().cursor_page(second.next_cursor.as_deref(), 2, &db).await.unwrap();
        assert_eq!(last.items.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Post 5"]);
        assert_eq!(last.next_cursor, None, "a última página não tem cursor");

        // exatamente `limit` linhas restantes: sem página seguinte vazia
        let exact = Post::query().cursor_page(Some(&cursor), 3, &db).await.unwrap();
        assert_eq!((exact.items.len(), exact.next_cursor), (3, None));

        // filtro e limites como no `paginate`
        let filtered = Post::query().filter(posts::title.eq("Post 4")).cursor_page(None, 0, &db).await.unwrap();
        assert_eq!((filtered.limit, filtered.items.len(), filtered.next_cursor), (1, 1, None));
        let all = Post::query().cursor_page(None, u32::MAX, &db).await.unwrap();
        assert_eq!((all.limit, all.items.len()), (MAX_PAGE_SIZE, 4));

        let json = rors::serde_json::to_value(&first).unwrap();
        let keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["items", "limit", "next_cursor"]);
        let titles = first.map(|p| p.title);
        assert_eq!((titles.items.len(), titles.next_cursor), (2, Some(cursor)));
    })
    .await;
}

#[tokio::test]
async fn cursor_page_refuses_a_forged_cursor_and_an_order() {
    both("cursor_page_errors", |db| async move {
        for bad in ["", "abc", "-1", "0", "01", "1.5", " 1", "99999999999999999999"] {
            let err = Post::query().cursor_page(Some(bad), 10, &db).await.unwrap_err();
            assert!(matches!(err, DbError::InvalidCursor { .. }), "{bad:?}: {err}");
            let app = AppError::from(err);
            assert_eq!((app.status(), app.code()), (StatusCode::UNPROCESSABLE_ENTITY, "RORS-DB-026"), "{bad:?}");
            assert!(app.fields().contains_key("cursor"), "{bad:?}");
        }
        let err = Post::query().order(posts::title.asc()).cursor_page(None, 10, &db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-027]"), "{err}");
    })
    .await;
}

#[tokio::test]
async fn cursor_page_by_walks_another_column_with_ties_broken_by_id() {
    use rors::record::Sort;
    both("cursor_page_by", |db| async move {
        let all = people(&db).await;
        // títulos repetidos entre autores, um deles com `_` e acento (o cursor leva o texto)
        for (author, title) in [(0, "b"), (1, "Olá_x"), (0, "a"), (2, "Olá_x"), (1, "c"), (2, "a")] {
            Post::create(NewPost { author_id: all[author].id, title: title.into() }, &db).await.unwrap();
        }
        let mut seen = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = Post::query().cursor_page_by(posts::title, Sort::Asc, cursor.as_deref(), 2, &db).await.unwrap();
            seen.extend(page.items.iter().map(|p| (p.title.clone(), p.id)));
            cursor = page.next_cursor;
            let Some(next) = &cursor else { break };
            let value = next.strip_prefix("title.a.").expect("o cursor leva a coluna e a direção");
            assert!(value.bytes().all(|b| b.is_ascii_hexdigit() || b == b'_'), "{next}");
        }
        let mut expected = seen.clone();
        expected.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.get().cmp(&b.1.get())));
        assert_eq!(seen, expected, "título e, no empate, o id");
        assert_eq!(seen.len(), 6, "nenhuma linha repetida nem perdida");

        // decrescente por instante, com empate desfeito pelo id também decrescente
        let same = Timestamp::from_unix_micros(1_800_000_000_000_000).unwrap();
        Author::query()
            .filter(authors::id.eq_any(all.iter().map(|a| a.id).collect::<Vec<_>>()))
            .update_all([authors::created_at.set(same)], &db)
            .await
            .unwrap();
        let first = Author::query().cursor_page_by(authors::created_at, Sort::Desc, None, 2, &db).await.unwrap();
        let ids = |items: &[Author]| items.iter().map(|a| a.id).collect::<Vec<_>>();
        assert_eq!(ids(&first.items), [all[3].id, all[2].id]);
        let second = Author::query()
            .cursor_page_by(authors::created_at, Sort::Desc, first.next_cursor.as_deref(), 2, &db)
            .await
            .unwrap();
        assert_eq!(ids(&second.items), [all[1].id, all[0].id]);
        assert_eq!(second.next_cursor, None);

        // os filtros continuam valendo, e o `id` desempata os iguais
        let active = Author::query()
            .filter(authors::active.eq(true))
            .cursor_page_by(authors::created_at, Sort::Asc, None, 10, &db)
            .await
            .unwrap();
        assert!(active.items.iter().all(|a| a.active));
        assert!(active.items.windows(2).all(|w| w[0].id.get() < w[1].id.get()));
    })
    .await;
}

#[tokio::test]
async fn cursor_page_by_refuses_a_forged_cursor_and_an_order() {
    use rors::record::Sort;
    both("cursor_page_by_errors", |db| async move {
        let long = format!("title.a.{}_1", "61".repeat(3000));
        let forged = ["", "1", "61", "61_1", "title.a.", "title.a.61", "title.a.61_", "title.a.61_0", "title.a.6_1"];
        let more = ["title.a.6g_1", "title.a.6A_1", "title.a.ff_1", "title.a.61_-1", "title.x.61_1", long.as_str()];
        for bad in forged.into_iter().chain(more) {
            let err = Post::query().cursor_page_by(posts::title, Sort::Asc, Some(bad), 10, &db).await.unwrap_err();
            assert!(matches!(err, DbError::InvalidCursor { .. }), "{bad:?}: {err}");
        }
        let at = |v: &str| format!("created_at.a.{v}");
        for bad in [at("01_1"), at("+1_1"), at("x_1"), at("99999999999999999999_1"), "1800000000000000_1".to_owned()] {
            let err =
                Author::query().cursor_page_by(authors::created_at, Sort::Asc, Some(&bad), 10, &db).await.unwrap_err();
            assert!(matches!(err, DbError::InvalidCursor { .. }), "{bad:?}: {err}");
        }
        // Um cursor verdadeiro só vale para a coluna e a direção que o geraram (ADR 0193).
        let all = people(&db).await;
        for (title, author) in [("a", &all[0]), ("b", &all[1]), ("c", &all[2])] {
            Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap();
        }
        let asc = Post::query().cursor_page_by(posts::title, Sort::Asc, None, 1, &db).await.unwrap();
        let cursor = asc.next_cursor.expect("há mais linhas");
        let err = Post::query().cursor_page_by(posts::title, Sort::Desc, Some(&cursor), 1, &db).await.unwrap_err();
        assert!(matches!(err, DbError::InvalidCursor { .. }), "outra direção: {err}");
        let err = Post::query().cursor_page_by(posts::id, Sort::Asc, Some(&cursor), 1, &db).await.unwrap_err();
        assert!(matches!(err, DbError::InvalidCursor { .. }), "outra coluna: {err}");
        let err = Post::query().cursor_page(Some(&cursor), 1, &db).await.unwrap_err();
        assert!(matches!(err, DbError::InvalidCursor { .. }), "sem ordem: {err}");
        let next = Post::query().cursor_page_by(posts::title, Sort::Asc, Some(&cursor), 1, &db).await.unwrap();
        assert_eq!(next.items.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["b"]);

        let err = Post::query()
            .order(posts::id.desc())
            .cursor_page_by(posts::title, Sort::Asc, None, 10, &db)
            .await
            .unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-036]"), "{err}");
    })
    .await;
}

#[tokio::test]
async fn delete_all_removes_only_the_matching_rows() {
    both("delete_all", |db| async move {
        let all = people(&db).await;
        Post::create(NewPost { author_id: all[0].id, title: "Olá".into() }, &db).await.unwrap();

        let removed = Author::query().filter(authors::active.eq(false)).delete_all(&db).await.unwrap();
        assert_eq!(removed, 2);
        assert_eq!(names(&Author::all(&db).await.unwrap()), ["Ana Souza", "Caio Souza"]);
        assert_eq!(Author::query().filter(authors::name.eq("Zé")).delete_all(&db).await.unwrap(), 0);

        // sem filtro (ex.: um filtro opcional que não veio): recusado, nada é apagado
        let err = Author::query().delete_all(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-016]"), "{err}");
        // apagar tudo é explícito; Ana ainda tem um post: conflito, e nada é apagado
        let err = Author::query().delete_all_rows(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-014]"), "{err}");
        assert_eq!(Author::count(&db).await.unwrap(), 2);
        Post::query().delete_all_rows(&db).await.unwrap();
        assert_eq!(Author::query().delete_all_rows(&db).await.unwrap(), 2);
    })
    .await;
}

#[tokio::test]
async fn update_all_sets_and_increments_only_the_matching_rows() {
    both("update_all", |db| async move {
        let all = people(&db).await;
        let changed = Author::query()
            .filter(authors::active.eq(true))
            .update_all(
                [authors::score.increment(1.5), authors::age.increment(1), authors::bio.set(Some("ativo".to_owned()))],
                &db,
            )
            .await
            .unwrap();
        assert_eq!(changed, 2);
        let ana = Author::find(all[0].id, &db).await.unwrap();
        assert_eq!((ana.score, ana.age, ana.bio.as_deref()), (9.0, Some(35), Some("ativo")));
        let bia = Author::find(all[1].id, &db).await.unwrap();
        assert_eq!((bia.score, bia.age, bia.bio), (9.0, None, None), "fora do filtro, nada muda");
        assert_eq!(bia.updated_at, all[1].updated_at, "sem changeset, `updated_at` não muda");

        // `NULL` + n continua `NULL`; `set(None)` grava `NULL`; `decrement`
        Author::query()
            .filter(authors::name.eq("Bia Lima"))
            .update_all([authors::age.increment(1), authors::score.decrement(2.0), authors::name.set("Bia")], &db)
            .await
            .unwrap();
        let bia = Author::find(all[1].id, &db).await.unwrap();
        assert_eq!((bia.age, bia.score, bia.name.as_str()), (None, 7.0, "Bia"));
        Author::query().filter(authors::id.eq(all[0].id)).update_all([authors::bio.set(None)], &db).await.unwrap();
        assert_eq!(Author::find(all[0].id, &db).await.unwrap().bio, None);

        // sem filtro: recusado, nada muda; a tabela inteira é explícita
        let err = Author::query().update_all([authors::active.set(true)], &db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-028]"), "{err}");
        assert_eq!(Author::query().filter(authors::active.eq(true)).count(&db).await.unwrap(), 2);
        assert_eq!(Author::query().update_all_rows([authors::active.set(true)], &db).await.unwrap(), 4);

        // atribuições inválidas, antes de ir ao banco
        let q = || Author::query().filter(authors::active.eq(true));
        for (assignments, expected) in [
            (vec![], "ao menos uma"),
            (vec![authors::age.increment(1), authors::age.set(Some(3))], "`age` aparece mais de uma vez"),
            (vec![authors::id.set(all[1].id)], "`id` não pode"),
        ] {
            let err = q().update_all(assignments, &db).await.unwrap_err();
            assert!(err.to_string().starts_with("[RORS-DB-029]") && err.to_string().contains(expected), "{err}");
        }

        // um valor que viola uma restrição: conflito, e nada muda
        let err = q().update_all([authors::email.set("ana@exemplo.com")], &db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-013]"), "{err}");
        assert_eq!(Author::find(all[2].id, &db).await.unwrap().email, "caio@exemplo.com");
    })
    .await;
}

#[tokio::test]
async fn aggregates_follow_the_filters_and_the_column_type() {
    both("aggregates", |db| async move {
        let q = Author::query();
        // vazio: `None`, não zero
        assert_eq!(q.sum(authors::age, &db).await.unwrap(), None);
        assert_eq!(q.avg(authors::score, &db).await.unwrap(), None);
        assert_eq!(q.max(authors::name, &db).await.unwrap(), None);

        let all = people(&db).await;
        // inteiros somam em `i64`; `NULL` (Bia) fica de fora
        let total: Option<i64> = q.sum(authors::age, &db).await.unwrap();
        assert_eq!(total, Some(94));
        assert_eq!(q.sum(authors::score, &db).await.unwrap(), Some(22.5));
        assert_eq!(q.avg(authors::age, &db).await.unwrap().map(|v| (v * 100.0).round()), Some(3133.0));
        assert_eq!(q.min(authors::age, &db).await.unwrap(), Some(20));
        assert_eq!(q.max(authors::score, &db).await.unwrap(), Some(9.0));
        assert_eq!(q.min(authors::name, &db).await.unwrap().as_deref(), Some("100%_real"));
        assert_eq!(q.max(authors::id, &db).await.unwrap(), Some(all[3].id));
        let first = q.min(authors::created_at, &db).await.unwrap().expect("há linhas");
        assert!(first <= all[3].created_at);

        // os filtros valem; ordem e limite não
        let active = Author::query().filter(authors::active.eq(true)).order(authors::age.desc()).limit(1);
        assert_eq!(active.sum(authors::age, &db).await.unwrap(), Some(54));
        assert_eq!(active.avg(authors::score, &db).await.unwrap(), Some(6.25));
        let nobody = Author::query().filter(authors::name.eq("Zé"));
        assert_eq!(nobody.min(authors::score, &db).await.unwrap(), None);
    })
    .await;
}

#[tokio::test]
async fn batches_walk_the_rows_by_id_with_bounded_memory() {
    both("batches", |db| async move {
        let ana = Author::create(ana(), &db).await.unwrap();
        for n in 1..=7 {
            Post::create(NewPost { author_id: ana.id, title: format!("Post {n}") }, &db).await.unwrap();
        }
        let titles = |batch: &[Post]| batch.iter().map(|p| p.title.clone()).collect::<Vec<_>>();

        // a ordem e o limite da consulta não contam: o `id` manda
        let mut batches = Post::query().order(posts::title.desc()).limit(1).batches(3);
        let mut sizes = Vec::new();
        let mut seen = Vec::new();
        while let Some(batch) = batches.next(&db).await.unwrap() {
            sizes.push(batch.len());
            seen.extend(titles(&batch));
        }
        assert_eq!(sizes, [3, 3, 1]);
        assert_eq!(seen, (1..=7).map(|n| format!("Post {n}")).collect::<Vec<_>>());
        assert!(batches.next(&db).await.unwrap().is_none(), "acabou, continua acabado");

        // com filtro, e apagando uma linha ainda não vista no meio do caminho
        let mut batches = Post::query().filter(posts::title.ne("Post 2")).batches(2);
        let first = batches.next(&db).await.unwrap().unwrap();
        assert_eq!(titles(&first), ["Post 1", "Post 3"]);
        Post::query().filter(posts::title.eq("Post 5")).delete_all(&db).await.unwrap();
        let mut rest = Vec::new();
        while let Some(batch) = batches.next(&db).await.unwrap() {
            rest.extend(titles(&batch));
        }
        assert_eq!(rest, ["Post 4", "Post 6", "Post 7"]);

        // tamanho exato: o último lote cheio é seguido de `None`; tamanho 0 vira 1; numa transação
        let mut tx = db.begin().await.unwrap();
        let mut batches = Post::query().batches(0);
        let mut count = 0;
        while let Some(batch) = batches.next(&mut tx).await.unwrap() {
            assert_eq!(batch.len(), 1);
            count += 1;
        }
        assert_eq!(count, 6);
        tx.commit().await.unwrap();
        let mut batches = Post::query().batches(3);
        assert_eq!(batches.next(&db).await.unwrap().map(|b| b.len()), Some(3));
        assert_eq!(batches.next(&db).await.unwrap().map(|b| b.len()), Some(3));
        assert!(batches.next(&db).await.unwrap().is_none());
    })
    .await;
}

#[tokio::test]
async fn upsert_inserts_or_updates_by_the_unique_key() {
    both("upsert", |db| async move {
        // inclui: normalizado e validado como no `create`
        let first = Author::upsert(ana()).on_conflict(authors::email).save(&db).await.unwrap();
        assert_eq!((first.name.as_str(), first.email.as_str()), ("Ana Souza", "ana@exemplo.com"));

        // a mesma chave (depois do `prepare`): altera a mesma linha, sem mexer no `created_at`
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let again = NewAuthor { name: "Ana S.".into(), email: " ANA@exemplo.com".into(), score: 8.0, ..ana() };
        let second = Author::upsert(again).on_conflict(authors::email).save(&db).await.unwrap();
        assert_eq!(second.id, first.id);
        assert_eq!((second.name.as_str(), second.score), ("Ana S.", 8.0));
        assert_eq!(second.created_at, first.created_at);
        assert!(second.updated_at > first.updated_at);
        assert_eq!(Author::count(&db).await.unwrap(), 1);

        // `update` limita o que muda
        let third = NewAuthor { name: "Outro nome".into(), score: 1.0, ..ana() };
        let kept = Author::upsert(third).on_conflict(authors::email).update(authors::score).save(&db).await.unwrap();
        assert_eq!((kept.name.as_str(), kept.score), ("Ana S.", 1.0));

        // chave composta, sem nada a alterar: devolve a linha que já existe
        let post = || NewPost { author_id: first.id, title: "Olá".into() };
        let p1 = Post::upsert(post()).on_conflict((posts::author_id, posts::title)).save(&db).await.unwrap();
        let p2 = Post::upsert(post()).on_conflict((posts::author_id, posts::title)).save(&db).await.unwrap();
        assert_eq!(p1, p2);
        assert_eq!(Post::count(&db).await.unwrap(), 1);

        // changeset inválido: 422, como no `create`
        let err = Author::upsert(NewAuthor { email: "sem-arroba".into(), ..ana() })
            .on_conflict(authors::email)
            .save(&db)
            .await
            .unwrap_err();
        assert!(fields(&err).contains_key("email"), "{err}");

        // uso errado, antes de ir ao banco
        for (upsert, expected) in [
            (Author::upsert(ana()), "on_conflict"),
            (Author::upsert(ana()).on_conflict(authors::id), "`id` não é um campo"),
            (Author::upsert(ana()).on_conflict(authors::email).update(authors::email), "`email` é da chave"),
            (Author::upsert(ana()).on_conflict(authors::email).update(authors::created_at), "`created_at` em `update`"),
        ] {
            let err = upsert.save(&db).await.unwrap_err();
            assert!(err.to_string().starts_with("[RORS-DB-030]") && err.to_string().contains(expected), "{err}");
        }

        // uma chave sem índice único é recusada pelo banco, e nada é gravado
        let err =
            Author::upsert(author("Bia", "bia@exemplo.com")).on_conflict(authors::name).save(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-003]"), "{err}");
        assert_eq!(Author::count(&db).await.unwrap(), 1);
    })
    .await;
}

#[tokio::test]
async fn insert_all_validates_everything_and_inserts_in_order() {
    both("insert_all", |db| async move {
        assert!(Author::insert_all(Vec::<NewAuthor>::new(), &db).await.unwrap().is_empty());

        let forms = (0..5).map(|n| author(&format!(" Pessoa {n} "), &format!("P{n}@Exemplo.com")));
        let created = Author::insert_all(forms, &db).await.unwrap();
        assert_eq!(names(&created), ["Pessoa 0", "Pessoa 1", "Pessoa 2", "Pessoa 3", "Pessoa 4"], "prepare e ordem");
        assert_eq!(created[0].email, "p0@exemplo.com");
        assert!(created.windows(2).all(|w| w[0].id < w[1].id));
        assert_eq!(created[0].created_at, created[4].created_at, "o mesmo instante para o lote");

        // um inválido: nada é gravado, e o erro diz a posição
        let forms = vec![author("Ok", "ok@exemplo.com"), author("", "x@exemplo.com"), author("Ruim", "sem-arroba")];
        let err = Author::insert_all(forms, &db).await.unwrap_err();
        let errors = fields(&err);
        assert_eq!(errors.keys().collect::<Vec<_>>(), ["1.name", "2.email"], "{err}");
        assert_eq!(Author::count(&db).await.unwrap(), 5);

        // uma coluna única violada no meio: tudo ou nada, também no pool
        let forms = vec![author("Nova", "nova@exemplo.com"), author("Repetida", "p1@exemplo.com")];
        let err = Author::insert_all(forms, &db).await.unwrap_err();
        assert!(fields(&err).contains_key("email"), "{err}");
        assert_eq!(Author::count(&db).await.unwrap(), 5);

        // muitos registros: vários lotes, numa transação de quem chama
        let mut tx = db.begin().await.unwrap();
        let author_id = created[0].id;
        let posts = (0..2500).map(|n| NewPost { author_id, title: format!("Post {n:04}") });
        let posts = Post::insert_all(posts, &mut tx).await.unwrap();
        assert_eq!(posts.len(), 2500);
        assert_eq!((posts[0].title.as_str(), posts[2499].title.as_str()), ("Post 0000", "Post 2499"));
        tx.rollback().await.unwrap();
        assert_eq!(Post::count(&db).await.unwrap(), 0);
    })
    .await;
}

#[tokio::test]
async fn select_returns_only_the_typed_columns() {
    both("select", |db| async move {
        let all = people(&db).await;

        // uma coluna: o tipo dela
        let names: Vec<String> = Author::query()
            .filter(authors::active.eq(true))
            .order(authors::name.asc())
            .select(authors::name)
            .all(&db)
            .await
            .unwrap();
        assert_eq!(names, ["Ana Souza", "Caio Souza"]);

        // tupla: os tipos na ordem pedida, com `Option` e `Id<T>`; ordem, limite e deslocamento valem
        let rows: Vec<(AuthorId, Option<i32>, f64)> = Author::query()
            .order(authors::score.desc())
            .limit(2)
            .offset(1)
            .select((authors::id, authors::age, authors::score))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(rows, [(all[0].id, Some(34), 7.5), (all[2].id, Some(20), 5.0)]);

        // a mesma coluna duas vezes; `first`
        let first = Author::query()
            .order(authors::id.desc())
            .select((authors::email, authors::email))
            .first(&db)
            .await
            .unwrap();
        assert_eq!(first, Some(("real@exemplo.com".to_owned(), "real@exemplo.com".to_owned())));
        let none = Author::query().filter(authors::name.eq("Zé")).select(authors::id).first(&db).await.unwrap();
        assert_eq!(none, None);
        let four: Vec<(String, bool, Option<Date>, Timestamp)> = Author::query()
            .filter(authors::id.eq(all[0].id))
            .select((authors::name, authors::active, authors::born_on, authors::created_at))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(four, [("Ana Souza".to_owned(), true, None, all[0].created_at)]);
    })
    .await;
}

#[tokio::test]
async fn window_functions_number_and_rank_rows_without_grouping_them() {
    use rors::record::{count_star, dense_rank, order_by, partition_by, rank, row_number, sum};
    both("window", |db| async move {
        let all = people(&db).await;
        let (ana, bia) = (&all[0], &all[1]);
        for (who, title) in [(ana, "b"), (bia, "x"), (ana, "a"), (ana, "c"), (bia, "y")] {
            Post::create(NewPost { author_id: who.id, title: title.into() }, &db).await.unwrap();
        }

        // posição de cada post entre os do autor, em ordem de título; os posts não são agrupados
        let rows = Post::query()
            .order(posts::id.asc())
            .select((
                posts::title,
                row_number().over(partition_by(posts::author_id).order(posts::title.asc())),
                count_star().over(partition_by(posts::author_id)),
            ))
            .all(&db)
            .await
            .unwrap();
        let expected: Vec<(String, i64, i64)> =
            [("b", 2, 3), ("x", 1, 2), ("a", 1, 3), ("c", 3, 3), ("y", 2, 2)].map(|(t, n, c)| (t.into(), n, c)).into();
        assert_eq!(rows, expected);

        // empates: `rank` salta, `dense_rank` não, `row_number` desempata pelo `id`
        let rows = Author::query()
            .order(authors::id.asc())
            .select((
                authors::active,
                rank().over(order_by(authors::active.desc())),
                dense_rank().over(order_by(authors::active.desc())),
                row_number().over(order_by(authors::active.desc())),
            ))
            .all(&db)
            .await
            .unwrap();
        let expected: Vec<(bool, i64, i64, i64)> =
            vec![(true, 1, 1, 1), (false, 3, 2, 3), (true, 1, 1, 2), (false, 3, 2, 4)];
        assert_eq!(rows, expected);

        // soma acumulada: agregação com ordem na janela
        let rows = Author::query()
            .filter(authors::age.is_not_null())
            .order(authors::id.asc())
            .select(sum(authors::age).over(order_by(authors::id.asc())))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(rows, [Some(34), Some(54), Some(94)]);

        // janela com agregação comum, `group_by` ou `having` é recusada antes de ir ao banco
        let err = Post::query()
            .select((count_star(), row_number().over(order_by(posts::id.asc()))))
            .all(&db)
            .await
            .unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-031]"), "{err}");
        let err = Post::query()
            .select((posts::author_id, row_number().over(partition_by(posts::author_id))))
            .group_by(posts::author_id)
            .all(&db)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("função de janela"), "{err}");
    })
    .await;
}

#[tokio::test]
async fn group_by_aggregates_each_group_with_the_same_rules_in_both_databases() {
    use rors::record::{avg, count_star, max, min, sum};
    both("group_by", |db| async move {
        let all = people(&db).await;
        for (author, n) in [(&all[0], 3), (&all[2], 1)] {
            for i in 0..n {
                Post::create(NewPost { author_id: author.id, title: format!("{} {i}", author.name) }, &db)
                    .await
                    .unwrap();
            }
        }

        // uma linha por grupo, na ordem do grupo
        let per_author: Vec<(AuthorId, i64)> =
            Post::query().select((posts::author_id, count_star())).group_by(posts::author_id).all(&db).await.unwrap();
        assert_eq!(per_author, [(all[0].id, 3), (all[2].id, 1)]);

        // várias agregações, filtro, ordem pela coluna do grupo e `first`
        let by_active: Vec<(bool, i64, Option<i64>, Option<f64>)> = Author::query()
            .order(authors::active.desc())
            .select((authors::active, count_star(), sum(authors::age), avg(authors::score)))
            .group_by(authors::active)
            .all(&db)
            .await
            .unwrap();
        assert_eq!(by_active, [(true, 2, Some(54), Some(6.25)), (false, 2, Some(40), Some(5.0))]);
        let top = Author::query()
            .filter(authors::active.eq(true))
            .select((authors::active, max(authors::name)))
            .group_by(authors::active)
            .first(&db)
            .await
            .unwrap();
        assert_eq!(top, Some((true, Some("Caio Souza".to_owned()))));

        // só agregações, sem grupo: uma linha
        let totals: Vec<(i64, Option<i32>)> =
            Author::query().select((count_star(), min(authors::age))).all(&db).await.unwrap();
        assert_eq!(totals, [(4, Some(20))]);

        // coluna solta fora do grupo, ou ordem fora do grupo: recusado antes do banco
        let err = Author::query().select((authors::name, count_star())).all(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-031]") && err.to_string().contains("`name`"), "{err}");
        let err = Author::query()
            .order(authors::name.asc())
            .select((authors::active, count_star()))
            .group_by(authors::active)
            .all(&db)
            .await
            .unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-031]") && err.to_string().contains("ordem"), "{err}");
    })
    .await;
}

#[tokio::test]
async fn having_filters_the_groups_by_their_aggregates() {
    use rors::record::{count_star, sum};
    both("having", |db| async move {
        let all = people(&db).await;
        for (author, n) in [(&all[0], 3), (&all[1], 2), (&all[2], 1)] {
            for i in 0..n {
                Post::create(NewPost { author_id: author.id, title: format!("{} {i}", author.name) }, &db)
                    .await
                    .unwrap();
            }
        }
        // a agregação do `having` não precisa estar na projeção; o filtro vale antes do grupo
        let busy: Vec<AuthorId> = Post::query()
            .filter(posts::title.ne("Ana Souza 0"))
            .select(posts::author_id)
            .group_by(posts::author_id)
            .having(count_star().ge(2))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(busy, [all[0].id, all[1].id]);

        // várias condições somam com `AND`; agregação com `Option` compara pelo tipo base
        let rows: Vec<(bool, i64)> = Author::query()
            .select((authors::active, count_star()))
            .group_by(authors::active)
            .having(sum(authors::age).gt(50))
            .having(count_star().eq(2))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(rows, [(true, 2)]);

        // sem grupo e sem agregação, `having` não faz sentido
        let err = Author::query().select(authors::name).having(count_star().gt(1)).all(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-031]") && err.to_string().contains("having"), "{err}");
    })
    .await;
}

#[tokio::test]
async fn selected_orders_by_aggregates_and_columns_in_the_requested_sequence() {
    use rors::record::{count_star, max, partition_by, sum};
    both("order_aggregate", |db| async move {
        let all = people(&db).await;
        for (author, n) in [(&all[0], 3), (&all[1], 2), (&all[2], 1)] {
            for i in 0..n {
                Post::create(NewPost { author_id: author.id, title: format!("{} {i}", author.name) }, &db)
                    .await
                    .unwrap();
            }
        }
        let per_author = || Post::query().select((posts::author_id, count_star())).group_by(posts::author_id);
        let ascending = per_author().order(count_star().asc()).all(&db).await.unwrap();
        assert_eq!(ascending, [(all[2].id, 1), (all[1].id, 2), (all[0].id, 3)]);
        let descending = per_author().order(count_star().desc()).all(&db).await.unwrap();
        assert_eq!(descending, [(all[0].id, 3), (all[1].id, 2), (all[2].id, 1)]);

        // Agregação nula (a idade da Bia): no começo na decrescente e no fim na crescente, nos
        // dois bancos.
        let by_age = |order: rors::record::AggregateOrder<Author>| {
            Author::query().select((authors::name, max(authors::age))).group_by(authors::name).order(order)
        };
        let names = |rows: Vec<(String, Option<i32>)>| rows.into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        let desc = by_age(max(authors::age).desc()).all(&db).await.unwrap();
        assert_eq!(names(desc), ["Bia Lima", "100%_real", "Ana Souza", "Caio Souza"]);
        let asc = by_age(max(authors::age).asc()).all(&db).await.unwrap();
        assert_eq!(names(asc), ["Caio Souza", "Ana Souza", "100%_real", "Bia Lima"]);

        // Os critérios valem na ordem pedida: a da consulta, depois os do `select`. No empate de
        // `count_star`, a coluna pedida depois decide; sem ela, o grupo desempataria ao contrário.
        let rows = Author::query()
            .select((authors::active, count_star()))
            .group_by(authors::active)
            .order(count_star().desc())
            .order(authors::active.desc())
            .all(&db)
            .await
            .unwrap();
        assert_eq!(rows, [(true, 2), (false, 2)]);
        let rows = Author::query()
            .order(authors::active.asc())
            .select((authors::active, sum(authors::age)))
            .group_by(authors::active)
            .order(sum(authors::age).desc())
            .all(&db)
            .await
            .unwrap();
        assert_eq!(rows, [(false, Some(40)), (true, Some(54))]);

        // Sem agrupamento, a ordem por coluna depois do `select` vale como antes dele.
        let names_desc = Author::query().select(authors::name).order(authors::name.desc()).all(&db).await.unwrap();
        assert_eq!(names_desc, ["Caio Souza", "Bia Lima", "Ana Souza", "100%_real"]);

        // Recusados antes do banco: agregação sem grupo, coluna fora do grupo e janela.
        let err = Author::query().select(authors::name).order(count_star().desc()).all(&db).await.unwrap_err();
        assert!(
            err.to_string().starts_with("[RORS-DB-031]") && err.to_string().contains("ordem por agregação"),
            "{err}"
        );
        let err = per_author().order(posts::title.asc()).all(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-031]") && err.to_string().contains("`title`"), "{err}");
        let windowed = Author::query()
            .select((authors::name, count_star().over(partition_by(authors::active))))
            .order(count_star().desc())
            .all(&db)
            .await;
        let err = windowed.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-031]") && err.to_string().contains("janela"), "{err}");
    })
    .await;
}

#[tokio::test]
async fn having_combines_conditions_with_or_and_not_in_parentheses() {
    use rors::record::{count_star, max};
    both("having_or", |db| async move {
        let all = people(&db).await;
        for (author, n) in [(&all[0], 3), (&all[1], 2), (&all[2], 1)] {
            for i in 0..n {
                Post::create(NewPost { author_id: author.id, title: format!("{} {i}", author.name) }, &db)
                    .await
                    .unwrap();
            }
        }
        let per_author = || Post::query().select(posts::author_id).group_by(posts::author_id);
        let either = per_author().having(count_star().eq(1).or(count_star().ge(3))).all(&db).await.unwrap();
        assert_eq!(either, [all[0].id, all[2].id]);
        let not_two = per_author().having(count_star().eq(2).not()).all(&db).await.unwrap();
        assert_eq!(not_two, [all[0].id, all[2].id]);

        // Cada combinação vai entre parênteses: `(idade >= 30 OR nota >= 9) AND nota < 5` só
        // deixa o "100%_real"; sem eles, o `AND` ligaria antes e a Ana passaria.
        let by_name = || Author::query().select(authors::name).group_by(authors::name);
        let rows = by_name()
            .having(max(authors::age).ge(30).or(max(authors::score).ge(9.0)).and(max(authors::score).lt(5.0)))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(rows, ["100%_real"]);

        // Negada, a comparação com `NULL` continua falsa: a Bia (sem idade) não entra.
        let young = by_name().having(max(authors::age).ge(30).not()).all(&db).await.unwrap();
        assert_eq!(young, ["Caio Souza"]);

        // `or` em laço não aprofunda a árvore; `not` em laço além do limite falha ao executar.
        let mut any = count_star().eq(-1);
        for n in 0..50 {
            any = any.or(count_star().eq(n));
        }
        assert_eq!(per_author().having(any).all(&db).await.unwrap().len(), 3);
        let mut deep = count_star().gt(0);
        for _ in 0..40 {
            deep = deep.not();
        }
        let err = per_author().having(deep).all(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-017]"), "{err}");

        // O `Debug` mostra a condição sem os valores.
        let shown = format!("{:?}", count_star::<Post>().gt(1).or(count_star().lt(5).not()));
        assert_eq!(shown, "Having((COUNT(*) > ? OR (NOT COUNT(*) < ?)))");
    })
    .await;
}

#[tokio::test]
async fn count_of_a_column_skips_nulls_and_count_distinct_skips_repeats() {
    use rors::record::{count, count_distinct, count_star};
    both("count_distinct", |db| async move {
        let all = people(&db).await;
        // idades: 34, NULL, 20, 40; ativo: sim, não, sim, não
        assert_eq!(Author::query().count_distinct(authors::active, &db).await.unwrap(), 2);
        assert_eq!(Author::query().count_distinct(authors::age, &db).await.unwrap(), 3, "NULL não conta");
        let nobody = Author::query().filter(authors::name.eq("Zé"));
        assert_eq!(nobody.count_distinct(authors::age, &db).await.unwrap(), 0);

        for (author, title) in [(&all[0], "a"), (&all[0], "b"), (&all[2], "c")] {
            Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap();
        }
        assert_eq!(Post::query().count_distinct(posts::author_id, &db).await.unwrap(), 2);

        let per_active: Vec<(bool, i64, i64, i64)> = Author::query()
            .select((authors::active, count_star(), count(authors::age), count_distinct(authors::score)))
            .group_by(authors::active)
            .all(&db)
            .await
            .unwrap();
        assert_eq!(per_active, [(false, 2, 1, 2), (true, 2, 2, 2)]);
    })
    .await;
}

#[tokio::test]
async fn in_query_filters_by_the_values_of_another_query() {
    both("in_query", |db| async move {
        let all = people(&db).await;
        for (author, title) in [(&all[0], "a"), (&all[1], "b"), (&all[2], "c"), (&all[3], "d")] {
            Post::create(NewPost { author_id: author.id, title: title.into() }, &db).await.unwrap();
        }
        let titles = |posts: Vec<Post>| posts.into_iter().map(|p| p.title).collect::<Vec<_>>();

        // posts de autores ativos com idade informada
        let active = Author::query().filter(authors::active.eq(true)).filter(authors::age.is_not_null());
        let posts =
            Post::query().filter(posts::author_id.in_query(active.clone(), authors::id)).all(&db).await.unwrap();
        assert_eq!(titles(posts), ["a", "c"]);
        // a negação e a ordem/limite da subconsulta, que não contam
        let posts = Post::query()
            .filter(posts::author_id.in_query(active.order(authors::name.desc()).limit(1), authors::id).not())
            .all(&db)
            .await
            .unwrap();
        assert_eq!(titles(posts), ["b", "d"]);

        // pela coluna anulável dos dois lados: idade de autores que têm a mesma idade de algum ativo
        let same_age = Author::query()
            .filter(authors::age.in_query(Author::query().filter(authors::active.eq(true)), authors::age))
            .count(&db)
            .await
            .unwrap();
        assert_eq!(same_age, 2, "Bia (NULL) não casa");
        let other_age = Author::query()
            .filter(authors::age.in_query(Author::query().filter(authors::active.eq(true)), authors::age).not())
            .count(&db)
            .await
            .unwrap();
        assert_eq!(other_age, 2, "Real (40) e Bia (NULL) estão fora do conjunto");
    })
    .await;
}

#[tokio::test]
async fn existence_filters_are_written_with_in_query() {
    both("exists", |db| async move {
        let all = people(&db).await;
        Post::create(NewPost { author_id: all[1].id, title: "x".into() }, &db).await.unwrap();
        Post::create(NewPost { author_id: all[1].id, title: "y".into() }, &db).await.unwrap();
        let names = |rows: Vec<Author>| rows.into_iter().map(|a| a.name).collect::<Vec<_>>();

        // EXISTS (SELECT 1 FROM posts WHERE posts.author_id = authors.id), ADR 0098
        let with_posts = Author::query().filter(authors::id.in_query(Post::query(), posts::author_id));
        assert_eq!(names(with_posts.all(&db).await.unwrap()), ["Bia Lima"], "uma vez só, mesmo com dois posts");
        // NOT EXISTS
        let without = Author::query().filter(authors::id.in_query(Post::query(), posts::author_id).not());
        assert_eq!(names(without.all(&db).await.unwrap()), ["Ana Souza", "Caio Souza", "100%_real"]);
    })
    .await;
}

#[tokio::test]
async fn explain_shows_the_plan_without_running_the_query() {
    both("explain", |db| async move {
        people(&db).await;
        let plan = Author::query()
            .filter(authors::name.eq("Ana"))
            .order(authors::age.desc())
            .limit(2)
            .explain(&db)
            .await
            .unwrap();
        assert!(plan.contains("authors"), "o plano cita a tabela: {plan}");
        assert!(!plan.contains("Souza"), "é o plano, não as linhas: {plan}");
        if db.dialect() == rors::record::Dialect::Sqlite {
            assert!(plan.contains("SCAN authors"), "sem índice em `name`, varre a tabela: {plan}");
        } else {
            assert!(plan.contains("Limit"), "o limite entra no plano: {plan}");
        }
    })
    .await;
}

#[tokio::test]
async fn explain_analyze_runs_the_query_and_reports_what_happened() {
    both("explain_analyze", |db| async move {
        people(&db).await;
        let query = || Author::query().filter(authors::name.contains("Souza")).order(authors::age.desc()).limit(5);
        let plan = query().explain_analyze(&db).await.unwrap();
        assert!(plan.contains("authors"), "o plano cita a tabela: {plan}");
        assert!(!plan.contains("Ana Souza"), "é o plano, não as linhas: {plan}");
        if db.dialect() == rors::record::Dialect::Sqlite {
            assert!(plan.contains("SCAN authors"), "{plan}");
            assert!(plan.contains("execução: 2 linhas em "), "conta as linhas da execução: {plan}");
        } else {
            assert!(plan.contains("actual"), "tempos e linhas reais de cada passo: {plan}");
            assert!(plan.contains("rows=2"), "as duas linhas que passaram: {plan}");
            assert!(plan.contains("Execution Time"), "{plan}");
        }
        // O `explain` simples não executa: não traz o que só a execução sabe.
        let plain = query().explain(&db).await.unwrap();
        assert!(!plain.contains("execução:") && !plain.contains("Execution Time"), "{plain}");
    })
    .await;
}

#[tokio::test]
async fn for_update_locks_rows_inside_a_transaction_and_skip_locked_skips_them() {
    both("for_update", |db| async move {
        people(&db).await;
        let names = |rows: Vec<Author>| rows.into_iter().map(|a| a.name).collect::<Vec<_>>();

        // No pool, a trava não duraria nada: erro, sem consultar.
        let err = Author::query().for_update().all(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-032]") && err.to_string().contains("begin"), "{err}");
        let err = Author::query().skip_locked().first(&db).await.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-032]"), "{err}");

        let mut tx = db.begin().await.unwrap();
        let ana = Author::query()
            .filter(authors::name.starts_with("Ana"))
            .for_update()
            .first(&mut tx)
            .await
            .unwrap()
            .expect("Ana existe");
        assert_eq!(ana.name, "Ana Souza");

        if db.dialect() == Dialect::Postgres {
            // Outra transação pula a linha travada em vez de esperar.
            let mut other = db.begin().await.unwrap();
            let free = Author::query().skip_locked().all(&mut other).await.unwrap();
            assert_eq!(names(free), ["Bia Lima", "Caio Souza", "100%_real"]);
            other.rollback().await.unwrap();
        }
        tx.commit().await.unwrap();

        let mut tx = db.begin().await.unwrap();
        let page = Author::query().order(authors::name.asc()).skip_locked().limit(2).all(&mut tx).await.unwrap();
        assert_eq!(names(page), ["100%_real", "Ana Souza"], "sem travas, nada é pulado");
        tx.commit().await.unwrap();
    })
    .await;
}

/// Soma 10 ao `score` de cada autor, dois por lote (ADR 0103).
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

static FAIL_SECOND_BATCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Marca a bio, um autor por lote; falha no segundo lote enquanto a flag estiver ligada.
async fn mark_bios(tx: &mut rors::record::Tx, after: Option<i64>) -> Result<rors::record::DataStep, DbError> {
    let Some(author) = Author::query()
        .filter(authors::id.gt(Id::new(after.unwrap_or(0))))
        .order(authors::id.asc())
        .first(&mut *tx)
        .await?
    else {
        return Ok(rors::record::DataStep::Done);
    };
    let bio = Some("migrada".to_owned());
    Author::query().filter(authors::id.eq(author.id)).update_all([authors::bio.set(bio)], &mut *tx).await?;
    if after.is_some() && FAIL_SECOND_BATCH.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(DbError::Url("falha simulada".into()));
    }
    Ok(rors::record::DataStep::Next(author.id.get()))
}

fn mark_bios_step(tx: &mut rors::record::Tx, after: Option<i64>) -> rors::__private::StepFuture<'_> {
    Box::pin(mark_bios(tx, after))
}

fn todo_step(_tx: &mut rors::record::Tx, _after: Option<i64>) -> rors::__private::StepFuture<'_> {
    Box::pin(async {
        Err(DbError::UnimplementedDataMigration {
            id: "20261208150000_todo".into(),
            file: "db/data_migrations/x.rs".into(),
        })
    })
}

fn stuck_step(_tx: &mut rors::record::Tx, after: Option<i64>) -> rors::__private::StepFuture<'_> {
    Box::pin(async move { Ok(rors::record::DataStep::Next(after.unwrap_or(7))) })
}

#[tokio::test]
async fn data_migrations_run_in_resumable_batches_exactly_once() {
    use rors::record::DataMigrator;
    both("data_migrations", |db| async move {
        people(&db).await;
        let scores = || async {
            Author::query()
                .order(authors::id.asc())
                .all(&db)
                .await
                .unwrap()
                .into_iter()
                .map(|a| a.score)
                .collect::<Vec<_>>()
        };

        // a registrada pela macro: 2 + 2 + o lote vazio que termina
        let migrator = DataMigrator::new(db.clone()).unwrap();
        let ran = migrator.run().await.unwrap();
        assert_eq!(
            ran.iter().map(|m| (m.name.as_str(), m.batches, m.done)).collect::<Vec<_>>(),
            [("score_authors", 3, true)]
        );
        assert_eq!(scores().await, [17.5, 19.0, 15.0, 11.0]);
        // terminada, não roda de novo
        assert!(migrator.run().await.unwrap().is_empty());
        assert_eq!(scores().await, [17.5, 19.0, 15.0, 11.0], "cada lote vale uma vez só");
        let status = migrator.status().await.unwrap();
        assert!(status.iter().all(|m| m.done && m.batches == 0), "{status:?}");

        // falha no segundo lote: só ele é desfeito, e a próxima execução retoma do cursor
        let def = rors::__private::DataMigrationDef {
            version: 20261208130000,
            name: "mark_bios",
            file: file!(),
            step: mark_bios_step,
        };
        let migrator = DataMigrator::with_data_migrations(db.clone(), [def]).unwrap();
        FAIL_SECOND_BATCH.store(true, std::sync::atomic::Ordering::SeqCst);
        let err = migrator.run().await.unwrap_err().to_string();
        let first = Author::query().order(authors::id.asc()).first(&db).await.unwrap().unwrap();
        assert!(err.starts_with("[RORS-DB-033]") && err.contains(&format!("cursor {}", first.id.get())), "{err}");
        let bios = || async { Author::query().filter(authors::bio.eq("migrada")).count(&db).await.unwrap() };
        assert_eq!(bios().await, 1, "o primeiro lote ficou; o segundo foi desfeito");
        let status = migrator.status().await.unwrap();
        assert_eq!(status.first().map(|m| (m.cursor, m.done)), Some((Some(first.id.get()), false)));
        FAIL_SECOND_BATCH.store(false, std::sync::atomic::Ordering::SeqCst);
        let ran = migrator.run().await.unwrap();
        assert_eq!(ran.first().map(|m| m.batches), Some(4), "3 autores restantes e o lote vazio");
        assert_eq!(bios().await, 4);

        // a gerada e ainda não escrita: o erro dela, sem embrulho, e nada gravado
        let def =
            rors::__private::DataMigrationDef { version: 20261208150000, name: "todo", file: file!(), step: todo_step };
        let err = DataMigrator::with_data_migrations(db.clone(), [def]).unwrap().run().await.unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-035]") && !err.contains("RORS-DB-033"), "{err}");

        // cursor que não avança: erro em vez de laço infinito
        let def = rors::__private::DataMigrationDef {
            version: 20261208140000,
            name: "stuck",
            file: file!(),
            step: stuck_step,
        };
        let err = DataMigrator::with_data_migrations(db.clone(), [def]).unwrap().run().await.unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-034]") && err.contains("Next(7)"), "{err}");
    })
    .await;
}

/// Marca a bio de todos os autores num lote só.
#[cfg(feature = "postgres")]
fn mark_all_step(tx: &mut rors::record::Tx, after: Option<i64>) -> rors::__private::StepFuture<'_> {
    Box::pin(async move {
        if after.is_some() {
            return Ok(rors::record::DataStep::Done);
        }
        let bio = Some("migrada".to_owned());
        Author::query().update_all_rows([authors::bio.set(bio)], &mut *tx).await?;
        Ok(rors::record::DataStep::Next(1))
    })
}

/// ADR 0341: no PostgreSQL, um lote que espera um lock além de `with_lock_timeout` desiste com
/// `RORS-DB-041`, só ele é desfeito, e a próxima execução retoma do mesmo cursor. Sem o prazo,
/// o lote esperaria a transação da aplicação para sempre.
#[cfg(feature = "postgres")]
#[tokio::test]
async fn a_data_migration_batch_waiting_for_a_lock_gives_up_after_the_lock_timeout() {
    use rors::record::DataMigrator;
    let Some(pg) = postgres("data_lock_timeout").await else {
        eprintln!("PostgreSQL pulado em `data_lock_timeout`: defina RORS_TEST_POSTGRES_URL para rodar");
        return;
    };
    let db = pg.db.clone();
    Migrator::with_migrations(db.clone(), [SCHEMA]).unwrap().migrate().await.unwrap();
    people(&db).await;
    let def = rors::__private::DataMigrationDef {
        version: 20261211100000,
        name: "mark_all",
        file: file!(),
        step: mark_all_step,
    };
    let migrator = DataMigrator::with_data_migrations(db.clone(), [def])
        .unwrap()
        .with_lock_timeout(std::time::Duration::from_millis(300));

    // Uma transação da aplicação segura a linha de um autor que o lote quer alterar.
    let mut holder = db.as_postgres().unwrap().begin().await.unwrap();
    rors::record::sqlx::query("SELECT id FROM authors ORDER BY id LIMIT 1 FOR UPDATE")
        .execute(&mut *holder)
        .await
        .unwrap();
    let started = std::time::Instant::now();
    let result = migrator.run().await;
    let elapsed = started.elapsed();
    // Solta a linha antes de conferir: uma asserção que falhe não deixa o lock preso.
    holder.rollback().await.unwrap();
    let err = result.unwrap_err().to_string();
    assert!(
        err.starts_with("[RORS-DB-041]")
            && err.contains("mark_all")
            && err.contains("cursor inicial")
            && err.contains("300ms"),
        "{err}"
    );
    assert!(elapsed < std::time::Duration::from_secs(5), "desistiu no prazo: {elapsed:?}");
    let bios = || async { Author::query().filter(authors::bio.eq("migrada")).count(&db).await.unwrap() };
    assert_eq!(bios().await, 0, "o lote foi desfeito");
    let status = migrator.status().await.unwrap();
    assert_eq!(status.first().map(|m| (m.cursor, m.done)), Some((None, false)));

    // Livre a linha, a mesma migration retoma e termina.
    let ran = migrator.run().await.unwrap();
    assert_eq!(ran.first().map(|m| (m.batches, m.done)), Some((2, true)));
    assert_eq!(bios().await, 4);
    db.close().await;
}

#[tokio::test]
async fn optional_and_typed_columns_accept_their_inner_values() {
    both("typed", |db| async move {
        let a = Author::create(ana(), &db).await.unwrap();
        let now = Timestamp::now();
        let day = Date::from_ymd(2026, 12, 5).unwrap();
        let full = NewSample {
            flag: Some(true),
            small: Some(1),
            big: Some(2),
            ratio: Some(0.5),
            label: Some("rótulo".into()),
            at: Some(now),
            day: Some(day),
            author_id: Some(a.id),
        };
        let s = Sample::create(full, &db).await.unwrap();
        let empty = NewSample {
            flag: None,
            small: None,
            big: None,
            ratio: None,
            label: None,
            at: None,
            day: None,
            author_id: None,
        };
        let e = Sample::create(empty, &db).await.unwrap();

        let q = Sample::query()
            .filter(samples::flag.eq(true))
            .filter(samples::small.eq(1))
            .filter(samples::big.ge(2))
            .filter(samples::ratio.lt(1.0))
            .filter(samples::label.eq("rótulo"))
            .filter(samples::at.le(now))
            .filter(samples::day.eq(day))
            .filter(samples::author_id.eq(a.id));
        assert_eq!(q.all(&db).await.unwrap(), vec![s.clone()]);
        assert_eq!(Sample::query().filter(samples::id.eq(e.id)).first(&db).await.unwrap(), Some(e.clone()));
        assert_eq!(Sample::query().filter(samples::author_id.is_null()).all(&db).await.unwrap(), vec![e.clone()]);
        let ids = Sample::query().filter(samples::id.eq_any([s.id])).all(&db).await.unwrap();
        assert_eq!(ids, vec![s.clone()]);
        // referências também servem: `eq(&valor)` e `eq_any(&lista)`
        let wanted = vec![s.id, e.id];
        assert_eq!(Sample::query().filter(samples::id.eq_any(&wanted)).count(&db).await.unwrap(), 2);
        #[expect(
            clippy::needless_borrows_for_generic_args,
            reason = "o teste cobre justamente o operando por referência"
        )]
        let by_ref = Sample::query().filter(samples::small.eq(&1));
        assert_eq!(by_ref.first(&db).await.unwrap(), Some(s));
    })
    .await;
}

#[tokio::test]
async fn huge_in_lists_are_errors_not_panics() {
    both("huge_in", |db| async move {
        let ids: Vec<AuthorId> = (1..=70_000).map(Id::new).collect();
        let result = Author::query().filter(authors::id.eq_any(ids)).all(&db).await;
        let err = result.unwrap_err();
        assert!(err.to_string().starts_with("[RORS-DB-015]"), "{err}");
    })
    .await;
}

#[test]
fn columns_know_their_names() {
    assert_eq!(authors::email.name(), "email");
    assert_eq!(posts::author_id.name(), "author_id");
    let debug = format!("{:?}", authors::name.eq("Ana"));
    assert!(!debug.contains("Ana"), "o Debug de uma expressão não mostra valores: {debug}");
}

#[tokio::test]
async fn timestamps_compare_chronologically_in_both_dialects() {
    both("ts_order", |db| async move {
        // Sem precisão fixa, o SQLite compara texto: "…:00Z" > "…:00.5Z" (`Z` > `.`).
        let whole: Timestamp = "2026-12-05T12:00:00Z".parse().unwrap();
        let half = whole.checked_add(Duration::from_millis(500)).unwrap();
        let next = whole.checked_add(Duration::from_secs(1)).unwrap();
        let mut ids = Vec::new();
        for at in [whole, half, next] {
            let form = NewSample {
                flag: None,
                small: None,
                big: None,
                ratio: None,
                label: None,
                at: Some(at),
                day: None,
                author_id: None,
            };
            ids.push(Sample::create(form, &db).await.unwrap().id);
        }
        let after = Sample::query().filter(samples::at.gt(whole)).all(&db).await.unwrap();
        assert_eq!(after.iter().map(|s| s.id).collect::<Vec<_>>(), ids[1..]);
        let latest = Sample::query().order(samples::at.desc()).first(&db).await.unwrap().unwrap();
        assert_eq!(latest.at, Some(next));
        assert_eq!(Sample::find(ids[1], &db).await.unwrap().at, Some(half), "ida e volta sem perder precisão");
    })
    .await;
}

/// SQL à mão, no dialeto do banco de teste.
async fn raw(db: &Db, sql: &'static str) {
    use rors::record::sqlx::raw_sql;
    if let Some(pool) = db.as_sqlite() {
        raw_sql(sql).execute(pool).await.unwrap();
        return;
    }
    #[cfg(feature = "postgres")]
    if let Some(pool) = db.as_postgres() {
        raw_sql(sql).execute(pool).await.unwrap();
        return;
    }
    panic!("dialeto sem suporte neste teste");
}

/// Conta linhas com SQL à mão, no dialeto do banco de teste.
async fn count_rows(db: &Db, sql: &'static str) -> i64 {
    use rors::record::sqlx::query_scalar;
    if let Some(pool) = db.as_sqlite() {
        return query_scalar(sql).fetch_one(pool).await.unwrap();
    }
    #[cfg(feature = "postgres")]
    if let Some(pool) = db.as_postgres() {
        return query_scalar(sql).fetch_one(pool).await.unwrap();
    }
    panic!("dialeto sem suporte neste teste");
}

#[tokio::test]
async fn rows_filled_by_the_column_default_compare_like_framework_rows() {
    both("ts_default", |db| async move {
        // `created_at` vem do DEFAULT da coluna (`t.timestamps()`), não do framework
        let before = Timestamp::now().checked_sub(Duration::from_secs(60)).unwrap();
        raw(&db, "INSERT INTO authors (name, email, score, active) VALUES ('Raw', 'raw@exemplo.com', 1.0, TRUE)").await;
        let raw_row = Author::find_by(authors::email.eq("raw@exemplo.com"), &db).await.unwrap();
        assert!(raw_row.created_at > before, "{:?}", raw_row.created_at);
        assert_eq!(Author::query().filter(authors::created_at.gt(before)).count(&db).await.unwrap(), 1);
        assert_eq!(Author::query().filter(authors::created_at.lt(before)).count(&db).await.unwrap(), 0);
    })
    .await;
}

// ---------------------------------------------------------------------------------------------
// Associações (M2.4, ADR 0006)
// ---------------------------------------------------------------------------------------------

async fn post(db: &Db, author: &Author, title: &str) -> Post {
    Post::create(NewPost { author_id: author.id, title: title.into() }, db).await.unwrap()
}

fn sample_of(author: Option<AuthorId>) -> NewSample {
    NewSample { flag: None, small: None, big: None, ratio: None, label: None, at: None, day: None, author_id: author }
}

fn titles(posts: &[Post]) -> Vec<&str> {
    posts.iter().map(|p| p.title.as_str()).collect()
}

#[tokio::test]
async fn belongs_to_and_has_many_navigate_both_ways() {
    both("assoc_nav", |db| async move {
        let people = people(&db).await;
        let (ana, bia) = (&people[0], &people[1]);
        let first = post(&db, ana, "Primeiro").await;
        post(&db, bia, "Da Bia").await;
        post(&db, ana, "Segundo").await;

        assert_eq!(&first.author(&db).await.unwrap(), ana);
        // `has_many` é uma consulta: aceita filtro, ordem e contagem
        assert_eq!(titles(&ana.posts().all(&db).await.unwrap()), ["Primeiro", "Segundo"]);
        let latest = ana.posts().order(posts::title.desc()).first(&db).await.unwrap().unwrap();
        assert_eq!(latest.title, "Segundo");
        assert_eq!(ana.posts().filter(posts::title.contains("Seg")).count(&db).await.unwrap(), 1);
        assert!(people[2].posts().all(&db).await.unwrap().is_empty());

        // dentro de uma transação, com o mesmo executor
        let mut tx = db.begin().await.unwrap();
        assert_eq!(first.author(&mut tx).await.unwrap().name, "Ana Souza");
        assert_eq!(bia.posts().count(&mut tx).await.unwrap(), 1);
        tx.rollback().await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn optional_belongs_to_and_has_one_return_options() {
    both("assoc_opt", |db| async move {
        let people = people(&db).await;
        let orphan = Sample::create(sample_of(None), &db).await.unwrap();
        let owned = Sample::create(sample_of(Some(people[0].id)), &db).await.unwrap();
        Sample::create(sample_of(Some(people[0].id)), &db).await.unwrap();

        assert_eq!(orphan.author(&db).await.unwrap(), None);
        assert_eq!(owned.author(&db).await.unwrap(), Some(people[0].clone()));
        // `has_one` com mais de uma linha: a primeira em ordem de `id`
        assert_eq!(people[0].sample(&db).await.unwrap(), Some(owned));
        assert_eq!(people[1].sample(&db).await.unwrap(), None);
    })
    .await;
}

#[tokio::test]
async fn join_load_brings_the_belongs_to_target_in_the_same_select() {
    both("join_load", |db| async move {
        let people = people(&db).await;
        let (ana, bia) = (&people[0], &people[1]);
        for (who, title) in [(ana, "A1"), (bia, "B1"), (ana, "A2")] {
            post(&db, who, title).await;
        }

        // filtro e ordem só da consulta principal, mesmo com `id` dos dois lados
        let rows = Post::query()
            .filter(posts::id.gt(Id::new(0)))
            .order(posts::title.desc())
            .join_load(posts::author)
            .all(&db)
            .await
            .unwrap();
        let shape: Vec<(&str, &str)> = rows.iter().map(|r| (r.title.as_str(), r.loaded().name.as_str())).collect();
        assert_eq!(shape, [("B1", "Bia Lima"), ("A2", "Ana Souza"), ("A1", "Ana Souza")]);
        assert_eq!(rows[0].loaded(), bia, "o alvo inteiro, com os tipos de cada coluna");
        assert_eq!(rows[0].record().author_id, bia.id);

        // limites, `first` e `paginate` limitam os Records da consulta principal
        let first = Post::query().order(posts::title.asc()).join_load(posts::author).first(&db).await.unwrap();
        assert_eq!(first.map(|r| (r.title.clone(), r.loaded().id)), Some(("A1".into(), ana.id)));
        let page = Post::query().order(posts::title.asc()).join_load(posts::author).paginate(2, 2, &db).await.unwrap();
        assert_eq!((page.total, page.items.len(), page.items[0].title.as_str()), (3, 1, "B1"));

        // chave opcional: `None` sem alvo
        let orphan = Sample::create(sample_of(None), &db).await.unwrap();
        Sample::create(sample_of(Some(ana.id)), &db).await.unwrap();
        let rows = Sample::query().join_load(samples::author).all(&db).await.unwrap();
        let loaded: Vec<Option<AuthorId>> = rows.iter().map(|r| r.loaded().as_ref().map(|a| a.id)).collect();
        assert_eq!(loaded, [None, Some(ana.id)]);
        assert_eq!(rows[0].record(), &orphan);

        // autorreferência: a mesma tabela dos dois lados do JOIN
        let root = Node::create(NewNode { name: "raiz".into(), parent_id: None }, &db).await.unwrap();
        Node::create(NewNode { name: "folha".into(), parent_id: Some(root.id) }, &db).await.unwrap();
        let rows = Node::query().join_load(nodes::parent).all(&db).await.unwrap();
        let tree: Vec<(&str, Option<&str>)> =
            rows.iter().map(|r| (r.name.as_str(), r.loaded().as_ref().map(|p| p.name.as_str()))).collect();
        assert_eq!(tree, [("raiz", None), ("folha", Some("raiz"))]);

        // com trava: só numa transação, e a trava fica nas linhas da consulta principal
        let err = Post::query().for_update().join_load(posts::author).all(&db).await.unwrap_err();
        assert!(matches!(err, DbError::LockOutsideTransaction { .. }), "{err}");
        let mut tx = db.begin().await.unwrap();
        assert_eq!(Post::query().for_update().join_load(posts::author).all(&mut tx).await.unwrap().len(), 3);
        tx.commit().await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn join_load_brings_the_has_one_target_with_its_order_and_scope() {
    both("join_load_has_one", |db| async move {
        let people = people(&db).await;
        let (ana, bia, caio) = (&people[0], &people[1], &people[2]);
        for (who, title) in [(ana, "A1"), (ana, "Rascunho X"), (bia, "Rascunho Y"), (ana, "Rascunho Z"), (ana, "A2")] {
            post(&db, who, title).await;
        }

        // `order = "id desc"`: a linha mais nova de cada autor; sem linha, `None`
        let rows = Author::query()
            .filter(authors::name.ne("100%_real"))
            .order(authors::name.asc())
            .join_load(authors::latest_post)
            .all(&db)
            .await
            .unwrap();
        let shape: Vec<(&str, Option<&str>)> =
            rows.iter().map(|r| (r.name.as_str(), r.loaded().as_ref().map(|p| p.title.as_str()))).collect();
        assert_eq!(shape, [("Ana Souza", Some("A2")), ("Bia Lima", Some("Rascunho Y")), ("Caio Souza", None)]);

        // `scope = "drafts"`: o filtro da associação tem parâmetro próprio, depois dos da
        // consulta principal; a primeira em ordem de `id`
        let rows = Author::query()
            .filter(authors::email.contains("@exemplo.com"))
            .filter(authors::id.ne(caio.id))
            .join_load(authors::first_draft)
            .all(&db)
            .await
            .unwrap();
        let shape: Vec<(&str, Option<&str>)> =
            rows.iter().map(|r| (r.name.as_str(), r.loaded().as_ref().map(|p| p.title.as_str()))).collect();
        assert_eq!(shape, [("Ana Souza", Some("Rascunho X")), ("Bia Lima", Some("Rascunho Y")), ("100%_real", None)]);
        assert_eq!(rows[0].loaded().as_ref().map(|p| p.author_id), Some(ana.id));

        // `first` e `paginate` limitam os Records, uma linha de cada
        let first = Author::query().join_load(authors::latest_post).first(&db).await.unwrap().unwrap();
        assert_eq!((first.id, first.loaded().as_ref().map(|p| p.title.as_str())), (ana.id, Some("A2")));
        let page = Author::query().join_load(authors::first_draft).paginate(1, 2, &db).await.unwrap();
        assert_eq!((page.total, page.items.len()), (4, 2));
    })
    .await;
}

#[tokio::test]
async fn join_load_combines_with_with_for_the_same_records() {
    both("join_load_with", |db| async move {
        let people = people(&db).await;
        let (ana, bia) = (&people[0], &people[1]);
        for (who, title) in [(ana, "A1"), (ana, "Rascunho X"), (bia, "B1"), (ana, "Rascunho Z")] {
            post(&db, who, title).await;
        }
        Sample::create(sample_of(Some(bia.id)), &db).await.unwrap();

        // o join traz a linha mais nova; o `with` carrega o resto para os mesmos Records
        let rows = Author::query()
            .filter(authors::id.eq_any([ana.id, bia.id]))
            .order(authors::name.asc())
            .join_load(authors::latest_post)
            .with((authors::drafts, authors::sample))
            .all(&db)
            .await
            .unwrap();
        let shape: Vec<(&str, Option<&str>, Vec<&str>, bool)> = rows
            .iter()
            .map(|r| {
                let (latest, (drafts, sample)) = r.loaded();
                (r.name.as_str(), latest.as_ref().map(|p| p.title.as_str()), titles(drafts), sample.is_some())
            })
            .collect();
        assert_eq!(
            shape,
            [
                ("Ana Souza", Some("Rascunho Z"), vec!["Rascunho Z", "Rascunho X"], false),
                ("Bia Lima", Some("B1"), vec![], true)
            ]
        );

        // `first` e `paginate` limitam os Records antes do `with`
        let first = Author::query().join_load(authors::latest_post).with(authors::posts).first(&db).await.unwrap();
        let (record, (latest, posts)) = first.unwrap().into_parts();
        assert_eq!((record.id, latest.map(|p| p.title), posts.len()), (ana.id, Some("Rascunho Z".into()), 3));
        let page =
            Author::query().join_load(authors::latest_post).with(authors::posts).paginate(2, 3, &db).await.unwrap();
        assert_eq!((page.total, page.items.len()), (4, 1));
        assert!(page.items[0].loaded().1.is_empty());
        let none = Author::query()
            .filter(authors::id.lt(Id::new(0)))
            .join_load(authors::latest_post)
            .with(authors::posts)
            .all(&db)
            .await
            .unwrap();
        assert!(none.is_empty());
    })
    .await;
}

#[tokio::test]
async fn with_loads_associations_for_the_whole_list() {
    both("assoc_with", |db| async move {
        let people = people(&db).await;
        let (ana, bia) = (&people[0], &people[1]);
        for (who, title) in [(ana, "A1"), (bia, "B1"), (ana, "A2")] {
            post(&db, who, title).await;
        }
        let owned = Sample::create(sample_of(Some(bia.id)), &db).await.unwrap();
        Sample::create(sample_of(None), &db).await.unwrap();

        // belongs_to obrigatório: cada post com o seu autor
        let rows = Post::query().order(posts::title.asc()).with(posts::author).all(&db).await.unwrap();
        let pairs: Vec<(&str, &str)> = rows.iter().map(|r| (r.title.as_str(), r.loaded().name.as_str())).collect();
        assert_eq!(pairs, [("A1", "Ana Souza"), ("A2", "Ana Souza"), ("B1", "Bia Lima")]);

        // belongs_to opcional
        let rows = Sample::query().with(samples::author).all(&db).await.unwrap();
        let loaded: Vec<Option<&str>> = rows.iter().map(|r| r.loaded().as_ref().map(|a| a.name.as_str())).collect();
        assert_eq!(loaded, [Some("Bia Lima"), None]);

        // várias associações numa tupla; quem não tem nada recebe vazio e None
        let rows = Author::query().with((authors::posts, authors::sample)).all(&db).await.unwrap();
        assert_eq!(rows.len(), people.len());
        let (record, (posts, sample)) = rows[0].clone().into_parts();
        assert_eq!((&record, titles(&posts), sample), (ana, vec!["A1", "A2"], None));
        assert_eq!((titles(&rows[1].loaded().0), rows[1].loaded().1.as_ref()), (vec!["B1"], Some(&owned)));
        assert!(rows[2].loaded().0.is_empty() && rows[2].loaded().1.is_none());

        // first e paginate também carregam
        let one = Author::query().filter(authors::name.eq("Bia Lima")).with(authors::posts).first(&db).await.unwrap();
        assert_eq!(titles(one.unwrap().loaded()), ["B1"]);
        let page = Author::query().with(authors::posts).paginate(1, 2, &db).await.unwrap();
        assert_eq!((page.total, page.items.len(), titles(page.items[0].loaded())), (4, 2, vec!["A1", "A2"]));
        let nobody = || Author::query().filter(authors::id.eq(Id::new(0))).with(authors::posts);
        assert!(nobody().all(&db).await.unwrap().is_empty());
        assert!(nobody().first(&db).await.unwrap().is_none());

        // offset e limit continuam valendo, e o carregado fica alinhado ao Record certo
        let by_name = || Author::query().order(authors::name.asc());
        let second = by_name().offset(1).with(authors::posts).first(&db).await.unwrap().unwrap();
        assert_eq!((second.name.as_str(), titles(second.loaded())), ("Ana Souza", vec!["A1", "A2"]));
        let window = by_name().limit(2).offset(1).with(authors::posts).all(&db).await.unwrap();
        let shape: Vec<(&str, usize)> = window.iter().map(|r| (r.name.as_str(), r.loaded().len())).collect();
        assert_eq!(shape, [("Ana Souza", 2), ("Bia Lima", 1)]);

        // numa transação
        let mut tx = db.begin().await.unwrap();
        assert_eq!(Post::query().with(posts::author).all(&mut tx).await.unwrap().len(), 3);
        tx.rollback().await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn queries_filter_by_their_associations() {
    both("assoc_filter", |db| async move {
        let people = people(&db).await;
        let (ana, bia) = (&people[0], &people[1]);
        post(&db, ana, "Rust na prática").await;
        post(&db, bia, "Receitas").await;
        // uma linha com a chave NULL: `NOT IN` não pode zerar o resultado
        Sample::create(sample_of(None), &db).await.unwrap();
        Sample::create(sample_of(Some(ana.id)), &db).await.unwrap();

        let by_ana = Post::query().filter(posts::author.has(authors::name.eq("Ana Souza"))).all(&db).await.unwrap();
        assert_eq!(titles(&by_ana), ["Rust na prática"]);
        let writers = Author::query().filter(authors::posts.has(posts::title.contains("Rust"))).all(&db).await.unwrap();
        assert_eq!(names(&writers), ["Ana Souza"]);
        let with_posts = Author::query().filter(authors::posts.exists()).count(&db).await.unwrap();
        assert_eq!(with_posts, 2);
        let without_sample = Author::query().filter(authors::sample.exists().not()).all(&db).await.unwrap();
        assert_eq!(names(&without_sample), ["Bia Lima", "Caio Souza", "100%_real"]);
        let owned = Sample::query().filter(samples::author.has(authors::active.eq(true))).count(&db).await.unwrap();
        assert_eq!(owned, 1);
        let unowned = Sample::query().filter(samples::author.exists().not()).count(&db).await.unwrap();
        assert_eq!(unowned, 1, "a amostra de chave nula");
        // subconsulta dentro de subconsulta: autores com posts de quem se chama Ana
        let nested = authors::posts.has(posts::author.has(authors::name.starts_with("Ana")));
        assert_eq!(names(&Author::query().filter(nested).all(&db).await.unwrap()), ["Ana Souza"]);
        // combinada com outras condições e com `with`
        let rows = Author::query()
            .filter(authors::posts.exists().and(authors::active.eq(false)))
            .with(authors::posts)
            .all(&db)
            .await
            .unwrap();
        assert_eq!((rows.len(), titles(rows[0].loaded())), (1, vec!["Receitas"]));
    })
    .await;
}

#[tokio::test]
async fn then_loads_the_associations_of_the_loaded_records() {
    both("assoc_then", |db| async move {
        let node = |name: &str, parent: Option<NodeId>| NewNode { name: name.into(), parent_id: parent };
        let root = Node::create(node("raiz", None), &db).await.unwrap();
        let a = Node::create(node("a", Some(root.id)), &db).await.unwrap();
        let b = Node::create(node("b", Some(root.id)), &db).await.unwrap();
        Node::create(node("a1", Some(a.id)), &db).await.unwrap();
        Node::create(node("a2", Some(a.id)), &db).await.unwrap();
        Node::create(node("b1", Some(b.id)), &db).await.unwrap();

        // has_many → has_many: netos, agrupados por filho
        let rows = Node::query()
            .filter(nodes::parent_id.is_null())
            .with(nodes::children.then(nodes::children))
            .all(&db)
            .await
            .unwrap();
        let tree: Vec<(&str, Vec<&str>)> = rows[0]
            .loaded()
            .iter()
            .map(|child| (child.name.as_str(), child.loaded().iter().map(|g| g.name.as_str()).collect()))
            .collect();
        assert_eq!(tree, [("a", vec!["a1", "a2"]), ("b", vec!["b1"])]);

        // belongs_to opcional → belongs_to opcional: avó, com `None` no meio do caminho
        let rows =
            Node::query().order(nodes::name.asc()).with(nodes::parent.then(nodes::parent)).all(&db).await.unwrap();
        let grand: Vec<(&str, Option<&str>)> = rows
            .iter()
            .map(|r| {
                let grandparent = r.loaded().as_ref().and_then(|p| p.loaded().as_ref()).map(|g| g.name.as_str());
                (r.name.as_str(), grandparent)
            })
            .collect();
        assert_eq!(
            grand,
            [
                ("a", None),
                ("a1", Some("raiz")),
                ("a2", Some("raiz")),
                ("b", None),
                ("b1", Some("raiz")),
                ("raiz", None)
            ]
        );

        // belongs_to obrigatório → has_many, e uma tupla no segundo nível
        let ana = Author::create(ana(), &db).await.unwrap();
        for title in ["p1", "p2"] {
            Post::create(NewPost { author_id: ana.id, title: title.into() }, &db).await.unwrap();
        }
        let posts = Post::query()
            .order(posts::title.asc())
            .with(posts::author.then((authors::posts, authors::sample)))
            .all(&db)
            .await
            .unwrap();
        assert_eq!(posts.len(), 2);
        for post in &posts {
            let author = post.loaded();
            assert_eq!(author.name, "Ana Souza");
            let (their_posts, sample) = author.loaded();
            assert_eq!(their_posts.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["p1", "p2"]);
            assert!(sample.is_none());
        }
    })
    .await;
}

#[tokio::test]
async fn self_references_use_explicit_names_and_keys() {
    both("assoc_tree", |db| async move {
        let node = |name: &str, parent: Option<NodeId>| NewNode { name: name.into(), parent_id: parent };
        let root = Node::create(node("raiz", None), &db).await.unwrap();
        let a = Node::create(node("a", Some(root.id)), &db).await.unwrap();
        Node::create(node("b", Some(root.id)), &db).await.unwrap();
        Node::create(node("a1", Some(a.id)), &db).await.unwrap();

        assert_eq!(root.parent(&db).await.unwrap(), None);
        assert_eq!(a.parent(&db).await.unwrap(), Some(root.clone()));
        let children: Vec<String> = root.children().all(&db).await.unwrap().into_iter().map(|n| n.name).collect();
        assert_eq!(children, ["a", "b"]);

        let rows = Node::query().with((nodes::parent, nodes::children)).all(&db).await.unwrap();
        let shape: Vec<(&str, Option<&str>, usize)> = rows
            .iter()
            .map(|r| (r.name.as_str(), r.loaded().0.as_ref().map(|p| p.name.as_str()), r.loaded().1.len()))
            .collect();
        assert_eq!(shape, [("raiz", None, 2), ("a", Some("raiz"), 1), ("b", Some("raiz"), 0), ("a1", Some("a"), 0)]);
        let leaves = Node::query().filter(nodes::children.exists().not()).count(&db).await.unwrap();
        assert_eq!(leaves, 2);
        // `belongs_to` negado inclui as chaves nulas: a raiz não tem mãe
        let orphans = Node::query().filter(nodes::parent.exists().not()).all(&db).await.unwrap();
        assert_eq!(orphans, std::slice::from_ref(&root));
        let not_under_root = Node::query().filter(nodes::parent.has(nodes::name.eq("raiz")).not()).count(&db).await;
        assert_eq!(not_under_root.unwrap(), 2, "a raiz (chave nula) e a1");

        // tuplas de 3 e 4 associações, na ordem do `with`
        let row = Node::query()
            .filter(nodes::name.eq("a"))
            .with((nodes::parent, nodes::children, nodes::parent))
            .first(&db)
            .await
            .unwrap()
            .unwrap();
        let (parent, children, again) = row.loaded();
        assert_eq!((parent, children.len(), again), (&Some(root.clone()), 1, &Some(root.clone())));
        let rows = Node::query().with((nodes::children, nodes::parent, nodes::children, nodes::parent)).all(&db).await;
        let (children, parent, more, again) = rows.unwrap()[1].loaded().clone();
        assert_eq!((children.len(), parent.as_ref(), more.len(), again.as_ref()), (1, Some(&root), 1, Some(&root)));
    })
    .await;
}

#[test]
fn associations_know_their_names_and_keys() {
    assert_eq!((posts::author.name(), posts::author.foreign_key()), ("author", "author_id"));
    assert_eq!((authors::posts.name(), authors::posts.foreign_key()), ("posts", "author_id"));
    assert_eq!((authors::sample.name(), authors::sample.foreign_key()), ("sample", "author_id"));
    assert_eq!((nodes::children.name(), nodes::children.foreign_key()), ("children", "parent_id"));
}

#[tokio::test]
async fn with_loads_lists_larger_than_one_block_of_keys() {
    both("assoc_blocks", |db| async move {
        // 10 050 autores: as chaves passam de um bloco (10 000) no carregamento antecipado
        raw(
            &db,
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 10050) \
             INSERT INTO authors (name, email, score, active) \
             SELECT 'A' || i, 'a' || i || '@exemplo.com', 1.0, TRUE FROM n",
        )
        .await;
        raw(
            &db,
            "INSERT INTO posts (author_id, title) SELECT id, 'P' || name FROM authors WHERE name IN ('A1', 'A10001', 'A10050')",
        )
        .await;

        let rows = Author::query().with(authors::posts).all(&db).await.unwrap();
        assert_eq!(rows.len(), 10_050);
        let mut loaded = Vec::new();
        for row in &rows {
            assert!(row.loaded().iter().all(|p| p.author_id == row.id), "post de outro autor em {}", row.name);
            loaded.extend(row.loaded().iter().map(|p| (row.name.clone(), p.title.clone())));
        }
        let expected = [("A1", "PA1"), ("A10001", "PA10001"), ("A10050", "PA10050")];
        assert_eq!(loaded, expected.map(|(a, p)| (a.to_owned(), p.to_owned())));

        let posts = Post::query().filter(posts::title.starts_with("PA")).with(posts::author).all(&db).await.unwrap();
        let pairs: Vec<(&str, &str)> = posts.iter().map(|p| (p.loaded().name.as_str(), p.title.as_str())).collect();
        assert_eq!(pairs, expected);
    })
    .await;
}

// ---------------------------------------------------------------------------------------------
// `Idempotency-Key` no banco (ADR 0202): o mesmo SQL nos dois dialetos
// ---------------------------------------------------------------------------------------------

fn idempotency_schema(m: &mut Migration) {
    rors::idempotency::create_idempotency_table(m);
}

#[tokio::test]
async fn the_idempotency_store_claims_once_and_replays_in_both_dialects() {
    use rors::idempotency::{Claim, DbIdempotencyStore, IdempotencyStore, StoredResponse};
    both("idempotency", |db| async move {
        let def =
            MigrationDef { version: 20261209120000, name: "idempotency", file: file!(), define: idempotency_schema };
        Migrator::with_migrations(db.clone(), [SCHEMA, def]).unwrap().migrate().await.unwrap();
        let store = DbIdempotencyStore::new(db.clone());
        let lease = Duration::from_secs(60);
        let response = StoredResponse {
            status: 201,
            headers: vec![("content-type".into(), b"application/json".to_vec()), ("x-bytes".into(), vec![0xff])],
            body: vec![0, 159, 146, 150, 255],
        };
        assert_eq!(store.claim("s", "r", lease).await.unwrap(), Claim::Claimed);
        assert_eq!(store.claim("s", "r", lease).await.unwrap(), Claim::Running);
        assert_eq!(store.claim("s", "x", lease).await.unwrap(), Claim::Mismatch);
        store.complete("s", &response, lease).await.unwrap();
        assert_eq!(store.claim("s", "r", lease).await.unwrap(), Claim::Done(response.clone()));
        store.release("s").await.unwrap();
        assert_eq!(store.claim("s", "r", lease).await.unwrap(), Claim::Done(response));

        assert_eq!(store.claim("t", "r", Duration::ZERO).await.unwrap(), Claim::Claimed);
        assert_eq!(store.claim("t", "r", lease).await.unwrap(), Claim::Claimed, "reserva vencida não trava");
        store.release("t").await.unwrap();
        assert_eq!(store.claim("t", "r", lease).await.unwrap(), Claim::Claimed, "reserva liberada");
    })
    .await;
}

// ---------------------------------------------------------------------------------------------
// Ids das entregas de webhook no banco (ADR 0362): o mesmo SQL nos dois dialetos
// ---------------------------------------------------------------------------------------------

fn webhook_deliveries_schema(m: &mut Migration) {
    rors::webhook::create_webhook_deliveries_table(m);
}

#[tokio::test]
async fn webhook_deliveries_are_first_once_per_source_until_they_expire_in_both_dialects() {
    use rors::webhook::{DbWebhookDeliveries, WebhookDeliveries};
    both("webhook_deliveries", |db| async move {
        let def = MigrationDef {
            version: 20261211150000,
            name: "webhook_deliveries",
            file: file!(),
            define: webhook_deliveries_schema,
        };
        Migrator::with_migrations(db.clone(), [SCHEMA, def]).unwrap().migrate().await.unwrap();
        let store = DbWebhookDeliveries::new(db.clone());
        let keep = Duration::from_secs(60);
        assert!(store.first("payments", "evt_1", keep).await.unwrap(), "primeira entrega");
        assert!(!store.first("payments", "evt_1", keep).await.unwrap(), "nova tentativa");
        assert!(store.first("payments", "evt_2", keep).await.unwrap(), "outro evento");
        assert!(store.first("shipping", "evt_1", keep).await.unwrap(), "o mesmo id em outra fonte");

        // Um id vencido volta a ser novo, e o prazo novo vale.
        assert!(store.first("payments", "evt_old", Duration::ZERO).await.unwrap());
        assert!(store.first("payments", "evt_old", keep).await.unwrap(), "vencido");
        assert!(!store.first("payments", "evt_old", keep).await.unwrap());

        // Entre duas chamadas simultâneas com o mesmo id, só uma é a primeira.
        let (a, b) = tokio::join!(store.first("payments", "evt_race", keep), store.first("payments", "evt_race", keep));
        assert!(a.unwrap() ^ b.unwrap(), "exatamente uma é a primeira");

        assert!(store.first("payments", "evt_gone", Duration::ZERO).await.unwrap());
        // A purga que a primeira chamada disparou em segundo plano pode já ter levado o vencido:
        // por isso a conta é das linhas que ficam, não do número que esta purga devolve.
        assert!(store.purge_expired().await.unwrap() <= 1, "só o vencido sai");
        assert_eq!(count_rows(&db, "SELECT COUNT(*) FROM rors_webhook_deliveries").await, 5, "os vigentes ficam");
    })
    .await;
}
