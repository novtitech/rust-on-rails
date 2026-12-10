//! DSL de migrations: descreve mudanças de schema em Rust, independente do dialeto.

use std::fmt;

use super::lint::Lint;
use crate::db::Dialect;

/// Mudanças de schema de uma migration, descritas por uma função `fn(&mut Migration)`.
///
/// A mesma descrição serve para aplicar (`db migrate`) e para desfazer (`db rollback`): cada
/// operação reversível sabe a sua inversa. Operações destrutivas (`drop_table`,
/// `drop_column`) e SQL sem volta tornam a migration irreversível.
///
/// ```
/// use rors_record::Migration;
///
/// fn create_products(m: &mut Migration) {
///     m.create_table("products", |t| {
///         t.string("name");
///         t.integer("price_cents").default(0);
///         t.references("category_id", "categories").nullable();
///         t.timestamps();
///     });
///     m.add_unique_index("products", &["name"]);
/// }
/// # let mut m = Migration::default();
/// # create_products(&mut m);
/// ```
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Migration {
    pub(crate) ops: Vec<Op>,
    /// Riscos do lint aceitos nesta migration, com o motivo (ADR 0043).
    pub(crate) allows: Vec<(Lint, String)>,
}

impl Migration {
    /// Cria uma tabela. Ela ganha uma chave primária `id` autoincremental, a menos que a
    /// definição chame [`TableBuilder::without_id`].
    pub fn create_table(&mut self, name: &str, define: impl FnOnce(&mut TableBuilder)) {
        let mut table = TableBuilder { columns: Vec::new(), with_id: true };
        define(&mut table);
        let indexed = indexed(&table.columns);
        self.ops.push(Op::CreateTable { name: name.to_owned(), columns: table.columns, with_id: table.with_id });
        for column in indexed {
            self.push_index(name, &[column.as_str()], false);
        }
    }

    /// Adiciona colunas a uma tabela existente (desfeito removendo-as).
    ///
    /// Colunas são `NOT NULL` por padrão: numa tabela com linhas, use `.nullable()` ou `.default(…)`.
    pub fn alter_table(&mut self, name: &str, define: impl FnOnce(&mut TableBuilder)) {
        let mut table = TableBuilder { columns: Vec::new(), with_id: false };
        define(&mut table);
        let indexed = indexed(&table.columns);
        for column in table.columns {
            self.ops.push(Op::AddColumn { table: name.to_owned(), column });
        }
        for column in indexed {
            self.push_index(name, &[column.as_str()], false);
        }
    }

    /// Remove uma tabela e todos os seus dados. **Irreversível.**
    pub fn drop_table(&mut self, name: &str) {
        self.ops.push(Op::DropTable { name: name.to_owned() });
    }

    /// Renomeia uma tabela.
    pub fn rename_table(&mut self, from: &str, to: &str) {
        self.ops.push(Op::RenameTable { from: from.to_owned(), to: to.to_owned() });
    }

    /// Renomeia uma coluna.
    pub fn rename_column(&mut self, table: &str, from: &str, to: &str) {
        self.ops.push(Op::RenameColumn { table: table.to_owned(), from: from.to_owned(), to: to.to_owned() });
    }

    /// Remove uma coluna e seus dados. **Irreversível.**
    pub fn drop_column(&mut self, table: &str, column: &str) {
        self.ops.push(Op::DropColumn { table: table.to_owned(), column: column.to_owned() });
    }

    /// Cria um índice `idx_<tabela>_<colunas>`.
    pub fn add_index(&mut self, table: &str, columns: &[&str]) {
        self.push_index(table, columns, false);
    }

    /// Cria um índice único `idx_<tabela>_<colunas>`.
    pub fn add_unique_index(&mut self, table: &str, columns: &[&str]) {
        self.push_index(table, columns, true);
    }

