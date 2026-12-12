//! `rors generate magic-link` (ADR 0367): login por link enviado ao e-mail, na fatia `accounts`.

use std::path::Path;

use anyhow::{Result, bail};

use super::auth::AuthPlan;
use super::{Plan, append_line, plan_migration};

const SLICE: &str = "src/features/accounts";
const CONFIG_DEFAULT: &str = "config/default.toml";
const MODULE_RS: &str = include_str!("../templates/auth/magic_link.rs");
const MAIL_TXT: &str = include_str!("../templates/auth/templates/magic_link.txt");
const MAIL_HTML: &str = include_str!("../templates/auth/templates/magic_link.html");
const PAGE_RS: &str = include_str!("../templates/auth/magic_link_page.rs");
const PAGE_TSX: &str = include_str!("../templates/auth/MagicLink.tsx");
const TEST_RS: &str = include_str!("../templates/auth/magic_link_test.rs");
const TEST_PATH: &str = "tests/magic_link.rs";

const MIGRATION: &str = r#"    m.create_table("magic_links", |t| {
        // Apagar a conta apaga os links dela.
        t.references("user_id", "users").on_delete(OnDelete::Cascade);
        // O endereço do pedido: se o e-mail da conta mudar, o link deixa de valer.
        t.string("email");
        // Só o hash (SHA-256) do token: quem lê o banco não consegue usar o link.
        t.string("token_hash").unique();
        // A versão da senha no pedido: trocar a senha invalida o link.
        t.big_integer("password_version");
        // Segundos desde 1970-01-01 (UTC).
        t.big_integer("expires_at");
        t.timestamps();
    });
    m.add_index("magic_links", &["user_id"]);
    m.create_table("magic_link_emails", |t| {
        // O endereço de cada conta já provado por um link: o primeiro login por link de um
        // endereço troca a senha e encerra as outras sessões.
        t.references("user_id", "users").on_delete(OnDelete::Cascade).unique();
        t.string("email");
        t.timestamps();
    });
"#;

/// Regras acrescentadas às de `rors generate auth` em `config/default.toml`.
const RATE_LIMIT_RULES: &str = r#"
# Gerado por `rors generate magic-link`: cada pedido manda um e-mail, e cada login tenta um token.
[[security.rate_limit.rules]]
name = "request_magic_link"
path = "/magic_link"
methods = ["POST"]
limit = "5/min"

[[security.rate_limit.rules]]
name = "sign_in_with_magic_link"
path = "/magic_link"
methods = ["PUT"]
limit = "10/min"

[[security.rate_limit.rules]]
name = "preview_magic_link"
path = "/magic_link/preview"
methods = ["POST"]
limit = "10/min"
"#;

/// A regra `global` que o padrão teria: definir regras substitui o padrão.
const GLOBAL_RULE: &str = r#"
# Gerado por `rors generate magic-link`. Definir regras substitui o padrão, por isso a `global`
# (300/min por IP) é repetida.
[[security.rate_limit.rules]]
name = "global"
limit = "300/min"
"#;

/// `rors generate magic-link`: o módulo `accounts/magic_link.rs`, os templates do e-mail, a
/// migration, os limites de pedidos, o teste e, com as páginas do `auth`, a página.
pub fn magic_link(root: &Path, crate_name: &str, now: u64) -> Result<AuthPlan> {
    super::require_database(root)?;
    let mod_rel = format!("{SLICE}/mod.rs");
    let mut plan = Plan::default();
    let module = plan.current(root, &mod_rel)?.unwrap_or_default();
    if !module.contains("current_user") || !module.lines().any(|l| l.trim() == "mod password_reset;") {
        bail!(
            "o login por link pertence às contas e usa o `User`, a sessão, o mailer e os jobs da fatia \
             `accounts`: rode `rors generate auth` antes"
        );
    }
    if module.lines().any(|l| l.trim() == "mod magic_link;") {
        bail!("{SLICE} já tem `mod magic_link;`: o login por link já foi gerado? Nada foi alterado");
    }
    if root.join(TEST_PATH).exists() {
        bail!("{TEST_PATH} já existe e o teste gerado iria nele; apague-o ou renomeie-o. Nada foi alterado");
    }
    let doc = "Tabelas `magic_links` e `magic_link_emails` do login por link (gerada por `rors generate magic-link`).";
    plan_migration(&mut plan, root, "create_magic_links", MIGRATION, doc, now)?;
    plan.create(root, &format!("{SLICE}/magic_link.rs"), MODULE_RS.to_owned())?;
    plan.create(root, &format!("{SLICE}/templates/magic_link.txt"), MAIL_TXT.to_owned())?;
    plan.create(root, &format!("{SLICE}/templates/magic_link.html"), MAIL_HTML.to_owned())?;
    let mut module = append_line(&module, "mod magic_link;", "mod ");
    let mut warnings = vec![
        "o link abre a conta de quem lê o e-mail: a segurança da conta passa a ser a da caixa de e-mail. O \
         primeiro login por link de um endereço troca a senha por uma que ninguém conhece e encerra as outras \
         sessões (a conta pode ter sido criada por outra pessoa); depois, a senha só volta pela redefinição"
            .to_owned(),
    ];
    if root.join(format!("{SLICE}/pages.rs")).is_file() && root.join("web/src/rors/index.ts").is_file() {
        plan.create(root, &format!("{SLICE}/magic_link_page.rs"), PAGE_RS.to_owned())?;
        plan.create(root, "web/src/pages/accounts/MagicLink.tsx", PAGE_TSX.to_owned())?;
        module = append_line(&module, "mod magic_link_page;", "mod ");
        warnings.push(
            "rode `rors contracts` depois de compilar: a página nova usa `routes.accounts.*`; ponha um link para \
             `/magic_link/edit` na página de login"
                .to_owned(),
        );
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
             `POST /magic_link` (ex.: `5/min` por IP), `PUT /magic_link` e `POST /magic_link/preview` (ex.: `10/min`)"
                .to_owned(),
        );
    }
    Ok(())
}
