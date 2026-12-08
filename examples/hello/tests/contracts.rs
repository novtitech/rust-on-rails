//! Contratos TypeScript (docs/05, ADR 0016): `#[derive(Contract)]`, `contracts.ts` e `routes.ts`.
#![expect(clippy::expect_used, reason = "asserções sobre o texto gerado")]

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
