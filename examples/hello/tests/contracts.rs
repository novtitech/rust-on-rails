//! Contratos TypeScript (docs/05, ADR 0016): `#[derive(Contract)]`, `contracts.ts` e `routes.ts`.
#![expect(clippy::expect_used, reason = "asserções sobre o texto gerado")]

use std::borrow::Cow;
use std::collections::BTreeMap;

use rors::Contract;
use rors::record::{Id, Paginated, Timestamp};
use rors::testing::TestApp;
use serde::Serialize;

/// Situação de um pedido, escrita em snake_case no JSON.
#[derive(Debug, Serialize, Contract)]
#[serde(rename_all = "snake_case")]
pub enum OrderStatus {
    AwaitingPayment,
    Shipped,
    #[serde(rename = "cancelado")]
    Cancelled,
}

/// Resumo de um pedido.
#[derive(Debug, Serialize, Contract)]
#[serde(rename_all = "camelCase")]
pub struct OrderSummary {
    pub id: Id<OrderStatus>,
    /// Total em centavos.
    pub total_cents: i64,
    pub status: OrderStatus,
    pub placed_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coupon: Option<String>,
    #[serde(skip)]
    pub internal_note: String,
    #[serde(rename = "tem-brinde")]
    pub gift: bool,
    pub tags: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Serialize, Contract)]
#[contract(rename = "OrdersPage")]
pub struct OrdersIndex {
    pub orders: Paginated<OrderSummary>,
}

#[derive(Debug, Serialize, Contract)]
pub struct Cents(pub i64);

/// Forma de pagamento: enum com dados na forma padrão do serde (ADR 0270).
#[derive(Debug, Serialize, Contract)]
#[serde(rename_all = "snake_case")]
pub enum Payment {
    Pix,
    Card {
        last4: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        installments: Option<u8>,
    },
    Voucher(String),
    Split(i64, i64),
}

#[derive(Debug, Serialize, Contract)]
pub struct PaidInfo {
    pub amount: i64,
}

/// Evento de um pedido, com a etiqueta dentro do objeto.
#[derive(Debug, Serialize, Contract)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OrderEvent {
    Opened,
    Shipped { tracking: String },
    Paid(PaidInfo),
}

#[derive(Debug, Serialize, Contract)]
#[serde(tag = "t", content = "c")]
pub enum Message {
    Ping,
    Text(String),
    Move(i32, i32),
}

/// Quem criou e quem alterou por último.
#[derive(Debug, Serialize, Contract)]
pub struct Audit {
    pub created_by: String,
    pub updated_by: Option<String>,
}

#[derive(Debug, Serialize, Contract)]
pub struct Stock {
    pub quantity: u32,
}

/// Produto com os campos da auditoria e do estoque no mesmo objeto (ADR 0271).
#[derive(Debug, Serialize, Contract)]
#[serde(rename_all = "camelCase")]
pub struct AuditedProduct {
    pub product_name: String,
    #[serde(flatten)]
    pub audit: Audit,
    #[serde(flatten)]
    pub stock: Stock,
}

/// Só os campos achatados, sem campos próprios.
#[derive(Debug, Serialize, Contract)]
pub struct AuditOnly {
    #[serde(flatten)]
    pub audit: Audit,
}

/// Rascunho com a auditoria só depois de salvo: todos os campos dela ou nenhum (ADR 0296).
#[derive(Debug, Serialize, Contract)]
pub struct Draft {
    pub title: String,
    #[serde(flatten)]
    pub audit: Option<Audit>,
}

/// Cartão de produto com textos emprestados, sem cópia (ADR 0297).
#[derive(Debug, Serialize, Contract)]
pub struct ProductCardRef<'a> {
    pub name: &'a str,
    pub tags: Vec<Cow<'a, str>>,
}

/// Rótulo com lifetimes e um parâmetro de tipo, um limitado pelo outro.
#[derive(Debug, Serialize, Contract)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Labeled<'a, 'b: 'a, T> {
    Plain { label: &'a str },
    Valued { label: &'b str, value: T },
}

/// Props de uma vitrine, montadas com empréstimos dos dados carregados.
#[derive(Debug, Serialize, Contract)]
pub struct ShelfProps<'a> {
    pub featured: ProductCardRef<'a>,
    pub labels: Vec<Labeled<'a, 'a, u32>>,
}

