//! `rors generate auth` (ADR 0020): a fatia `accounts`, com o código no projeto.

use std::path::Path;

use anyhow::{Result, bail};

use super::{FEATURES_MOD, Plan, append_line, existing_migrations, find_record, plan_migration};

const SLICE: &str = "src/features/accounts";
const LIB_RS: &str = "src/lib.rs";
const CONFIG_DEFAULT: &str = "config/default.toml";
const CONFIG_TEST: &str = "config/test.toml";
const TEST_RS: &str = "tests/accounts.rs";

const MOD_RS: &str = include_str!("../templates/auth/mod.rs");
const RECORDS_RS: &str = include_str!("../templates/auth/records.rs");
const ACTIONS_RS: &str = include_str!("../templates/auth/actions.rs");
const ACCOUNTS_TEST_RS: &str = include_str!("../templates/auth/accounts_test.rs");

const USERS_MIGRATION: &str = r#"    m.create_table("users", |t| {
        t.string("email").unique();
        t.string("password_hash");
        // Muda a cada troca de senha: sessões abertas com a versão anterior deixam de valer.
        t.big_integer("password_version").default(0_i64);
        t.timestamps();
    });
"#;

const SESSIONS_MIGRATION: &str = "    rors::auth::create_sessions_table(m);\n";

/// Sessões no banco e limites de tentativas, acrescentados a `config/default.toml`.
const SESSION_CONFIG: &str = r#"
# Gerado por `rors generate auth`: sessões no banco (tabela `rors_sessions`).
[security.session]
store = "database"
"#;

const RATE_LIMIT_CONFIG: &str = r#"
# Gerado por `rors generate auth`. Definir regras substitui o padrão, por isso a `global`
# (300/min por IP) é repetida; as outras limitam as tentativas de login e de cadastro por IP.
[[security.rate_limit.rules]]
name = "global"
limit = "300/min"

[[security.rate_limit.rules]]
name = "sign_in"
path = "/session"
methods = ["POST"]
limit = "10/min"

[[security.rate_limit.rules]]
name = "sign_up"
path = "/registration"
methods = ["POST"]
limit = "10/min"

# A troca de senha confere a senha atual: o mesmo limite contra adivinhação.
[[security.rate_limit.rules]]
name = "change_password"
path = "/password"
methods = ["PUT"]
limit = "10/min"
"#;

const TEST_CONFIG: &str = r#"
# Gerado por `rors generate auth`: Argon2id rápido nos testes. Fora de development e test,
# parâmetros abaixo da OWASP impedem o boot.
[security.password]
memory_kib = 64
iterations = 1
"#;

/// Plano do `generate auth` e os avisos do que ficou para a pessoa fazer.
#[derive(Debug)]
pub struct AuthPlan {
    pub plan: Plan,
    pub warnings: Vec<String>,
}

