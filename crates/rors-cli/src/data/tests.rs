use std::fs;
use std::path::Path;

use super::*;
use crate::generate::{Database, NewProject, new_project, rors_dependency};

/// 2026-12-06 12:00:00 UTC.
const NOW: u64 = 1_796_558_400;

fn project(database: Database) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let opts = NewProject {
        name: "loja",
        preset: "api",
        rors_dep: rors_dependency(None, database),
        rors_dev_dep: crate::generate::rors_dev_dependency(None, database),
        database,
    };
    new_project(tmp.path(), &opts).unwrap();
    tmp
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn opts<'a>(record: &'a str, fields: &'a [String], slice: Option<&'a str>) -> DataOpts<'a> {
    DataOpts { record, fields, slice, crate_name: "loja", tenant: false }
}

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// A mensagem do erro esperado. Sem `unwrap_err`: o pânico dele mostraria o valor de sucesso,
/// que pode ser um arquivo gerado inteiro (com nomes de tokens e senhas de exemplo).
fn err<T>(result: Result<T>) -> String {
    match result {
        Ok(_) => panic!("era esperado um erro"),
        Err(e) => format!("{e:#}"),
    }
}

// -------------------------------------------------------------------------------------------
// Campos e nomes
// -------------------------------------------------------------------------------------------

#[test]
fn defaults_become_typed_literals_in_the_migration() {
    let fields = parse_fields(&args(&[
        "stock:integer:default=-3",
        "views:bigint:default=0",
        "ratio:float:default=1",
        "active:boolean:default=true",
        "note:text:null:default=a\\b",
    ]))
    .unwrap();
    let calls: Vec<String> = fields.iter().map(Field::column_call).collect();
    assert_eq!(
        calls,
        [
            "t.integer(\"stock\").default(-3)",
            "t.big_integer(\"views\").default(0_i64)",
            "t.float(\"ratio\").default(1.0_f64)",
            "t.boolean(\"active\").default(true)",
            "t.text(\"note\").nullable().default(\"a\\\\b\")",
        ]
    );
    // O tipo Rust não muda: o padrão é do banco.
    assert_eq!(fields.first().map(Field::rust_type).as_deref(), Some("i32"));
}

#[test]
fn a_string_limit_sizes_the_column_the_validation_the_samples_and_the_form() {
    let fields = parse_fields(&args(&["sku:string:32:uniq", "uf:string:2", "nickname:string:null"])).unwrap();
    let calls: Vec<String> = fields.iter().map(Field::column_call).collect();
    assert_eq!(
        calls,
        ["t.string(\"sku\").limit(32).unique()", "t.string(\"uf\").limit(2)", "t.string(\"nickname\").nullable()"]
    );
    let samples: Vec<String> = fields.iter().map(Field::sample_json).collect();
    assert_eq!(samples, ["\"Exemplo\"", "\"Ex\"", "\"Exemplo\""], "o exemplo cabe no limite");

    let dir = project(Database::Sqlite);
    let fields = args(&["sku:string:32:uniq", "uf:string:2"]);
    model(dir.path(), &opts("Store", &fields, None), NOW).unwrap().apply(dir.path(), false).unwrap();
    let records = read(dir.path(), "src/features/stores/records.rs");
    assert!(records.contains("    #[validate(not_blank, length(max = 32))]\n    pub sku: String,\n"), "{records}");
    assert!(records.contains("    #[validate(not_blank, length(max = 2))]\n    pub uf: String,\n"), "{records}");
    let factories = read(dir.path(), "db/seeds/factories.rs");
    assert!(factories.contains("uf: n.to_string(),"), "o nome não cabe em 2 caracteres:\n{factories}");
    assert!(factories.contains("sku: format!(\"Sku {n}\"),"), "{factories}");
}

#[test]
fn fields_map_to_columns_and_rust_types() {
    let fields = parse_fields(&args(&[
        "name:string:uniq",
        "bio:text:null",
        "stock:integer:index",
        "views:bigint",
        "rating:float",
        "active:boolean",
        "born_on:date",
        "seen_at:datetime:null",
        "avatar:binary:null",
        "settings:json",
        "public_id:uuid:uniq",
        "category:references",
        "main_brand:references:null",
    ]))
    .unwrap();
    let shape: Vec<(String, String, String)> =
        fields.iter().map(|f| (f.column(), f.rust_type(), f.column_call())).collect();
    let expected = [
        ("name", "String", "t.string(\"name\").unique()"),
        ("bio", "Option<String>", "t.text(\"bio\").nullable()"),
        ("stock", "i32", "t.integer(\"stock\")"),
        ("views", "i64", "t.big_integer(\"views\")"),
        ("rating", "f64", "t.float(\"rating\")"),
        ("active", "bool", "t.boolean(\"active\")"),
        ("born_on", "Date", "t.date(\"born_on\")"),
        ("seen_at", "Option<Timestamp>", "t.timestamp(\"seen_at\").nullable()"),
        ("avatar", "Option<Vec<u8>>", "t.binary(\"avatar\").nullable()"),
        ("settings", "rors::record::Json<rors::serde_json::Value>", "t.json(\"settings\")"),
        ("public_id", "rors::record::Uuid", "t.uuid(\"public_id\").unique()"),
        ("category_id", "CategoryId", "t.references(\"category_id\", \"categories\")"),
        (
            "main_brand_id",
            "Option<MainBrandId>",
            "t.references(\"main_brand_id\", \"main_brands\").nullable().on_delete(OnDelete::SetNull)",
        ),
    ];
    let expected: Vec<(String, String, String)> =
        expected.iter().map(|(a, b, c)| ((*a).to_owned(), (*b).to_owned(), (*c).to_owned())).collect();
    assert_eq!(shape, expected);
    let indexed: Vec<String> = fields.iter().filter(|f| f.needs_index()).map(Field::column).collect();
    assert_eq!(indexed, ["stock", "category_id", "main_brand_id"]);
}

#[test]
fn field_mistakes_say_how_to_fix_them() {
    let cases = [
        ("name", "sem tipo"),
        ("name:strng", "use um de: string, text"),
        ("price:decimal", "ainda não está disponível; por ora, use `integer` com centavos"),
        ("price:decimal{12,2}", "ainda não está disponível"),
        ("data:json:default={}", "`default=` (em `data:json:default={}`) vale para"),
        ("code:uuid:default=x", "`default=` (em `code:uuid:default=x`) vale para"),
        ("stock:integer:10", "vale só para `string`"),
        ("name:string:0", "vai de 1 a 10485760"),
        ("status:enumdraft", "ponha o campo entre aspas"),
        ("status:enum{draft", "feche a lista"),
        ("status:enum{}", "de 1 a 64 valores"),
        ("status:enum{Draft}", "snake_case"),
        ("status:enum{item_2}", "não volta igual"),
        ("status:enum{draft,draft}", "mais de uma vez"),
        ("status:enum{draft}:default=x", "um dos valores do enum"),
        ("name:string:10485761", "use `text`"),
        ("name:string:10:20", "mais de uma vez"),
        ("uf:string:2:default=abc", "passa do limite de 2"),
        ("stock:integer:default=", "`default=` sem valor"),
        ("stock:integer:default=x", "não é um inteiro de 32 bits"),
        ("stock:integer:default=3000000000", "use `bigint`"),
        ("ratio:float:default=inf", "número finito"),
        ("active:boolean:default=sim", "`true` ou `false`"),
        ("born:date:default=2026-01-01", "vale para string, text"),
        ("stock:integer:default=1:default=2", "mais de uma vez"),
        ("stock:integer:default", "use `default=<valor>`"),
        ("name:string:unique", "modificador `unique` desconhecido"),
        ("id:integer", "gerado automaticamente"),
        ("created_at:datetime", "gerado automaticamente"),
        ("type:string", "palavra reservada do Rust"),
        ("Name:string", "snake_case"),
        ("category_id:references", "use `category:references`"),
        ("record:references", "nome reservado de associação"),
    ];
    for (field, expected) in cases {
        let message = err(parse_fields(&args(&[field])));
        assert!(message.contains(expected), "{field}: {message}");
    }
    assert!(err(parse_fields(&args(&["a:string", "a:text"]))).contains("mais de uma vez"));
    assert!(err(parse_fields(&args(&["category:references", "category_id:integer"]))).contains("mais de uma vez"));
}

#[test]
fn tables_follow_the_same_plural_as_the_associations() {
    let cases = [
        ("Product", "products"),
        ("Category", "categories"),
        ("Day", "days"),
        ("Address", "addresses"),
        ("Box", "boxes"),
        ("Match", "matches"),
        ("OrderItem", "order_items"),
    ];
    for (record, table) in cases {
        assert_eq!(table_name(record), table);
    }
    assert!(err(check_record_name("product")).contains("CamelCase"));
    assert!(err(check_record_name("Order_Item")).contains("CamelCase"));
    assert!(err(check_record_name("Record")).contains("não pode se chamar"));
    assert!(check_record_name("OrderItem").is_ok());
}

#[test]
fn stamps_are_utc_and_always_increase() {
    assert_eq!(fields::stamp(NOW), "20261206120000");
    assert_eq!(fields::stamp(0), "19700101000000");
    assert_eq!(fields::stamp(951_782_400), "20000229000000");
    for secs in [0, 951_782_400, NOW, 4_102_444_799] {
        assert_eq!(parse_stamp(&fields::stamp(secs)), Some(secs));
    }
    assert_eq!(parse_stamp("20261332120000"), None);
    assert_eq!(parse_stamp("20260230120000"), None, "30 de fevereiro");
    assert_eq!(parse_stamp("2026120612000"), None);
    // a hora atual, ou a última existente mais um segundo
    assert_eq!(next_stamp(NOW, []), "20261206120000");
    assert_eq!(next_stamp(NOW, [NOW - 10]), "20261206120000");
    assert_eq!(next_stamp(NOW, [NOW, NOW - 1]), "20261206120001");
    assert_eq!(next_stamp(NOW, [NOW + 3600]), "20261206130001");
}

// -------------------------------------------------------------------------------------------
// Projeto com banco
// -------------------------------------------------------------------------------------------

#[test]
fn new_projects_come_with_a_database_unless_asked_not_to() {
    let sqlite = project(Database::Sqlite);
    let root = sqlite.path();
    assert!(read(root, "Cargo.toml").contains("features = [\"sqlite\"]"));
    assert!(read(root, "src/lib.rs").contains(".database()"));
    assert!(read(root, "src/lib.rs").contains("mod migrations;"));
    assert!(read(root, "db/migrations/mod.rs").contains("rors generate migration"));
    assert!(read(root, "config/development.toml").contains("url = \"sqlite://db/development.sqlite3\""));
    assert!(read(root, "config/test.toml").contains("url = \"sqlite::memory:\""));
    assert!(!read(root, "config/production.toml").contains("[database]"), "produção usa RORS__DATABASE__URL");
    assert!(read(root, ".gitignore").contains("/db/*.sqlite3*"));
    assert!(read(root, "AGENTS.md").contains("rors generate resource"));

    let postgres = project(Database::Postgres);
    let root = postgres.path();
    let cargo = read(root, "Cargo.toml");
    let (deps, dev) = cargo.split_once("[dev-dependencies]").expect("seção de teste");
    assert!(deps.contains("features = [\"postgres\"] }") && !deps.contains("\"sqlite\""), "{cargo}");
    assert!(
        dev.contains("rors = { version = ") && dev.contains("features = [\"sqlite\"] }"),
        "SQLite só no teste: {cargo}"
    );
    assert!(read(root, "config/development.toml").contains("url = \"postgres://localhost/loja_development\""));
    assert!(read(root, "config/test.toml").contains("url = \"sqlite::memory:\""), "testes isolados");

    let none = project(Database::None);
    let root = none.path();
    assert!(!root.join("db").exists());
    assert!(!read(root, "Cargo.toml").contains("\"sqlite\""));
    assert!(!read(root, "src/lib.rs").contains("database"));
    assert!(!read(root, "config/development.toml").contains("[database]"));
    assert!(!read(root, "AGENTS.md").contains("rors generate resource"));
    let message = err(model(root, &opts("Product", &args(&["name:string"]), None), NOW));
    assert!(message.contains("não tem banco") && message.contains("rors new"), "{message}");
}

// -------------------------------------------------------------------------------------------
// generate migration
// -------------------------------------------------------------------------------------------

fn migration_file(plan: &Plan, label: &str) -> String {
    let rel = plan.files.keys().find(|k| k.ends_with(&format!("_{label}.rs"))).expect("migration planejada").clone();
    plan.content(&rel).unwrap_or_default().to_owned()
}

#[test]
fn migration_names_choose_the_body() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let make = |name: &str, fields: &[&str]| migration(root, name, &args(fields), NOW).map(|m| m.plan);

    let plan = make("CreateProducts", &["name:string:uniq", "category:references"]).unwrap();
    let file = migration_file(&plan, "create_products");
    assert!(file.contains("#[migration(\"20261206120000_create_products\")]"), "{file}");
    assert!(file.contains("fn create_products(m: &mut Migration)"));
    assert!(file.contains("        t.string(\"name\").unique();\n"));
    assert!(file.contains("        t.references(\"category_id\", \"categories\");\n"));
    assert!(file.contains("        t.timestamps();\n"));
    assert!(file.contains("    m.add_index(\"products\", &[\"category_id\"]);\n"));
    assert!(plan.content(MIGRATIONS_MOD).unwrap().ends_with("\n\nmod m20261206120000_create_products;\n"));

    let file = migration_file(&make("AddSkuToProducts", &["sku:string:uniq:null"]).unwrap(), "add_sku_to_products");
    assert!(file.contains("m.alter_table(\"products\", |t| {\n        t.string(\"sku\").nullable();\n"), "{file}");
    assert!(file.contains("m.add_unique_index(\"products\", &[\"sku\"]);"), "o SQLite não adiciona coluna UNIQUE");
    let file = migration_file(&make("AddOwnerToItems", &["owner:references:null"]).unwrap(), "add_owner_to_items");
    assert!(file.contains("use rors::record::OnDelete;"), "{file}");

    // Uma coluna NOT NULL nova numa tabela com linhas precisa de um padrão.
    let file = migration_file(
        &make("AddStockToProducts", &["stock:integer:default=0", "status:string:default=rascunho \"novo\""]).unwrap(),
        "add_stock_to_products",
    );
    assert!(file.contains("        t.integer(\"stock\").default(0);\n"), "{file}");
    assert!(file.contains("        t.string(\"status\").default(\"rascunho \\\"novo\\\"\");\n"), "{file}");

    let file = migration_file(&make("AddTopicToUsers", &["topic:string:null"]).unwrap(), "add_topic_to_users");
    assert!(file.contains("m.alter_table(\"users\""), "divide no último `To`: {file}");

    let file = migration_file(&make("RemoveSkuFromProducts", &["sku:string"]).unwrap(), "remove_sku_from_products");
    assert!(file.contains("m.drop_column(\"products\", \"sku\");") && file.contains("**Irreversível**"), "{file}");

    let file = migration_file(&make("AddIndexToProducts", &["name", "slug:uniq"]).unwrap(), "add_index_to_products");
    assert!(file.contains("m.add_unique_index(\"products\", &[\"name\", \"slug\"]);"), "{file}");

    let file = migration_file(&make("BackfillSlugs", &[]).unwrap(), "backfill_slugs");
    assert!(file.contains("let _ = m;"), "{file}");
}

#[test]
fn migration_mistakes_are_refused_before_writing() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let make = |name: &str, fields: &[&str]| migration(root, name, &args(fields), NOW).map(|m| m.plan);
    assert!(err(make("create_products", &[])).contains("CamelCase"));
    let message = err(make("AddSkuToProducts", &["sku:string"]));
    assert!(message.contains("precisa de `:null` ou de um valor padrão"), "{message}");
    assert!(err(make("AddSkuToProducts", &[])).contains("informe as colunas"));
    assert!(err(make("AddIndexToProducts", &[])).contains("colunas do índice"));
    assert!(err(make("BackfillSlugs", &["slug:string"])).contains("não segue nenhum padrão"));

    make("CreateProducts", &["name:string"]).unwrap().apply(root, false).unwrap();
    assert!(err(make("CreateProducts", &["name:string"])).contains("já existe uma migration `create_products`"));
    // a próxima vem depois, mesmo gerada no mesmo segundo
    let plan = make("AddSkuToProducts", &["sku:string:null"]).unwrap();
    assert!(plan.files.contains_key("db/migrations/m20261206120001_add_sku_to_products.rs"));
    let changes = plan.apply(root, false).unwrap();
    let registered = read(root, MIGRATIONS_MOD);
    assert!(
        registered.ends_with("mod m20261206120000_create_products;\nmod m20261206120001_add_sku_to_products;\n"),
        "{registered}"
    );
    assert_eq!(changes.iter().map(|c| c.action).collect::<Vec<_>>(), ["create", "update"]);
}

// -------------------------------------------------------------------------------------------
// generate model
// -------------------------------------------------------------------------------------------

#[test]
fn model_creates_the_migration_record_changeset_and_test() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let fields = args(&["name:string:uniq", "description:text:null", "nickname:string:null", "born_on:date"]);
    let changes = model(root, &opts("Product", &fields, None), NOW).unwrap().apply(root, false).unwrap();
    let paths: Vec<String> = changes.iter().map(|c| format!("{} {}", c.action, c.path.display())).collect();
    assert_eq!(
        paths,
        [
            "create db/migrations/m20261206120000_create_products.rs",
            "update db/migrations/mod.rs",
            "create src/features/products/records.rs",
            "create src/features/products/slice.toml",
            "create src/features/products/AGENTS.md",
            "create src/features/products/mod.rs",
            "update src/features/mod.rs",
            "update db/seeds/mod.rs",
            "create db/seeds/factories.rs",
            "create tests/products.rs",
        ]
    );

    // A fatia nova ganha o manifesto (ADR 0057), e ele é válido para o `rors check boundaries`.
    assert!(read(root, "src/features/products/slice.toml").contains("[slice]\nname = \"products\"\nlevel = 1\n"));
    assert!(crate::boundaries::check(root).unwrap().violations.is_empty());
    let records = read(root, "src/features/products/records.rs");
    assert!(
        records.starts_with("use rors::prelude::*;\nuse rors::record::Date;\nuse serde::{Deserialize, Serialize};\n\n")
    );
    assert!(
        records.contains("#[record(table = \"products\", timestamps)]\npub struct Product {\n    pub id: ProductId,\n")
    );
    assert!(
        records.contains(
            "    pub description: Option<String>,\n    pub nickname: Option<String>,\n    pub born_on: Date,\n"
        )
    );
    assert!(records.contains("#[changeset(for = Product)]\n#[serde(deny_unknown_fields)]\npub struct ProductForm {"));
    assert!(records.contains("    #[validate(not_blank, length(max = 255))]\n    pub name: String,\n"));
    assert!(
        records
            .contains("    #[validate(length(max = 255))]\n    #[serde(default)]\n    pub nickname: Option<String>,\n")
    );
    assert!(records.contains("    #[serde(default)]\n    pub description: Option<String>,\n"));

    let module = read(root, "src/features/products/mod.rs");
    assert_eq!(
        module,
        "//! Fatia `products` (gerada por `rors generate model`).\n\nmod records;\n\n\
         pub use records::{Product, ProductForm, ProductId};\n"
    );
    assert!(read(root, "src/features/mod.rs").ends_with("pub mod home;\npub mod products;\n"));

    let test = read(root, "tests/products.rs");
    assert!(test.contains("use loja::features::products::{Product, ProductForm};"));
    assert!(test.contains("json!({ \"name\": \"Exemplo\", \"description\": \"Texto de exemplo\", \"nickname\": \"Exemplo\", \"born_on\": \"2026-01-15\" })"));
    assert!(test.contains("async fn products_are_saved_found_and_deleted()"));
    assert!(test.contains("fn blank_name_is_rejected()"));
}

#[test]
fn references_import_the_target_or_ask_for_it_first() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let message = err(model(root, &opts("Product", &args(&["category:references"]), None), NOW));
    assert!(message.contains("`Category`") && message.contains("rors g model Category"), "{message}");

    model(root, &opts("Category", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();
    let fields = args(&["name:string", "category:references", "parent_category:references:null"]);
    let message = err(model(root, &opts("Product", &fields, None), NOW + 60));
    assert!(message.contains("`ParentCategory`"), "{message}");

    let fields = args(&["name:string", "category:references"]);
    model(root, &opts("Product", &fields, None), NOW + 60).unwrap().apply(root, false).unwrap();
    let records = read(root, "src/features/products/records.rs");
    assert!(records.contains("use crate::features::categories::{Category, CategoryId};"), "{records}");
    assert!(records.contains("#[record(table = \"products\", timestamps, belongs_to(Category))]"));
    assert!(records.contains("    pub category_id: CategoryId,\n"));
    let test = read(root, "tests/products.rs");
    assert!(test.contains("async fn products_need_an_existing_category()"), "{test}");
    assert!(!test.contains("are_saved_found_and_deleted"));
}

#[test]
fn a_second_record_in_the_same_slice_reuses_its_files() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    model(root, &opts("Category", &args(&["name:string"]), Some("catalog")), NOW).unwrap().apply(root, false).unwrap();
    let fields = args(&["name:string", "category:references", "launched_on:date"]);
    model(root, &opts("Product", &fields, Some("catalog")), NOW).unwrap().apply(root, false).unwrap();

    let records = read(root, "src/features/catalog/records.rs");
    assert_eq!(records.matches("use serde::{Deserialize, Serialize};").count(), 1, "{records}");
    assert_eq!(records.matches("use rors::record::Date;").count(), 1, "o `use` que faltava entra");
    assert!(!records.contains("use crate::features"), "o alvo está na mesma fatia");
    assert!(records.contains("pub struct Category {") && records.contains("pub struct Product {"));
    let module = read(root, "src/features/catalog/mod.rs");
    assert!(module.contains(
        "pub use records::{Category, CategoryForm, CategoryId};\npub use records::{Product, ProductForm, ProductId};\n"
    ));
    assert_eq!(read(root, "src/features/mod.rs").matches("pub mod catalog;").count(), 1);
    let registered = read(root, MIGRATIONS_MOD);
    assert!(
        registered.contains("m20261206120000_create_categories;\nmod m20261206120001_create_products;"),
        "{registered}"
    );
}