/// Uma página de itens de qualquer tipo (ADR 0272).
#[derive(Debug, Serialize, Contract)]
pub struct Listing<T> {
    pub items: Vec<T>,
    pub next: Option<String>,
}

/// O resultado de uma operação, com o valor ou o erro.
#[derive(Debug, Serialize, Contract)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Outcome<V, E> {
    Ok { value: V },
    Failed { error: E },
}

/// Props que usam os genéricos com tipos concretos.
#[derive(Debug, Serialize, Contract)]
pub struct CatalogProps {
    pub products: Listing<Stock>,
    pub last_import: Outcome<u32, String>,
}

/// Prioridade de um chamado, com cada valor documentado (ADR 0294).
#[derive(Debug, Serialize, Contract)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    /// Atender hoje.
    Urgent,
    Normal,
}

/// Como entregar um pedido, com as variantes e os campos documentados (ADR 0294).
#[derive(Debug, Serialize, Contract)]
#[serde(tag = "via", rename_all = "snake_case")]
pub enum Delivery {
    /// Retirada na loja.
    Pickup,
    /// Envio pelo correio.
    ///
    /// Pode levar dias.
    Mail {
        /// CEP de destino.
        zip: String,
        /// Código de rastreio, quando já houver.
        /// Vem do correio.
        #[serde(skip_serializing_if = "Option::is_none")]
        tracking: Option<String>,
    },
    Courier {
        name: String,
    },
}

/// Preço de um item, com campos que saem da API (ADR 0336).
#[derive(Debug, Serialize, Contract)]
pub struct PriceTag {
    pub cents: i64,
    /// Preço em reais, como texto.
    #[contract(deprecated = "Use `cents`; sai em 2027-06.")]
    pub price: String,
    #[contract(deprecated)]
    pub legacy_code: Option<String>,
}

/// Desconto aplicado, com um campo de variante depreciado (ADR 0336).
#[derive(Debug, Serialize, Contract)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Discount {
    Percent {
        value: i64,
        /// Texto pronto para mostrar.
        #[contract(deprecated = "Formate */ no cliente")]
        label: String,
    },
}

#[derive(Debug, Serialize, Contract)]
#[serde(untagged)]
pub enum Loose {
    Number(i64),
    Text(String),
    Nothing,
}

fn files() -> (String, String) {
    let app = TestApp::new(hello::app());
    let files = app.app().typescript().expect("tipos gerados");
    let get = |name: &str| files.iter().find(|f| f.name == name).expect("arquivo gerado").content.clone();
    (get("contracts.ts"), get("routes.ts"))
}

#[tokio::test]
async fn contracts_follow_the_serde_json_shape() {
    let (contracts, _) = files();
    assert!(contracts.starts_with("// GERADO por `rors contracts`"), "{contracts}");
    assert!(contracts.contains(
        "/**\n * Situação de um pedido, escrita em snake_case no JSON.\n */\nexport type OrderStatus = \"awaiting_payment\" | \"shipped\" | \"cancelado\";"
    ), "{contracts}");
    let summary = "/**\n * Resumo de um pedido.\n */\nexport interface OrderSummary {\n  id: number;\n  /**\n   * Total em centavos.\n   */\n  totalCents: number;\n  status: OrderStatus;\n  placedAt: string | null;\n  coupon?: string | null;\n  \"tem-brinde\": boolean;\n  tags: Record<string, string[]>;\n}";
    assert!(contracts.contains(summary), "{contracts}");
    assert!(contracts.contains(
        "export interface OrdersPage {\n  orders: { items: OrderSummary[]; page: number; per_page: number; total: number; total_pages: number };\n}"
    ), "{contracts}");
    assert!(contracts.contains("export type Cents = number;"));
    assert!(contracts.contains("export interface DashboardProps {\n  store_name: string;\n  env: string;\n}"));
    // Ordem alfabética: o arquivo não muda entre compilações.
    let cents = contracts.find("export type Cents").expect("Cents");
    let dashboard = contracts.find("export interface DashboardProps").expect("DashboardProps");
    assert!(cents < dashboard);
}

#[test]
fn the_typescript_keys_are_the_json_keys() {
    let order = OrderSummary {
        id: Id::new(1),
        total_cents: 1990,
        status: OrderStatus::AwaitingPayment,
        placed_at: None,
        coupon: None,
        internal_note: "não sai".into(),
        gift: true,
        tags: BTreeMap::new(),
    };
    let json = serde_json::to_value(&order).expect("serializa");
    let mut keys: Vec<_> = json.as_object().expect("objeto").keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["id", "placedAt", "status", "tags", "tem-brinde", "totalCents"]);
    assert_eq!(json["status"], "awaiting_payment");
}