    /// Cria um índice `idx_<tabela>_<colunas>` sem bloquear as escritas na tabela: no
    /// PostgreSQL, `CREATE INDEX CONCURRENTLY`, fora de transação (ADR 0101).
    ///
    /// Roda fora de transação, então precisa ficar sozinho na migration (só com outros índices
    /// concorrentes); senão o `db migrate` recusa a definição (`RORS-DB-009`). Se a criação
    /// falhar, o índice inválido que sobra é apagado antes do erro. No SQLite, é um índice comum.
    ///
    /// ```
    /// use rors_record::Migration;
    ///
    /// fn index_orders_by_customer(m: &mut Migration) {
    ///     m.add_index_concurrently("orders", &["customer_id"]);
    /// }
    /// # index_orders_by_customer(&mut Migration::default());
    /// ```
    pub fn add_index_concurrently(&mut self, table: &str, columns: &[&str]) {
        self.push_index_with(table, columns, false, true);
    }

    /// Como [`Migration::add_index_concurrently`], com índice único: a criação falha se já
    /// houver valores repetidos, e o índice inválido é apagado.
    pub fn add_unique_index_concurrently(&mut self, table: &str, columns: &[&str]) {
        self.push_index_with(table, columns, true, true);
    }

    fn push_index(&mut self, table: &str, columns: &[&str], unique: bool) {
        self.push_index_with(table, columns, unique, false);
    }

    fn push_index_with(&mut self, table: &str, columns: &[&str], unique: bool, concurrently: bool) {
        self.ops.push(Op::AddIndex(Index {
            table: table.to_owned(),
            columns: columns.iter().map(|c| (*c).to_owned()).collect(),
            unique,
            concurrently,
        }));
    }

    /// Se a migration tem índices concorrentes, que rodam fora de transação no PostgreSQL.
    pub(crate) fn concurrent(&self) -> bool {
        self.ops.iter().any(|op| matches!(op, Op::AddIndex(i) | Op::DropIndex(i) if i.concurrently))
    }

    /// SQL escrito à mão, com o SQL que o desfaz (`down`). Pode conter várias instruções.
    ///
    /// O SQL é executado como está, sem parâmetros: nunca o monte com dados externos.
    pub fn sql(&mut self, up: &str, down: &str) {
        self.ops.push(Op::Sql { up: up.to_owned(), down: Some(down.to_owned()), only: None });
    }

    /// SQL escrito à mão que só roda no `dialect`, com o SQL que o desfaz (ADR 0095).
    ///
    /// Nos outros bancos a operação é ignorada, na aplicação e no rollback. Use para recursos
    /// de um banco só (extensões, índices parciais, tipos próprios), em par com a alternativa do
    /// outro dialeto quando ela existir:
    ///
    /// ```
    /// use rors_record::{Dialect, Migration};
    ///
    /// fn search_index(m: &mut Migration) {
    ///     m.sql_for(
    ///         Dialect::Postgres,
    ///         "CREATE INDEX idx_products_name_lower ON products (lower(name))",
    ///         "DROP INDEX idx_products_name_lower",
    ///     );
    /// }
    /// # search_index(&mut Migration::default());
    /// ```
    ///
    /// O SQL é executado como está, sem parâmetros: nunca o monte com dados externos.
    pub fn sql_for(&mut self, dialect: Dialect, up: &str, down: &str) {
        self.ops.push(Op::Sql { up: up.to_owned(), down: Some(down.to_owned()), only: Some(dialect) });
    }

    /// Aceita um risco que o lint aponta nesta migration (`rors db lint`, ADR 0043), com o motivo,
    /// que aparece no relatório. Não muda o SQL.
    ///
    /// ```
    /// use rors_record::{Lint, Migration};
    ///
    /// fn drop_legacy_stock(m: &mut Migration) {
    ///     m.allow(Lint::DropColumn, "nenhuma release lê `stock` desde a v1.4");
    ///     m.drop_column("products", "stock");
    /// }
    /// # drop_legacy_stock(&mut Migration::default());
    /// ```
    pub fn allow(&mut self, lint: Lint, reason: &str) {
        self.allows.push((lint, reason.to_owned()));
    }

    /// SQL escrito à mão sem volta. **Torna a migration irreversível.**
    pub fn irreversible_sql(&mut self, up: &str) {
        self.ops.push(Op::Sql { up: up.to_owned(), down: None, only: None });
    }
}

