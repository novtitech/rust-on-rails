//! `rors generate rbac` (ADR 0380): papéis e permissões na fatia `accounts`.

use std::path::Path;

use anyhow::{Result, bail};

use super::auth::AuthPlan;
use super::{Plan, append_line, plan_migration};

const SLICE: &str = "src/features/accounts";
const MODULE_RS: &str = include_str!("../templates/auth/rbac.rs");
const TEST_RS: &str = include_str!("../templates/auth/rbac_test.rs");
const TEST_PATH: &str = "tests/rbac.rs";

const MIGRATION: &str = r#"    m.create_table("roles", |t| {
        t.string("name").unique();
        t.timestamps();
    });
    m.create_table("role_permissions", |t| {
        // Apagar o papel apaga as permissões dele.
        t.references("role_id", "roles").on_delete(OnDelete::Cascade);
        // A chave de `Perm` (`#[perm("roles.manage")]`).
        t.string("permission");
    });
    m.add_unique_index("role_permissions", &["role_id", "permission"]);
    m.create_table("user_roles", |t| {
        // Apagar a conta ou o papel apaga a atribuição.
        t.references("user_id", "users").on_delete(OnDelete::Cascade);
        t.references("role_id", "roles").on_delete(OnDelete::Cascade);
    });
    m.add_unique_index("user_roles", &["user_id", "role_id"]);
    m.add_index("user_roles", &["role_id"]);
"#;

/// `rors generate rbac`: o módulo `accounts/rbac.rs`, a migration e o teste.
pub fn rbac(root: &Path, crate_name: &str, now: u64) -> Result<AuthPlan> {
    super::require_database(root)?;
    let mod_rel = format!("{SLICE}/mod.rs");
    let mut plan = Plan::default();
    let module = plan.current(root, &mod_rel)?.unwrap_or_default();
    if !module.contains("current_user") {
        bail!(
            "os papéis são das contas e precisam do `current_user` da fatia `accounts`: rode `rors generate auth` antes"
        );
    }
    if module.lines().any(|l| l.trim() == "mod rbac;") {
        bail!("{SLICE} já tem `mod rbac;`: os papéis já foram gerados? Nada foi alterado");
    }
    if root.join(TEST_PATH).exists() {
        bail!("{TEST_PATH} já existe e o teste gerado iria nele; apague-o ou renomeie-o. Nada foi alterado");
    }
    let doc = "Tabelas `roles`, `role_permissions` e `user_roles` dos papéis (gerada por `rors generate rbac`).";
    plan_migration(&mut plan, root, "create_rbac", MIGRATION, doc, now)?;
    plan.create(root, &format!("{SLICE}/rbac.rs"), MODULE_RS.to_owned())?;
    let module = append_line(&module, "mod rbac;", "mod ");
    let module = append_line(
        &module,
        // já no formato do rustfmt, que quebra a linha longa (o `rors verify` confere o fmt)
        "pub use rbac::{\n    Perm, Role, RoleId, assign_role, create_role, permissions_of, revoke_role, set_role_permissions,\n};",
        "pub use ",
    );
    plan.put(root, &mod_rel, module);
    plan.create(root, TEST_PATH, TEST_RS.replace("__CRATE__", crate_name))?;
    let warnings = vec![
        "acrescente ao `Perm` (accounts/rbac.rs) uma variante por ação que precisa de permissão; a chave em \
         `#[perm(\"..\")]` é o que fica gravado nos papéis e não deve mudar"
            .to_owned(),
        "na action: `authorize!(permissions_of(user.id, &ctx.db()).await?.require(Perm::..))?;`".to_owned(),
        "não há tela para os papéis: crie-os com `create_role` e `assign_role` (num seed ou numa action protegida \
         por `Perm::RolesManage`)"
            .to_owned(),
    ];
    Ok(AuthPlan { plan, warnings })
}
