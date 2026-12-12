//! `rors generate api-tokens` (ADR 0073): tokens de API pessoais na fatia `accounts`.

use std::path::Path;

use anyhow::{Result, bail};

use super::auth::AuthPlan;
use super::{Plan, append_line, plan_migration};

const SLICE: &str = "src/features/accounts";
const MODULE_RS: &str = include_str!("../templates/auth/api_tokens.rs");
const SCOPES_RS: &str = include_str!("../templates/auth/api_scopes.rs");
const TEST_RS: &str = include_str!("../templates/auth/api_tokens_test.rs");
const TEST_PATH: &str = "tests/api_tokens.rs";

const MIGRATION: &str = r#"    m.create_table("api_tokens", |t| {
        // Apagar a conta apaga os tokens dela.
        t.references("user_id", "users").on_delete(OnDelete::Cascade);
        t.string("name");
        // Só o hash (SHA-256) do token: quem lê o banco não consegue usá-lo.
        t.string("token_hash").unique();
        t.big_integer("password_version");
        // `read` ou `write` (ADR 0189).
        t.string("scope");
        // Os recursos que o token alcança, separados por vírgula; NULL alcança todos (ADR 0208).
        t.text("resources").nullable();
        t.text("actions").nullable();
        // Segundos desde 1970-01-01 (UTC).
        t.big_integer("expires_at");
        t.big_integer("last_used_at").nullable();
        t.timestamps();
    });
    m.add_index("api_tokens", &["user_id"]);
"#;

/// `rors generate api-tokens`: os módulos `accounts/api_tokens.rs` e `accounts/api_scopes.rs`, a
/// migration e o teste.
pub fn api_tokens(root: &Path, crate_name: &str, now: u64) -> Result<AuthPlan> {
    super::require_database(root)?;
    let mod_rel = format!("{SLICE}/mod.rs");
    let mut plan = Plan::default();
    let module = plan.current(root, &mod_rel)?.unwrap_or_default();
    let records = plan.current(root, &format!("{SLICE}/records.rs"))?.unwrap_or_default();
    if !module.contains("current_user") || !records.contains("password_version") {
        bail!(
            "os tokens de API pertencem às contas e precisam do `current_user` e da `password_version` da fatia \
             `accounts`: rode `rors generate auth` antes"
        );
    }
    if module.lines().any(|l| l.trim() == "mod api_tokens;") {
        bail!("{SLICE} já tem `mod api_tokens;`: os tokens já foram gerados? Nada foi alterado");
    }
    if root.join(TEST_PATH).exists() {
        bail!("{TEST_PATH} já existe e o teste gerado iria nele; apague-o ou renomeie-o. Nada foi alterado");
    }
    let doc = "Tabela `api_tokens` dos tokens de API pessoais (gerada por `rors generate api-tokens`).";
    plan_migration(&mut plan, root, "create_api_tokens", MIGRATION, doc, now)?;
    plan.create(root, &format!("{SLICE}/api_tokens.rs"), MODULE_RS.to_owned())?;
    plan.create(root, &format!("{SLICE}/api_scopes.rs"), SCOPES_RS.to_owned())?;
    let module = append_line(&module, "mod api_scopes;", "mod ");
    let module = append_line(&module, "mod api_tokens;", "mod ");
    let module = append_line(&module, "pub use api_scopes::{ApiAccess, ApiScope};", "pub use ");
    let module = append_line(&module, "pub use api_tokens::current_api_user;", "pub use ");
    plan.put(root, &mod_rel, module);
    plan.create(root, TEST_PATH, TEST_RS.replace("__CRATE__", crate_name))?;
    let warnings = vec![
        "as APIs geradas daqui em diante (`rors generate api`) aceitam `Authorization: Bearer`; nas já geradas, \
         troque `current_user(&ctx, &session)` por `current_api_user(&ctx, &session, token.as_ref(), ApiScope::Read)` \
         (`ApiScope::Write` nas que alteram dados), com `token: Option<BearerToken>` na action"
            .to_owned(),
        "o token aparece uma vez só, na resposta de `POST /api_tokens`: mostre-o ao usuário e não o guarde".to_owned(),
        "um token é só de leitura por padrão; para alterar dados, crie-o com `\"scope\": \"write\"`".to_owned(),
        "um token pode ficar restrito a recursos (`\"resources\": [\"products\"]`): ele só passa nas actions que \
         declaram um deles, com `ApiScope::Read.on(\"products\")`; e a actions (`\"actions\":          [\"api.v1.products.index\"]`), com `.action(\"api.v1.products.index\")`, que o `rors generate api` gera"
            .to_owned(),
    ];
    Ok(AuthPlan { plan, warnings })
}