#[tokio::test]
async fn enums_with_data_follow_each_serde_representation() {
    let (contracts, _) = files();
    for expected in [
        "/**\n * Forma de pagamento: enum com dados na forma padrão do serde (ADR 0270).\n */\nexport type Payment =\n  | \"pix\"\n  | { card: { last4: string; installments?: number | null } }\n  | { voucher: string }\n  | { split: [number, number] };",
        "export type OrderEvent =\n  | { kind: \"opened\" }\n  | { kind: \"shipped\"; tracking: string }\n  | ({ kind: \"paid\" } & PaidInfo);",
        "export type Message =\n  | { t: \"Ping\" }\n  | { t: \"Text\"; c: string }\n  | { t: \"Move\"; c: [number, number] };",
        "export type Loose =\n  | number\n  | string\n  | null;",
    ] {
        assert!(contracts.contains(expected), "falta {expected}\nem\n{contracts}");
    }

    // O JSON do serde tem exatamente as formas declaradas acima.
    use serde_json::{json, to_value};
    let card = Payment::Card { last4: "4242".into(), installments: None };
    assert_eq!(to_value(&card).expect("serializa"), json!({ "card": { "last4": "4242" } }));
    assert_eq!(to_value(Payment::Pix).expect("serializa"), json!("pix"));
    assert_eq!(to_value(Payment::Voucher("V1".into())).expect("serializa"), json!({ "voucher": "V1" }));
    assert_eq!(to_value(Payment::Split(1, 2)).expect("serializa"), json!({ "split": [1, 2] }));
    assert_eq!(to_value(OrderEvent::Opened).expect("serializa"), json!({ "kind": "opened" }));
    let shipped = OrderEvent::Shipped { tracking: "BR1".into() };
    assert_eq!(to_value(shipped).expect("serializa"), json!({ "kind": "shipped", "tracking": "BR1" }));
    let paid = OrderEvent::Paid(PaidInfo { amount: 10 });
    assert_eq!(to_value(paid).expect("serializa"), json!({ "kind": "paid", "amount": 10 }));
    assert_eq!(to_value(Message::Ping).expect("serializa"), json!({ "t": "Ping" }));
    assert_eq!(to_value(Message::Move(1, -1)).expect("serializa"), json!({ "t": "Move", "c": [1, -1] }));
    assert_eq!(to_value(Loose::Nothing).expect("serializa"), json!(null));
    assert_eq!(to_value(Loose::Text("x".into())).expect("serializa"), json!("x"));
}

#[test]
fn enums_with_data_have_a_one_of_json_schema() {
    use rors::contract::Contract as _;
    use serde_json::json;

    let payment = Payment::schema();
    assert_eq!(payment["description"], "Forma de pagamento: enum com dados na forma padrão do serde (ADR 0270).");
    assert_eq!(payment["oneOf"][0], json!({ "type": "string", "const": "pix" }));
    assert_eq!(payment["oneOf"][1]["required"], json!(["card"]));
    assert_eq!(payment["oneOf"][1]["properties"]["card"]["required"], json!(["last4"]), "parcelas podem faltar");
    assert_eq!(payment["oneOf"][3]["properties"]["split"]["prefixItems"].as_array().map(Vec::len), Some(2));

    let event = OrderEvent::schema();
    assert_eq!(event["oneOf"][1]["properties"]["kind"], json!({ "type": "string", "const": "shipped" }));
    assert_eq!(event["oneOf"][1]["required"], json!(["kind", "tracking"]));
    assert_eq!(event["oneOf"][2]["allOf"][1], json!({ "$ref": "#/components/schemas/PaidInfo" }));

    let message = Message::schema();
    assert_eq!(message["oneOf"][2]["required"], json!(["t", "c"]));
    assert_eq!(Loose::schema()["anyOf"][2], json!({ "type": "null" }), "untagged: as formas podem coincidir");
}