#[test]
fn a_refused_generation_writes_nothing_and_dry_run_never_writes() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(root.join("tests/products.rs"), "// do usuário\n").unwrap();
    let before = read(root, MIGRATIONS_MOD);
    let message = err(model(root, &opts("Product", &args(&["name:string"]), None), NOW));
    assert!(message.contains("tests/products.rs já existe"), "{message}");
    assert_eq!(read(root, MIGRATIONS_MOD), before);
    assert!(!root.join("src/features/products").exists());
    assert_eq!(fs::read_dir(root.join(MIGRATIONS_DIR)).unwrap().count(), 1, "só o mod.rs");
    fs::remove_file(root.join("tests/products.rs")).unwrap();

    let changes = model(root, &opts("Product", &args(&["name:string"]), None), NOW).unwrap().apply(root, true).unwrap();
    assert_eq!(changes.len(), 10, "com o slice.toml e o AGENTS.md da fatia nova e as factories");
    assert!(!root.join("db/seeds/factories.rs").exists(), "a simulação não grava");
    assert!(!root.join("src/features/products").exists() && !root.join("tests/products.rs").exists());
    assert_eq!(read(root, MIGRATIONS_MOD), before);

    model(root, &opts("Product", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();
    let message = err(model(root, &opts("Product", &args(&["name:string"]), Some("other")), NOW));
    assert!(message.contains("o Record `Product` já existe em src/features/products/records.rs"), "{message}");
    assert!(err(model(root, &opts("Tag", &[], None), NOW)).contains("informe ao menos um campo"));
}

// -------------------------------------------------------------------------------------------
// generate resource
// -------------------------------------------------------------------------------------------

#[test]
fn resource_adds_the_five_actions_and_the_http_test() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let fields = args(&["name:string", "price_cents:integer"]);
    let changes = resource(root, &opts("OrderItem", &fields, None), NOW).unwrap().apply(root, false).unwrap();
    assert!(changes.iter().any(|c| c.path == Path::new("src/features/order_items/actions.rs")));

    let actions = read(root, "src/features/order_items/actions.rs");
    assert!(actions.starts_with(
        "//! Actions JSON geradas por `rors generate resource`.\n//!\n//! Atenção: estas rotas são públicas"
    ));
    assert!(actions.contains(
        "\n\nuse rors::prelude::*;\nuse serde::Deserialize;\n\nuse super::records::{OrderItem, OrderItemForm, OrderItemId, order_items};\n"
    ));
    for expected in [
        "pub struct OrderItemsPage {",
        "#[action(GET \"/order-items\", name = \"order_items.index\")]",
        "pub async fn list_order_items(
    ctx: Ctx,
    Query(params): Query<OrderItemsPage>,
) -> Result<Json<Paginated<OrderItem>>> {",
        ".order(order_items::id.asc())",
        "#[action(GET \"/order-items/{id}\", name = \"order_items.show\")]",
        "#[action(POST \"/order-items\", name = \"order_items.create\")]",
        "    let order_item = OrderItem::create(form, &ctx.db()).await?;",
        "#[action(PUT \"/order-items/{id}\", name = \"order_items.update\")]",
        "pub async fn update_order_item(\n    ctx: Ctx,\n    Path(id): Path<OrderItemId>,\n    Json(form): Json<OrderItemForm>,\n) -> Result<Json<OrderItem>> {",
        "#[action(DELETE \"/order-items/{id}\", name = \"order_items.delete\")]",
        // status na assinatura e `Location` no `201` (ADR 0170)
        "-> Result<Created<OrderItem>> {",
        "    let location = format!(\"/order-items/{}\", order_item.id);\n    Ok(Created::new(order_item).at(location))",
        "pub async fn delete_order_item(ctx: Ctx, Path(id): Path<OrderItemId>) -> Result<NoContent> {",
    ] {
        assert!(actions.contains(expected), "falta {expected}:\n{actions}");
    }
    let module = read(root, "src/features/order_items/mod.rs");
    assert!(module.contains("\n\nmod actions;\nmod records;\n\npub use records::"), "{module}");

    let test = read(root, "tests/order_items.rs");
    assert!(test.contains("async fn order_items_are_created_listed_updated_and_deleted()"), "{test}");
    assert!(test.contains("app.post_json(\"/order-items\", &valid())"));
    assert!(
        test.contains("assert_eq!(res.header(\"location\"), Some(format!(\"/order-items/{id}\").as_str()));"),
        "{test}"
    );
    assert!(test.contains("async fn blank_name_is_a_422_with_the_field_error()"));
}

#[test]
fn resource_refuses_routes_that_already_exist() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    crate::generate::slice(root, "products").unwrap();
    let message = err(resource(root, &opts("Product", &args(&["name:string"]), None), NOW));
    assert!(message.contains("a rota `products.index` já existe") && message.contains("--in"), "{message}");
    assert!(!root.join("src/features/products/records.rs").exists(), "nada foi escrito");

    // o teste da fatia ocupa tests/products.rs: sem ele, outra fatia recebe o recurso
    fs::remove_file(root.join("tests/products.rs")).unwrap();
    resource(root, &opts("Product", &args(&["name:string"]), Some("shop")), NOW).unwrap().apply(root, false).unwrap();
    assert!(read(root, "src/features/shop/actions.rs").contains("fn list_products("));
}

#[test]
fn imports_already_present_are_not_repeated() {
    let current = "//! Fatia.\n\nuse rors::prelude::*;\nuse serde::{Deserialize, Serialize};\n\nfn x() {}\n";
    let merged = merge(
        Some(current),
        &[
            "use rors::prelude::*;".to_owned(),
            "use serde::Deserialize;".to_owned(),
            "use rors::record::Date;".to_owned(),
        ],
        "fn y() {}\n",
    );
    assert_eq!(
        merged,
        "//! Fatia.\n\nuse rors::prelude::*;\nuse serde::{Deserialize, Serialize};\nuse rors::record::Date;\n\nfn x() {}\n\nfn y() {}\n"
    );
    let records = "use super::records::{A, AForm};\n";
    assert_eq!(missing_import(records, "use super::records::{A, AForm};"), None);
    assert_eq!(
        missing_import("use super::records::{A};\n", "use super::records::{A, AForm};").as_deref(),
        Some("use super::records::AForm;")
    );
    assert_eq!(missing_import("use serde_json::Value;\n", "use serde::Value;").as_deref(), Some("use serde::Value;"));
    // só os nomes que faltam: repetir `Serialize` seria E0252
    assert_eq!(
        missing_import("use serde::Serialize;\n", "use serde::{Deserialize, Serialize};").as_deref(),
        Some("use serde::Deserialize;")
    );
    assert_eq!(missing_import("use rors::prelude::*; // tudo\n", "use rors::prelude::*;"), None);
    // `use` em várias linhas (como o rustfmt quebra os longos)
    let multi = "use super::records::{\n    LongRecordName, LongRecordNameForm,\n};\n";
    assert_eq!(missing_import(multi, "use super::records::{LongRecordName, LongRecordNameForm};"), None);
    let merged = merge(Some(multi), &["use serde::Deserialize;".to_owned()], "fn y() {}\n");
    assert!(
        merged.starts_with(
            "use super::records::{\n    LongRecordName, LongRecordNameForm,\n};\nuse serde::Deserialize;\n"
        ),
        "{merged}"
    );
}

#[test]
fn lines_join_their_group_in_order() {
    let module = "//! Fatia.\n\nmod records;\n\npub use records::{B, BForm, BId, bs};\n";
    assert_eq!(
        append_line(module, "mod actions;", "mod "),
        "//! Fatia.\n\nmod actions;\nmod records;\n\npub use records::{B, BForm, BId, bs};\n"
    );
    assert_eq!(
        append_line(module, "pub use records::{A, AForm, AId, a_s};", "pub use "),
        "//! Fatia.\n\nmod records;\n\npub use records::{A, AForm, AId, a_s};\npub use records::{B, BForm, BId, bs};\n"
    );
    assert_eq!(append_line("//! Doc.\n", "mod m1;", "mod "), "//! Doc.\n\nmod m1;\n");
    // atributos e docs acompanham o `mod` deles
    assert_eq!(
        append_line("mod a;\n#[cfg(test)]\nmod tests;\n", "mod records;", "mod "),
        "mod a;\nmod records;\n#[cfg(test)]\nmod tests;\n"
    );
    // nunca dentro de um `pub use` em várias linhas
    assert_eq!(
        append_line("pub use records::{\n    A, B,\n};\n", "pub use records::{C, D};", "pub use "),
        "pub use records::{\n    A, B,\n};\npub use records::{C, D};\n"
    );
    assert_eq!(append_line("", "pub mod a;", "pub mod "), "pub mod a;\n");
    assert_eq!(
        append_line("pub mod home;\npub mod x;\n", "pub mod catalog;", "pub mod "),
        "pub mod catalog;\npub mod home;\npub mod x;\n"
    );
}

// -------------------------------------------------------------------------------------------
// Achados das revisões
// -------------------------------------------------------------------------------------------

#[test]
fn names_that_would_not_compile_are_refused() {
    for record in ["Type", "Match", "Box", "Option", "Value"] {
        assert!(check_record_name(record).is_err(), "{record}");
    }
    assert!(err(check_record_name("Type")).contains("variável `type`"));
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    assert!(err(model(root, &opts("Product", &args(&["name:string"]), Some("type")), NOW)).contains("reservado"));
    assert!(err(migration(root, "Match", &[], NOW)).contains("palavra reservada"));
    // o prefixo só vale seguido de maiúscula
    let file = migration_file(&migration(root, "CreatedAtBackfill", &[], NOW).unwrap().plan, "created_at_backfill");
    assert!(file.contains("let _ = m;"), "{file}");
    assert!(split_camel("AddressToCheck", "Add", "To").is_none());
}

#[test]
fn secrets_are_never_generated_into_json_records() {
    for field in
        ["password:string", "password_digest:string", "api_token:string", "client_secret:text", "stripe_api_key:string"]
    {
        let message = err(parse_fields(&args(&[field])));
        assert!(message.contains("parece um segredo") && message.contains("skip_serializing"), "{field}: {message}");
    }
    assert!(parse_fields(&args(&["tokenizer:string", "spinner:boolean", "description:text"])).is_ok());
}

#[test]
fn sample_json_covers_every_kind() {
    let fields = parse_fields(&args(&[
        "a:string",
        "b:text",
        "c:integer",
        "d:bigint",
        "e:float",
        "f:boolean",
        "g:date",
        "h:datetime",
        "i:binary",
        "j:json",
        "k:uuid",
        "category:references",
        "brand:references:null",
    ]))
    .unwrap();
    let samples: Vec<String> = fields.iter().map(Field::sample_json).collect();
    assert_eq!(
        samples,
        [
            "\"Exemplo\"",
            "\"Texto de exemplo\"",
            "1",
            "1",
            "1.5",
            "true",
            "\"2026-01-15\"",
            "\"2026-01-15T10:00:00Z\"",
            "[1, 2, 3]",
            "{\"chave\": \"valor\"}",
            "\"0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b\"",
            "999",
            "null"
        ]
    );
    for sample in &samples {
        assert!(serde_json::from_str::<serde_json::Value>(sample).is_ok(), "{sample}");
    }
}

#[test]
fn resource_with_a_required_reference_tests_the_refusal() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    model(root, &opts("Category", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();
    resource(root, &opts("Product", &args(&["name:string", "category:references"]), None), NOW)
        .unwrap()
        .apply(root, false)
        .unwrap();
    let test = read(root, "tests/products.rs");
    for expected in [
        "async fn products_need_an_existing_category()",
        "\"category_id\": 999",
        "StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY",
        "Some(\"RORS-DB-012\")",
    ] {
        assert!(test.contains(expected), "falta {expected}:\n{test}");
    }
    assert!(!test.contains("are_created_listed_updated_and_deleted"));
}

#[test]
fn resource_in_a_slice_with_actions_keeps_them() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    crate::generate::slice(root, "shop").unwrap();
    resource(root, &opts("Product", &args(&["name:string"]), Some("shop")), NOW).unwrap().apply(root, false).unwrap();
    let actions = read(root, "src/features/shop/actions.rs");
    assert!(actions.contains("name = \"shop.index\"") && actions.contains("fn list_products("), "{actions}");
    assert_eq!(actions.matches("use rors::prelude::*;").count(), 1);
    assert!(actions.contains("use super::records::{Product, ProductForm, ProductId, products};"));
    assert!(!actions.contains("rotas são públicas"), "o aviso vai só num actions.rs novo (a saída da CLI avisa)");
    let module = read(root, "src/features/shop/mod.rs");
    assert_eq!(module.matches("mod actions;").count(), 1, "{module}");
    assert!(read(root, "tests/shop.rs").contains("shop_index_responds"));
}

#[test]
fn resource_refuses_existing_functions_and_page_structs() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    crate::generate::slice(root, "shop").unwrap();
    let actions = root.join("src/features/shop/actions.rs");
    let original = fs::read_to_string(&actions).unwrap();
    fs::write(&actions, format!("{original}\npub async fn list_products() {{}}\n")).unwrap();
    let message = err(resource(root, &opts("Product", &args(&["name:string"]), Some("shop")), NOW));
    assert!(message.contains("a função `list_products` já existe"), "{message}");
    fs::write(&actions, format!("{original}\npub struct ProductsPage;\n")).unwrap();
    let message = err(resource(root, &opts("Product", &args(&["name:string"]), Some("shop")), NOW));
    assert!(message.contains("o struct `ProductsPage` já existe"), "{message}");
    assert!(!root.join("src/features/shop/records.rs").exists(), "nada foi escrito");
}

#[test]
fn a_slice_test_file_in_the_way_is_explained() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    crate::generate::slice(root, "products").unwrap();
    let message = err(model(root, &opts("Product", &args(&["name:string"]), Some("catalog")), NOW));
    assert!(message.contains("tests/products.rs já existe") && message.contains("rors g slice products"), "{message}");
}

#[test]
fn struct_names_match_whole_words_only() {
    assert!(!declares_struct("pub struct ProductForm {", "Product"));
    assert!(!declares_struct("pub struct ProductsPage {", "Product"));
    assert!(declares_struct("pub struct Product {", "Product"));
    assert!(declares_struct("pub struct Product<'a> {", "Product"));
    assert!(declares_struct("    pub struct Product;", "Product"));
}

#[test]
fn rors_dependency_covers_every_database() {
    let version = env!("CARGO_PKG_VERSION");
    let path = Some(Path::new("C:\\x\\rors"));
    assert_eq!(rors_dependency(None, Database::None), format!("rors = \"{version}\""));
    assert_eq!(rors_dependency(path, Database::None), "rors = { path = \"C:/x/rors\" }");
    assert_eq!(
        rors_dependency(None, Database::Sqlite),
        format!("rors = {{ version = \"{version}\", features = [\"sqlite\"] }}")
    );
    assert_eq!(rors_dependency(path, Database::Postgres), "rors = { path = \"C:/x/rors\", features = [\"postgres\"] }");
    assert_eq!(crate::generate::rors_dev_dependency(path, Database::Sqlite), "");
    assert_eq!(
        crate::generate::rors_dev_dependency(path, Database::Postgres),
        "rors = { path = \"C:/x/rors\", features = [\"sqlite\"] }\n"
    );
    assert!(err(Database::parse("mysql")).contains("sqlite, postgres, none"));
}

#[test]
fn invalid_slices_and_column_migrations_are_refused() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    for slice in ["Loja-X", "../x", "a/b"] {
        assert!(
            err(model(root, &opts("Product", &args(&["name:string"]), Some(slice)), NOW)).contains("nome de fatia")
        );
    }
    assert!(!root.join("src/features/products").exists());
    let file = migration_file(
        &migration(root, "AddOwnerToItems", &args(&["owner:references:null", "note:string:null:index"]), NOW)
            .unwrap()
            .plan,
        "add_owner_to_items",
    );
    assert!(
        file.contains("m.add_index(\"items\", &[\"owner_id\"]);")
            && file.contains("m.add_index(\"items\", &[\"note\"]);")
    );
    assert!(!file.contains("add_unique_index"), "{file}");
    assert!(err(migration(root, "RemoveSkuFromProducts", &[], NOW)).contains("informe as colunas a remover"));
    // nomes de arquivo fora do padrão não entram na conta
    fs::write(root.join("db/migrations/m202601011200001_x.rs"), "").unwrap();
    fs::write(root.join("db/migrations/m20260101120000Xfoo.rs"), "").unwrap();
    assert!(existing_migrations(root).unwrap().is_empty());
}

// -------------------------------------------------------------------------------------------
// generate auth
// -------------------------------------------------------------------------------------------

#[test]
fn auth_plans_the_accounts_slice_migrations_config_and_tests() {
    let tmp = project(Database::Sqlite);
    let AuthPlan { plan, warnings } = auth(tmp.path(), "loja", NOW).unwrap();
    // Só o lembrete de produção: nada no projeto conflitou.
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("RORS__APP__URL") && warnings[0].contains("worker"), "{warnings:?}");
    let paths: Vec<String> = plan.preview().into_iter().map(|(p, _)| p).collect();
    for expected in [
        "src/features/accounts/mod.rs",
        "src/features/accounts/slice.toml",
        "src/features/accounts/records.rs",
        "src/features/accounts/actions.rs",
        "src/features/accounts/password_reset.rs",
        "src/features/accounts/templates/password_reset.txt",
        "src/features/accounts/templates/password_reset.html",
        "tests/accounts.rs",
        "config/default.toml",
        "config/test.toml",
        "config/development.toml",
        ".gitignore",
    ] {
        assert!(paths.contains(&expected.to_owned()), "{expected} em {paths:?}");
    }
    // Quatro migrations com carimbos diferentes, todas registradas no `mod.rs`.
    let migrations: Vec<&String> = paths
        .iter()
        .filter(|p| p.starts_with("db/migrations/m") && p.ends_with(".rs") && !p.ends_with("mod.rs"))
        .collect();
    let expected = [
        "db/migrations/m20261206120000_create_users.rs",
        "db/migrations/m20261206120001_create_rors_sessions.rs",
        "db/migrations/m20261206120002_create_password_resets.rs",
        "db/migrations/m20261206120003_create_rors_jobs.rs",
    ];
    assert_eq!(migrations, expected.iter().collect::<Vec<_>>(), "carimbos distintos");
    let mods = plan.content("db/migrations/mod.rs").unwrap();
    for label in ["create_users", "create_rors_sessions", "create_password_resets", "create_rors_jobs"] {
        assert!(mods.contains(&format!("_{label};")), "{mods}");
    }
    // a fila já nasce com as colunas da unicidade (ADR 0045) e a tabela do agendador (ADR 0046)
    let queue = plan.content(expected[3]).unwrap();
    assert!(
        queue.contains(
            "rors::jobs::create_jobs_table(m);\n    rors::jobs::add_job_uniqueness(m);\n    rors::jobs::create_job_schedules_table(m);"
        ),
        "{queue}"
    );
    let resets = plan.content(expected[2]).unwrap();
    assert!(
        resets.contains("use rors::record::OnDelete;") && resets.contains("t.string(\"token_hash\").unique()"),
        "{resets}"
    );

    let lib = plan.content("src/lib.rs").unwrap();
    assert!(lib.contains("        .database()\n        .passwords()\n        .jobs()\n        .mailer()\n"), "{lib}");
    let uses: Vec<usize> = [
        "use rors::auth::PasswordsExt as _;",
        "use rors::jobs::JobsExt as _;",
        "use rors::mailer::MailerExt as _;",
        "use rors::record::DatabaseExt as _;",
    ]
    .iter()
    .map(|u| lib.find(u).unwrap_or_else(|| panic!("{u} em\n{lib}")))
    .collect();
    assert!(uses.is_sorted(), "em ordem alfabética:\n{lib}");
    assert!(plan.content("src/features/mod.rs").unwrap().contains("pub mod accounts;"));
    assert!(plan.content("tests/accounts.rs").unwrap().contains("loja::app()"));
    assert!(!plan.content("tests/accounts.rs").unwrap().contains("__"), "marcadores substituídos");
    let config = plan.content("config/default.toml").unwrap();
    assert!(config.contains("store = \"database\"") && config.contains("path = \"/session\""), "{config}");
    assert!(config.contains("name = \"global\""), "a regra padrão continua valendo:\n{config}");
    assert!(config.contains("path = \"/password\""), "a troca de senha também é limitada:\n{config}");
    assert!(config.contains("path = \"/password/reset\"") && config.contains("limit = \"5/min\""), "{config}");
    let test = plan.content("config/test.toml").unwrap();
    assert!(test.contains("memory_kib = 64") && test.contains("url = \"http://localhost:3000\""), "{test}");
    assert!(test.contains("[mailer]\nfrom = "), "{test}");
    let dev = plan.content("config/development.toml").unwrap();
    assert!(dev.starts_with("[log]") && dev.contains("[mailer]") && dev.contains("worker_in_server = true"), "{dev}");
    assert!(plan.content(".gitignore").unwrap().ends_with("/tmp/mails/\n"));
}

#[test]
fn the_generated_auth_code_fits_the_default_budgets() {
    // O `rors verify` do projeto gerado não deve começar com aviso de `budgets` (RORS-AI-015,
    // 016 e 018) no código que o próprio gerador escreveu.
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    api_tokens(root, "loja", NOW + 1).unwrap().plan.apply(root, false).unwrap();
    email_confirmation(root, "loja", NOW + 2).unwrap().plan.apply(root, false).unwrap();
    // Como o `rors generate` faz depois de gravar: o `rustfmt` do projeto (largura 100) quebra
    // linhas que no template cabem numa só, e o orçamento conta as linhas formatadas.
    let accounts = root.join("src/features/accounts");
    let files: Vec<_> = fs::read_dir(&accounts)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "rs") && !p.ends_with("mod.rs"))
        .collect();
    let status = std::process::Command::new("rustfmt").args(["--edition", "2024"]).args(&files).status();
    assert!(status.is_ok_and(|s| s.success()), "rustfmt formata o código gerado");
    let report = crate::budgets::check(root);
    assert!(report.oversized.is_empty(), "{:?}", report.oversized);
    assert!(report.long_fns.is_empty(), "{:?}", report.long_fns);
    assert!(report.complex_fns.is_empty(), "{:?}", report.complex_fns);
}

#[test]
fn api_tokens_need_the_accounts_slice_and_add_the_module_the_migration_and_the_test() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    assert!(err(api_tokens(root, "loja", NOW)).contains("rode `rors generate auth` antes"));
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();

    let AuthPlan { plan, warnings } = api_tokens(root, "loja", NOW + 1).unwrap();
    plan.apply(root, false).unwrap();
    let module = read(root, "src/features/accounts/mod.rs");
    assert!(
        module.contains("mod api_tokens;")
            && module.contains("mod api_scopes;")
            && module.contains("pub use api_scopes::{ApiAccess, ApiScope};")
            && module.contains("pub use api_tokens::current_api_user;"),
        "{module}"
    );
    let code = read(root, "src/features/accounts/api_tokens.rs");
    assert!(code.contains("pub async fn current_api_user(\n    ctx: &Ctx,\n    session: &Session,\n    token: Option<&BearerToken>,\n    needs: impl Into<ApiAccess>,\n) -> Result<User>"));
    let scopes = read(root, "src/features/accounts/api_scopes.rs");
    assert!(
        scopes.contains("pub const fn on(self, resource: &'static str) -> ApiAccess"),
        "recursos por token (ADR 0208)"
    );
    assert!(scopes.contains("fn a_restricted_token_reaches_only_the_resources_it_lists()"), "{scopes}");
    assert!(code.contains("#[serde(skip)]\n    pub token_hash: String,"), "o hash nunca sai nas respostas");
    let migration = fs::read_dir(root.join("db/migrations"))
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().ends_with("_create_api_tokens.rs"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .expect("migration create_api_tokens");
    assert!(migration.contains("t.string(\"token_hash\").unique();"), "{migration}");
    assert!(migration.contains("on_delete(OnDelete::Cascade)"), "{migration}");
    assert!(migration.contains("t.text(\"resources\").nullable();"), "{migration}");
    assert!(read(root, "tests/api_tokens.rs").contains("TestApp::new(loja::app())"));
    assert!(
        warnings.iter().any(|w| w.contains("Authorization: Bearer")),
        "um aviso do `generate api-tokens` explica o cabeçalho `Authorization: Bearer`"
    );

    assert!(err(api_tokens(root, "loja", NOW + 2)).contains("já tem `mod api_tokens;`"));
}