/// As colunas marcadas com [`Column::index`] que ainda precisam de um índice: uma coluna
/// `unique` já tem o dela.
fn indexed(columns: &[Column]) -> Vec<String> {
    columns.iter().filter(|c| c.index && !c.unique).map(|c| c.name.clone()).collect()
}

/// Colunas de uma tabela em criação ou alteração.
#[derive(Debug)]
pub struct TableBuilder {
    columns: Vec<Column>,
    with_id: bool,
}

macro_rules! column_methods {
    ($($(#[$doc:meta])* $method:ident => $ty:expr;)*) => {
        $(
            $(#[$doc])*
            pub fn $method(&mut self, name: &str) -> &mut Column {
                self.push(Column::new(name, $ty))
            }
        )*
    };
}

impl TableBuilder {
    column_methods! {
        /// Texto curto (`VARCHAR(255)` no PostgreSQL, `TEXT` no SQLite); outro tamanho com
        /// [`Column::limit`].
        string => ColumnType::String;
        /// Texto longo.
        text => ColumnType::Text;
        /// Inteiro de 32 bits.
        integer => ColumnType::Integer;
        /// Inteiro de 64 bits.
        big_integer => ColumnType::BigInteger;
        /// Verdadeiro ou falso.
        boolean => ColumnType::Boolean;
        /// Ponto flutuante de 64 bits.
        float => ColumnType::Float;
        /// Data sem hora.
        date => ColumnType::Date;
        /// Data e hora (`TIMESTAMPTZ` no PostgreSQL).
        timestamp => ColumnType::Timestamp;
        /// UUID (`UUID` no PostgreSQL, `BLOB` no SQLite).
        uuid => ColumnType::Uuid;
        /// JSON (`JSONB` no PostgreSQL, `TEXT` no SQLite).
        json => ColumnType::Json;
        /// Bytes (`BYTEA` no PostgreSQL, `BLOB` no SQLite).
        binary => ColumnType::Binary;
    }

    /// Decimal exato com `precision` dígitos, `scale` deles após a vírgula (dinheiro, medidas).
    pub fn decimal(&mut self, name: &str, precision: u8, scale: u8) -> &mut Column {
        self.push(Column::new(name, ColumnType::Decimal { precision, scale }))
    }

    /// Chave estrangeira `column` (inteiro de 64 bits) para `table(id)`.
    pub fn references(&mut self, column: &str, table: &str) -> &mut Column {
        let mut c = Column::new(column, ColumnType::BigInteger);
        c.references = Some(ForeignKey { table: table.to_owned(), on_delete: OnDelete::Restrict });
        self.push(c)
    }

    /// Colunas `created_at` e `updated_at`, preenchidas com a hora atual por padrão.
    pub fn timestamps(&mut self) {
        for name in ["created_at", "updated_at"] {
            self.timestamp(name).default(DefaultValue::CurrentTimestamp);
        }
    }

    /// Não cria a chave primária `id` automática (tabelas de junção, chaves naturais).
    pub fn without_id(&mut self) {
        self.with_id = false;
    }

    #[expect(clippy::expect_used, reason = "o elemento acabou de ser inserido")]
    fn push(&mut self, column: Column) -> &mut Column {
        self.columns.push(column);
        self.columns.last_mut().expect("coluna recém-inserida")
    }
}

/// Uma coluna. Por padrão `NOT NULL`, sem valor padrão e sem unicidade.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub(crate) name: String,
    pub(crate) ty: ColumnType,
    pub(crate) nullable: bool,
    pub(crate) default: Option<DefaultValue>,
    pub(crate) unique: bool,
    /// Ganha o índice `idx_<tabela>_<coluna>` depois de criada ([`Column::index`]).
    pub(crate) index: bool,
    pub(crate) references: Option<ForeignKey>,
    /// Máximo de caracteres de uma coluna `string` (`VARCHAR(n)` no PostgreSQL).
    pub(crate) limit: Option<u32>,
}

/// Maior `VARCHAR(n)` do PostgreSQL; acima disso, use `text`.
pub(crate) const MAX_STRING_LIMIT: u32 = 10_485_760;

impl Column {
    fn new(name: &str, ty: ColumnType) -> Self {
        Self {
            name: name.to_owned(),
            ty,
            nullable: false,
            default: None,
            unique: false,
            index: false,
            references: None,
            limit: None,
        }
    }

    /// Máximo de caracteres de uma coluna `string`: `VARCHAR(chars)` no PostgreSQL (o padrão é
    /// 255). O SQLite não confere tamanho; valide também no changeset (`length(max = ..)`).
    ///
    /// Vale só para `string`, de 1 a 10.485.760 (o maior `VARCHAR` do PostgreSQL); fora disso,
    /// a migration falha ao gerar o SQL.
    ///
    /// ```
    /// use rors_record::Migration;
    ///
    /// fn create_products(m: &mut Migration) {
    ///     m.create_table("products", |t| {
    ///         t.string("sku").limit(32).unique();
    ///     });
    /// }
    /// # create_products(&mut Migration::default());
    /// ```
    pub fn limit(&mut self, chars: u32) -> &mut Self {
        self.limit = Some(chars);
        self
    }

    /// Aceita `NULL` (por padrão as colunas são `NOT NULL`).
    pub fn nullable(&mut self) -> &mut Self {
        self.nullable = true;
        self
    }

    /// Valor padrão: número, booleano, texto ou [`DefaultValue::CurrentTimestamp`].
    pub fn default(&mut self, value: impl Into<DefaultValue>) -> &mut Self {
        self.default = Some(value.into());
        self
    }

    /// Valores únicos na tabela.
    pub fn unique(&mut self) -> &mut Self {
        self.unique = true;
        self
    }

    /// Cria o índice `idx_<tabela>_<coluna>` logo depois da coluna, como um
    /// [`Migration::add_index`] na mesma migration: o rollback o apaga antes da coluna ou da
    /// tabela. Numa coluna `unique`, não faz nada (ela já tem índice).
    ///
    /// Use em chaves estrangeiras e colunas filtradas com frequência; para índices de várias
    /// colunas, use o `add_index`. Numa tabela que já existe (`alter_table`), o `rors db lint`
    /// aponta o risco de bloquear as escritas, como no `add_index`.
    ///
    /// ```
    /// use rors_record::Migration;
    ///
    /// fn create_posts(m: &mut Migration) {
    ///     m.create_table("posts", |t| {
    ///         t.references("author_id", "authors").index();
    ///         t.string("title");
    ///     });
    /// }
    /// # create_posts(&mut Migration::default());
    /// ```
    pub fn index(&mut self) -> &mut Self {
        self.index = true;
        self
    }

    /// O que acontece com esta linha quando a linha referenciada é apagada (só em `references`).
    pub fn on_delete(&mut self, action: OnDelete) -> &mut Self {
        if let Some(fk) = &mut self.references {
            fk.on_delete = action;
        }
        self
    }
}

/// Tipo de coluna independente do dialeto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ColumnType {
    String,
    Text,
    Integer,
    BigInteger,
    Boolean,
    Float,
    Decimal { precision: u8, scale: u8 },
    Date,
    Timestamp,
    Uuid,
    Json,
    Binary,
}

/// Valor padrão de uma coluna.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum DefaultValue {
    Integer(i64),
    Float(f64),
    Boolean(bool),
    Text(String),
    /// Hora atual no momento da inserção.
    CurrentTimestamp,
}