#[tokio::test]
async fn variant_docs_become_jsdoc_and_schema_descriptions() {
    use rors::contract::Contract as _;
    use serde_json::json;

    let (contracts, _) = files();
    for expected in [
        "export type Priority =\n  /**\n   * Atender hoje.\n   */\n  | \"urgent\"\n  | \"normal\";",
        "export type Delivery =\n  /**\n   * Retirada na loja.\n   */\n  | { via: \"pickup\" }\n  /**\n   * Envio pelo correio.\n   *\n   * Pode levar dias.\n   */\n  | { via: \"mail\"; /** CEP de destino. */ zip: string; /** Código de rastreio, quando já houver. Vem do correio. */ tracking?: string | null }\n  | { via: \"courier\"; name: string };",
    ] {
        assert!(contracts.contains(expected), "falta {expected}\nem\n{contracts}");
    }
    // Sem nenhuma variante documentada, a união continua numa linha.
    assert!(contracts.contains("export type OrderStatus = \"awaiting_payment\" | \"shipped\" | \"cancelado\";"));

    let delivery = Delivery::schema();
    assert_eq!(delivery["oneOf"][0]["description"], "Retirada na loja.");
    assert_eq!(delivery["oneOf"][1]["description"], "Envio pelo correio.\n\nPode levar dias.");
    assert_eq!(delivery["oneOf"][1]["properties"]["zip"]["description"], "CEP de destino.");
    assert_eq!(delivery["oneOf"][1]["properties"]["zip"]["type"], json!("string"));
    assert!(delivery["oneOf"][2].get("description").is_none(), "variante sem `///`, sem description");
    assert!(delivery["oneOf"][2]["properties"]["name"].get("description").is_none());
}

/// ADR 0336: `#[contract(deprecated)]` põe `@deprecated` no JSDoc do campo (depois dos `///`) e
/// `deprecated: true` no esquema dele; os outros campos ficam como estavam.
#[tokio::test]
async fn deprecated_fields_get_a_jsdoc_tag_and_a_deprecated_schema() {
    use rors::contract::Contract as _;
    use serde_json::json;

    let (contracts, _) = files();
    for expected in [
        "export interface PriceTag {\n  cents: number;\n  /**\n   * Preço em reais, como texto.\n   * @deprecated Use `cents`; sai em 2027-06.\n   */\n  price: string;\n  /**\n   * @deprecated\n   */\n  legacy_code: string | null;\n}",
        "| { kind: \"percent\"; value: number; /** Texto pronto para mostrar. @deprecated Formate *\\/ no cliente */ label: string }",
    ] {
        assert!(contracts.contains(expected), "falta {expected}\nem\n{contracts}");
    }

    let tag = PriceTag::schema();
    assert!(tag["properties"]["cents"].get("deprecated").is_none(), "{tag}");
    assert_eq!(tag["properties"]["price"]["deprecated"], json!(true), "{tag}");
    assert_eq!(tag["properties"]["price"]["description"], "Preço em reais, como texto.");
    assert_eq!(tag["properties"]["legacy_code"]["deprecated"], json!(true), "{tag}");
    assert_eq!(tag["required"], json!(["cents", "price", "legacy_code"]), "depreciado continua obrigatório");
    let discount = Discount::schema();
    assert_eq!(discount["oneOf"][0]["properties"]["label"]["deprecated"], json!(true), "{discount}");
    assert!(discount["oneOf"][0]["properties"]["value"].get("deprecated").is_none(), "{discount}");
}

#[tokio::test]
async fn a_flattened_option_has_all_of_its_fields_or_none() {
    use rors::contract::Contract as _;
    use serde_json::{json, to_value};

    let (contracts, _) = files();
    let expected = "export type Draft = {\n  title: string;\n} & (Audit | { [K in keyof Audit]?: never });";
    assert!(contracts.contains(expected), "falta {expected}\nem\n{contracts}");

    // O JSON do serde: com `None`, nenhum campo de `Audit`; com `Some`, todos.
    let empty = Draft { title: "Rascunho".into(), audit: None };
    assert_eq!(to_value(&empty).expect("serializa"), json!({ "title": "Rascunho" }));
    let saved = Draft { title: "Rascunho".into(), audit: Some(Audit { created_by: "ana".into(), updated_by: None }) };
    assert_eq!(
        to_value(&saved).expect("serializa"),
        json!({ "title": "Rascunho", "created_by": "ana", "updated_by": null })
    );

    let schema = Draft::schema();
    assert_eq!(schema["allOf"][0]["required"], json!(["title"]));
    assert_eq!(schema["allOf"][1], json!({ "anyOf": [{ "$ref": "#/components/schemas/Audit" }, {}] }));
}