#[test]
fn email_confirmation_needs_the_accounts_slice_and_adds_the_module_the_migration_the_limits_and_the_test() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    assert!(err(email_confirmation(root, "loja", NOW)).contains("rode `rors generate auth` antes"));
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();

    let AuthPlan { plan, warnings } = email_confirmation(root, "loja", NOW + 1).unwrap();
    plan.apply(root, false).unwrap();
    let module = read(root, "src/features/accounts/mod.rs");
    assert!(
        module.contains("mod email_confirmation;")
            && module.contains("pub use email_confirmation::{SendEmailConfirmation, confirmed_user};")
            && !module.contains("mod email_confirmation_page;"),
        "sem `web/`, sem página: {module}"
    );
    let code = read(root, "src/features/accounts/email_confirmation.rs");
    assert!(code.contains("pub async fn confirmed_user(ctx: &Ctx, session: &Session) -> Result<User>"), "{code}");
    assert!(code.contains("u.email == pending.email"), "o link de um endereço antigo não confirma o novo");
    assert!(read(root, "src/features/accounts/templates/email_confirmation.html").contains("{{ link }}"));
    let migration = fs::read_dir(root.join("db/migrations"))
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().ends_with("_create_email_confirmations.rs"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .expect("migration create_email_confirmations");
    assert!(migration.contains("t.string(\"token_hash\").unique();"), "{migration}");
    assert!(
        migration.contains("t.references(\"user_id\", \"users\").on_delete(OnDelete::Cascade).unique();"),
        "uma confirmação por conta: {migration}"
    );
    // As regras entram depois das do `auth`, sem repetir a `global`.
    let config = read(root, "config/default.toml");
    assert_eq!(config.matches("name = \"global\"").count(), 1, "{config}");
    assert!(config.contains("name = \"request_email_confirmation\"\npath = \"/email/confirmation\"\nmethods = [\"POST\"]\nlimit = \"5/min\""), "{config}");
    let test = read(root, "tests/email_confirmation.rs");
    assert!(test.contains("TestApp::new(loja::app())") && !test.contains("__CRATE__"), "{test}");
    assert!(warnings.iter().any(|w| w.contains("SendEmailConfirmation { user_id: user.id }")), "{warnings:?}");

    assert!(err(email_confirmation(root, "loja", NOW + 2)).contains("já tem `mod email_confirmation;`"));
}

#[test]
fn email_confirmation_adds_the_global_rule_only_when_there_are_no_rules() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    fs::write(root.join("config/default.toml"), "[app]\nname = \"loja\"\n").unwrap();
    email_confirmation(root, "loja", NOW + 1).unwrap().plan.apply(root, false).unwrap();
    let config = read(root, "config/default.toml");
    assert!(config.starts_with("[app]\nname = \"loja\"\n"), "{config}");
    assert_eq!(config.matches("name = \"global\"").count(), 1, "definir regras substitui o padrão: {config}");
    assert!(config.contains("name = \"confirm_email\""), "{config}");

    // Declarado de outro jeito, o limite não é mexido: vira aviso.
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    let declared = "[security.rate_limit]\nenabled = false\n";
    fs::write(root.join("config/default.toml"), declared).unwrap();
    let AuthPlan { plan, warnings } = email_confirmation(root, "loja", NOW + 1).unwrap();
    plan.apply(root, false).unwrap();
    assert_eq!(read(root, "config/default.toml"), declared);
    assert!(warnings.iter().any(|w| w.contains("`POST /email/confirmation`")), "{warnings:?}");
}

#[test]
fn in_a_fullstack_project_email_confirmation_also_adds_its_page() {
    let tmp = fullstack();
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    let AuthPlan { plan, warnings } = email_confirmation(root, "loja", NOW + 1).unwrap();
    plan.apply(root, false).unwrap();
    assert!(read(root, "src/features/accounts/mod.rs").contains("mod email_confirmation_page;"));
    let page = read(root, "src/features/accounts/email_confirmation_page.rs");
    assert!(
        page.contains("#[action(GET \"/email/confirmation/edit\", name = \"accounts.confirm_email_page\")]"),
        "{page}"
    );
    let tsx = read(root, "web/src/pages/accounts/ConfirmEmail.tsx");
    assert!(tsx.contains("routes.accounts.confirm_email()"), "{tsx}");
    assert!(warnings.iter().any(|w| w.contains("rors contracts")), "{warnings:?}");
}

#[test]
fn magic_link_needs_the_accounts_slice_and_adds_the_module_the_migration_the_limits_and_the_test() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    assert!(err(magic_link(root, "loja", NOW)).contains("rode `rors generate auth` antes"));
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();

    let AuthPlan { plan, warnings } = magic_link(root, "loja", NOW + 1).unwrap();
    plan.apply(root, false).unwrap();
    let module = read(root, "src/features/accounts/mod.rs");
    assert!(module.contains("mod magic_link;") && !module.contains("mod magic_link_page;"), "sem `web/`: {module}");
    let code = read(root, "src/features/accounts/magic_link.rs");
    assert!(code.contains("const LINK_TTL_SECS: i64 = 15 * 60;"), "link curto: {code}");
    assert!(code.contains("u.email == pending.email"), "o link de um endereço antigo não abre a conta");
    assert!(code.contains("session.login(user.id.to_string())?;"), "troca o token da sessão");
    assert!(read(root, "src/features/accounts/templates/magic_link.html").contains("{{ link }}"));
    let migration = fs::read_dir(root.join("db/migrations"))
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().ends_with("_create_magic_links.rs"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .expect("migration create_magic_links");
    assert!(migration.contains("t.string(\"token_hash\").unique();"), "{migration}");
    assert!(migration.contains("m.create_table(\"magic_link_emails\""), "a prova de cada endereço: {migration}");
    assert!(code.contains("session.revoke_subject("), "o primeiro login por link encerra as outras sessões");
    let config = read(root, "config/default.toml");
    assert_eq!(config.matches("name = \"global\"").count(), 1, "{config}");
    assert!(config.contains("path = \"/magic_link/preview\""), "{config}");
    assert!(
        config
            .contains("name = \"request_magic_link\"\npath = \"/magic_link\"\nmethods = [\"POST\"]\nlimit = \"5/min\""),
        "{config}"
    );
    let test = read(root, "tests/magic_link.rs");
    assert!(test.contains("TestApp::new(loja::app())") && !test.contains("__CRATE__"), "{test}");
    assert!(warnings.iter().any(|w| w.contains("caixa de e-mail")), "{warnings:?}");

    assert!(err(magic_link(root, "loja", NOW + 2)).contains("já tem `mod magic_link;`"));
}

#[test]
fn rbac_needs_the_accounts_slice_and_adds_the_module_the_tables_and_the_test() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    assert!(err(rbac(root, "loja", NOW)).contains("rode `rors generate auth` antes"));
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();

    let AuthPlan { plan, warnings } = rbac(root, "loja", NOW + 1).unwrap();
    plan.apply(root, false).unwrap();
    let module = read(root, "src/features/accounts/mod.rs");
    assert!(module.contains("mod rbac;"), "{module}");
    assert!(
        module.contains(
            "pub use rbac::{\n    Perm, Role, RoleId, assign_role, create_role, permissions_of, revoke_role, \
             set_role_permissions,\n};"
        ),
        "{module}"
    );
    let code = read(root, "src/features/accounts/rbac.rs");
    assert!(code.contains("#[derive(Debug, Clone, Copy, PartialEq, Eq, Permission)]\npub enum Perm {"), "{code}");
    assert!(code.contains("#[perm(\"roles.manage\")]"), "{code}");
    assert!(code.contains("role_permissions::role_id.in_query(roles, user_roles::role_id)"), "uma consulta só");
    let migration = fs::read_dir(root.join("db/migrations"))
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().ends_with("_create_rbac.rs"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .expect("migration create_rbac");
    assert!(migration.contains("m.add_unique_index(\"user_roles\", &[\"user_id\", \"role_id\"]);"), "{migration}");
    assert!(migration.contains("m.add_unique_index(\"role_permissions\", &[\"role_id\", \"permission\"]);"));
    assert!(migration.contains("t.references(\"user_id\", \"users\").on_delete(OnDelete::Cascade);"));
    let test = read(root, "tests/rbac.rs");
    assert!(test.contains("TestApp::new(loja::app())") && !test.contains("__CRATE__"), "{test}");
    assert!(warnings.iter().any(|w| w.contains("Perm::RolesManage")), "{warnings:?}");

    assert!(err(rbac(root, "loja", NOW + 2)).contains("já tem `mod rbac;`"));
}

#[test]
fn tenant_needs_the_accounts_slice_and_adds_the_tables_the_resolver_and_the_test() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    assert!(err(tenant(root, "loja", NOW)).contains("rode `rors generate auth` antes"));
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();

    let AuthPlan { plan, warnings } = tenant(root, "loja", NOW + 1).unwrap();
    plan.apply(root, false).unwrap();
    let module = read(root, "src/features/accounts/mod.rs");
    assert!(module.contains("mod organizations;"), "{module}");
    assert!(
        module.contains(
            "pub use organizations::{\n    NewOrganization, Organization, OrganizationId, OrganizationTenant, \
             add_member,\n    create_organization, remove_member,\n};"
        ),
        "{module}"
    );
    let lib = read(root, "src/lib.rs");
    assert_eq!(lib.matches(".tenant::<features::accounts::OrganizationTenant>()").count(), 1, "{lib}");
    let code = read(root, "src/features/accounts/organizations.rs");
    assert!(code.contains("impl ResolveTenant for OrganizationTenant"), "{code}");
    assert!(code.contains("rors::tenant_subdomain(ctx, parts)?"), "{code}");
    assert!(code.contains("#[action(GET \"/organization\", name = \"accounts.organization\")]"), "{code}");
    let migration = fs::read_dir(root.join("db/migrations"))
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().ends_with("_create_organizations.rs"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .expect("migration create_organizations");
    assert!(migration.contains("t.string(\"slug\").limit(63).unique();"), "{migration}");
    assert!(migration.contains("m.add_unique_index(\"memberships\", &[\"user_id\", \"organization_id\"]);"));
    assert!(migration.contains("rors::jobs::add_job_tenant(m);"), "a fila do auth ganha o tenant: {migration}");
    let test = read(root, "tests/organizations.rs");
    assert!(test.contains("TestApp::new(loja::app())") && !test.contains("__CRATE__"), "{test}");
    assert!(warnings.iter().any(|w| w.contains("#[record(tenant = \"organization_id\")]")), "{warnings:?}");

    assert!(err(tenant(root, "loja", NOW + 2)).contains("já tem `mod organizations;`"));
}

#[test]
fn tenant_keeps_the_resolver_the_app_already_has_and_the_tenant_column_of_the_queue() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    let lib = read(root, "src/lib.rs").replace(".database()", ".database()\n        .tenant::<features::x::Mine>()");
    fs::write(root.join("src/lib.rs"), &lib).unwrap();
    assert!(err(tenant(root, "loja", NOW + 1)).contains("já liga um resolvedor de tenant"));
    assert!(!root.join("src/features/accounts/organizations.rs").exists(), "nada foi gravado");

    let lib = lib.replace("\n        .tenant::<features::x::Mine>()", "");
    fs::write(root.join("src/lib.rs"), lib).unwrap();
    fs::write(root.join("db/migrations/m99_add_tenant.rs"), "    rors::jobs::add_job_tenant(m);\n").unwrap();
    tenant(root, "loja", NOW + 1).unwrap().plan.apply(root, false).unwrap();
    let migration = fs::read_dir(root.join("db/migrations"))
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().ends_with("_create_organizations.rs"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .expect("migration create_organizations");
    assert!(!migration.contains("add_job_tenant"), "a coluna já existe: {migration}");
}

#[test]
fn a_model_in_the_tenant_gets_the_organization_column_and_a_test_in_its_scope() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let fields = vec!["title:string".to_owned(), "code:string:uniq".to_owned()];
    let in_tenant = DataOpts { tenant: true, ..opts("Ticket", &fields, None) };
    assert!(err(model(root, &in_tenant, NOW)).contains("rode `rors generate tenant` antes"));
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    tenant(root, "loja", NOW + 1).unwrap().plan.apply(root, false).unwrap();
    let refused = check_tenant(root, &parse_fields(&fields).unwrap(), "scaffold").unwrap_err().to_string();
    assert!(refused.contains("vale em `rors generate model` e `resource`"), "{refused}");
    let clash = vec!["organization:references".to_owned()];
    assert!(err(model(root, &DataOpts { tenant: true, ..opts("Ticket", &clash, None) }, NOW + 2)).contains("tire-o"));

    model(root, &in_tenant, NOW + 2).unwrap().apply(root, false).unwrap();
    let records = read(root, "src/features/tickets/records.rs");
    assert!(
        records.contains("tenant = \"organization_id\", belongs_to(Organization)"),
        "o atributo do tenant: {records}"
    );
    assert!(records.contains("use crate::features::accounts::{Organization, OrganizationId};"), "{records}");
    assert!(records.contains("pub organization_id: OrganizationId,"), "{records}");
    let form = records.split("pub struct TicketForm").nth(1).expect("changeset");
    assert!(!form.contains("organization_id"), "o changeset não traz o tenant: {form}");
    let migration = fs::read_dir(root.join("db/migrations"))
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().ends_with("_create_tickets.rs"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .expect("migration create_tickets");
    assert!(
        migration.contains("t.references(\"organization_id\", \"organizations\").on_delete(OnDelete::Cascade);"),
        "{migration}"
    );
    assert!(migration.contains("m.add_index(\"tickets\", &[\"organization_id\"]);"), "{migration}");
    assert!(
        migration.contains("m.add_unique_index(\"tickets\", &[\"organization_id\", \"code\"]);"),
        "único dentro da organização: {migration}"
    );
    assert!(!migration.contains(".unique()"), "sem índice único entre organizações: {migration}");
    let test = read(root, "tests/tickets.rs");
    assert!(test.contains("with_tenant(acme.id.get(), Ticket::create(form(), &db))"), "{test}");
    assert!(test.contains("assert!(Ticket::count(&db).await.is_err()"), "{test}");
}

#[test]
fn a_resource_in_the_tenant_asks_for_login_and_the_organization_in_every_action() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    tenant(root, "loja", NOW + 1).unwrap().plan.apply(root, false).unwrap();
    let fields = vec!["title:string".to_owned()];
    resource(root, &DataOpts { tenant: true, ..opts("Ticket", &fields, None) }, NOW + 2)
        .unwrap()
        .apply(root, false)
        .unwrap();

    let records = read(root, "src/features/tickets/records.rs");
    assert!(records.contains("tenant = \"organization_id\""), "o Record é do tenant: {records}");
    let actions = read(root, "src/features/tickets/actions.rs");
    assert!(actions.starts_with("//! Actions JSON geradas por `rors generate resource --tenant`."), "{actions}");
    assert!(!actions.contains("estas rotas são públicas"), "{actions}");
    assert!(actions.contains("use crate::features::accounts::User;"), "{actions}");
    assert_eq!(actions.matches("fn require_organization()").count(), 1, "{actions}");
    assert_eq!(actions.matches("Current(_user): Current<User>").count(), 5, "o login em cada action: {actions}");
    assert_eq!(actions.matches("    require_organization()?;").count(), 5, "a organização em cada action: {actions}");
    let test = read(root, "tests/tickets.rs");
    assert!(test.contains("use loja::features::accounts::{User, create_organization};"), "{test}");
    assert!(test.contains("fn tickets_live_in_the_organization_of_the_subdomain()"), "{test}");
    assert!(test.contains("on(&bia, Method::GET, globex, &item, None).await.assert_status(StatusCode::NOT_FOUND);"));
    assert!(test.contains(".assert_status(StatusCode::UNAUTHORIZED);"), "{test}");

    // Um segundo recurso na mesma fatia não repete a função.
    let fields = vec!["body:text".to_owned()];
    let second = DataOpts { tenant: true, ..opts("Reply", &fields, Some("tickets")) };
    resource(root, &second, NOW + 3).unwrap().apply(root, false).unwrap();
    let actions = read(root, "src/features/tickets/actions.rs");
    assert_eq!(actions.matches("fn require_organization()").count(), 1, "{actions}");
    assert_eq!(actions.matches("    require_organization()?;").count(), 10, "{actions}");
}

#[test]
fn rename_column_generates_the_expand_and_the_backfill() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let fields = vec!["name:string".to_owned(), "stock:integer".to_owned(), "kind:enum{a,b}".to_owned()];
    model(root, &opts("Product", &fields, None), NOW).unwrap().apply(root, false).unwrap();
    let rename = |field: &'static str, column: &'static str| RenameOpts {
        record: "Product",
        field,
        column,
        phase: RenamePhase::Expand,
    };
    assert!(err(rename_column(root, &rename("stock", "stock"), NOW + 1).map(|p| p.plan)).contains("escolha outro"));
    assert!(err(rename_column(root, &rename("price", "cost"), NOW + 1).map(|p| p.plan)).contains("não tem o campo"));
    assert!(err(rename_column(root, &rename("stock", "name"), NOW + 1).map(|p| p.plan)).contains("já tem o campo"));
    assert!(
        err(rename_column(root, &rename("kind", "category"), NOW + 1).map(|p| p.plan)).contains("ainda não é gerado")
    );
    let other = RenameOpts { record: "Order", field: "stock", column: "quantity", phase: RenamePhase::Expand };
    assert!(err(rename_column(root, &other, NOW + 1).map(|p| p.plan)).contains("não está em"));

    let AuthPlan { plan, warnings } = rename_column(root, &rename("stock", "quantity"), NOW + 1).unwrap();
    plan.apply(root, false).unwrap();
    let records = read(root, "src/features/products/records.rs");
    assert!(records.contains("dual_write(stock = \"quantity\")"), "{records}");
    assert!(records.contains("pub stock: i32,") && !records.contains("pub quantity"), "o campo fica: {records}");
    let migration = fs::read_dir(root.join("db/migrations"))
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().ends_with("_add_quantity_to_products.rs"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .expect("migration add_quantity_to_products");
    assert!(migration.contains("t.integer(\"quantity\").nullable();"), "{migration}");
    let backfill = fs::read_dir(root.join("db/data_migrations"))
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().ends_with("_backfill_products_quantity.rs"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .expect("migration de dados backfill_products_quantity");
    assert!(
        backfill.contains("UPDATE products SET quantity = stock WHERE id > {after} AND id <= {last}"),
        "{backfill}"
    );
    assert!(!backfill.contains("UnimplementedDataMigration"), "a cópia já está escrita: {backfill}");
    assert!(read(root, "src/lib.rs").contains("mod data_migrations;"));
    assert!(warnings.iter().any(|w| w.contains("rors db data")), "{warnings:?}");

    // De novo, a fase "expand" já existe.
    assert!(
        err(rename_column(root, &rename("stock", "amount"), NOW + 2).map(|p| p.plan)).contains("já tem `dual_write`")
    );

    // A fase "switch" pede a "expand" desta mesma coluna nova.
    let switch =
        |column: &'static str| RenameOpts { record: "Product", field: "stock", column, phase: RenamePhase::Switch };
    assert!(err(rename_column(root, &switch("amount"), NOW + 2).map(|p| p.plan)).contains("gere antes a fase"));
    let migrations_before = fs::read_dir(root.join("db/migrations")).unwrap().count();
    let AuthPlan { plan, warnings } = rename_column(root, &switch("quantity"), NOW + 2).unwrap();
    plan.apply(root, false).unwrap();
    let records = read(root, "src/features/products/records.rs");
    assert!(records.contains("dual_write(quantity = \"stock\")"), "{records}");
    assert!(!records.contains("dual_write(stock = "), "o `dual_write` se inverte: {records}");
    assert!(records.contains("pub quantity: i32,") && !records.contains("pub stock:"), "Record e Changeset: {records}");
    assert_eq!(fs::read_dir(root.join("db/migrations")).unwrap().count(), migrations_before, "sem migration nova");
    assert!(warnings.iter().any(|w| w.contains("`.stock` por `.quantity`")), "{warnings:?}");
    let factories = read(root, "db/seeds/factories.rs");
    assert!(
        factories.contains("quantity: 1,") && !factories.contains("stock:"),
        "a factory monta o Changeset: {factories}"
    );
    assert!(err(rename_column(root, &switch("quantity"), NOW + 3).map(|p| p.plan)).contains("gere antes a fase"));
}

#[test]
fn magic_link_adds_the_global_rule_only_when_there_are_no_rules_and_a_page_in_a_fullstack_project() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    let declared = "[security.rate_limit]\nenabled = false\n";
    fs::write(root.join("config/default.toml"), declared).unwrap();
    let AuthPlan { plan, warnings } = magic_link(root, "loja", NOW + 1).unwrap();
    plan.apply(root, false).unwrap();
    assert_eq!(read(root, "config/default.toml"), declared, "declarado de outro jeito, não é mexido");
    assert!(warnings.iter().any(|w| w.contains("`POST /magic_link`")), "{warnings:?}");

    let tmp = fullstack();
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    let AuthPlan { plan, warnings } = magic_link(root, "loja", NOW + 1).unwrap();
    plan.apply(root, false).unwrap();
    assert!(read(root, "src/features/accounts/mod.rs").contains("mod magic_link_page;"));
    let page = read(root, "src/features/accounts/magic_link_page.rs");
    assert!(page.contains("#[action(GET \"/magic_link/edit\", name = \"accounts.magic_link_page\")]"), "{page}");
    let tsx = read(root, "web/src/pages/accounts/MagicLink.tsx");
    assert!(
        tsx.contains("routes.accounts.request_magic_link()")
            && tsx.contains("routes.accounts.sign_in_with_magic_link()"),
        "{tsx}"
    );
    assert!(warnings.iter().any(|w| w.contains("rors contracts")), "{warnings:?}");
}

#[test]
fn auth_never_overwrites_and_keeps_existing_config() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    fs::write(root.join("config/default.toml"), "[security.session]\nstore = \"memory\"\n").unwrap();
    let AuthPlan { plan, warnings } = auth(root, "loja", NOW).unwrap();
    assert_eq!(plan.content("config/default.toml").unwrap().matches("[security.session]").count(), 1);
    assert!(warnings.iter().any(|w| w.contains("store = \"database\"")), "{warnings:?}");
    plan.apply(root, false).unwrap();

    assert!(err(auth(root, "loja", NOW)).contains("já existe"));
    let unchanged = read(root, "src/lib.rs");
    assert_eq!(unchanged.matches(".passwords()").count(), 1);
}