impl From<i64> for DefaultValue {
    fn from(v: i64) -> Self {
        DefaultValue::Integer(v)
    }
}

impl From<i32> for DefaultValue {
    fn from(v: i32) -> Self {
        DefaultValue::Integer(v.into())
    }
}

impl From<f64> for DefaultValue {
    fn from(v: f64) -> Self {
        DefaultValue::Float(v)
    }
}

impl From<bool> for DefaultValue {
    fn from(v: bool) -> Self {
        DefaultValue::Boolean(v)
    }
}

impl From<&str> for DefaultValue {
    fn from(v: &str) -> Self {
        DefaultValue::Text(v.to_owned())
    }
}

impl From<String> for DefaultValue {
    fn from(v: String) -> Self {
        DefaultValue::Text(v)
    }
}

/// Chave estrangeira de uma coluna.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForeignKey {
    pub(crate) table: String,
    pub(crate) on_delete: OnDelete,
}

/// Ação quando a linha referenciada por uma chave estrangeira é apagada.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum OnDelete {
    /// Impede apagar a linha referenciada (padrão seguro).
    #[default]
    Restrict,
    /// Apaga também as linhas que a referenciam.
    Cascade,
    /// Define a coluna como `NULL` (exige `.nullable()`).
    SetNull,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Index {
    pub(crate) table: String,
    pub(crate) columns: Vec<String>,
    pub(crate) unique: bool,
    /// `CONCURRENTLY` no PostgreSQL (ADR 0101).
    pub(crate) concurrently: bool,
}