#[tokio::test]
async fn contracts_with_lifetimes_are_declared_without_them() {
    use rors::contract::Contract as _;
    use serde_json::{json, to_value};

    let (contracts, _) = files();
    for expected in [
        "export interface ProductCardRef {\n  name: string;\n  tags: string[];\n}",
        "export type Labeled<T> =\n  | { kind: \"plain\"; label: string }\n  | { kind: \"valued\"; label: string; value: T };",
        "export interface ShelfProps {\n  featured: ProductCardRef;\n  labels: Labeled<number>[];\n}",
    ] {
        assert!(contracts.contains(expected), "falta {expected}\nem\n{contracts}");
    }
    assert_eq!(contracts.matches("export interface ProductCardRef ").count(), 1, "uma declaração por tipo");

    // O JSON do serde com os empréstimos, igual ao de um tipo com dados próprios.
    let name = String::from("Café");
    let props = ShelfProps {
        featured: ProductCardRef { name: &name, tags: vec![Cow::Borrowed("novo"), Cow::Owned("moído".into())] },
        labels: vec![Labeled::Plain { label: &name }, Labeled::Valued { label: "estoque", value: 3 }],
    };
    assert_eq!(
        to_value(&props).expect("serializa"),
        json!({
            "featured": { "name": "Café", "tags": ["novo", "moído"] },
            "labels": [{ "kind": "plain", "label": "Café" }, { "kind": "valued", "label": "estoque", "value": 3 }]
        })
    );

    let schema = ShelfProps::schema();
    assert_eq!(schema["properties"]["featured"], json!({ "$ref": "#/components/schemas/ProductCardRef" }));
    assert_eq!(schema["properties"]["labels"]["items"]["oneOf"][1]["properties"]["value"]["type"], "integer");
    assert_eq!(
        ProductCardRef::schema()["properties"]["tags"],
        json!({ "type": "array", "items": { "type": "string" } })
    );
}

#[tokio::test]
async fn flattened_fields_join_the_outer_object() {
    use rors::contract::Contract as _;
    use serde_json::{json, to_value};

    let (contracts, _) = files();
    for expected in [
        "/**\n * Produto com os campos da auditoria e do estoque no mesmo objeto (ADR 0271).\n */\nexport type AuditedProduct = {\n  productName: string;\n} & Audit & Stock;",
        "/**\n * Só os campos achatados, sem campos próprios.\n */\nexport type AuditOnly = Audit;",
    ] {
        assert!(contracts.contains(expected), "falta {expected}\nem\n{contracts}");
    }

    // O JSON do serde: os campos de `Audit` e de `Stock` ao lado de `productName`, sem aninhar.
    let product = AuditedProduct {
        product_name: "Café".into(),
        audit: Audit { created_by: "ana".into(), updated_by: None },
        stock: Stock { quantity: 3 },
    };
    assert_eq!(
        to_value(&product).expect("serializa"),
        json!({ "productName": "Café", "created_by": "ana", "updated_by": null, "quantity": 3 })
    );

    let schema = AuditedProduct::schema();
    assert_eq!(schema["description"], "Produto com os campos da auditoria e do estoque no mesmo objeto (ADR 0271).");
    assert_eq!(schema["allOf"][0]["required"], json!(["productName"]));
    assert_eq!(schema["allOf"][1], json!({ "$ref": "#/components/schemas/Audit" }));
    assert_eq!(schema["allOf"][2], json!({ "$ref": "#/components/schemas/Stock" }));
}

#[tokio::test]
async fn generic_contracts_declare_their_parameters_and_are_used_with_arguments() {
    use rors::contract::{Contract as _, TsType as _};
    use serde_json::json;

    let (contracts, _) = files();
    for expected in [
        "/**\n * Uma página de itens de qualquer tipo (ADR 0272).\n */\nexport interface Listing<T> {\n  items: T[];\n  next: string | null;\n}",
        "export type Outcome<V, E> =\n  | { status: \"ok\"; value: V }\n  | { status: \"failed\"; error: E };",
        "export interface CatalogProps {\n  products: Listing<Stock>;\n  last_import: Outcome<number, string>;\n}",
    ] {
        assert!(contracts.contains(expected), "falta {expected}\nem\n{contracts}");
    }
    assert_eq!(contracts.matches("export interface Listing").count(), 1, "um registro por tipo genérico");

    // O JSON Schema de um genérico vem inline, com o esquema de cada argumento.
    let props = CatalogProps::schema();
    assert_eq!(
        props["properties"]["products"]["properties"]["items"]["items"],
        json!({ "$ref": "#/components/schemas/Stock" })
    );
    assert_eq!(props["properties"]["last_import"]["oneOf"][1]["properties"]["error"], json!({ "type": "string" }));
    assert_eq!(<Listing<Stock>>::ts_type(), "Listing<Stock>");
}

