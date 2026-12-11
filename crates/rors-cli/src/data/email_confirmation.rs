//! `rors generate email-confirmation` (ADR 0209): confirmação de e-mail na fatia `accounts`.

use std::path::Path;

use anyhow::{Result, bail};

use super::auth::AuthPlan;
use super::{Plan, append_line, plan_migration};

const SLICE: &str = "src/features/accounts";
const CONFIG_DEFAULT: &str = "config/default.toml";
const MODULE_RS: &str = include_str!("../templates/auth/email_confirmation.rs");
const MAIL_TXT: &str = include_str!("../templates/auth/templates/email_confirmation.txt");
const MAIL_HTML: &str = include_str!("../templates/auth/templates/email_confirmation.html");
const PAGE_RS: &str = include_str!("../templates/auth/email_confirmation_page.rs");
const PAGE_TSX: &str = include_str!("../templates/auth/ConfirmEmail.tsx");
const TEST_RS: &str = include_str!("../templates/auth/email_confirmation_test.rs");
const TEST_PATH: &str = "tests/email_confirmation.rs";

const MIGRATION: &str = r#"    m.create_table("email_confirmations", |t| {
        // Apagar a conta apaga os links dela.
        t.references("user_id", "users").on_delete(OnDelete::Cascade);
        // O endereço que o link confirma: se o e-mail da conta mudar, o link deixa de valer.
        t.string("email");
        // Só o hash (SHA-256) do token: quem lê o banco não consegue usar o link.
        t.string("token_hash").unique();
        // Segundos desde 1970-01-01 (UTC).
        t.big_integer("expires_at");
        t.timestamps();
    });
    m.add_index("email_confirmations", &["user_id"]);
    m.create_table("confirmed_emails", |t| {
        // Uma confirmação por conta, do endereço que ela tinha ao confirmar.
        t.references("user_id", "users").on_delete(OnDelete::Cascade).unique();
        t.string("email");
        t.timestamps();
    });
"#;

/// Regras acrescentadas às de `rors generate auth` em `config/default.toml`.
const RATE_LIMIT_RULES: &str = r#"
# Gerado por `rors generate email-confirmation`: cada pedido manda um e-mail.
[[security.rate_limit.rules]]
name = "request_email_confirmation"
path = "/email/confirmation"
methods = ["POST"]
limit = "5/min"

[[security.rate_limit.rules]]
name = "confirm_email"
path = "/email/confirmation"
methods = ["PUT"]
limit = "10/min"
"#;

/// A regra `global` que o padrão teria: definir regras substitui o padrão.
const GLOBAL_RULE: &str = r#"
# Gerado por `rors generate email-confirmation`. Definir regras substitui o padrão, por isso a
# `global` (300/min por IP) é repetida.
[[security.rate_limit.rules]]
name = "global"
limit = "300/min"
"#;

/// `rors generate email-confirmation`: o módulo `accounts/email_confirmation.rs`, os templates do
/// e-mail, a migration, os limites de pedidos, o teste e, com as páginas do `auth`, a página.
pub fn email_confirmation(root: &Path, crate_name: &str, now: u64) -> Result<AuthPlan> {
    super::require_database(root)?;
    let mod_rel = format!("{SLICE}/mod.rs");
    let mut plan = Plan::default();
    let module = plan.current(root, &mod_rel)?.unwrap_or_default();
    if !module.contains("current_user") || !module.lines().any(|l| l.trim() == "mod password_reset;") {
        bail!(
            "a confirmação de e-mail pertence às contas e usa o `current_user`, o mailer e os jobs da fatia \
             `accounts`: rode `rors generate auth` antes"
        );
    }
    if module.lines().any(|l| l.trim() == "mod email_confirmation;") {
        bail!("{SLICE} já tem `mod email_confirmation;`: a confirmação já foi gerada? Nada foi alterado");
    }
    if root.join(TEST_PATH).exists() {
        bail!("{TEST_PATH} já existe e o teste gerado iria nele; apague-o ou renomeie-o. Nada foi alterado");
    }
    let doc = "Tabelas `email_confirmations` e `confirmed_emails` da confirmação de e-mail \
               (gerada por `rors generate email-confirmation`).";
    plan_migration(&mut plan, root, "create_email_confirmations", MIGRATION, doc, now)?;
    plan.create(root, &format!("{SLICE}/email_confirmation.rs"), MODULE_RS.to_owned())?;
    plan.create(root, &format!("{SLICE}/templates/email_confirmation.txt"), MAIL_TXT.to_owned())?;
    plan.create(root, &format!("{SLICE}/templates/email_confirmation.html"), MAIL_HTML.to_owned())?;
    let mut module = append_line(&module, "mod email_confirmation;", "mod ");
    module = append_line(&module, "pub use email_confirmation::{SendEmailConfirmation, confirmed_user};", "pub use ");
    let mut warnings = vec![
        "para enviar o link no cadastro, enfileire o job em `sign_up` (accounts/actions.rs): \
         `super::SendEmailConfirmation { user_id: user.id }.enqueue(&ctx.db()).await?;`"
            .to_owned(),
        "nas actions que só uma conta confirmada pode usar, troque `current_user(&ctx, &session)` por \
         `confirmed_user(&ctx, &session)` (`403` enquanto o e-mail não estiver confirmado)"
            .to_owned(),
    ];
    if root.join(format!("{SLICE}/pages.rs")).is_file() && root.join("web/src/rors/index.ts").is_file() {
        plan.create(root, &format!("{SLICE}/email_confirmation_page.rs"), PAGE_RS.to_owned())?;
        plan.create(root, "web/src/pages/accounts/ConfirmEmail.tsx", PAGE_TSX.to_owned())?;
        module = append_line(&module, "mod email_confirmation_page;", "mod ");
        warnings.push("rode `rors contracts` depois de compilar: a página nova usa `routes.accounts.*`".to_owned());
    }
    plan.put(root, &mod_rel, module);
    plan_rate_limit(&mut plan, root, &mut warnings)?;
    plan.create(root, TEST_PATH, TEST_RS.replace("__CRATE__", crate_name))?;
    Ok(AuthPlan { plan, warnings })
}

/// Acrescenta os limites dos pedidos a `config/default.toml`: depois das regras que já existem,
/// ou com a `global` quando não há nenhuma. Declarados de outro jeito, viram aviso.
fn plan_rate_limit(plan: &mut Plan, root: &Path, warnings: &mut Vec<String>) -> Result<()> {
    let rors_toml = plan.current(root, "rors.toml")?.unwrap_or_default();
    let default = plan.current(root, CONFIG_DEFAULT)?.unwrap_or_default();
    let has_rules = default.lines().any(|l| l.trim() == "[[security.rate_limit.rules]]");
    if has_rules && !rors_toml.contains("security.rate_limit") {
        plan.put(root, CONFIG_DEFAULT, format!("{}\n{RATE_LIMIT_RULES}", default.trim_end()));
    } else if !default.contains("security.rate_limit") && !rors_toml.contains("security.rate_limit") {
        plan.put(root, CONFIG_DEFAULT, format!("{}\n{GLOBAL_RULE}{RATE_LIMIT_RULES}", default.trim_end()));
    } else {
        warnings.push(
            "a configuração já declara `security.rate_limit` de outro jeito: acrescente regras para \
             `POST /email/confirmation` (ex.: `5/min` por IP) e `PUT /email/confirmation` (ex.: `10/min`)"
                .to_owned(),
        );
    }
    Ok(())
}