#[test]
fn auth_reuses_jobs_and_mailer_already_in_the_project() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    migration(root, "CreateRorsJobs", &[], NOW).unwrap().plan.apply(root, false).unwrap();
    let lib = read(root, "src/lib.rs").replace(".database()", ".database()\n        .jobs()");
    let lib = lib.replace(
        "use rors::record::DatabaseExt as _;",
        "use rors::jobs::JobsExt as _;\nuse rors::record::DatabaseExt as _;",
    );
    fs::write(root.join("src/lib.rs"), lib).unwrap();
    let dev = format!("{}\n[mailer]\nfrom = \"suporte@loja.exemplo\"\n", read(root, "config/development.toml"));
    fs::write(root.join("config/development.toml"), dev).unwrap();

    let AuthPlan { plan, warnings } = auth(root, "loja", NOW).unwrap();
    let lib = plan.content("src/lib.rs").unwrap();
    assert_eq!(lib.matches(".jobs()").count(), 1, "{lib}");
    assert_eq!(lib.matches("use rors::jobs::JobsExt as _;").count(), 1, "{lib}");
    assert!(lib.contains(".passwords()") && lib.contains(".mailer()"), "{lib}");
    let paths: Vec<String> = plan.preview().into_iter().map(|(p, _)| p).collect();
    assert!(!paths.iter().any(|p| p.contains("m2026") && p.ends_with("_create_rors_jobs.rs")), "{paths:?}");
    let dev = plan.content("config/development.toml").unwrap();
    assert_eq!(dev.matches("[mailer]").count(), 1, "{dev}");
    assert!(dev.contains("suporte@loja.exemplo") && dev.contains("worker_in_server = true"), "{dev}");
    assert!(warnings.iter().any(|w| w.contains("`[mailer]` já existe em config/development.toml")), "{warnings:?}");
}

#[test]
fn auth_refuses_projects_without_database_or_with_a_user_record() {
    let tmp = project(Database::None);
    assert!(err(auth(tmp.path(), "loja", NOW)).contains("não tem banco"));

    let tmp = project(Database::Sqlite);
    model(tmp.path(), &opts("User", &args(&["email:string"]), Some("people")), NOW)
        .unwrap()
        .apply(tmp.path(), false)
        .unwrap();
    assert!(err(auth(tmp.path(), "loja", NOW)).contains("`User` já existe"));
}

#[test]
fn auth_adds_pages_only_to_projects_with_rors_react() {
    let api = project(Database::Sqlite);
    let AuthPlan { plan, .. } = auth(api.path(), "loja", NOW).unwrap();
    assert!(plan.content("src/features/accounts/pages.rs").is_none(), "sem web/, sem páginas");
    assert!(plan.content("web/src/pages/accounts/ResetPassword.tsx").is_none());

    let tmp = tempfile::tempdir().unwrap();
    let opts = NewProject {
        name: "loja",
        preset: "fullstack",
        rors_dep: rors_dependency(None, Database::Sqlite),
        rors_dev_dep: crate::generate::rors_dev_dependency(None, Database::Sqlite),
        database: Database::Sqlite,
    };
    new_project(tmp.path(), &opts).unwrap();
    let AuthPlan { plan, warnings } = auth(tmp.path(), "loja", NOW).unwrap();
    assert!(plan.content("src/features/accounts/mod.rs").unwrap().contains("mod pages;"));
    assert!(plan.content("src/features/accounts/pages.rs").unwrap().contains("\"accounts/SignIn\""));
    assert!(plan.content("web/src/pages/accounts/SignUp.tsx").unwrap().contains("routes.accounts.sign_up()"));
    let reset = plan.content("web/src/pages/accounts/ResetPassword.tsx").unwrap();
    assert!(reset.contains("window.location.hash") && reset.contains("routes.accounts.reset_password()"), "{reset}");
    assert!(plan.content("web/src/pages/accounts/ForgotPassword.tsx").unwrap().contains("request_password_reset()"));
    assert!(plan.content("web/src/pages/accounts/SignIn.tsx").unwrap().contains("forgot_password_page()"));
    let change = plan.content("web/src/pages/accounts/ChangePassword.tsx").unwrap();
    assert!(change.contains("routes.accounts.change_password()") && change.contains("current_password"), "{change}");
    assert!(plan.content("src/features/accounts/pages.rs").unwrap().contains("\"accounts/ChangePassword\""));
    let accounts_test = plan.content("tests/accounts.rs").unwrap();
    assert!(accounts_test.contains("the_account_pages_render_through_the_bridge"));
    assert!(accounts_test.contains("the_change_password_page_needs_a_login"));
    // O teste acrescentado não pode depender dos `use` do template base, que mudam com ele.
    assert!(
        accounts_test.contains("rors::axum::http::Request::builder()"),
        "o teste de contas acrescentado usa o caminho completo de `Request`"
    );
    assert!(warnings.iter().any(|w| w.contains("rors contracts")), "{warnings:?}");

    // `web/` sem o `@rors/react` (projetos do M4.6): sem páginas, com aviso.
    fs::remove_file(tmp.path().join("web/src/rors/index.ts")).unwrap();
    let AuthPlan { plan, warnings } = auth(tmp.path(), "loja", NOW).unwrap();
    assert!(plan.content("web/src/pages/accounts/SignIn.tsx").is_none());
    assert!(warnings.iter().any(|w| w.contains("@rors/react")), "{warnings:?}");
}

#[test]
fn generated_pages_are_listed_in_web_agents_md_so_verify_stays_quiet() {
    let tmp = tempfile::tempdir().unwrap();
    let opts = NewProject {
        name: "loja",
        preset: "fullstack",
        rors_dep: rors_dependency(None, Database::Sqlite),
        rors_dev_dep: crate::generate::rors_dev_dependency(None, Database::Sqlite),
        database: Database::Sqlite,
    };
    new_project(tmp.path(), &opts).unwrap();
    let agents = || fs::read_to_string(tmp.path().join("web/AGENTS.md")).unwrap();
    let before = agents();

    // A simulação anuncia a atualização sem gravar nada.
    let changes = auth(tmp.path(), "loja", NOW).unwrap().plan.apply(tmp.path(), true).unwrap();
    assert!(changes.iter().any(|c| c.path == Path::new("web/AGENTS.md") && c.action == "update"), "{changes:?}");
    assert_eq!(agents(), before);

    let changes = auth(tmp.path(), "loja", NOW).unwrap().plan.apply(tmp.path(), false).unwrap();
    assert!(changes.iter().any(|c| c.path == Path::new("web/AGENTS.md") && c.action == "update"), "{changes:?}");
    assert!(agents().contains("`accounts/SignIn`") && agents().contains("`accounts/ChangePassword`"), "{}", agents());
    assert!(crate::slice_agents::drift(tmp.path()).0.is_empty(), "o `rors verify` não avisa com RORS-AI-010");
}

// -------------------------------------------------------------------------------------------
// generate scaffold
// -------------------------------------------------------------------------------------------

fn fullstack() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let opts = NewProject {
        name: "loja",
        preset: "fullstack",
        rors_dep: rors_dependency(None, Database::Sqlite),
        rors_dev_dep: crate::generate::rors_dev_dependency(None, Database::Sqlite),
        database: Database::Sqlite,
    };
    new_project(tmp.path(), &opts).unwrap();
    tmp
}

const SCAFFOLD_FILES: [&str; 6] = [
    "src/features/products/actions.rs",
    "src/features/products/policies.rs",
    "web/src/pages/products/Index.tsx",
    "web/src/pages/products/Show.tsx",
    "web/src/pages/products/New.tsx",
    "web/src/components/products/ProductForm.tsx",
];

/// As actions de escrita do scaffold gravam o flash que o `AppLayout` mostra na página seguinte
/// (ADR 0263), depois de alterar; as páginas não gravam nada.
fn assert_write_actions_flash(actions: &str, table: &str) {
    for (name, message) in [
        ("create", Some("Registro criado.")),
        ("update", Some("Registro atualizado.")),
        ("delete", Some("Registro apagado.")),
        ("index", None),
        ("show", None),
    ] {
        let route = format!("name = \"{table}.{name}\"");
        let start = actions.find(&route).unwrap_or_else(|| panic!("falta {route}:\n{actions}"));
        let body = actions.get(start..).unwrap().split("\n}\n").next().unwrap();
        match message {
            Some(message) => {
                let notice = format!("flash.notice(\"{message}\")?;\n    Ok(");
                assert!(body.contains("flash: Flash,") && body.contains(&notice), "{name}:\n{body}");
            }
            None => assert!(!body.contains("flash"), "{name}:\n{body}"),
        }
    }
}

#[test]
fn scaffold_adds_pages_form_policy_and_contracts() {
    let tmp = fullstack();
    let root = tmp.path();
    let fields = args(&["name:string", "notes:text:null", "price:integer", "active:boolean", "seen_at:datetime:null"]);
    let changes = scaffold(root, &opts("Product", &fields, None), NOW).unwrap().apply(root, false).unwrap();
    for rel in SCAFFOLD_FILES.iter().chain(&["web/src/pages/products/Edit.tsx", "tests/products.rs"]) {
        assert!(changes.iter().any(|c| c.path == Path::new(rel)), "falta {rel}");
    }

    let records = read(root, "src/features/products/records.rs");
    assert!(records.contains("#[derive(Record, Debug, Clone, PartialEq, Serialize, Contract)]"), "{records}");
    assert!(records.contains("#[derive(Changeset, Debug, Deserialize, Contract)]"), "{records}");
    let module = read(root, "src/features/products/mod.rs");
    assert!(module.contains("mod actions;\nmod policies;\nmod records;"), "{module}");

    let actions = read(root, "src/features/products/actions.rs");
    assert!(actions.contains("use super::policies::manage_product;"), "{actions}");
    for (route, page) in [
        ("GET \"/products\", name = \"products.index\"", Some("products/Index")),
        ("GET \"/products/new\", name = \"products.new\"", Some("products/New")),
        ("GET \"/products/{id}\", name = \"products.show\"", Some("products/Show")),
        ("GET \"/products/{id}/edit\", name = \"products.edit\"", Some("products/Edit")),
        ("POST \"/products\", name = \"products.create\"", None),
        ("PATCH \"/products/{id}\", name = \"products.update\"", None),
        ("DELETE \"/products/{id}\", name = \"products.delete\"", None),
    ] {
        let start = actions.find(route).unwrap_or_else(|| panic!("falta {route}:\n{actions}"));
        let body = actions.get(start..).unwrap().split("\n}\n").next().unwrap();
        // só as que alteram dados passam pela policy; as páginas renderizam o componente certo
        assert_eq!(body.contains("authorize!(manage_product(&ctx))?;"), page.is_none(), "{body}");
        if let Some(page) = page {
            assert!(body.contains(&format!("Page::new(\"{page}\"")), "{body}");
        }
    }
    assert_write_actions_flash(&actions, "products");

    let policies = read(root, "src/features/products/policies.rs");
    assert!(policies.contains("pub fn manage_product(ctx: &Ctx) -> Decision {"), "{policies}");
    // build de depuração E ambiente local: um binário `--release` sem `RORS_ENV` continua negando
    assert!(
        policies.contains("Decision::from(local_development(ctx.env())).with_reason(\"product_policy_not_written\")"),
        "{policies}"
    );
    assert!(
        policies.contains("    cfg!(debug_assertions) && matches!(env, \"development\" | \"test\")\n"),
        "{policies}"
    );
    // a negação fora do desenvolvimento local é testada sem subir a aplicação noutro ambiente
    assert!(
        policies.ends_with(
            "        assert!(local_development(\"development\") && local_development(\"test\"));\n    }\n}\n"
        )
    );

    let form = read(root, "web/src/components/products/ProductForm.tsx");
    for expected in [
        "import type { Product, ProductForm as ProductFormData } from \"@/generated/contracts\";",
        "  notes: null,\n  price: 0,\n  active: false,\n  seen_at: null,\n",
        "<textarea",
        "onChange={(e) => form.setData(\"price\", Number(e.target.value))}",
        "type=\"checkbox\"",
        "type=\"datetime-local\"",
        "form.setData(\"seen_at\", e.target.value === \"\" ? null : `${e.target.value}:00Z`)",
        "onSuccess: (body) => router.visit(routes.products.show({ id: (body as Product).id })),",
    ] {
        assert!(form.contains(expected), "falta {expected}:\n{form}");
    }
    let show = read(root, "web/src/pages/products/Show.tsx");
    assert!(show.contains("useForm(routes.products.delete({ id: product.id }), {})"), "{show}");
    assert!(show.contains("window.confirm("), "{show}");
    let index = read(root, "web/src/pages/products/Index.tsx");
    assert!(index.contains("routes.products.index({ page: page.page + 1 })"), "{index}");

    let test = read(root, "tests/products.rs");
    assert!(test.contains("async fn products_are_created_shown_edited_and_deleted()"), "{test}");
    assert!(test.contains("header(\"X-Inertia\", \"true\")"), "{test}");
    assert!(test.contains("async fn blank_name_is_a_422_with_the_field_error()"), "{test}");
    assert!(!test.contains("in_env"), "o teste HTTP só roda em `test`: {test}");
}