#[tokio::test]
async fn routes_are_typed_by_action_name() {
    let (_, routes) = files();
    assert!(routes.contains("export interface Route {\n  url: string;\n  method: Method;\n}"), "{routes}");
    assert!(
        routes.contains("    dashboard: (query?: Query): Route => ({ url: url(`/painel`, query), method: \"get\" }),"),
        "{routes}"
    );
    let show = routes.lines().find(|l| l.contains("`/products/${param(params[\"id\"])}`")).expect("rota com parâmetro");
    assert!(show.contains("(params: { \"id\": string | number }, query?: Query): Route"), "{show}");
}

#[test]
fn the_cli_check_reports_missing_generated_files() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_hello"))
        .env("RORS__DATABASE__URL", "sqlite::memory:")
        .env("RORS__FRONTEND__GENERATED_DIR", "target/nao-existe")
        .args(["--env", "test", "contracts", "--check", "--json"])
        .output()
        .expect("o binário executa");
    assert!(!out.status.success());
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON");
    assert_eq!(report["status"], "error");
    assert!(report["error"].as_str().expect("erro").contains("RORS-CONTRACT-003"), "{report}");
}

/// Com `.i18n(..)`, o `rors contracts` também gera o `i18n.ts` (ADR 0047).
#[tokio::test]
async fn i18n_ts_types_the_keys_and_arguments_of_the_ftl_files() {
    let app = TestApp::new(hello::app());
    let files = app.app().typescript().expect("tipos gerados");
    let names: Vec<&str> = files.iter().map(|f| f.name).collect();
    assert_eq!(names, ["contracts.ts", "routes.ts", "i18n.ts"]);
    let i18n = &files.iter().find(|f| f.name == "i18n.ts").expect("i18n.ts").content;
    assert!(i18n.contains("export const locales = [\"en\", \"pt-BR\"] as const;"), "{i18n}");
    assert!(i18n.contains("export const defaultLocale: Locale = \"pt-BR\";"), "{i18n}");
    assert!(i18n.contains("  \"home-greeting\": { readonly \"name\": Value };"), "{i18n}");
    assert!(i18n.contains("  \"home-products\": { readonly \"count\": Value };"), "{i18n}");
    assert!(i18n.contains("export function t<K extends MessageKey>("), "{i18n}");
}

#[test]
fn contracts_have_a_json_schema_with_the_json_keys() {
    use rors::contract::{Contract as _, TsType as _};
    use serde_json::json;

    let summary = OrderSummary::schema();
    assert_eq!(summary["description"], "Resumo de um pedido.");
    assert_eq!(summary["type"], "object");
    let keys: Vec<&str> = summary["properties"].as_object().expect("propriedades").keys().map(String::as_str).collect();
    assert_eq!(keys, ["coupon", "id", "placedAt", "status", "tags", "tem-brinde", "totalCents"], "os nomes do JSON");
    assert_eq!(
        summary["required"],
        json!(["id", "totalCents", "status", "placedAt", "tem-brinde", "tags"]),
        "o `coupon` pode faltar"
    );
    assert_eq!(
        summary["properties"]["totalCents"],
        json!({ "type": "integer", "format": "int64", "description": "Total em centavos." })
    );
    assert_eq!(summary["properties"]["status"], json!({ "$ref": "#/components/schemas/OrderStatus" }));
    assert_eq!(summary["properties"]["placedAt"], json!({ "type": ["string", "null"], "format": "date-time" }));
    assert_eq!(summary["properties"]["tags"]["additionalProperties"]["items"], json!({ "type": "string" }));

    let status = OrderStatus::schema();
    assert_eq!(status["enum"], json!(["awaiting_payment", "shipped", "cancelado"]));
    assert_eq!(OrdersIndex::json_schema(), json!({ "$ref": "#/components/schemas/OrdersPage" }), "o nome do contrato");
    assert_eq!(
        OrdersIndex::schema()["properties"]["orders"]["properties"]["items"]["items"]["$ref"],
        "#/components/schemas/OrderSummary"
    );
    assert_eq!(Cents::schema(), json!({ "type": "integer", "format": "int64" }), "newtype: o valor de dentro");
}