/// `rors generate auth`: Record `User`, migrations, actions, configuração e testes.
pub fn auth(root: &Path, crate_name: &str, now: u64) -> Result<AuthPlan> {
    super::require_database(root)?;
    if !root.join(FEATURES_MOD).is_file() || !root.join(LIB_RS).is_file() {
        bail!("{FEATURES_MOD} ou {LIB_RS} não encontrado: execute dentro de um projeto RoRs");
    }
    if root.join(SLICE).exists() {
        bail!("{SLICE} já existe: a autenticação já foi gerada? Nada foi alterado");
    }
    if let Some(slice) = find_record(root, "User")? {
        bail!("o Record `User` já existe em src/features/{slice}/records.rs; nada foi alterado");
    }
    if root.join(TEST_RS).exists() {
        bail!("{TEST_RS} já existe e o teste gerado iria nele; apague-o ou renomeie-o. Nada foi alterado");
    }
    let mut plan = Plan::default();
    let mut warnings = Vec::new();

    let lib = plan.current(root, LIB_RS)?.unwrap_or_default();
    if !lib.lines().any(|l| !l.trim_start().starts_with("//") && l.contains(".passwords()")) {
        // A chamada no código, não num comentário.
        let mut offset = 0;
        let mut found = None;
        for line in lib.split_inclusive('\n') {
            if !line.trim_start().starts_with("//")
                && let Some(i) = line.find(".database()")
            {
                found = Some(offset + i);
                break;
            }
            offset += line.len();
        }
        let Some(at) = found else {
            bail!(
                "{LIB_RS} não chama `.database()` em `App::builder()`; a autenticação precisa do banco. \
                 Acrescente `.database()` e rode o gerador de novo"
            );
        };
        let end = at + ".database()".len();
        // Na linha seguinte, com o mesmo recuo, quando `.database()` está sozinho na linha.
        let line_head = lib.get(..at).and_then(|head| head.rsplit('\n').next()).unwrap_or_default();
        let call =
            if line_head.trim().is_empty() { format!("\n{line_head}.passwords()") } else { ".passwords()".to_owned() };
        let with_call = format!("{}{call}{}", lib.get(..end).unwrap_or_default(), lib.get(end..).unwrap_or_default());
        // `lib.rs` não passa pelo rustfmt do gerador: o `use` entra já em ordem alfabética.
        let import = "use rors::auth::PasswordsExt as _;";
        let with_import = if with_call.lines().any(|l| l.trim() == import) {
            with_call
        } else {
            append_line(&with_call, import, "use ")
        };
        plan.put(root, LIB_RS, with_import);
    }

    let users_doc = "Tabela `users` das contas (gerada por `rors generate auth`).";
    plan_migration(&mut plan, root, "create_users", USERS_MIGRATION, users_doc, now)?;
    if existing_migrations(root)?.iter().any(|(_, label)| label == "create_rors_sessions") {
        warnings.push("a migration `create_rors_sessions` já existe e foi mantida".to_owned());
    } else {
        let doc = "Tabela `rors_sessions` das sessões de navegador (gerada por `rors generate auth`).";
        plan_migration(&mut plan, root, "create_rors_sessions", SESSIONS_MIGRATION, doc, now)?;
    }

    plan.create(root, &format!("{SLICE}/mod.rs"), MOD_RS.to_owned())?;
    plan.create(root, &format!("{SLICE}/records.rs"), RECORDS_RS.to_owned())?;
    plan.create(root, &format!("{SLICE}/actions.rs"), ACTIONS_RS.to_owned())?;
    let features = plan.current(root, FEATURES_MOD)?.unwrap_or_default();
    plan.put(root, FEATURES_MOD, append_line(&features, "pub mod accounts;", "pub mod "));
    plan.create(root, TEST_RS, ACCOUNTS_TEST_RS.replace("__CRATE__", crate_name))?;

    plan_config(&mut plan, root, &mut warnings)?;
    Ok(AuthPlan { plan, warnings })
}

/// Acrescenta a configuração que falta; o que já está declarado vira aviso, nunca é trocado.
fn plan_config(plan: &mut Plan, root: &Path, warnings: &mut Vec<String>) -> Result<()> {
    let rors_toml = plan.current(root, "rors.toml")?.unwrap_or_default();
    let original = plan.current(root, CONFIG_DEFAULT)?.unwrap_or_default();
    let declared = |section: &str| original.contains(section) || rors_toml.contains(section);
    let mut default = original.clone();
    if declared("[security.session]") {
        warnings
            .push("`[security.session]` já existe na configuração: confira se tem `store = \"database\"`".to_owned());
    } else {
        default = format!("{}\n{SESSION_CONFIG}", default.trim_end());
    }
    if declared("security.rate_limit") {
        warnings.push(
            "a configuração já declara `security.rate_limit`: acrescente regras para `POST /session`, \
             `POST /registration` e `PUT /password` (ex.: `10/min` por IP)"
                .to_owned(),
        );
    } else {
        default = format!("{}\n{RATE_LIMIT_CONFIG}", default.trim_end());
    }
    plan.put(root, CONFIG_DEFAULT, default.trim_start().to_owned());

    let test = plan.current(root, CONFIG_TEST)?.unwrap_or_default();
    if test.contains("[security.password]") {
        warnings.push("`[security.password]` já existe em config/test.toml e foi mantida".to_owned());
    } else {
        plan.put(root, CONFIG_TEST, format!("{}\n{TEST_CONFIG}", test.trim_end()).trim_start().to_owned());
    }
    Ok(())
}
