//! `rors generate tenant` (ADR 0404): organizações, membros e o tenant pelo subdomínio, na fatia
//! `accounts`.

use std::path::Path;

use anyhow::{Result, bail};

use super::auth::{AuthPlan, with_builder_calls};
use super::{Plan, append_line, plan_migration};

const SLICE: &str = "src/features/accounts";
const LIB_RS: &str = "src/lib.rs";
const MODULE_RS: &str = include_str!("../templates/auth/organizations.rs");
const TEST_RS: &str = include_str!("../templates/auth/organizations_test.rs");
const TEST_PATH: &str = "tests/organizations.rs";
/// O resolvedor no `App::builder()`, como `with_builder_calls` o procura e insere.
const TENANT_CALL: &str = ".tenant::<features::accounts::OrganizationTenant>()";

const MIGRATION: &str = r#"    m.create_table("organizations", |t| {
        t.string("name");
        // O subdomínio (`acme` em `acme.loja.com`).
        t.string("slug").limit(63).unique();
        t.timestamps();
    });
    m.create_table("memberships", |t| {
        // Apagar a conta ou a organização apaga o vínculo.
        t.references("user_id", "users").on_delete(OnDelete::Cascade);
        t.references("organization_id", "organizations").on_delete(OnDelete::Cascade);
    });
    m.add_unique_index("memberships", &["user_id", "organization_id"]);
    m.add_index("memberships", &["organization_id"]);
"#;

/// A coluna do tenant na fila (ADR 0390): o job enfileirado numa requisição com tenant roda no
/// mesmo tenant.
const JOBS_TENANT_MIGRATION: &str = "    rors::jobs::add_job_tenant(m);\n";

/// `rors generate tenant`: o módulo `accounts/organizations.rs`, a migration, o resolvedor no
/// `App::builder()` e o teste.
pub fn tenant(root: &Path, crate_name: &str, now: u64) -> Result<AuthPlan> {
    super::require_database(root)?;
    let mod_rel = format!("{SLICE}/mod.rs");
    let mut plan = Plan::default();
    let module = plan.current(root, &mod_rel)?.unwrap_or_default();
    if !module.contains("current_user") {
        bail!("as organizações são das contas e precisam da fatia `accounts`: rode `rors generate auth` antes");
    }
    if module.lines().any(|l| l.trim() == "mod organizations;") {
        bail!("{SLICE} já tem `mod organizations;`: as organizações já foram geradas? Nada foi alterado");
    }
    if root.join(TEST_PATH).exists() {
        bail!("{TEST_PATH} já existe e o teste gerado iria nele; apague-o ou renomeie-o. Nada foi alterado");
    }
    let lib = plan.current(root, LIB_RS)?.unwrap_or_default();
    if lib.lines().any(|l| !l.trim_start().starts_with("//") && l.contains(".tenant::<")) {
        bail!("{LIB_RS} já liga um resolvedor de tenant (`.tenant::<..>()`), e o app só tem um. Nada foi alterado");
    }

    let mut body = MIGRATION.to_owned();
    let migrations = migrations_code(root);
    let has = |call: &str| migrations.iter().any(|code| code.contains(call));
    if has("create_jobs_table(") && !has("add_job_tenant(") {
        body.push_str(JOBS_TENANT_MIGRATION);
    }
    let doc = "Tabelas `organizations` e `memberships` dos tenants (gerada por `rors generate tenant`).";
    plan_migration(&mut plan, root, "create_organizations", &body, doc, now)?;
    plan.create(root, &format!("{SLICE}/organizations.rs"), MODULE_RS.to_owned())?;
    let module = append_line(&module, "mod organizations;", "mod ");
    let module = append_line(
        &module,
        // já no formato do rustfmt, que quebra a linha longa (o `rors verify` confere o fmt)
        "pub use organizations::{\n    NewOrganization, Organization, OrganizationId, OrganizationTenant, add_member,\n    create_organization, remove_member,\n};",
        "pub use ",
    );
    plan.put(root, &mod_rel, module);
    if let Some(lib) = with_builder_calls(&lib, &[(TENANT_CALL, None)], "o tenant")? {
        plan.put(root, LIB_RS, lib);
    }
    plan.create(root, TEST_PATH, TEST_RS.replace("__CRATE__", crate_name))?;
    let warnings = vec![
        "marque os Records de cada organização com `#[record(tenant = \"organization_id\")]` e uma coluna \
         `organization_id` (`t.references(\"organization_id\", \"organizations\")`): fora do tenant da requisição, \
         eles falham em vez de vazar dados de outra organização"
            .to_owned(),
        "o tenant vem do subdomínio de `app.url` (`acme.localhost:3000` em desenvolvimento); em produção, \
         `RORS__APP__URL` com o domínio e um DNS curinga (`*.loja.com`)"
            .to_owned(),
        "não há tela para as organizações: crie-as com `create_organization` e os membros com `add_member` \
         (num seed ou numa action com login)"
            .to_owned(),
    ];
    Ok(AuthPlan { plan, warnings })
}

/// O código das migrations do projeto, para saber se a fila existe e já tem a coluna do tenant.
fn migrations_code(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root.join("db/migrations")) else { return Vec::new() };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "rs"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .collect()
}