#[test]
fn scaffold_adds_the_list_to_the_menu_once_and_only_with_the_mark() {
    let tmp = fullstack();
    let root = tmp.path();
    let nav_path = "web/src/layouts/nav.ts";
    let fresh = read(root, nav_path);
    assert!(fresh.contains("export const nav: NavLink[] = [\n  // rors:nav\n];\n"), "{fresh}");
    assert!(!fresh.contains("generated/routes"), "sem link, sem o import das rotas (noUnusedLocals): {fresh}");
    scaffold(root, &opts("Product", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();
    scaffold(root, &opts("Order", &args(&["total:integer"]), None), NOW + 1).unwrap().apply(root, false).unwrap();
    let nav = read(root, nav_path);
    assert!(
        nav.ends_with(
            "export const nav: NavLink[] = [\n  { label: \"Products\", href: routes.products.index() },\n  \
             { label: \"Orders\", href: routes.orders.index() },\n  // rors:nav\n];\n"
        ),
        "um link por recurso, na ordem, acima da marca: {nav}"
    );
    assert!(
        nav.starts_with(
            "import type { Route } from \"@rors/react\";\nimport { routes } from \"@/generated/routes\";\n\n"
        ),
        "o import das rotas uma vez, no bloco de imports: {nav}"
    );
    // O mesmo link não entra duas vezes.
    let again = with_nav(&nav, "Product");
    assert_eq!(again, None);
    // Sem a marca, o menu é do projeto: o scaffold não mexe.
    let tmp = fullstack();
    let root = tmp.path();
    let edited = fresh.replace("  // rors:nav\n", "");
    fs::write(root.join(nav_path), &edited).unwrap();
    let changes =
        scaffold(root, &opts("Product", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();
    assert!(!changes.iter().any(|c| c.path == Path::new(nav_path)), "sem a marca, intocado");
    assert_eq!(read(root, nav_path), edited);
    // Sem o nav.ts (projeto anterior ao menu), o scaffold segue sem ele.
    let tmp = fullstack();
    let root = tmp.path();
    fs::remove_file(root.join(nav_path)).unwrap();
    scaffold(root, &opts("Product", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();
    assert!(!root.join(nav_path).exists());
    // Os dois layouts mostram o menu.
    let layout = include_str!("../templates/web/src/layouts/AppLayout.tsx");
    let auth_layout = include_str!("../templates/auth/AppLayout.tsx");
    for text in [layout, auth_layout] {
        assert!(text.contains("import { nav } from \"./nav\";") && text.contains("{nav.map((link) => ("), "{text}");
    }
}

/// O `with_nav_link` de um Record, pelo nome.
fn with_nav(text: &str, record: &str) -> Option<String> {
    let table = super::Names::new(record, None).unwrap().table;
    super::scaffold::with_nav_link(
        text,
        &heck::ToTitleCase::to_title_case(table.as_str()),
        &format!("routes.{table}.index()"),
    )
}

#[test]
fn scaffold_needs_a_frontend_and_form_friendly_fields() {
    let tmp = project(Database::Sqlite);
    let message = err(scaffold(tmp.path(), &opts("Product", &args(&["name:string"]), None), NOW));
    assert!(message.contains("não tem frontend") && message.contains("rors generate resource"), "{message}");

    let tmp = fullstack();
    let root = tmp.path();
    let message = err(scaffold(root, &opts("Product", &args(&["name:string", "photo:binary:null"]), None), NOW));
    assert!(message.contains("`photo:binary:null` é `binary`"), "{message}");
    let message = err(scaffold(root, &opts("Product", &args(&["name:string", "specs:json"]), None), NOW));
    assert!(message.contains("`specs:json` é `json`") && message.contains("rors generate resource"), "{message}");
    for name in ["Route", "Props", "Errors"] {
        let message = err(scaffold(root, &opts(name, &args(&["name:string"]), None), NOW));
        assert!(message.contains("já usa em TypeScript"), "{name}: {message}");
    }
    assert!(!root.join("src/features/products").exists());
}

#[test]
fn scaffold_never_overwrites_pages_or_policies() {
    let tmp = fullstack();
    let root = tmp.path();
    fs::create_dir_all(root.join("web/src/pages/products")).unwrap();
    fs::write(root.join("web/src/pages/products/Show.tsx"), "// do usuário\n").unwrap();
    let message = err(scaffold(root, &opts("Product", &args(&["name:string"]), None), NOW));
    assert!(message.contains("web/src/pages/products/Show.tsx"), "{message}");
    assert!(!root.join("src/features/products").exists(), "nada foi escrito");
    assert_eq!(read(root, "web/src/pages/products/Show.tsx"), "// do usuário\n");
    fs::remove_dir_all(root.join("web/src/pages/products")).unwrap();

    // uma fatia com policies.rs: a policy nova entra no fim, a do usuário fica
    fs::create_dir_all(root.join("src/features/shop")).unwrap();
    fs::write(root.join("src/features/shop/mod.rs"), "mod policies;\n").unwrap();
    fs::write(
        root.join("src/features/shop/policies.rs"),
        "use rors::prelude::*;\n\npub fn open(_: &Ctx) -> bool {\n    true\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn x() {}\n}\n",
    )
    .unwrap();
    scaffold(root, &opts("Product", &args(&["name:string"]), Some("shop")), NOW).unwrap().apply(root, false).unwrap();
    let policies = read(root, "src/features/shop/policies.rs");
    assert!(policies.starts_with("use rors::prelude::*;\n\npub fn open(") && policies.contains("fn manage_product("));
    // nenhum item depois de um módulo de teste (`clippy::items_after_test_module`)
    let first_test = policies.find("#[cfg(test)]").unwrap();
    assert!(policies.find("fn manage_product(").unwrap() < first_test, "{policies}");
    assert!(policies.find("fn local_development(").unwrap() < first_test, "{policies}");
    assert!(policies.ends_with("mod tests {\n    #[test]\n    fn x() {}\n}\n"), "{policies}");
    let module = read(root, "src/features/shop/mod.rs");
    assert_eq!(module.matches("mod policies;").count(), 1, "{module}");

    // um segundo scaffold na mesma fatia soma a sua policy e as suas rotas
    scaffold(root, &opts("Tag", &args(&["name:string"]), Some("shop")), NOW + 1).unwrap().apply(root, false).unwrap();
    let policies = read(root, "src/features/shop/policies.rs");
    assert!(policies.contains("fn manage_product(") && policies.contains("fn manage_tag("), "{policies}");
    assert_eq!(policies.matches("use rors::prelude::*;").count(), 1, "{policies}");
    assert_eq!(policies.matches("fn local_development(").count(), 1, "{policies}");
    assert_eq!(policies.matches("mod generated_policy_tests").count(), 1, "{policies}");
    assert!(policies.find("fn manage_tag(").unwrap() < policies.find("#[cfg(test)]").unwrap(), "{policies}");
    let actions = read(root, "src/features/shop/actions.rs");
    assert!(actions.contains("use super::policies::manage_tag;") && actions.contains("fn list_products("));
}

#[test]
fn scaffold_with_a_required_reference_tests_the_refusal() {
    let tmp = fullstack();
    let root = tmp.path();
    model(root, &opts("Category", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();
    scaffold(root, &opts("Product", &args(&["name:string", "category:references"]), None), NOW + 1)
        .unwrap()
        .apply(root, false)
        .unwrap();
    let test = read(root, "tests/products.rs");
    assert!(test.contains("async fn products_need_an_existing_category()"), "{test}");
    assert!(!test.contains("are_created_shown_edited_and_deleted"), "{test}");
    let form = read(root, "web/src/components/products/ProductForm.tsx");
    assert!(form.contains("category_id: 0,") && form.contains("step=\"1\""), "{form}");
}

// -------------------------------------------------------------------------------------------
// generate api
// -------------------------------------------------------------------------------------------

fn api_opts<'a>(record: &'a str, version: &'a str) -> ApiOpts<'a> {
    ApiOpts { record, version, crate_name: "loja" }
}

#[test]
fn api_wraps_an_existing_record_in_a_versioned_resource() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let fields = args(&["name:string", "price:integer", "born_on:date:null"]);
    model(root, &opts("Product", &fields, None), NOW).unwrap().apply(root, false).unwrap();
    let changes = api(root, &api_opts("Product", "v1")).unwrap().apply(root, false).unwrap();
    for rel in [
        "src/features/products/api/mod.rs",
        "src/features/products/api/v1/mod.rs",
        "src/features/products/api/v1/products.rs",
        "src/features/products/policies.rs",
        "tests/api_v1_products.rs",
    ] {
        assert!(changes.iter().any(|c| c.path == Path::new(rel)), "falta {rel}");
    }
    assert!(read(root, "src/features/products/api/mod.rs").ends_with("\nmod v1;\n"));
    assert!(read(root, "src/features/products/api/v1/mod.rs").ends_with("\nmod products;\n"));
    let module = read(root, "src/features/products/mod.rs");
    assert!(module.contains("mod api;") && module.contains("mod policies;"), "{module}");

    let code = read(root, "src/features/products/api/v1/products.rs");
    for expected in [
        "use rors::record::Date;",
        "use crate::features::products::policies::manage_product;",
        "use crate::features::products::records::{Product, ProductForm, ProductId, products};",
        "#[derive(Debug, Serialize, Contract)]\npub struct ProductResource {\n    pub id: ProductId,\n    pub name: String,\n    pub price: i32,\n    pub born_on: Option<Date>,\n    pub created_at: Timestamp,\n    pub updated_at: Timestamp,\n}",
        "            born_on: product.born_on,\n",
        "Ok((links.next(page.next_cursor.as_deref()), fields.select_items(page.map(ProductResource::from))))",
        // paginação por cursor (ADR 0072): sem total nem deslocamento
        "#[derive(Debug, Deserialize, Contract)]\n#[serde(deny_unknown_fields)]\n#[contract(rename = \"ProductResourceListParams\")]\npub struct ListParams {",
        "    pub cursor: Option<String>,\n",
        "    pub limit: Option<u32>,\n",
        // ordenação pedida pelo cliente, com o cursor preso à ordem (ADR 0193): `Option<Date>` fica de fora
        "    pub sort: Option<Sorting>,\n",
        "const SORTABLE: &[&str] = &[\"id\", \"name\", \"price\", \"created_at\", \"updated_at\"];",
        "params.limit.unwrap_or(20).min(100)",
        "        None => query.cursor_page(cursor, limit, db).await?,\n",
        "        Some((\"price\", sort)) => query.cursor_page_by(products::price, sort, cursor, limit, db).await?,\n",
        // filtros declarados na query (ADR 0194): igualdade no texto, intervalo nos números e datas
        "    #[serde(rename = \"filter[name]\")]\n    pub filter_name: Option<String>,\n",
        "    #[serde(rename = \"filter[price][gte]\")]\n    pub filter_price_gte: Option<i32>,\n",
        "    #[serde(rename = \"filter[created_at][lte]\")]\n    pub filter_created_at_lte: Option<Timestamp>,\n",
        "    if let Some(value) = params.filter_price_lte.take() {\n        query = query.filter(products::price.le(value));\n    }\n",
        "fn filtered(mut query: QueryOf<Product>, params: &mut ListParams) -> QueryOf<Product> {",
        // o `///` de cada action vira o `summary` no OpenAPI (ADR 0075)
        "/// Lista os `Product` em páginas por cursor.\n#[action(GET",
        "-> Result<(PageLinks, Sparse<CursorPage<ProductResource>>)>",
        "let page = page_of(Product::query(), params, &ctx.db()).await?;",
        // `?fields=` na lista, pelo `ListParams`, e no `show`, pelo extrator (ADR 0309)
        "    pub fields: Option<Fields>,\n",
        "    let fields = params.fields.take().unwrap_or_default();\n",
        "fields.select_items(page.map(ProductResource::from))",
        "Path(id): Path<ProductId>, fields: Fields) -> Result<Sparse<ProductResource>> {",
        "Ok(fields.select(ProductResource::from(Product::find(id, &ctx.db()).await?)))",
        ") -> Result<Created<ProductResource>> {",
        "    let location = format!(\"/api/v1/products/{}\", product.id);\n    Ok(Created::new(ProductResource::from(product)).at(location))",
        "-> Result<NoContent> {",
        // `If-Match` no `update`, com o `ETag` do `show` (ADR 0332)
        "    if_match: IfMatch,\n",
        ") -> Result<(ETag, Json<ProductResource>)> {",
        "    if_match.check(&ETag::of_json(&ProductResource::from(product.clone()))?)?;\n    product.update(form, &db).await?;",
        "    Ok((ETag::of_json(&updated)?, Json(updated)))",
        // e no `delete` (ADR 0333)
        "    if_match.check(&ETag::of_json(&ProductResource::from(product.clone()))?)?;\n    product.delete(&db).await?;",
    ] {
        assert!(code.contains(expected), "falta {expected}:\n{code}");
    }
    for absent in ["filter[id]", "filter[born_on]", "filter[name][contains]"] {
        assert!(!code.contains(absent), "{absent} não é filtro:\n{code}");
    }
    for (route, writes) in [
        ("GET \"/api/v1/products\", name = \"api.v1.products.index\"", false),
        ("GET \"/api/v1/products/{id}\", name = \"api.v1.products.show\"", false),
        ("POST \"/api/v1/products\", name = \"api.v1.products.create\"", true),
        ("PATCH \"/api/v1/products/{id}\", name = \"api.v1.products.update\"", true),
        ("DELETE \"/api/v1/products/{id}\", name = \"api.v1.products.delete\"", true),
    ] {
        let start = code.find(route).unwrap_or_else(|| panic!("falta {route}:\n{code}"));
        let body = code.get(start..).unwrap().split("\n}\n").next().unwrap();
        assert_eq!(body.contains("authorize!(manage_product(&ctx))?;"), writes, "{body}");
    }
    let policies = read(root, "src/features/products/policies.rs");
    assert!(policies.contains("pub fn manage_product(ctx: &Ctx) -> Decision {"), "{policies}");

    let test = read(root, "tests/api_v1_products.rs");
    assert!(test.contains("async fn products_are_created_read_updated_and_deleted_through_the_v1_api()"), "{test}");
    assert!(test.contains("json!({ \"name\": \"Exemplo\", \"price\": 1, \"born_on\": \"2026-01-15\" })"), "{test}");
    assert!(test.contains("async fn blank_name_is_a_422_with_the_field_error()"), "{test}");
    assert!(test.contains(".header(\"if-match\", if_match)"), "o teste gerado confere o If-Match:\n{test}");
    assert!(test.contains("Some(\"RORS-WEB-412\")"), "{test}");
    assert!(
        test.contains("rors::axum::http::Request::delete("),
        "o teste gerado confere o If-Match no delete:\n{test}"
    );
}

#[test]
fn api_reuses_the_slice_policy_and_adds_versions_side_by_side() {
    let tmp = fullstack();
    let root = tmp.path();
    scaffold(root, &opts("Product", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();
    let before = read(root, "src/features/products/policies.rs");
    let changes = api(root, &api_opts("Product", "v1")).unwrap().apply(root, false).unwrap();
    assert!(!changes.iter().any(|c| c.path == Path::new("src/features/products/policies.rs")), "policy reaproveitada");
    assert_eq!(read(root, "src/features/products/policies.rs"), before);

    api(root, &api_opts("Product", "v2")).unwrap().apply(root, false).unwrap();
    assert!(read(root, "src/features/products/api/mod.rs").ends_with("\nmod v1;\nmod v2;\n"));
    let v2 = read(root, "src/features/products/api/v2/products.rs");
    assert!(v2.contains("pub struct ProductResourceV2 {") && v2.contains("name = \"api.v2.products.index\""));
    assert!(v2.contains("pub async fn list_products_v2("), "{v2}");

    let message = err(api(root, &api_opts("Product", "v2")));
    assert!(message.contains("src/features/products/api/v2/products.rs já existe"), "{message}");
}

#[test]
fn api_mistakes_are_explained_before_writing() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let message = err(api(root, &api_opts("Product", "v1")));
    assert!(message.contains("o Record `Product` não existe") && message.contains("rors generate model Product"));
    model(root, &opts("Product", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();
    for version in ["1", "v0", "v01", "v1000", "v1a", "../v1"] {
        assert!(err(api(root, &api_opts("Product", version))).contains("inválida"), "{version}");
    }

    // Record escrito à mão, sem changeset ou com um tipo que o teste não sabe preencher
    let records = "src/features/products/records.rs";
    let original = read(root, records);
    let without_form = original.split("/// Dados aceitos").next().unwrap().to_owned();
    fs::write(root.join(records), &without_form).unwrap();
    let message = err(api(root, &api_opts("Product", "v1")));
    assert!(message.contains("o changeset `ProductForm` não existe"), "{message}");
    fs::write(
        root.join(records),
        original.replace("    pub name: String,\n}", "    pub name: String,\n    pub tags: Vec<String>,\n}"),
    )
    .unwrap();
    let message = err(api(root, &api_opts("Product", "v1")));
    assert!(message.contains("`tags: Vec<String>`"), "{message}");
    assert!(!root.join("src/features/products/api").exists(), "nada foi escrito");
}

#[test]
fn api_fills_a_json_field_of_a_generated_record_with_an_object() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let fields = args(&["name:string", "specs:json", "notes:json:null"]);
    model(root, &opts("Gadget", &fields, None), NOW).unwrap().apply(root, false).unwrap();
    api(root, &api_opts("Gadget", "v1")).unwrap().apply(root, false).unwrap();
    let code = read(root, "src/features/gadgets/api/v1/gadgets.rs");
    assert!(code.contains("    pub specs: rors::record::Json<rors::serde_json::Value>,\n"), "{code}");
    let test = read(root, "tests/api_v1_gadgets.rs");
    assert!(test.contains("\"specs\": {\"chave\": \"valor\"}"), "{test}");
}

#[test]
fn uuid_fields_reach_the_record_the_factory_the_api_and_the_scaffold_form() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let fields = args(&["name:string", "public_id:uuid:uniq", "parent:uuid:null"]);
    model(root, &opts("Gadget", &fields, None), NOW).unwrap().apply(root, false).unwrap();
    let records = read(root, "src/features/gadgets/records.rs");
    assert!(records.contains("    pub public_id: rors::record::Uuid,\n"), "{records}");
    assert!(records.contains("    pub parent: Option<rors::record::Uuid>,\n"), "{records}");
    let factories = read(root, "db/seeds/factories.rs");
    assert!(factories.contains("public_id: rors::record::Uuid::now_v7(),"), "um valor por linha: {factories}");
    api(root, &api_opts("Gadget", "v1")).unwrap().apply(root, false).unwrap();
    let test = read(root, "tests/api_v1_gadgets.rs");
    assert!(test.contains("\"public_id\": \"0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b\""), "{test}");

    let tmp = fullstack();
    let root = tmp.path();
    scaffold(root, &opts("Coupon", &args(&["code:uuid:uniq"]), None), NOW).unwrap().apply(root, false).unwrap();
    let form = read(root, "web/src/components/coupons/CouponForm.tsx");
    assert!(form.contains("type=\"text\"\n            maxLength={36}"), "{form}");
}

#[test]
fn api_imports_ids_of_other_slices_and_tests_the_missing_reference() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    model(root, &opts("Category", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();
    let fields = args(&["title:string", "category:references"]);
    model(root, &opts("Item", &fields, None), NOW + 1).unwrap().apply(root, false).unwrap();
    api(root, &api_opts("Item", "v1")).unwrap().apply(root, false).unwrap();
    let code = read(root, "src/features/items/api/v1/items.rs");
    assert!(code.contains("use crate::features::categories::CategoryId;"), "{code}");
    assert!(code.contains("    pub category_id: CategoryId,\n"), "{code}");
    let test = read(root, "tests/api_v1_items.rs");
    assert!(test.contains("async fn the_v1_api_needs_an_existing_category()"), "{test}");
    assert!(!test.contains("are_created_read_updated_and_deleted"), "{test}");
}

#[test]
fn mailer_plans_the_structs_templates_and_module_in_an_existing_slice() {
    let tmp = project(Database::Sqlite);
    crate::generate::slice(tmp.path(), "accounts").unwrap();
    // Sem `.i18n(..)`: o assunto é uma constante (ADR 0049).
    let lib = read(tmp.path(), "src/lib.rs").replace(".i18n(rors::locales!())", "");
    fs::write(tmp.path().join("src/lib.rs"), lib).unwrap();
    let MailerPlan { plan, warnings } =
        mailer(tmp.path(), "accounts", &args(&["boas_vindas", "pedido_enviado"])).unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains(".mailer()"), "{warnings:?}");
    let paths: Vec<String> = plan.preview().into_iter().map(|(p, _)| p).collect();
    assert_eq!(
        paths,
        [
            "src/features/accounts/templates/boas_vindas.txt",
            "src/features/accounts/templates/boas_vindas.html",
            "src/features/accounts/templates/pedido_enviado.txt",
            "src/features/accounts/templates/pedido_enviado.html",
            "src/features/accounts/mailers.rs",
            "src/features/accounts/mod.rs",
        ]
    );
    let code = plan.content("src/features/accounts/mailers.rs").unwrap();
    assert!(code.starts_with("//! E-mails da fatia"), "{code}");
    assert!(code.contains("use rors::mailer::MailError;\nuse rors::prelude::*;\n"), "{code}");
    for (email, ty, subject) in
        [("boas_vindas", "BoasVindasMail", "Boas vindas"), ("pedido_enviado", "PedidoEnviadoMail", "Pedido enviado")]
    {
        assert!(
            code.contains(&format!(
                "#[mail(text = \"templates/{email}.txt\", html = \"templates/{email}.html\")]\npub struct {ty} {{"
            )),
            "{code}"
        );
        assert!(code.contains(&format!("pub const SUBJECT: &str = \"{subject}\";")), "{code}");
        assert!(code.contains(&format!("mod {email}_tests {{")), "{code}");
        assert!(
            code.contains(&format!(
                "#[rors::mailer::mail_preview]\npub fn preview_{email}() -> Result<Mail, MailError> {{"
            )),
            "{code}"
        );
        assert!(plan.content(&format!("src/features/accounts/templates/{email}.txt")).unwrap().contains("{{ name }}"));
    }
    assert!(plan.content("src/features/accounts/mod.rs").unwrap().contains("pub mod mailers;"));
}

#[test]
fn mailer_takes_the_subject_from_i18n_when_the_app_uses_it() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    crate::generate::slice(root, "user_accounts").unwrap();
    assert!(read(root, "src/lib.rs").contains(".i18n(rors::locales!())"));
    let plan = mailer(root, "user_accounts", &args(&["boas_vindas"])).unwrap().plan;
    let code = plan.content("src/features/user_accounts/mailers.rs").unwrap();
    let key = "user-accounts-mail-boas-vindas-subject";
    assert!(code.contains(&format!("Mail::new(to, t!(locale, \"{key}\")).with_template(self)")), "{code}");
    assert!(code.contains("pub fn to_mail(&self, locale: &Locale, to: impl Into<String>)"), "{code}");
    assert!(!code.contains("SUBJECT"), "{code}");
    assert!(code.contains("assert_eq!(mail.subject(), \"Boas vindas\");"), "{code}");
    assert!(code.contains("I18n::new(rors::locales!(), \"pt-BR\")"), "{code}");
    let pt = plan.content("config/locales/pt-BR/mailers.ftl").unwrap();
    assert!(pt.ends_with(&format!("\n{key} = Boas vindas\n")) && !pt.contains("Traduza"), "{pt}");
    let en = plan.content("config/locales/en/mailers.ftl").unwrap();
    assert!(en.contains(&format!("# Traduza: copiado do idioma padrão.\n{key} = Boas vindas\n")), "{en}");
    plan.apply(root, false).unwrap();

    // Um segundo e-mail acrescenta ao mesmo `.ftl`; a chave repetida recusa tudo.
    let plan = mailer(root, "user_accounts", &args(&["aviso"])).unwrap().plan;
    let pt = plan.content("config/locales/pt-BR/mailers.ftl").unwrap();
    assert!(pt.contains(key) && pt.contains("user-accounts-mail-aviso-subject = Aviso"), "{pt}");
    fs::write(root.join("config/locales/en/mailers.ftl"), "user-accounts-mail-outro-subject = X\n").unwrap();
    assert!(
        err(mailer(root, "user_accounts", &args(&["outro"]))).contains("já existe em config/locales/en/mailers.ftl")
    );
}

#[test]
fn mailer_appends_to_an_existing_mailers_file_and_never_overwrites() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    crate::generate::slice(root, "accounts").unwrap();
    fs::write(root.join("src/features/accounts/mailers.rs"), "//! Meus e-mails.\n\npub const X: u8 = 1;\n").unwrap();
    let plan = mailer(root, "accounts", &args(&["boas_vindas"])).unwrap().plan;
    let code = plan.content("src/features/accounts/mailers.rs").unwrap();
    assert!(code.starts_with("//! Meus e-mails.\n"), "{code}");
    assert!(code.contains("use rors::mailer::MailError;") && code.contains("use rors::prelude::*;"), "{code}");
    assert!(code.contains("pub const X: u8 = 1;") && code.contains("pub struct BoasVindasMail {"), "{code}");
    plan.apply(root, false).unwrap();
    assert_eq!(read(root, "src/features/accounts/mod.rs").matches("pub mod mailers;").count(), 1);

    // de novo: o struct já existe
    assert!(err(mailer(root, "accounts", &args(&["boas_vindas"]))).contains("`BoasVindasMail` já existe"));
    // template solto com o nome de um e-mail novo
    fs::write(root.join("src/features/accounts/templates/aviso.txt"), "meu").unwrap();
    assert!(err(mailer(root, "accounts", &args(&["aviso"]))).contains("aviso.txt já existe"));
    assert_eq!(read(root, "src/features/accounts/templates/aviso.txt"), "meu");
    // com `.mailer()` no app, nenhum aviso
    let lib = read(root, "src/lib.rs").replace("rors::App::builder()", "rors::App::builder().mailer()");
    fs::write(root.join("src/lib.rs"), lib).unwrap();
    assert!(mailer(root, "accounts", &args(&["outro"])).unwrap().warnings.is_empty());
}

#[test]
fn mailer_validates_the_slice_and_the_names() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    assert!(err(mailer(root, "accounts", &args(&["boas_vindas"]))).contains("rors generate slice accounts"));
    crate::generate::slice(root, "accounts").unwrap();
    assert!(err(mailer(root, "accounts", &[])).contains("ao menos um e-mail"));
    assert!(err(mailer(root, "accounts", &args(&["BoasVindas"]))).contains("nome de e-mail inválido"));
    assert!(err(mailer(root, "accounts", &args(&["../x"]))).contains("nome de e-mail inválido"));
    assert!(err(mailer(root, "accounts", &args(&["match"]))).contains("reservado"));
    assert!(err(mailer(root, "accounts", &args(&["a", "a"]))).contains("duas vezes"));
    assert!(err(mailer(root, "Accounts", &args(&["a"]))).contains("nome de fatia inválido"));
    let many: Vec<String> = (0..21).map(|i| format!("e{i}")).collect();
    assert!(err(mailer(root, "accounts", &many)).contains("no máximo 20"));
}

fn job_opts<'a>(name: &'a str, queue: Option<&'a str>, cron: Option<&'a str>) -> JobOpts<'a> {
    JobOpts { slice: "orders", name, queue, cron, crate_name: "loja" }
}

#[test]
fn job_plans_the_struct_the_test_the_queue_table_and_the_builder_call() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    crate::generate::slice(root, "orders").unwrap();
    let JobPlan { plan, warnings } = job(root, &job_opts("SendInvoice", None, None), NOW).unwrap();
    assert!(warnings.iter().any(|w| w.contains("rors db migrate")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("worker")), "{warnings:?}");
    let paths: Vec<String> = plan.preview().into_iter().map(|(p, _)| p).collect();
    assert_eq!(
        paths,
        [
            "src/features/orders/jobs.rs",
            "src/features/orders/mod.rs",
            "tests/job_send_invoice.rs",
            "db/migrations/m20261206120000_create_rors_jobs.rs",
            "db/migrations/mod.rs",
            "src/lib.rs",
        ]
    );
    let code = plan.content("src/features/orders/jobs.rs").unwrap();
    assert!(
        code.contains(
            "#[derive(Debug, Serialize, Deserialize, Job)]\n#[serde(deny_unknown_fields)]\npub struct SendInvoice {"
        ),
        "{code}"
    );
    assert!(code.contains("impl Perform for SendInvoice {"), "{code}");
    assert!(plan.content("src/features/orders/mod.rs").unwrap().contains("pub mod jobs;"));
    let test = plan.content("tests/job_send_invoice.rs").unwrap();
    assert!(test.contains("use loja::features::orders::jobs::SendInvoice;"), "{test}");
    assert!(test.contains("SendInvoice { id: 1 }.enqueue(&app.ctx().db())"), "{test}");
    let lib = plan.content("src/lib.rs").unwrap();
    assert!(lib.contains(".database()\n        .jobs()") || lib.contains(".database().jobs()"), "{lib}");
    assert!(lib.contains("use rors::jobs::JobsExt as _;"), "{lib}");
    assert!(
        plan.content("db/migrations/m20261206120000_create_rors_jobs.rs")
            .unwrap()
            .contains("create_job_schedules_table")
    );
}

#[test]
fn job_with_cron_and_queue_is_a_unit_struct_with_default() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    crate::generate::slice(root, "orders").unwrap();
    let plan = job(root, &job_opts("Nightly", Some("reports"), Some("30 3 * * *")), NOW).unwrap().plan;
    let code = plan.content("src/features/orders/jobs.rs").unwrap();
    assert!(
        code.contains("#[derive(Debug, Default, Serialize, Deserialize, Job)]\n#[job(cron = \"30 3 * * *\", queue = \"reports\")]\npub struct Nightly;"),
        "{code}"
    );
    assert!(plan.content("tests/job_nightly.rs").unwrap().contains("    Nightly.enqueue(&app.ctx().db())"));
    plan.apply(root, false).unwrap();

    // a segunda vez: nem migration nem `.jobs()` de novo, e o arquivo recebe o job novo no fim
    let JobPlan { plan, warnings } = job(root, &job_opts("Cleanup", None, None), NOW + 60).unwrap();
    let paths: Vec<String> = plan.preview().into_iter().map(|(p, _)| p).collect();
    assert_eq!(paths, ["src/features/orders/jobs.rs", "tests/job_cleanup.rs"], "{warnings:?}");
    let code = plan.content("src/features/orders/jobs.rs").unwrap();
    assert!(code.contains("pub struct Nightly;") && code.contains("pub struct Cleanup {"), "{code}");
    assert_eq!(code.matches("use rors::prelude::*;").count(), 1, "{code}");
    assert!(err(job(root, &job_opts("Nightly", None, None), NOW)).contains("`Nightly` já existe"));
}

#[test]
fn job_validates_the_project_the_slice_and_the_options() {
    let none = project(Database::None);
    assert!(err(job(none.path(), &job_opts("SendInvoice", None, None), NOW)).contains("não tem banco"));
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    assert!(err(job(root, &job_opts("SendInvoice", None, None), NOW)).contains("rors generate slice orders"));
    crate::generate::slice(root, "orders").unwrap();
    assert!(err(job(root, &job_opts("send_invoice", None, None), NOW)).contains("CamelCase"));
    assert!(err(job(root, &job_opts("SendInvoice", Some("Alta"), None), NOW)).contains("fila inválida"));
    assert!(err(job(root, &job_opts("SendInvoice", None, Some("61 * * * *")), NOW)).contains("cron inválido"));
    assert!(err(job(root, &job_opts("SendInvoice", None, Some("\" ; x")), NOW)).contains("cron inválido"));
}

#[test]
fn with_accounts_the_scaffold_and_the_api_require_a_login_and_pass_the_user_to_the_policy() {
    let tmp = fullstack();
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    scaffold(root, &opts("Product", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();

    let policies = read(root, "src/features/products/policies.rs");
    assert!(policies.contains("use crate::features::accounts::User;"), "{policies}");
    assert!(policies.contains("pub fn manage_product(ctx: &Ctx, _user: &User) -> Decision {"), "{policies}");
    assert!(policies.contains("with_reason(\"product_policy_not_written\")"), "continua negando fora do local");
    let actions = read(root, "src/features/products/actions.rs");
    assert!(actions.contains("use crate::features::accounts::current_user;"), "{actions}");
    let guard = "let user = current_user(&ctx, &session).await?;\n    authorize!(manage_product(&ctx, &user))?;";
    assert_eq!(actions.matches(guard).count(), 3, "as três escritas exigem login:\n{actions}");
    // ADR 0070: o corpo só é lido depois do `authorize!` (403 antes de 422).
    let parse_after_guard = format!("{guard}\n    let form = body.parse()?;");
    assert_eq!(actions.matches(&parse_after_guard).count(), 2, "{actions}");
    assert!(actions.contains("body: Body<ProductForm>") && !actions.contains("Json(form)"), "{actions}");
    let test = read(root, "tests/products.rs");
    assert!(test.contains("async fn signed_in(app: &TestApp) -> TestClient<'_> {"), "{test}");
    assert!(test.contains("async fn writing_products_needs_a_login()"), "{test}");
    assert!(test.contains("let created: Value = client.post_json(\"/products\""), "{test}");

    api(root, &api_opts("Product", "v1")).unwrap().apply(root, false).unwrap();
    let v1 = read(root, "src/features/products/api/v1/products.rs");
    assert!(v1.contains("use crate::features::accounts::current_user;"), "{v1}");
    assert_eq!(v1.matches("authorize!(manage_product(&ctx, &user))?;").count(), 3, "{v1}");
    assert_eq!(
        v1.matches("authorize!(manage_product(&ctx, &user))?;\n    let form = body.parse()?;").count(),
        2,
        "{v1}"
    );
    let test = read(root, "tests/api_v1_products.rs");
    assert!(test.contains("async fn writing_products_through_the_v1_api_needs_a_login()"), "{test}");
}

#[test]
fn with_api_tokens_the_generated_api_also_accepts_a_bearer_token() {
    let tmp = fullstack();
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    api_tokens(root, "loja", NOW + 1).unwrap().plan.apply(root, false).unwrap();
    scaffold(root, &opts("Product", &args(&["name:string"]), None), NOW + 2).unwrap().apply(root, false).unwrap();
    let (plan, warnings) = api_with_warning(root, &api_opts("Product", "v1")).unwrap();
    assert!(warnings.iter().any(|w| w.contains("também aceitam `Authorization: Bearer`")), "{warnings:?}");
    plan.apply(root, false).unwrap();

    let v1 = read(root, "src/features/products/api/v1/products.rs");
    assert!(
        v1.contains("use crate::features::accounts::{ApiScope, current_api_user};") && !v1.contains("current_user;"),
        "{v1}"
    );
    // As três actions de escrita pedem o escopo `write` (ADR 0189) sobre o recurso (ADR 0208), com
    // o nome da rota (ADR 0386).
    for action in ["create", "update", "delete"] {
        let guard = format!(
            "let user = current_api_user(&ctx, &session, token.as_ref(), \
             ApiScope::Write.on(\"products\").action(\"api.v1.products.{action}\")).await?;"
        );
        assert_eq!(v1.matches(&guard).count(), 1, "{action}:\n{v1}");
    }
    assert_eq!(v1.matches("token: Option<BearerToken>").count(), 3, "{v1}");
    // As páginas continuam só com a sessão.
    let actions = read(root, "src/features/products/actions.rs");
    assert!(!actions.contains("BearerToken"), "{actions}");
    let test = read(root, "tests/api_v1_products.rs");
    assert!(test.contains("async fn the_v1_api_of_products_accepts_an_api_token()"), "{test}");
}

#[test]
fn the_api_follows_a_policy_written_before_the_login_existed() {
    let tmp = fullstack();
    let root = tmp.path();
    scaffold(root, &opts("Product", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    api(root, &api_opts("Product", "v1")).unwrap().apply(root, false).unwrap();
    let v1 = read(root, "src/features/products/api/v1/products.rs");
    assert!(v1.contains("authorize!(manage_product(&ctx))?;"), "a assinatura da policy decide:\n{v1}");
    assert!(!v1.contains("current_user"), "{v1}");
}

#[test]
fn adding_columns_also_adds_the_fields_to_the_record_of_the_table() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    model(root, &opts("User", &args(&["email:string"]), Some("accounts")), NOW).unwrap().apply(root, false).unwrap();
    let before = read(root, "src/features/accounts/records.rs");

    let fields =
        args(&["admin:boolean:default=false", "nickname:string:null", "email:string:null", "team:references:null"]);
    let MigrationPlan { plan, warnings } = migration(root, "AddAdminToUsers", &fields, NOW + 1).unwrap();
    plan.apply(root, false).unwrap();
    let records = read(root, "src/features/accounts/records.rs");
    let record = records.split("pub struct User {").nth(1).unwrap().split("\n}\n").next().unwrap();
    assert!(
        record.contains("    pub admin: bool,\n    pub nickname: Option<String>,\n    pub created_at: Timestamp,"),
        "os campos entram antes dos timestamps:\n{record}"
    );
    assert_eq!(record.matches("pub email:").count(), 1, "campo que já existe fica como estava");
    assert!(!record.contains("team_id"), "referência fica para quem gerou");
    let form = records.split("pub struct UserForm {").nth(1).unwrap().split("\n}\n").next().unwrap();
    assert!(!form.contains("admin"), "o changeset não muda: {form}");
    assert!(warnings.iter().any(|w| w.contains("`team_id` é uma referência")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("já tem o campo `email`")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("acrescente-os também ao changeset")), "{warnings:?}");
    assert_ne!(records, before);

    let MigrationPlan { plan, warnings } =
        migration(root, "AddSkuToProducts", &args(&["sku:string:null"]), NOW + 2).unwrap();
    assert!(plan.preview().iter().all(|(rel, _)| !rel.ends_with("records.rs")));
    assert!(warnings.iter().any(|w| w.contains("nenhum Record grava a tabela `products`")), "{warnings:?}");
    let MigrationPlan { warnings, .. } = migration(root, "AddIndexToUsers", &args(&["admin"]), NOW + 3).unwrap();
    assert!(warnings.is_empty(), "índice não mexe no Record: {warnings:?}");
}

#[test]
fn models_get_a_factory_with_valid_fictitious_data_shared_by_tests_and_seeds() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    model(root, &opts("Category", &args(&["name:string:uniq"]), Some("catalog")), NOW)
        .unwrap()
        .apply(root, false)
        .unwrap();
    model(root, &opts("Owner", &args(&["name:string"]), Some("catalog")), NOW + 2).unwrap().apply(root, false).unwrap();
    let fields = args(&[
        "name:string",
        "notes:text:null",
        "price:integer",
        "sku:integer:uniq",
        "born_on:date",
        "category:references",
        "owner:references:null",
    ]);
    model(root, &opts("Product", &fields, Some("shop")), NOW + 3).unwrap().apply(root, false).unwrap();

    let seeds = read(root, "db/seeds/mod.rs");
    assert_eq!(seeds.matches("pub mod factories;").count(), 1, "declarado uma vez só:\n{seeds}");
    let factories = read(root, "db/seeds/factories.rs");
    assert!(factories.contains("pub fn category_form(n: u32) -> CategoryForm {"), "{factories}");
    assert!(factories.contains("pub fn product_form(n: u32, category_id: CategoryId) -> ProductForm {"), "{factories}");
    assert!(factories.contains("use crate::features::catalog::CategoryId;"), "{factories}");
    assert!(factories.contains("use crate::features::shop::{Product, ProductForm};"), "{factories}");
    for line in [
        "name: format!(\"Name {n}\"),",
        "notes: None,",
        "price: 1,",
        "sku: i32::try_from(n).unwrap_or(i32::MAX),",
        "born_on: rors::record::Date::today(),",
        "category_id,",
        "owner_id: None,",
    ] {
        assert!(factories.contains(&format!("        {line}\n")), "falta {line}:\n{factories}");
    }
    assert!(
        factories.contains("pub async fn create_product<'e>(n: u32, category_id: CategoryId, exec: impl Executor<'e>)"),
        "{factories}"
    );
    assert_eq!(factories.matches("//! Factories").count(), 1, "o cabeçalho entra uma vez");
    assert!(factories.contains("`loja::seeds::factories::create_category(1, &db).await?`"), "{factories}");
    assert!(!factories.contains("category_id: category_id"), "clippy::redundant_field_names");
}

#[test]
fn scaffold_with_an_owner_takes_the_owner_from_the_session_and_checks_it_in_the_policy() {
    let tmp = fullstack();
    let root = tmp.path();
    let fields = args(&["title:string"]);
    let message = err(scaffold_with(root, &opts("Note", &fields, None), NOW, Owner::SignedInUser));
    assert!(message.contains("rors generate auth"), "{message}");

    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    let wrong = args(&["user:string"]);
    let message = err(scaffold_with(root, &opts("Note", &wrong, None), NOW, Owner::SignedInUser));
    assert!(message.contains("`user` é o dono"), "{message}");
    scaffold_with(root, &opts("Note", &fields, None), NOW, Owner::SignedInUser).unwrap().apply(root, false).unwrap();

    let records = read(root, "src/features/notes/records.rs");
    assert!(records.contains("pub user_id: UserId,"), "o dono entra no Record:\n{records}");
    let actions = read(root, "src/features/notes/actions.rs");
    assert!(
        actions.contains("pub struct NoteInput {\n    pub title: String,\n}"),
        "o corpo não tem o dono:\n{actions}"
    );
    assert!(actions.contains("NoteForm { user_id, title: self.title }"), "{actions}");
    assert!(actions.contains("Note::create(input.into_form(user.id), &db)"), "o cadastro grava o usuário logado");
    assert!(
        actions.contains("let owner = note.user_id;\n    note.update(input.into_form(owner), &db)"),
        "a alteração mantém o dono"
    );
    assert!(actions.contains(".scoped::<NotePolicy>(&user)\n        .order"), "a lista é só do usuário:\n{actions}");
    // detalhe, edição, alteração e remoção leem pelo escopo: o de outro usuário é 404 (ADR 0377)
    assert_eq!(actions.matches("Note::query().scoped::<NotePolicy>(&user).find(id, ").count(), 4, "{actions}");
    assert!(!actions.contains("Note::find("), "{actions}");
    assert_write_actions_flash(&actions, "notes");
    assert!(actions.contains("skip_authz = \"o dono é o usuário logado\""), "{actions}");
    assert_eq!(actions.matches("authorize!(manage_note(&user, &note))?;").count(), 4, "{actions}");
    let policies = read(root, "src/features/notes/policies.rs");
    assert!(policies.contains("pub fn manage_note(user: &User, note: &Note) -> Decision {"), "{policies}");
    assert!(policies.contains("Decision::from(note.user_id == user.id).with_reason(\"owner_only\")"), "{policies}");
    assert!(!policies.contains("local_development"), "a regra já está escrita:\n{policies}");
    assert!(policies.contains("pub struct NotePolicy;\n\nimpl Policy<Note> for NotePolicy {"), "{policies}");
    assert!(policies.contains("query.filter(notes::user_id.eq(user.id))"), "{policies}");
    assert!(policies.contains("use super::records::{Note, notes};"), "{policies}");
    // um `policies.rs` de um `scaffold --owner` anterior, sem o escopo, o recebe pela API
    let old = policies.get(..policies.find("/// O que cada usuário vê").expect("escopo")).unwrap_or_default();
    std::fs::write(root.join("src/features/notes/policies.rs"), old.trim_end()).unwrap();
    let form = read(root, "web/src/components/notes/NoteForm.tsx");
    assert!(form.contains("NoteInput as NoteFormData") && !form.contains("user_id"), "{form}");
    let test = read(root, "tests/notes.rs");
    assert!(test.contains("async fn only_the_owner_sees_edits_and_deletes_a_note()"), "{test}");
    assert!(test.contains("async fn the_owner_comes_from_the_session_never_from_the_body()"), "{test}");

    // A API do Record com dono segue as mesmas regras: login, lista do usuário, policy com o
    // registro e o dono vindo da sessão (`<Record>Input` de `actions.rs`).
    let (plan, warnings) = api_with_warning(root, &api_opts("Note", "v1")).unwrap();
    assert_eq!(warnings.first(), Some(&super::api::OWNER_WARNING));
    assert!(warnings.iter().any(|w| w.contains("rode `rors generate api-tokens` antes")), "{warnings:?}");
    plan.apply(root, false).unwrap();
    let module = read(root, "src/features/notes/api/v1/notes.rs");
    assert!(module.contains("use crate::features::notes::actions::NoteInput;"), "{module}");
    assert!(!module.contains("NoteForm"), "o Form não é usado:\n{module}");
    assert!(module.contains("page_of(Note::query().scoped::<NotePolicy>(&user), params, &ctx.db())"), "{module}");
    assert_eq!(module.matches("authorize!(manage_note(&user, &note))?;").count(), 3, "{module}");
    assert_eq!(module.matches("Note::query().scoped::<NotePolicy>(&user).find(id, ").count(), 3, "{module}");
    assert!(module.contains("use crate::features::notes::policies::NotePolicy;"), "{module}");
    let policies = read(root, "src/features/notes/policies.rs");
    assert_eq!(policies.matches("pub struct NotePolicy;").count(), 1, "a API devolve o escopo:\n{policies}");
    // outra versão da API não repete o escopo
    api_with_warning(root, &api_opts("Note", "v2")).unwrap().0.apply(root, false).unwrap();
    let policies = read(root, "src/features/notes/policies.rs");
    assert_eq!(policies.matches("pub struct NotePolicy;").count(), 1, "{policies}");
    assert_eq!(module.matches("body: Body<NoteInput>").count(), 2, "{module}");
    assert!(module.contains("note.update(input.into_form(owner), &db)"), "{module}");
    // `If-Match` depois da policy: quem não é dono recebe 403, não 412 (ADR 0332)
    // no `update` e no `delete` (ADR 0333)
    assert_eq!(
        module
            .matches(
                "authorize!(manage_note(&user, &note))?;\n    if_match.check(&ETag::of_json(&NoteResource::from(note.clone()))?)?;"
            )
            .count(),
        2,
        "{module}"
    );
    assert!(module.contains("Note::create(input.into_form(user.id), &db)"), "{module}");
    let test = read(root, "tests/api_v1_notes.rs");
    assert!(test.contains("async fn only_the_owner_reads_updates_and_deletes_a_note_through_the_v1_api()"), "{test}");
    assert!(test.contains("async fn the_v1_api_takes_the_owner_of_notes_from_the_session()"), "{test}");

    // Uma referência a um Record com dono só aceita um registro do próprio usuário (achado da
    // revisão de segurança): a action o lê pelo escopo dele e aplica a policy antes de gravar; o
    // de outro usuário é 404 (ADR 0378). Um `policies.rs` antigo, sem a `NotePolicy`, a recebe.
    let policies = read(root, "src/features/notes/policies.rs");
    let old = policies.get(..policies.find("/// O que cada usuário vê").expect("escopo")).unwrap_or_default();
    std::fs::write(root.join("src/features/notes/policies.rs"), old.trim_end()).unwrap();
    let comment = args(&["note:references", "text:string"]);
    let message = err(scaffold_with(root, &opts("Comment", &comment, None), NOW + 1, Owner::SignedInUser));
    assert!(message.contains("Gere `Comment` com `--in notes`"), "{message}");
    scaffold_with(root, &opts("Comment", &comment, Some("notes")), NOW + 1, Owner::SignedInUser)
        .unwrap()
        .apply(root, false)
        .unwrap();
    let actions = read(root, "src/features/notes/actions.rs");
    let check = "let note = Note::query().scoped::<NotePolicy>(&user).find(input.note_id, &db).await?;\n    authorize!(manage_note(&user, &note))?;";
    assert_eq!(actions.matches(check).count(), 2, "no cadastro e na alteração:\n{actions}");
    assert!(actions.contains("use super::policies::{manage_note, NotePolicy};"), "{actions}");
    let policies = read(root, "src/features/notes/policies.rs");
    assert_eq!(policies.matches("pub struct NotePolicy;").count(), 1, "o alvo ganha o escopo:\n{policies}");
    assert_eq!(policies.matches("pub struct CommentPolicy;").count(), 1, "{policies}");
    assert!(!actions.contains("name = \"comments.create\", skip_authz"), "o cadastro decide acesso:\n{actions}");
    let test = read(root, "tests/comments.rs");
    assert!(test.contains("async fn a_comment_cannot_point_to_a_note_of_another_user()"), "{test}");
    assert!(test.contains("loja::seeds::factories::create_note(1, rors::record::Id::new(ana_id), &db)"), "{test}");

    // a API do `Comment` também devolve a `NotePolicy` a um `policies.rs` que a perdeu
    let policies = read(root, "src/features/notes/policies.rs");
    let at = policies.find("/// O que cada usuário vê de `Note`").expect("escopo da nota");
    let end = policies.get(at..).and_then(|rest| rest.find("\n}\n")).expect("fim do impl") + at + 3;
    let without = format!("{}{}", policies.get(..at).unwrap_or_default(), policies.get(end..).unwrap_or_default());
    std::fs::write(root.join("src/features/notes/policies.rs"), without).unwrap();
    api(root, &api_opts("Comment", "v1")).unwrap().apply(root, false).unwrap();
    let policies = read(root, "src/features/notes/policies.rs");
    assert_eq!(policies.matches("pub struct NotePolicy;").count(), 1, "{policies}");
    let module = read(root, "src/features/notes/api/v1/comments.rs");
    assert_eq!(module.matches(check).count(), 2, "a API também confere a nota:\n{module}");
    assert!(!module.contains("skip_authz"), "{module}");
    let test = read(root, "tests/api_v1_comments.rs");
    assert!(test.contains("async fn the_v1_api_refuses_a_note_of_another_user()"), "{test}");
}

#[test]
fn an_enum_field_becomes_a_db_enum_named_after_the_record() {
    let tmp = fullstack();
    let root = tmp.path();
    let fields = args(&["title:string", "state:enum{open,in_review}:default=open", "previous:enum{open,closed}:null"]);
    scaffold(root, &opts("Ticket", &fields, None), NOW).unwrap().apply(root, false).unwrap();

    let records = read(root, "src/features/tickets/records.rs");
    assert!(
        records.contains(
            "#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, DbEnum, Contract)]\n\
             #[serde(rename_all = \"snake_case\")]\npub enum TicketState {\n    Open,\n    InReview,\n}"
        ),
        "{records}"
    );
    assert!(records.contains("    pub state: TicketState,\n"), "{records}");
    assert!(records.contains("    pub previous: Option<TicketPrevious>,\n"), "{records}");
    let create = fs::read_dir(root.join("db/migrations"))
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().contains("create_tickets"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .unwrap();
    assert!(create.contains("t.string(\"state\").default(\"open\");"), "{create}");
    assert!(create.contains("t.string(\"previous\").nullable();"), "{create}");
    let module = read(root, "src/features/tickets/mod.rs");
    assert!(
        module.contains("pub use records::{Ticket, TicketForm, TicketId, TicketPrevious, TicketState};"),
        "{module}"
    );
    let factories = read(root, "db/seeds/factories.rs");
    assert!(
        factories.contains("use crate::features::tickets::{Ticket, TicketForm, TicketState};"),
        "o opcional recebe None:\n{factories}"
    );
    assert!(factories.contains("state: TicketState::Open,"), "{factories}");
    let form = read(root, "web/src/components/tickets/TicketForm.tsx");
    assert!(form.contains("<option value=\"in_review\">in_review</option>"), "{form}");
    assert!(form.contains("state: \"open\","), "o valor inicial é o primeiro:\n{form}");
    assert!(
        form.contains("e.target.value === \"\" ? null : (e.target.value as NonNullable<typeof form.data.previous>)"),
        "{form}"
    );
    let test = read(root, "tests/tickets.rs");
    assert!(test.contains("\"state\": \"open\""), "{test}");

    // A API relê o enum de records.rs para o corpo de exemplo e importa o tipo.
    api(root, &ApiOpts { record: "Ticket", version: "v1", crate_name: "loja" }).unwrap().apply(root, false).unwrap();
    let code = read(root, "src/features/tickets/api/v1/tickets.rs");
    assert!(code.contains("TicketPrevious") && code.contains("TicketState"), "{code}");
    assert!(read(root, "tests/api_v1_tickets.rs").contains("\"state\": \"open\""));

    // Numa migration de colunas, o enum ainda não é gerado.
    let message =
        err(migration(root, "AddPriorityToTickets", &args(&["priority:enum{low,high}:null"]), NOW).map(|m| m.plan));
    assert!(message.contains("`#[derive(DbEnum)]`"), "{message}");
}

// -------------------------------------------------------------------------------------------
// Migrations de dados (ADR 0104)
// -------------------------------------------------------------------------------------------

#[test]
fn data_migration_creates_the_file_the_folder_module_and_wires_lib_once() {
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let first = data_migration(root, "BackfillProductSlugs", NOW).unwrap();
    assert!(first.warnings.is_empty(), "{:?}", first.warnings);
    first.plan.apply(root, false).unwrap();
    let file = "db/data_migrations/d20261206120000_backfill_product_slugs.rs";
    let body = read(root, file);
    assert!(body.contains("#[rors::data_migration(\"20261206120000_backfill_product_slugs\")]"), "{body}");
    assert!(body.contains("pub async fn backfill_product_slugs(tx: &mut Tx, after: Option<i64>)"), "{body}");
    assert!(body.contains("UnimplementedDataMigration") && body.contains(file), "falha até ser escrita: {body}");
    assert!(read(root, "db/data_migrations/mod.rs").contains("mod d20261206120000_backfill_product_slugs;"));
    let lib = read(root, "src/lib.rs");
    assert!(lib.contains("#[path = \"../db/data_migrations/mod.rs\"]\nmod data_migrations;"), "{lib}");

    // a segunda: carimbo seguinte, o `lib.rs` não muda, nome repetido é recusado
    data_migration(root, "CopyStock", NOW).unwrap().plan.apply(root, false).unwrap();
    assert!(root.join("db/data_migrations/d20261206120001_copy_stock.rs").is_file());
    assert_eq!(read(root, "src/lib.rs"), lib);
    assert_eq!(read(root, "db/data_migrations/mod.rs").matches("mod d").count(), 2);
    assert!(err(data_migration(root, "CopyStock", NOW)).contains("já existe uma migration de dados `copy_stock`"));
    assert!(err(data_migration(root, "copy_stock", NOW)).contains("CamelCase"));
}

#[test]
fn data_migration_needs_a_database() {
    let tmp = project(Database::None);
    assert!(err(data_migration(tmp.path(), "BackfillProductSlugs", NOW)).contains("não tem banco"));
}

/// O `rors g auth` põe o usuário logado nas props compartilhadas do `fullstack` (ADR 0264), só com
/// o `id` e o `email`, e não mexe num `layouts.rs` editado.
#[test]
fn auth_adds_the_signed_in_user_to_the_shared_props_of_an_untouched_layout() {
    let tmp = fullstack();
    let root = tmp.path();
    let generated = auth(root, "loja", NOW).unwrap();
    generated.plan.apply(root, false).unwrap();
    let layouts = read(root, "src/shared/layouts.rs");
    assert!(
        layouts.contains(
            "pub struct SharedProps {\n    pub flash: FlashMessages,\n    pub user: Option<SignedInUser>,\n}"
        ),
        "{layouts}"
    );
    assert!(layouts.contains("pub struct SignedInUser {\n    pub id: UserId,\n    pub email: String,\n}"), "{layouts}");
    assert!(layouts.contains("MaybeCurrent::<User>::from_request_parts(parts, ctx).await?"), "{layouts}");
    assert!(!generated.warnings.iter().any(|w| w.contains("layouts.rs")), "{:?}", generated.warnings);

    // Editado pelo projeto: fica como está, com um aviso que diz o que acrescentar.
    let tmp = fullstack();
    let root = tmp.path();
    let edited = format!("{}\n// regra do projeto\n", read(root, "src/shared/layouts.rs"));
    std::fs::write(root.join("src/shared/layouts.rs"), &edited).unwrap();
    let generated = auth(root, "loja", NOW).unwrap();
    generated.plan.apply(root, false).unwrap();
    assert_eq!(read(root, "src/shared/layouts.rs"), edited);
    let warning = generated.warnings.iter().find(|w| w.contains("src/shared/layouts.rs foi alterado"));
    assert!(warning.is_some_and(|w| w.contains("MaybeCurrent<User>")), "{:?}", generated.warnings);

    // Sem `src/shared/` (preset `api`), nada é criado.
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    assert!(!root.join("src/shared").exists());
}

#[test]
fn auth_shows_the_signed_in_user_and_sign_out_in_an_untouched_app_layout() {
    const LAYOUT: &str = "web/src/layouts/AppLayout.tsx";
    let tmp = fullstack();
    let root = tmp.path();
    let generated = auth(root, "loja", NOW).unwrap();
    generated.plan.apply(root, false).unwrap();
    let layout = read(root, LAYOUT);
    for expected in [
        "const { flash, user } = useShared<Partial<SharedProps>>();",
        "<span>{user.email}</span>",
        "<Link href={routes.accounts.change_password_page()}>Trocar a senha</Link>",
        "<Link href={routes.accounts.sign_in_page()}>Entrar</Link>",
        "const form = useForm(routes.accounts.sign_out(), {});",
        "onClick={() => void form.submit({ visit: routes.accounts.sign_in_page() })}",
        "{flash.notice}",
    ] {
        assert!(layout.contains(expected), "falta {expected:?} em\n{layout}");
    }
    assert!(!generated.warnings.iter().any(|w| w.contains("AppLayout")), "{:?}", generated.warnings);

    // Editado pelo projeto: fica como está, com um aviso que diz o que ler.
    let tmp = fullstack();
    let root = tmp.path();
    let edited = format!("{}\n// regra do projeto\n", read(root, LAYOUT));
    std::fs::write(root.join(LAYOUT), &edited).unwrap();
    let generated = auth(root, "loja", NOW).unwrap();
    generated.plan.apply(root, false).unwrap();
    assert_eq!(read(root, LAYOUT), edited);
    let warning = generated.warnings.iter().find(|w| w.contains("AppLayout.tsx foi alterado"));
    assert!(warning.is_some_and(|w| w.contains("routes.accounts.sign_out()")), "{:?}", generated.warnings);

    // Com o `layouts.rs` editado, o `SharedProps` não ganha `user`, e o layout intacto não muda.
    let tmp = fullstack();
    let root = tmp.path();
    let original = read(root, LAYOUT);
    let shared = format!("{}\n// regra do projeto\n", read(root, "src/shared/layouts.rs"));
    std::fs::write(root.join("src/shared/layouts.rs"), shared).unwrap();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    assert_eq!(read(root, LAYOUT), original);
}

#[test]
fn auth_errors_come_from_the_ftl_in_both_presets() {
    for (tmp, preset) in [(project(Database::Sqlite), "api"), (fullstack(), "fullstack")] {
        let root = tmp.path();
        auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
        let actions = read(root, "src/features/accounts/actions.rs");
        let reset = read(root, "src/features/accounts/password_reset.rs");
        for expected in [
            ".check(\"email\", is_email(&email), &t!(locale, \"accounts-invalid-email\"))",
            ".check(\"current_password\", valid, &t!(locale, \"accounts-wrong-current-password\"))",
            "    locale: Locale,\n    Json(form): Json<Credentials>,\n) -> Result<(StatusCode, Json<User>)> {",
        ] {
            assert!(actions.contains(expected), "{preset}: falta {expected:?} em\n{actions}");
        }
        assert_eq!(actions.matches("invalid_credentials(&t!(locale, \"accounts-invalid-credentials\"))").count(), 3);
        assert_eq!(actions.matches("&t!(locale, \"accounts-short-password\")").count(), 2, "{preset}");
        assert!(!actions.contains("\"E-mail ou senha incorretos.\""), "{preset}: {actions}");
        for expected in [
            "    ctx: Ctx,\n    locale: Locale,\n    Json(form): Json<ResetRequest>,",
            "valid_reset(&ctx, &token_hash, &t!(locale, \"accounts-invalid-token\")).await?",
            "return Err(invalid_token(&t!(locale, \"accounts-invalid-token\")));",
        ] {
            assert!(reset.contains(expected), "{preset}: falta {expected:?} em\n{reset}");
        }
        assert!(!actions.contains("__") && !reset.contains("__"), "{preset}: marcador sem troca");
        let (pt, en) = (read(root, "config/locales/pt-BR/accounts.ftl"), read(root, "config/locales/en/accounts.ftl"));
        for (key, pt_text, en_text) in [
            ("accounts-invalid-email", "informe um e-mail válido", "enter a valid e-mail"),
            ("accounts-short-password", "use ao menos 15 caracteres", "use at least 15 characters"),
            ("accounts-wrong-current-password", "a senha atual não confere", "the current password does not match"),
            ("accounts-invalid-credentials", "E-mail ou senha incorretos.", "Wrong e-mail or password."),
            (
                "accounts-invalid-token",
                "o link é inválido ou venceu; peça um novo",
                "the link is invalid or expired; request a new one",
            ),
        ] {
            assert!(pt.contains(&format!("{key} = {pt_text}\n")), "{preset}: {pt}");
            assert!(en.contains(&format!("{key} = {en_text}\n")), "{preset}: {en}");
        }
        // Sem páginas, o `.ftl` não traz as mensagens do flash, que ficariam sem uso.
        assert_eq!(pt.contains("accounts-signed-in = "), preset == "fullstack", "{preset}: {pt}");
        assert_eq!(en.contains("accounts-signed-out = "), preset == "fullstack", "{preset}: {en}");
        let test = read(root, "tests/accounts.rs");
        assert!(test.contains("async fn the_errors_follow_the_language_of_the_request()"), "{preset}: {test}");
        assert!(test.contains(r#"[("en", "Wrong e-mail or password."), ("pt-BR", "E-mail ou senha incorretos.")]"#));
        // ADR 0340: o `Current<User>` sem login responde no idioma da requisição.
        assert!(
            actions.contains(
                "    async fn sign_in_required(ctx: &Ctx, parts: &mut Parts) -> AppError {\n        match Locale::from_request_parts(parts, ctx).await {\n            Ok(locale) => AppError::unauthorized(t!(locale, \"accounts-sign-in-required\")),"
            ),
            "{preset}: {actions}"
        );
        assert!(pt.contains("accounts-sign-in-required = Faça login para continuar.\n"), "{preset}: {pt}");
        assert!(en.contains("accounts-sign-in-required = Sign in to continue.\n"), "{preset}: {en}");
        assert!(test.contains(r#"[("en", "Sign in to continue."), ("pt-BR", "Faça login para continuar.")]"#));
    }
    // Sem idiomas, as mensagens ficam em português no código, sem `Locale` nem o teste.
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let lib = read(root, "src/lib.rs").replace(".i18n(rors::locales!())", "");
    std::fs::write(root.join("src/lib.rs"), lib).unwrap();
    let generated = auth(root, "loja", NOW).unwrap();
    assert!(generated.warnings.iter().any(|w| w.contains("ficam em português no código")), "{:?}", generated.warnings);
    generated.plan.apply(root, false).unwrap();
    let actions = read(root, "src/features/accounts/actions.rs");
    assert!(actions.contains("invalid_credentials(\"E-mail ou senha incorretos.\")"), "{actions}");
    assert!(!actions.contains("Locale") && !actions.contains("__"), "{actions}");
    assert!(!read(root, "tests/accounts.rs").contains("the_errors_follow_the_language"));
}

#[test]
fn auth_flashes_after_sign_in_sign_out_and_password_changes_only_with_pages() {
    let tmp = fullstack();
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    let actions = read(root, "src/features/accounts/actions.rs");
    // As mensagens vêm do `.ftl` de cada idioma, pelo `t!` com o `Locale` da requisição (ADR 0310).
    for expected in [
        "    session: Session,\n    flash: Flash,\n    locale: Locale,\n    Json(form): Json<Credentials>,\n) -> Result<StatusCode> {",
        "    sign_in_as(&session, &user)?;\n    flash.notice(t!(locale, \"accounts-signed-in\"))?;\n    Ok(StatusCode::NO_CONTENT)",
        "pub async fn sign_out(session: Session, flash: Flash, locale: Locale) -> Result<StatusCode> {\n    session.logout();",
        "    flash.notice(t!(locale, \"accounts-signed-out\"))?;\n    Ok(StatusCode::NO_CONTENT)\n}",
        "    session: Session,\n    flash: Flash,\n    locale: Locale,\n    Json(form): Json<PasswordChange>,",
        "    sign_in_as(&session, &user)?;\n    flash.notice(t!(locale, \"accounts-password-changed\"))?;",
    ] {
        assert!(actions.contains(expected), "falta {expected:?} em\n{actions}");
    }
    // O cadastro responde com o usuário em JSON e não grava flash.
    assert_eq!(actions.matches("flash.notice(").count(), 3, "{actions}");
    assert!(!actions.contains("__"), "marcador sem troca:\n{actions}");
    let reset = read(root, "src/features/accounts/password_reset.rs");
    assert!(
        reset.contains(
            "    session: Session,\n    flash: Flash,\n    locale: Locale,\n    Json(form): Json<ResetForm>,"
        ),
        "{reset}"
    );
    assert!(
        reset.contains("    flash.notice(t!(locale, \"accounts-password-reset\"))?;\n    Ok(StatusCode::NO_CONTENT)"),
        "{reset}"
    );
    let pt = read(root, "config/locales/pt-BR/accounts.ftl");
    let en = read(root, "config/locales/en/accounts.ftl");
    assert!(pt.contains("accounts-signed-in = Você entrou.\n"), "{pt}");
    assert!(pt.contains("accounts-password-reset = Senha redefinida. Entre com a senha nova.\n"), "{pt}");
    assert!(en.contains("accounts-signed-out = You are signed out.\n"), "{en}");
    for key in ["accounts-signed-in", "accounts-signed-out", "accounts-password-changed", "accounts-password-reset"] {
        assert!(pt.contains(&format!("{key} = ")) && en.contains(&format!("{key} = ")), "{key}");
    }
    // O teste gerado confere o flash no idioma da requisição.
    let test = read(root, "tests/accounts.rs");
    assert!(test.contains("async fn the_flash_follows_the_language_of_the_request()"), "{test}");
    assert!(test.contains(r#"[("en", "You are signed out."), ("pt-BR", "Você saiu.")]"#), "{test}");

    // Um idioma sem tradução recebe o inglês, com o aviso para traduzir: o `t!` exige a chave.
    let tmp = fullstack();
    let root = tmp.path();
    std::fs::create_dir_all(root.join("config/locales/es")).unwrap();
    std::fs::write(root.join("config/locales/es/app.ftl"), "home-running = ok\n").unwrap();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    let es = read(root, "config/locales/es/accounts.ftl");
    assert!(
        es.starts_with("# TODO: traduza para `es`") && es.contains("accounts-signed-in = You are signed in.\n"),
        "{es}"
    );

    // Um `accounts.ftl` que já existe não é sobrescrito: nada é gerado.
    let tmp = fullstack();
    let root = tmp.path();
    std::fs::write(root.join("config/locales/en/accounts.ftl"), "minha = mensagem\n").unwrap();
    let err = auth(root, "loja", NOW).unwrap_err().to_string();
    assert!(err.contains("config/locales/en/accounts.ftl já existe"), "{err}");
    assert_eq!(read(root, "config/locales/en/accounts.ftl"), "minha = mensagem\n");

    // Sem idiomas registrados no app, as mensagens ficam em português no código, com um aviso.
    let tmp = fullstack();
    let root = tmp.path();
    let lib = read(root, "src/lib.rs").replace("        .i18n(rors::locales!())\n", "");
    std::fs::write(root.join("src/lib.rs"), lib).unwrap();
    let generated = auth(root, "loja", NOW).unwrap();
    assert!(generated.warnings.iter().any(|w| w.contains("não registra idiomas")), "{:?}", generated.warnings);
    generated.plan.apply(root, false).unwrap();
    let actions = read(root, "src/features/accounts/actions.rs");
    assert!(actions.contains("    flash.notice(\"Você entrou.\")?;\n"), "{actions}");
    assert!(
        actions.contains("pub async fn sign_out(session: Session, flash: Flash) -> Result<StatusCode> {"),
        "{actions}"
    );
    assert!(!actions.contains("Locale") && !actions.contains("t!("), "{actions}");
    assert!(!root.join("config/locales/pt-BR/accounts.ftl").exists());
    assert!(!read(root, "tests/accounts.rs").contains("the_flash_follows_the_language"), "sem idiomas, sem o teste");

    // Sem páginas (preset `api`): as actions ficam como no template, sem flash.
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    let actions = read(root, "src/features/accounts/actions.rs");
    assert!(!actions.contains("Flash") && !actions.contains("flash"), "{actions}");
    assert!(actions.contains("pub async fn sign_out(session: Session) -> StatusCode {"), "{actions}");
    assert!(!read(root, "src/features/accounts/password_reset.rs").contains("flash"));
}

#[test]
fn attachment_fields_keep_a_checked_storage_key() {
    let fields = parse_fields(&args(&["contract:attachment", "photo:attachment:null"])).unwrap();
    let shape: Vec<(String, String, String)> =
        fields.iter().map(|f| (f.column(), f.rust_type(), f.column_call())).collect();
    let expected = [
        ("contract_key", "String", "t.string(\"contract_key\").limit(512).unique()"),
        ("photo_key", "Option<String>", "t.string(\"photo_key\").nullable().limit(512).unique()"),
    ];
    let expected: Vec<(String, String, String)> =
        expected.iter().map(|(a, b, c)| ((*a).to_owned(), (*b).to_owned(), (*c).to_owned())).collect();
    assert_eq!(shape, expected);
    let message = err(parse_fields(&args(&["contract:attachment:default=x"])));
    assert!(message.contains("`default=` (em `contract:attachment:default=x`) vale para"), "{message}");
    // Com tenant, a chave é única na tabela inteira, não só na organização (ADR 0441).
    let in_tenant = super::render::create_table_in_tenant("leases", &fields);
    assert!(in_tenant.contains("m.add_unique_index(\"leases\", &[\"contract_key\"]);"), "{in_tenant}");
    assert!(!in_tenant.contains("\"organization_id\", \"contract_key\""), "{in_tenant}");

    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let fields = args(&["name:string", "contract:attachment", "photo:attachment:null"]);
    model(root, &opts("Lease", &fields, None), NOW).unwrap().apply(root, false).unwrap();
    let records = read(root, "src/features/leases/records.rs");
    assert!(
        records.contains("    #[validate(custom = contract_key_is_an_upload)]\n    pub contract_key: String,\n"),
        "o changeset confere a chave: {records}"
    );
    assert!(
        records.contains("    #[validate(custom = photo_key_is_an_upload)]\n    #[serde(default)]\n    pub photo_key: Option<String>,\n"),
        "{records}"
    );
    // A chave fica presa ao prefixo do upload do campo (ADR 0439).
    assert!(
        records.contains(
            "fn contract_key_is_an_upload(key: &str) -> Result<(), String> {\n    \
             rors::storage::StorageKey::check_in(key, \"leases/contract\")\n}\n"
        ),
        "{records}"
    );
    assert!(records.contains("StorageKey::check_in(key, \"leases/photo\")"), "{records}");
    let factories = read(root, "db/seeds/factories.rs");
    assert!(
        factories.contains("contract_key: format!(\"leases/contract/{n}.bin\"),"),
        "uma chave válida por linha, no prefixo do campo: {factories}"
    );
    // Só com o arquivo, o `n` da chave ainda é usado: o parâmetro não pode virar `_n`.
    model(root, &opts("Scan", &args(&["file:attachment"]), None), NOW + 1).unwrap().apply(root, false).unwrap();
    let factories = read(root, "db/seeds/factories.rs");
    assert!(factories.contains("pub fn scan_form(n: u32) -> ScanForm {"), "{factories}");
    api(root, &api_opts("Lease", "v1")).unwrap().apply(root, false).unwrap();
    let test = read(root, "tests/api_v1_leases.rs");
    assert!(test.contains("\"contract_key\": \"leases/contract/exemplo.pdf\""), "{test}");
}

/// `attachment{png,jpeg}` lê os tipos aceitos pelos nomes do `rors-storage`, e a tabela da CLI
/// bate com `FileKind`: a variante, a extensão, o media type, o nome e uma amostra que o
/// `detect` reconhece (ADR 0458).
#[test]
fn attachment_types_follow_the_storage_file_kinds() {
    use super::fields::{FILE_TYPES, Kind};
    use rors::storage::FileKind;
    assert_eq!(FILE_TYPES.len(), FileKind::ALL.len());
    for (file_type, kind) in FILE_TYPES.iter().zip(FileKind::ALL) {
        assert_eq!(file_type.variant, format!("{kind:?}"));
        assert_eq!(FileKind::from_extension(file_type.name), Some(*kind));
        assert_eq!(
            (file_type.extension, file_type.media_type, file_type.label),
            (kind.extension(), kind.media_type(), kind.label())
        );
        assert_eq!(FileKind::detect(file_type.sample), Some(*kind), "{}", file_type.name);
    }

    let fields = parse_fields(&args(&["photo:attachment{png,jpg}:null"])).unwrap();
    let Some(Kind::Attachment { accept, .. }) = fields.first().map(|f| &f.kind) else { panic!("{fields:?}") };
    assert_eq!(accept.iter().map(|t| t.variant).collect::<Vec<_>>(), ["Png", "Jpeg"]);
    assert!(fields.first().is_some_and(|f| f.nullable && f.column() == "photo_key"));
    for (field, expected) in [
        ("photo:attachment{svg}", "o tipo de arquivo `svg` (em `photo:attachment{svg}`) não é reconhecido"),
        ("photo:attachment{png,png}", "o tipo `png` aparece mais de uma vez"),
        ("photo:attachment{}", "tem um tipo vazio; use um ou mais de: pdf, png, jpeg, gif, webp, zip"),
        ("photo:attachment{png", "feche a lista com `}`"),
        // `photo:attachment{png,jpeg}` sem aspas: o bash abre as chaves em dois argumentos.
        ("photo:attachmentpng", "parece um `attachment{…}` aberto pelo shell"),
    ] {
        let message = err(parse_fields(&args(&[field])));
        assert!(message.contains(expected), "{field}: {message}");
    }

    // Fora do `scaffold`, ninguém gera o upload: a lista seria ignorada em silêncio.
    let tmp = project(Database::Sqlite);
    let root = tmp.path();
    let message = err(model(root, &opts("Lease", &args(&["contract:attachment{pdf}"]), None), NOW));
    assert!(message.contains("vale só no `rors g scaffold`") && message.contains("no `model`"), "{message}");
    let message = err(migration(root, "CreateLeases", &args(&["contract:attachment{pdf}"]), NOW));
    assert!(message.contains("vale só no `rors g scaffold`"), "{message}");
}

/// O scaffold com `attachment` gera a limpeza diária dos uploads órfãos, com a trava contra um
/// banco e um storage de ambientes diferentes (ADR 0461).
#[test]
fn scaffold_with_files_discards_the_orphan_uploads_every_day() {
    let tmp = fullstack();
    let root = tmp.path();
    let fields = args(&["name:string", "photo:attachment{png}", "contract:attachment:null"]);
    scaffold(root, &opts("Member", &fields, None), NOW).unwrap().apply(root, false).unwrap();

    let jobs = read(root, "src/features/members/jobs.rs");
    for expected in [
        "use super::records::{Member, members};",
        "pub const MEMBERS_ORPHAN_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);",
        "pub async fn discard_orphan_members_files(ctx: &Ctx, now: std::time::SystemTime) -> Result<usize, JobError> {",
        "let page = storage.list(\"members/photo\", after.as_deref(), 500).await?;",
        "let page = storage.list(\"members/contract\", after.as_deref(), 500).await?;",
        ".filter(|entry| entry.modified.is_some_and(|modified| modified < cutoff))",
        ".filter(members::photo_key.eq_any(old.iter().map(|key| key.to_string())))",
        "pub const MEMBERS_ORPHAN_GUARD: usize = 100;",
        "if orphans > MEMBERS_ORPHAN_GUARD && orphans.saturating_mul(2) > old {",
        "check_members_orphan_share(\"members/photo\", old_total, orphan_total)?;",
        // Com `soft_delete`, o arquivo do registro apagado fica para o `restore`.
        ".with_deleted()",
        // Só conta o que saiu; a falha de um arquivo volta no fim, sem parar os outros.
        "Ok(true) => discarded += 1,",
        "None => return failure.map_or(Ok(discarded), Err),",
        "o de limpeza gerado por `rors generate scaffold`",
        // Uma função por campo, para nenhuma passar do limite de linhas do `rors verify`.
        "Ok(discard_orphan_members_photo_files(ctx, cutoff).await? + discard_orphan_members_contract_files(ctx, cutoff).await?)",
        "async fn discard_orphan_members_photo_files(ctx: &Ctx, cutoff: std::time::SystemTime) -> Result<usize, JobError> {",
        "#[job(cron = \"17 4 * * *\")]\npub struct DiscardOrphanMemberFiles;",
        "discard_orphan_members_files(&ctx, std::time::SystemTime::now()).await?;",
    ] {
        assert!(jobs.contains(expected), "{expected}\n{jobs}");
    }
    // A coluna `NULL` volta como `Option`: só a dela passa pelo `flatten`.
    assert_eq!(jobs.matches(".flatten()").count(), 1, "{jobs}");
    assert!(read(root, "src/features/members/mod.rs").lines().any(|l| l == "pub mod jobs;"));
    // A fila de jobs fica ligada: `.jobs()` e a migration `create_rors_jobs`.
    assert!(read(root, "src/lib.rs").contains(".jobs()"));
    let migrations: Vec<String> = std::fs::read_dir(root.join("db/migrations"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(migrations.iter().any(|m| m.ends_with("create_rors_jobs.rs")), "{migrations:?}");

    let test = read(root, "tests/members.rs");
    assert!(test.contains("use rors::jobs::Job as _;"), "{test}");
    assert!(test.contains("use rors::record::{CtxDbExt as _, DatabaseAdmin};"), "{test}");
    assert!(!jobs.contains("CtxStorageExt"), "o prelude já traz `ctx.storage()`: {jobs}");
    assert!(
        test.contains(
            "::features::members::jobs::{DiscardOrphanMemberFiles, MEMBERS_ORPHAN_AGE, MEMBERS_ORPHAN_GUARD, discard_orphan_members_files};"
        ),
        "{test}"
    );
    assert!(test.contains("async fn the_orphan_members_files_leave_the_storage_after_a_day()"), "{test}");
    assert!(test.contains("StorageKey::new(\"members/photo/orfao.png\")"), "{test}");
    assert!(test.contains("async fn the_orphan_members_cleanup_stops_when_almost_nothing_has_a_record()"), "{test}");
    assert!(test.contains("for n in 0..=MEMBERS_ORPHAN_GUARD {"), "{test}");
    // O aviso da CLI lembra o worker e a pasta de cada ambiente; sem `attachment`, não aparece.
    let warnings = super::scaffold_warnings(&fields, false);
    assert!(warnings.iter().any(|w| w.contains("DiscardOrphan<Record>Files") && w.contains("worker")), "{warnings:?}");
    assert_eq!(super::scaffold_warnings(&args(&["name:string"]), true).len(), 1);
    assert!(test.contains("StorageKey::new(\"members/contract/orfao.pdf\")"), "{test}");
    assert!(test.contains("assert_eq!(discarded, 2);"), "{test}");
    // `app.ctx()` já é `&Ctx` (clippy `needless_borrow`).
    assert!(test.contains("discard_orphan_members_files(app.ctx(), today)"), "{test}");
    assert!(!test.contains("_files(&app.ctx()"), "{test}");
    assert!(test.contains("DiscardOrphanMemberFiles.enqueue(&app.ctx().db())"), "{test}");
    let survives = "discard_orphan_members_files(app.ctx(), later).await.expect(\"a limpeza roda\");\n    \
                    assert!(stored(&app, &key).await, \"o arquivo do registro fica\");";
    assert_eq!(test.matches(survives).count(), 2, "{test}");

    // Com um campo só, a função devolve o resultado dele, sem `Ok(..?)` (clippy).
    let tmp = fullstack();
    let root = tmp.path();
    scaffold(root, &opts("Doc", &args(&["file:attachment"]), None), NOW).unwrap().apply(root, false).unwrap();
    let jobs = read(root, "src/features/docs/jobs.rs");
    assert!(jobs.contains("    };\n    discard_orphan_docs_file_files(ctx, cutoff).await\n}"), "{jobs}");

    // Sem `attachment`, nada de job.
    let tmp = fullstack();
    let root = tmp.path();
    scaffold(root, &opts("Tag", &args(&["name:string"]), None), NOW).unwrap().apply(root, false).unwrap();
    assert!(!root.join("src/features/tags/jobs.rs").exists());
    assert!(!read(root, "tests/tags.rs").contains("orphan"));
}

/// O scaffold com `attachment{png,jpeg}` confere o conteúdo nas três entradas do upload, filtra a
/// escolha no navegador e testa a recusa (ADR 0458).
#[test]
fn scaffold_with_accepted_types_checks_the_content_of_every_upload() {
    let tmp = fullstack();
    let root = tmp.path();
    let fields = args(&["name:string", "photo:attachment{png,jpeg}", "contract:attachment"]);
    scaffold(root, &opts("Member", &fields, None), NOW).unwrap().apply(root, false).unwrap();

    let actions = read(root, "src/features/members/actions.rs");
    assert!(actions.contains("use rors::storage::FileKind;"), "{actions}");
    assert!(
        actions.contains("const MEMBERS_PHOTO_KINDS: &[FileKind] = &[FileKind::Png, FileKind::Jpeg];"),
        "{actions}"
    );
    assert!(actions.contains("put_upload_as(\"members/photo\", part, MEMBERS_PHOTO_KINDS).await?"), "{actions}");
    assert!(
        actions.contains(
            "start_direct_upload_as(\"members/photo\", &request, std::time::Duration::from_secs(300), MEMBERS_PHOTO_KINDS)?"
        ),
        "{actions}"
    );
    assert!(
        actions.contains("finish_direct_upload_as(\"members/photo\", &confirmation, MEMBERS_PHOTO_KINDS).await?"),
        "{actions}"
    );
    assert!(actions.contains("Só aceita PNG ou JPEG, pelo conteúdo"), "{actions}");
    // O campo sem lista continua aceitando qualquer conteúdo.
    assert!(actions.contains("put_upload(\"members/contract\", part).await?"), "{actions}");
    assert!(!actions.contains("MEMBERS_CONTRACT_KINDS"), "{actions}");

    let form = read(root, "web/src/components/members/MemberForm.tsx");
    assert!(form.contains("type=\"file\"\n            accept=\"image/png,image/jpeg\"\n"), "{form}");
    assert_eq!(form.matches("accept=").count(), 1, "{form}");

    let test = read(root, "tests/members.rs");
    assert!(test.contains("const PHOTO_FILE: &[u8] = b\"\\x89PNG\\r\\n\\x1a\\n ficticio\";"), "{test}");
    assert!(test.contains("const CONTRACT_FILE: &[u8] = \"conteúdo fictício\".as_bytes();"), "{test}");
    assert!(test.contains("key.ends_with(\".png\")"), "{test}");
    assert!(test.contains("upload_form(\"/members/uploads/photo\", \"exemplo.png\", b\"<svg></svg>\")"), "{test}");
    assert!(test.contains("\"file_name\": \"exemplo.svg\""), "{test}");
    assert!(test.contains("nao-enviado.png"), "{test}");
    assert!(test.contains("key.ends_with(\".pdf\")"), "o campo sem lista segue com PDF: {test}");
    let factories = read(root, "db/seeds/factories.rs");
    assert!(factories.contains("photo_key: format!(\"members/photo/{n}.png\"),"), "{factories}");
    assert!(factories.contains("contract_key: format!(\"members/contract/{n}.bin\"),"), "{factories}");

    let message = err(scaffold(root, &opts("Memo", &args(&["edit:attachment{pdf}"]), None), NOW));
    assert!(message.contains("/<recurso>/{id}/edit"), "{message}");
}

/// O `uploadFile` do ADR 0440 ainda intacto vira o atual, com o envio direto; alterado, fica
/// como está, e o formulário envia só pela action de upload, para o projeto seguir compilando
/// (ADR 0454).
#[test]
fn scaffold_upgrades_an_intact_upload_ts_and_keeps_an_edited_one() {
    let tmp = fullstack();
    let root = tmp.path();
    std::fs::write(root.join("web/src/rors/upload.ts"), crate::templates::RORS_UPLOAD_TS_0440).unwrap();
    let fields = args(&["title:string", "contract:attachment"]);
    scaffold(root, &opts("Lease", &fields, None), NOW).unwrap().apply(root, false).unwrap();
    assert_eq!(read(root, "web/src/rors/upload.ts"), crate::templates::RORS_UPLOAD_TS);
    let form = read(root, "web/src/components/leases/LeaseForm.tsx");
    assert!(form.contains("start: routes.leases.start_upload_contract()"), "{form}");

    let edited = format!("{}// meu ajuste\n", crate::templates::RORS_UPLOAD_TS_0440);
    std::fs::write(root.join("web/src/rors/upload.ts"), &edited).unwrap();
    let fields = args(&["name:string", "file:attachment"]);
    scaffold(root, &opts("Document", &fields, None), NOW + 1).unwrap().apply(root, false).unwrap();
    assert_eq!(read(root, "web/src/rors/upload.ts"), edited);
    let form = read(root, "web/src/components/documents/DocumentForm.tsx");
    assert!(form.contains("uploadFile(routes.documents.upload_file(), file).then("), "{form}");
}

/// O scaffold com `attachment` gera o upload, o download, o campo de arquivo e o link, e liga
/// o storage no projeto (ADR 0440).
#[test]
fn scaffold_with_an_attachment_uploads_and_downloads_the_file() {
    let tmp = fullstack();
    let root = tmp.path();
    // Um projeto gerado antes do `uploadFile` ganha o arquivo.
    std::fs::remove_file(root.join("web/src/rors/upload.ts")).unwrap();
    let fields = args(&["title:string", "contract:attachment", "photo:attachment:null"]);
    scaffold(root, &opts("Lease", &fields, None), NOW).unwrap().apply(root, false).unwrap();

    let actions = read(root, "src/features/leases/actions.rs");
    assert!(
        actions.contains("use rors::storage::{DirectUpload, Upload, UploadConfirmation, UploadRequest};"),
        "{actions}"
    );
    // O envio direto ao bucket: começar e confirmar, com a mesma policy (ADR 0454).
    assert!(
        actions.contains(
            "#[action(POST \"/leases/uploads/contract/direct\", name = \"leases.start_upload_contract\")]\n\
             pub async fn start_upload_leases_contract(ctx: Ctx, Json(request): Json<UploadRequest>) \
             -> Result<Json<Option<DirectUpload>>> {\n    authorize!(manage_lease(&ctx))?;\n    \
             let upload = ctx.storage().start_direct_upload(\"leases/contract\", &request, \
             std::time::Duration::from_secs(300))?;"
        ),
        "{actions}"
    );
    assert!(
        actions.contains(
            "#[action(POST \"/leases/uploads/contract/confirm\", name = \"leases.finish_upload_contract\")]\n\
             pub async fn finish_upload_leases_contract(ctx: Ctx, Json(confirmation): Json<UploadConfirmation>) \
             -> Result<Json<Upload>> {\n    authorize!(manage_lease(&ctx))?;\n    \
             Ok(Json(ctx.storage().finish_direct_upload(\"leases/contract\", &confirmation).await?))"
        ),
        "{actions}"
    );
    assert!(
        actions.contains(
            "#[action(POST \"/leases/uploads/contract\", name = \"leases.upload_contract\", body_limit = \"26MiB\")]"
        ),
        "{actions}"
    );
    assert!(actions.contains("ctx.storage().put_upload(\"leases/contract\", part).await?"), "{actions}");
    assert!(
        actions.contains("authorize!(manage_lease(&ctx))?;\n    while let Some(part)"),
        "o upload exige a policy: {actions}"
    );
    assert!(
        actions.contains("#[action(GET \"/leases/{id}/contract\", name = \"leases.download_contract\")]"),
        "{actions}"
    );
    assert!(actions.contains("let key = StorageKey::new(&lease.contract_key)"), "{actions}");
    assert!(actions.contains("lease.photo_key.as_deref().ok_or_else(|| AppError::not_found("), "{actions}");
    assert!(actions.contains("download_range(&key, &filename, range.as_ref())"), "{actions}");
    // No `s3`, o download redireciona para uma URL pré-assinada de 5 minutos (ADR 0450).
    assert!(
        actions.contains(
            "-> Result<Response> {\n    let lease = Lease::find(id, &ctx.db()).await?;\n    let key = StorageKey::new(&lease.contract_key)"
        ),
        "{actions}"
    );
    assert!(
        actions.contains(
            ".presigned_download(&key, &filename, std::time::Duration::from_secs(300))\n        \
             .map_err(|e| AppError::internal(e.to_string()))?;\n    \
             if let Some(url) = link {\n        return Ok(Redirect::to(&url).into_response());\n    }"
        ),
        "{actions}"
    );
    // O arquivo que sai do registro é descartado (ADR 0441).
    assert!(
        actions.contains(
            "let before = lease.clone();\n    lease.update(form, &db).await?;\n    \
             discard_replaced_leases_files(&ctx, &before, Some(&lease)).await;"
        ),
        "{actions}"
    );
    assert!(
        actions.contains(
            "lease.clone().delete(&db).await?;\n    discard_replaced_leases_files(&ctx, &lease, None).await;"
        ),
        "{actions}"
    );
    assert!(actions.contains("if after.is_none_or(|after| after.contract_key != before.contract_key) {"), "{actions}");
    assert!(actions.contains("&& after.is_none_or(|after| after.photo_key.as_ref() != Some(old))"), "{actions}");

    let lib = read(root, "src/lib.rs");
    assert!(lib.contains(".storage()") && lib.contains("use rors::storage::StorageExt as _;"), "{lib}");
    assert!(read(root, "config/test.toml").contains("[storage]\nservice = \"memory\""));
    assert!(read(root, ".gitignore").lines().any(|l| l == "/storage"));
    assert_eq!(read(root, "web/src/rors/upload.ts"), crate::templates::RORS_UPLOAD_TS);

    let form = read(root, "web/src/components/leases/LeaseForm.tsx");
    assert!(form.contains("import { uploadFile } from \"@/rors/upload\";"), "{form}");
    assert!(form.contains("type=\"file\""), "{form}");
    assert!(
        form.contains(
            "uploadFile(routes.leases.upload_contract(), file, { start: routes.leases.start_upload_contract(), \
             finish: routes.leases.finish_upload_contract() })"
        ),
        "{form}"
    );
    assert!(form.contains("form.setData(\"contract_key\", result.upload.key)"), "{form}");
    assert!(form.contains("disabled={form.processing || uploading > 0}"), "{form}");
    let show = read(root, "web/src/pages/leases/Show.tsx");
    assert!(show.contains("href={routes.leases.download_contract({ id: lease.id }).url}"), "{show}");
    assert!(show.contains("{lease.photo_key === null ? \"—\" : <a"), "{show}");
    let test = read(root, "tests/leases.rs");
    assert!(test.contains("async fn the_contract_upload_stores_the_file_that_the_download_serves()"), "{test}");
    assert!(test.contains("key.starts_with(\"leases/contract/\")"), "{test}");
    assert!(test.contains("assert!(start.is_null(), \"{start}\");"), "{test}");
    assert!(
        test.contains("post_json(confirm, &json!({\"key\": \"leases/contract/nao-enviado.pdf\"})).await.assert_status(StatusCode::CONFLICT);"),
        "{test}"
    );
    assert!(test.contains("use rors::storage::{CtxStorageExt as _, StorageKey};"), "{test}");
    assert!(test.contains("assert!(!stored(&app, &key).await, \"o arquivo substituído saiu do storage\");"), "{test}");

    // Gerar de novo não duplica o `.storage()` nem a seção de teste.
    let fields = args(&["name:string", "file:attachment"]);
    scaffold(root, &opts("Document", &fields, None), NOW + 1).unwrap().apply(root, false).unwrap();
    assert_eq!(read(root, "src/lib.rs").matches(".storage()").count(), 1);
    assert_eq!(read(root, "config/test.toml").matches("[storage]").count(), 1);
    assert_eq!(read(root, ".gitignore").matches("/storage").count(), 1);

    let message = err(scaffold(root, &opts("Memo", &args(&["edit:attachment"]), None), NOW));
    assert!(message.contains("/<recurso>/{id}/edit"), "{message}");
}

/// Com dono, cada usuário envia para a própria pasta (`<tabela>/<campo>/<id>/`), o cadastro e a
/// alteração só aceitam chaves dela, e só o dono baixa (ADR 0459).
#[test]
fn scaffold_with_an_owner_keeps_each_users_files_in_their_folder() {
    let tmp = fullstack();
    let root = tmp.path();
    auth(root, "loja", NOW).unwrap().plan.apply(root, false).unwrap();
    let fields = args(&["title:string", "photo:attachment{png}", "scan:attachment:null"]);
    scaffold_with(root, &opts("Note", &fields, None), NOW, Owner::SignedInUser).unwrap().apply(root, false).unwrap();

    // A limpeza dos órfãos lista o prefixo do campo, que cobre a pasta de cada usuário (ADR 0461).
    let jobs = read(root, "src/features/notes/jobs.rs");
    assert!(jobs.contains("let page = storage.list(\"notes/photo\", after.as_deref(), 500).await?;"), "{jobs}");
    let test = read(root, "tests/notes.rs");
    assert!(test.contains("async fn the_orphan_notes_files_leave_the_storage_after_a_day()"), "{test}");
    // O órfão fica na pasta de um usuário, como os uploads do scaffold com dono.
    assert!(test.contains("StorageKey::new(\"notes/photo/1/orfao.png\")"), "{test}");
    // O teste enfileira a limpeza com `app.ctx().db()`, mesmo sem referências a criar.
    assert!(test.contains("use rors::record::{CtxDbExt as _, DatabaseAdmin};"), "{test}");
    assert!(
        test.contains(
            "discard_orphan_notes_files(app.ctx(), later).await.expect(\"a limpeza roda\");\n    \
             assert!(stored(&app, &key).await, \"o arquivo do registro fica\");"
        ),
        "{test}"
    );

    let actions = read(root, "src/features/notes/actions.rs");
    for expected in [
        // Qualquer conta logada envia: o limite por IP vale no upload e no começo do envio direto.
        "body_limit = \"26MiB\", skip_authz = \"cada usuário envia só para a própria pasta\", rate_limit = \"30/min\")]",
        "name = \"notes.start_upload_photo\", skip_authz = \"cada usuário envia só para a própria pasta\", rate_limit = \"30/min\")]",
        "name = \"notes.finish_upload_photo\", skip_authz = \"cada usuário envia só para a própria pasta\")]",
        "let user = current_user(&ctx, &session).await?;\n    let prefix = format!(\"notes/photo/{}\", user.id.get());",
        "put_upload_as(&prefix, part, NOTES_PHOTO_KINDS)",
        "ctx.storage().finish_direct_upload(&prefix, &confirmation).await?",
        // O download lê como a página de detalhe: o arquivo de outro usuário é `404`.
        "-> Result<Response> {\n    let user = current_user(&ctx, &session).await?;\n    \
         let note = Note::query().scoped::<NotePolicy>(&user).find(id, &ctx.db()).await?;\n    \
         authorize!(manage_note(&user, &note))?;\n    let key = StorageKey::new(&note.photo_key)",
        "pub(super) fn notes_files_of(owner: UserId, input: &NoteInput) -> Result<()> {",
        "if let Err(message) = StorageKey::check_in(&input.photo_key, &format!(\"notes/photo/{}\", owner.get())) {",
        "if let Some(key) = &input.scan_key\n        && let Err(message) = StorageKey::check_in(key, &format!(\"notes/scan/{}\", owner.get()))",
        "    notes_files_of(user.id, &input)?;\n    let note = Note::create(input.into_form(user.id), &db).await?;",
        "let owner = note.user_id;\n    notes_files_of(owner, &input)?;\n    let before = note.clone();\n    \
         note.update(input.into_form(owner), &db).await?;\n    discard_replaced_notes_files(&ctx, &before, Some(&note)).await;",
        "note.clone().delete(&db).await?;\n    discard_replaced_notes_files(&ctx, &note, None).await;",
    ] {
        assert!(actions.contains(expected), "falta {expected:?} em {actions}");
    }

    let test = read(root, "tests/notes.rs");
    for expected in [
        "use rors::storage::{CtxStorageExt as _, StorageKey};",
        "fn valid_of(owner: i64) -> Value {",
        "body[\"photo_key\"] = json!(format!(\"notes/photo/{owner}/exemplo.png\"));",
        "let body = valid_of(ana_id);",
        "async fn the_photo_files_belong_to_whoever_sent_them()",
        "key.starts_with(&format!(\"notes/photo/{ana_id}/\"))",
        "bia.post_json(confirm, &json!({\"key\": key})).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);",
        "bia.get(&format!(\"/notes/{id}/photo\")).await.assert_status(StatusCode::NOT_FOUND);",
        "assert!(problem[\"errors\"][\"photo_key\"].is_array(), \"{problem}\");",
        // A pasta `7` não aceita a chave da pasta `70`.
        "json!(format!(\"notes/photo/{ana_id}0/exemplo.png\"))",
        "let res = ana.post_json(\"/notes\", &body).await.assert_status(StatusCode::UNPROCESSABLE_ENTITY);",
    ] {
        assert!(test.contains(expected), "falta {expected:?} em {test}");
    }
    let factories = read(root, "db/seeds/factories.rs");
    assert!(factories.contains("photo_key: format!(\"notes/photo/{}/{n}.png\", user_id.get()),"), "{factories}");

    // A API com dono reaproveitaria o `NoteInput` sem conferir a pasta: recusada por ora.
    let message = err(api(root, &api_opts("Note", "v1")));
    assert!(message.contains("tem dono e arquivo") && message.contains("notes_files_of"), "{message}");

    // Sem dono, num app com login, o download continua público: sem `session` sobrando, que o
    // clippy do `rors verify` recusaria.
    scaffold(root, &opts("Lease", &args(&["title:string", "file:attachment"]), None), NOW + 1)
        .unwrap()
        .apply(root, false)
        .unwrap();
    let actions = read(root, "src/features/leases/actions.rs");
    assert!(
        actions
            .contains("pub async fn download_lease_file(ctx: Ctx, Path(id): Path<LeaseId>, range: Option<ByteRange>)"),
        "{actions}"
    );
    assert!(
        actions.contains("pub async fn upload_leases_file(ctx: Ctx, session: Session, mut form: Multipart)"),
        "{actions}"
    );
    assert!(!actions.contains("rate_limit"), "sem dono, o upload segue a policy: {actions}");
}

#[test]
fn layout_creates_the_folder_layout_that_the_new_boot_already_uses() {
    let tmp = fullstack();
    let root = tmp.path();
    let main = read(root, "web/src/main.tsx");
    assert!(main.contains(r#"layouts: import.meta.glob("./pages/**/layout.tsx", { eager: true })"#), "{main}");
    assert!(main.contains(r#""!./pages/**/layout.tsx""#), "o layout não vira página: {main}");
    assert!(read(root, "web/src/rors/layouts.ts").contains("export function layoutChain"));

    let LayoutPlan { plan, warnings } = layout(root, "admin/reports/").unwrap();
    plan.apply(root, false).unwrap();
    let tsx = read(root, "web/src/pages/admin/reports/layout.tsx");
    assert!(tsx.contains("export default function AdminReportsLayout({ children }"), "{tsx}");
    assert!(tsx.contains("src/pages/admin/reports/") && tsx.contains("É só visual"), "{tsx}");
    assert!(warnings.is_empty(), "o boot novo já passa os layouts: {warnings:?}");

    assert!(err(layout(root, "admin/reports")).contains("já existe"));
    for bad in ["", "/", "Admin", "admin/../x", "admin//x", "1admin", "admin/x y", "a/b/c/d/e/f/g/h/i"] {
        assert!(err(layout(root, bad)).contains("pasta de páginas inválida"), "{bad:?}");
    }

    // Um projeto de antes do ADR 0447: o layout é criado, com o passo que falta no boot.
    fs::write(root.join("web/src/main.tsx"), "createBridgeApp({ pages: import.meta.glob(\"./pages/**/*.tsx\") });\n")
        .unwrap();
    let LayoutPlan { warnings, .. } = layout(root, "conta").unwrap();
    assert!(warnings.iter().any(|w| w.contains("import.meta.glob(\"./pages/**/layout.tsx\"")), "{warnings:?}");

    let api = project(Database::Sqlite);
    assert!(err(layout(api.path(), "admin")).contains("não tem frontend"));
}