impl Index {
    pub(crate) fn name(&self) -> String {
        format!("idx_{}_{}", self.table, self.columns.join("_"))
    }
}

/// Uma operação de schema. Em `Sql`, `only` é o dialeto em que roda (`sql_for`); `None` roda em todos.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Op {
    CreateTable { name: String, columns: Vec<Column>, with_id: bool },
    DropTable { name: String },
    RenameTable { from: String, to: String },
    AddColumn { table: String, column: Column },
    DropColumn { table: String, column: String },
    RenameColumn { table: String, from: String, to: String },
    AddIndex(Index),
    DropIndex(Index),
    Sql { up: String, down: Option<String>, only: Option<Dialect> },
}

impl Op {
    /// A operação que desfaz esta, ou `None` se ela for irreversível.
    pub(crate) fn inverse(&self) -> Option<Op> {
        Some(match self {
            Op::CreateTable { name, .. } => Op::DropTable { name: name.clone() },
            Op::RenameTable { from, to } => Op::RenameTable { from: to.clone(), to: from.clone() },
            Op::AddColumn { table, column } => Op::DropColumn { table: table.clone(), column: column.name.clone() },
            Op::RenameColumn { table, from, to } => {
                Op::RenameColumn { table: table.clone(), from: to.clone(), to: from.clone() }
            }
            Op::AddIndex(index) => Op::DropIndex(index.clone()),
            Op::DropIndex(index) => Op::AddIndex(index.clone()),
            Op::Sql { up, down: Some(down), only } => Op::Sql { up: down.clone(), down: Some(up.clone()), only: *only },
            Op::DropTable { .. } | Op::DropColumn { .. } | Op::Sql { down: None, .. } => return None,
        })
    }

    /// Se a operação roda no `dialect` (só `sql_for` é de um dialeto).
    pub(crate) fn runs_on(&self, dialect: Dialect) -> bool {
        match self {
            Op::Sql { only: Some(only), .. } => *only == dialect,
            _ => true,
        }
    }
}

impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Op::CreateTable { name, .. } => write!(f, "create_table(\"{name}\")"),
            Op::DropTable { name } => write!(f, "drop_table(\"{name}\")"),
            Op::RenameTable { from, to } => write!(f, "rename_table(\"{from}\", \"{to}\")"),
            Op::AddColumn { table, column } => write!(f, "alter_table(\"{table}\") adiciona `{}`", column.name),
            Op::DropColumn { table, column } => write!(f, "drop_column(\"{table}\", \"{column}\")"),
            Op::RenameColumn { table, from, to } => write!(f, "rename_column(\"{table}\", \"{from}\", \"{to}\")"),
            Op::AddIndex(i) => write!(f, "add_index(\"{}\", {:?})", i.table, i.columns),
            Op::DropIndex(i) => write!(f, "drop_index(\"{}\", {:?})", i.table, i.columns),
            Op::Sql { down: None, .. } => f.write_str("irreversible_sql(…)"),
            Op::Sql { only: Some(dialect), .. } => write!(f, "sql_for({dialect}, …)"),
            Op::Sql { .. } => f.write_str("sql(…)"),
        }
    }
}
