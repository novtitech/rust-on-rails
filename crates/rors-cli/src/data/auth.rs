//! `rors generate auth` (ADR 0020): a fatia `accounts`, com o código no projeto.

use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result, bail};

use super::{FEATURES_MOD, Plan, append_line, existing_migrations, find_record, plan_migration};

const SLICE: &str = "src/features/accounts";
pub(super) const LIB_RS: &str = "src/lib.rs";
const CONFIG_DEFAULT: &str = "config/default.toml";
const CONFIG_TEST: &str = "config/test.toml";
const CONFIG_DEVELOPMENT: &str = "config/development.toml";
const GITIGNORE: &str = ".gitignore";
const TEST_RS: &str = "tests/accounts.rs";

const MOD_RS: &str = include_str!("../templates/auth/mod.rs");
const RECORDS_RS: &str = include_str!("../templates/auth/records.rs");
const ACTIONS_RS: &str = include_str!("../templates/auth/actions.rs");
const PASSWORD_RESET_RS: &str = include_str!("../templates/auth/password_reset.rs");
const PASSWORD_RESET_TXT: &str = include_str!("../templates/auth/templates/password_reset.txt");
const PASSWORD_RESET_HTML: &str = include_str!("../templates/auth/templates/password_reset.html");
const ACCOUNTS_TEST_RS: &str = include_str!("../templates/auth/accounts_test.rs");
const PAGES_RS: &str = include_str!("../templates/auth/pages.rs");
/// Flash das actions de conta num projeto com páginas (ADR 0268): o login, o logout e as
/// trocas de senha respondem `204`, e a página que o formulário visita em seguida mostra a
/// mensagem. Sem páginas (preset `api`), as actions ficam sem flash: ninguém leria a
/// mensagem, e o logout continua sem abrir uma sessão nova.
const ACTIONS_FLASH: &[(&str, &str)] = &[
    (
        "    session: Session,\n__LOCALE_PARAM__    Json(form): Json<Credentials>,\n) -> Result<StatusCode> {\n",
        "    session: Session,\n    flash: Flash,\n__LOCALE_PARAM__    Json(form): Json<Credentials>,\n) -> Result<StatusCode> {\n",
    ),
    (
        "        Verification::Valid => {}\n    }\n    sign_in_as(&session, &user)?;\n",
        "        Verification::Valid => {}\n    }\n    sign_in_as(&session, &user)?;\n    flash.notice(__SIGNED_IN__)?;\n",
    ),
    (
        "pub async fn sign_out(session: Session) -> StatusCode {\n    session.logout();\n    StatusCode::NO_CONTENT\n}",
        "pub async fn sign_out(session: Session, flash: Flash__LOCALE_ARG__) -> Result<StatusCode> {\n    session.logout();\n    \
         // Depois do logout, o flash abre uma sessão nova, sem login, só com a mensagem.\n    \
         flash.notice(__SIGNED_OUT__)?;\n    Ok(StatusCode::NO_CONTENT)\n}",
    ),
    (
        "    session: Session,\n__LOCALE_PARAM__    Json(form): Json<PasswordChange>,\n",
        "    session: Session,\n    flash: Flash,\n__LOCALE_PARAM__    Json(form): Json<PasswordChange>,\n",
    ),
    (
        "    session.revoke_subject(&user.id.to_string()).await?;\n    sign_in_as(&session, &user)?;\n",
        "    session.revoke_subject(&user.id.to_string()).await?;\n    sign_in_as(&session, &user)?;\n    \
         flash.notice(__PASSWORD_CHANGED__)?;\n",
    ),
];
/// Flash da redefinição de senha num projeto com páginas (ADR 0268).
const PASSWORD_RESET_FLASH: &[(&str, &str)] = &[
    (
        "    session: Session,\n__LOCALE_PARAM__    Json(form): Json<ResetForm>,\n",
        "    session: Session,\n    flash: Flash,\n__LOCALE_PARAM__    Json(form): Json<ResetForm>,\n",
    ),
    (
        "    session.revoke_subject(&user.id.to_string()).await?;\n    Ok(StatusCode::NO_CONTENT)\n",
        "    session.revoke_subject(&user.id.to_string()).await?;\n    \
         flash.notice(__PASSWORD_RESET__)?;\n    Ok(StatusCode::NO_CONTENT)\n",
    ),
];
/// O `src/shared/layouts.rs` do preset `fullstack` com o usuário logado (ADR 0264).
const SHARED_LAYOUTS_RS: &str = include_str!("../templates/auth/shared_layouts.rs");
const SHARED_LAYOUTS: &str = "src/shared/layouts.rs";
/// O `AppLayout.tsx` com quem está logado e o "Sair" (ADR 0269).
const APP_LAYOUT_TSX: &str = include_str!("../templates/auth/AppLayout.tsx");
const APP_LAYOUT: &str = "web/src/layouts/AppLayout.tsx";
const SIGN_IN_TSX: &str = include_str!("../templates/auth/SignIn.tsx");
const SIGN_UP_TSX: &str = include_str!("../templates/auth/SignUp.tsx");
const FORGOT_PASSWORD_TSX: &str = include_str!("../templates/auth/ForgotPassword.tsx");
const RESET_PASSWORD_TSX: &str = include_str!("../templates/auth/ResetPassword.tsx");
const CHANGE_PASSWORD_TSX: &str = include_str!("../templates/auth/ChangePassword.tsx");

/// O `@rors/react` do projeto (ADR 0021): sem ele, as páginas não compilam.
const RORS_REACT: &str = "web/src/rors/index.ts";

/// Teste das páginas, acrescentado a `tests/accounts.rs` em projetos com `web/`.
const PAGES_TEST: &str = r#"
#[tokio::test]
async fn the_account_pages_render_through_the_bridge() {
    let app = app().await;
    for (uri, component) in [
        ("/session/new", "accounts/SignIn"),
        ("/registration/new", "accounts/SignUp"),
        ("/password/reset/new", "accounts/ForgotPassword"),
        ("/password/reset/edit", "accounts/ResetPassword"),
    ] {
        let req = rors::axum::http::Request::builder()
            .uri(uri)
            .header("X-Inertia", "true")
            .body(rors::axum::body::Body::empty())
            .expect("requisição");
        let page: Value = app.request(req).await.assert_status(StatusCode::OK).json();
        assert_eq!(page["component"], component);
        assert_eq!(page["props"]["redirect_to"], "/");
    }
}

#[tokio::test]
async fn the_change_password_page_needs_a_login() {
    let app = app().await;
    let browser = app.client();
    let res = browser.get("/password/edit").await.assert_status(StatusCode::SEE_OTHER);
    assert_eq!(res.header("location"), Some("/session/new"), "sem login, vai ao login");

    sign_up(&browser, "ana@example.com").await.assert_status(StatusCode::CREATED);
    let req = rors::axum::http::Request::builder()
        .uri("/password/edit")
        .header("X-Inertia", "true")
        .body(rors::axum::body::Body::empty())
        .expect("requisição");
    let page: Value = browser.request(req).await.assert_status(StatusCode::OK).json();
    assert_eq!(page["component"], "accounts/ChangePassword");
}
"#;

const USERS_MIGRATION: &str = r#"    m.create_table("users", |t| {
        t.string("email").unique();
        t.string("password_hash");
        // Muda a cada troca de senha: sessões abertas com a versão anterior deixam de valer.
        t.big_integer("password_version").default(0_i64);
        t.timestamps();
    });
"#;

const SESSIONS_MIGRATION: &str = "    rors::auth::create_sessions_table(m);\n";

const PASSWORD_RESETS_MIGRATION: &str = r#"    m.create_table("password_resets", |t| {
        // Apagar a conta apaga os pedidos de redefinição dela.
        t.references("user_id", "users").on_delete(OnDelete::Cascade);
        // Só o hash (SHA-256) do token: quem lê o banco não consegue usar o link.
        t.string("token_hash").unique();
        // Segundos desde 1970-01-01 (UTC).
        t.big_integer("expires_at");
        t.timestamps();
    });
    m.add_index("password_resets", &["user_id"]);
"#;

/// A fila já com as colunas da unicidade (`#[job(unique_for = "…")]`, ADR 0045) e a tabela do
/// agendador (`#[job(cron = "…")]`, ADR 0046): um job único ou agendado escrito depois não
/// precisa de outra migration.
pub(super) const JOBS_MIGRATION: &str = "    rors::jobs::create_jobs_table(m);\n    rors::jobs::add_job_uniqueness(m);\n    rors::jobs::create_job_schedules_table(m);\n";

/// Chamadas que a autenticação precisa em `App::builder()`, com o `use` de cada uma.
const BUILDER_CALLS: [(&str, Option<&str>); 4] = [
    (".passwords()", Some("use rors::auth::PasswordsExt as _;")),
    (".jobs()", Some("use rors::jobs::JobsExt as _;")),
    (".mailer()", Some("use rors::mailer::MailerExt as _;")),
    // Sem `app.url`, a aplicação não sobe: o reset de senha não teria para onde apontar.
    (".on_boot(features::accounts::require_app_url)", None),
];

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

# Cada pedido de redefinição manda um e-mail: um limite menor contra abuso.
[[security.rate_limit.rules]]
name = "request_password_reset"
path = "/password/reset"
methods = ["POST"]
limit = "5/min"

[[security.rate_limit.rules]]
name = "reset_password"
path = "/password/reset"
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

/// Endereço dos links e remetente dos e-mails, em `config/development.toml` e `config/test.toml`.
/// Em produção, `RORS__APP__URL` e `RORS__MAILER__FROM` (ou `config/production.toml`).
const APP_URL_CONFIG: &str = r#"
# Gerado por `rors generate auth`: base dos links enviados por e-mail (reset de senha).
[app]
url = "http://localhost:3000"
"#;

const MAILER_CONFIG: &str = r#"
# Gerado por `rors generate auth`: remetente dos e-mails. Em development, cada e-mail vira um
# arquivo `.eml` em tmp/mails; nos testes, fica na memória (`ctx.mailer().deliveries()`).
[mailer]
from = "nao-responda@example.com"
"#;

/// Em development, o `rors dev` também executa os jobs (o envio do e-mail de reset).
const DEV_JOBS_CONFIG: &str = r#"
# Gerado por `rors generate auth`: o servidor também executa os jobs, como o envio de e-mails.
# Em produção, rode o worker à parte (`<app> worker`).
[jobs]
worker_in_server = true
"#;

/// Plano do `generate auth` e os avisos do que ficou para a pessoa fazer.
#[derive(Debug)]
pub struct AuthPlan {
    pub plan: Plan,
    pub warnings: Vec<String>,
}

/// As mensagens do flash das actions de conta (ADR 0310): a chave do `.ftl` e o texto em
/// português, que fica no código quando o projeto não tem idiomas.
const FLASH_MESSAGES: &[(&str, &str, &str)] = &[
    ("__SIGNED_IN__", "accounts-signed-in", "Você entrou."),
    ("__SIGNED_OUT__", "accounts-signed-out", "Você saiu."),
    ("__PASSWORD_CHANGED__", "accounts-password-changed", "Senha trocada. As outras sessões foram encerradas."),
    ("__PASSWORD_RESET__", "accounts-password-reset", "Senha redefinida. Entre com a senha nova."),
];

/// As mensagens de erro das actions de conta (ADR 0318), também nos projetos sem páginas: a
/// marca no template, a chave do `.ftl` e o texto em português, que fica no código sem idiomas.
const ERROR_MESSAGES: &[(&str, &str, &str)] = &[
    ("__INVALID_EMAIL__", "accounts-invalid-email", "informe um e-mail válido"),
    ("__SHORT_PASSWORD__", "accounts-short-password", "use ao menos 15 caracteres"),
    ("__WRONG_PASSWORD__", "accounts-wrong-current-password", "a senha atual não confere"),
    ("__INVALID_CREDENTIALS__", "accounts-invalid-credentials", "E-mail ou senha incorretos."),
    ("__INVALID_TOKEN__", "accounts-invalid-token", "o link é inválido ou venceu; peça um novo"),
];

/// O `accounts.ftl` em português (ADRs 0310 e 0318): o cabeçalho, as mensagens do flash (só
/// com páginas) e as de erro.
const ACCOUNTS_FTL_PT_BR: [&str; 3] = [
    "# Mensagens das actions de conta, geradas por `rors generate auth` (ADRs 0310 e 0318).\n",
    "accounts-signed-in = Você entrou.
accounts-signed-out = Você saiu.
accounts-password-changed = Senha trocada. As outras sessões foram encerradas.
accounts-password-reset = Senha redefinida. Entre com a senha nova.
",
    "accounts-invalid-email = informe um e-mail válido
accounts-short-password = use ao menos 15 caracteres
accounts-wrong-current-password = a senha atual não confere
accounts-invalid-credentials = E-mail ou senha incorretos.
accounts-invalid-token = o link é inválido ou venceu; peça um novo
accounts-sign-in-required = Faça login para continuar.
",
];

/// O `accounts.ftl` em inglês, também o ponto de partida de um idioma sem tradução (ADRs 0310
/// e 0318), nas mesmas três partes.
const ACCOUNTS_FTL_EN: [&str; 3] = [
    "# Account action messages, generated by `rors generate auth` (ADRs 0310 and 0318).\n",
    "accounts-signed-in = You are signed in.
accounts-signed-out = You are signed out.
accounts-password-changed = Password changed. Your other sessions were signed out.
accounts-password-reset = Password reset. Sign in with your new password.
",
    "accounts-invalid-email = enter a valid e-mail
accounts-short-password = use at least 15 characters
accounts-wrong-current-password = the current password does not match
accounts-invalid-credentials = Wrong e-mail or password.
accounts-invalid-token = the link is invalid or expired; request a new one
accounts-sign-in-required = Sign in to continue.
",
];

/// A resposta do `Current<User>` sem login no idioma da requisição (ADR 0340).
const SIGN_IN_REQUIRED_I18N: &str = "
    /// O `401` sem login, no idioma da requisição (ADR 0340).
    async fn sign_in_required(ctx: &Ctx, parts: &mut Parts) -> AppError {
        match Locale::from_request_parts(parts, ctx).await {
            Ok(locale) => AppError::unauthorized(t!(locale, \"accounts-sign-in-required\")),
            Err(e) => e,
        }
    }
";

/// Pasta dos idiomas e o arquivo das mensagens de conta em cada um.
const LOCALES_DIR: &str = "config/locales";
const ACCOUNTS_FTL: &str = "accounts.ftl";

/// Os idiomas do projeto (as pastas de `config/locales/`, em ordem), se o app registra o I18n
/// (`.i18n(` no `src/lib.rs`); vazio sem eles: as mensagens ficam no código, em português.
fn project_locales(root: &Path, lib: &str) -> Result<Vec<String>> {
    let dir = root.join(LOCALES_DIR);
    if !lib.contains(".i18n(") || !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut locales = Vec::new();
    for entry in fs::read_dir(&dir).with_context(|| format!("lendo {LOCALES_DIR}"))? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            locales.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    locales.sort();
    Ok(locales)
}

/// O `accounts.ftl` de um idioma: o português, o inglês ou, em outro idioma, o inglês com um
/// aviso para traduzir (o `t!` exige a chave em todos os idiomas).
/// Sem páginas, só as mensagens de erro: as do flash ficariam sem uso (`RORS-I18N-007`).
fn accounts_ftl(locale: &str, pages: bool) -> String {
    let (todo, [header, flash, errors]) = match locale {
        "pt-BR" | "pt" => (String::new(), ACCOUNTS_FTL_PT_BR),
        "en" => (String::new(), ACCOUNTS_FTL_EN),
        other => (
            format!("# TODO: traduza para `{other}` (texto em inglês, gerado por `rors generate auth`).\n"),
            ACCOUNTS_FTL_EN,
        ),
    };
    format!("{todo}{header}{}{errors}", if pages { flash } else { "" })
}

/// O teste gerado do flash no idioma da requisição (ADR 0310), com o português e o inglês que
/// o gerador escreveu; vazio sem nenhum dos dois.
fn flash_language_test(locales: &[String]) -> String {
    let cases: Vec<String> = [("en", "You are signed out."), ("pt-BR", "Você saiu.")]
        .iter()
        .filter(|(locale, _)| locales.iter().any(|l| l == locale))
        .map(|(locale, message)| format!("(\"{locale}\", \"{message}\")"))
        .collect();
    if cases.is_empty() {
        return String::new();
    }
    format!(
        r#"
#[tokio::test]
async fn the_flash_follows_the_language_of_the_request() {{
    let app = app().await;
    let browser = app.client();
    sign_up(&browser, "bia@example.com").await.assert_status(StatusCode::CREATED);
    for (language, message) in [{cases}] {{
        let req = rors::axum::http::Request::builder()
            .method("DELETE")
            .uri("/session")
            .header("accept-language", language)
            .body(rors::axum::body::Body::empty())
            .expect("requisição");
        browser.request(req).await.assert_status(StatusCode::NO_CONTENT);
        let req = rors::axum::http::Request::builder()
            .uri("/session/new")
            .header("X-Inertia", "true")
            .body(rors::axum::body::Body::empty())
            .expect("requisição");
        let page: Value = browser.request(req).await.assert_status(StatusCode::OK).json();
        assert_eq!(page.pointer("/props/shared/flash/notice"), Some(&Value::from(message)), "{{language}}");
    }}
}}
"#,
        cases = cases.join(", "),
    )
}

/// O teste gerado dos erros no idioma da requisição (ADR 0318), com o português e o inglês que o
/// gerador escreveu; vazio sem nenhum dos dois.
fn errors_language_test(locales: &[String]) -> String {
    let cases: Vec<String> = [("en", "Wrong e-mail or password."), ("pt-BR", "E-mail ou senha incorretos.")]
        .iter()
        .filter(|(locale, _)| locales.iter().any(|l| l == locale))
        .map(|(locale, message)| format!("(\"{locale}\", \"{message}\")"))
        .collect();
    let sign_in: Vec<String> = [("en", "Sign in to continue."), ("pt-BR", "Faça login para continuar.")]
        .iter()
        .filter(|(locale, _)| locales.iter().any(|l| l == locale))
        .map(|(locale, message)| format!("(\"{locale}\", \"{message}\")"))
        .collect();
    if cases.is_empty() {
        return String::new();
    }
    format!(
        r#"
#[tokio::test]
async fn the_errors_follow_the_language_of_the_request() {{
    let app = app().await;
    let body = json!({{ "email": "ninguem@example.com", "password": "errada" }}).to_string();
    for (language, message) in [{cases}] {{
        let req = rors::axum::http::Request::builder()
            .method("POST")
            .uri("/session")
            .header("content-type", "application/json")
            .header("accept-language", language)
            .body(rors::axum::body::Body::from(body.clone()))
            .expect("requisição");
        let problem: Value = app.client().request(req).await.assert_status(StatusCode::UNAUTHORIZED).json();
        assert_eq!(problem["detail"], Value::from(message), "{{language}}");
    }}
    // `Current<User>` sem login (ADR 0340).
    for (language, message) in [{sign_in}] {{
        let req = rors::axum::http::Request::builder()
            .uri("/me")
            .header("accept-language", language)
            .body(rors::axum::body::Body::empty())
            .expect("requisição");
        let problem: Value = app.client().request(req).await.assert_status(StatusCode::UNAUTHORIZED).json();
        assert_eq!(problem["detail"], Value::from(message), "{{language}}");
    }}
}}
"#,
        cases = cases.join(", "),
        sign_in = sign_in.join(", "),
    )
}

/// Aplica as trocas de `edits` ao template; cada trecho antigo precisa aparecer uma vez só,
/// para uma mudança no template não deixar uma action sem o flash em silêncio. Com idiomas
/// (`i18n`), as mensagens vêm do `.ftl` por `t!` e a action recebe o `Locale` (ADR 0310); sem
/// eles, ficam no código, em português.
fn with_flash(template: &str, edits: &[(&str, &str)], i18n: bool) -> Result<String> {
    let mut text = template.to_owned();
    for (old, new) in edits {
        if text.matches(old).count() != 1 {
            bail!("template do `rors g auth` sem o trecho esperado para o flash: {old:?} (bug do rors)");
        }
        text = text.replacen(old, new, 1);
    }
    let (param, arg) = if i18n { ("    locale: Locale,\n", ", locale: Locale") } else { ("", "") };
    text = text.replace("__LOCALE_PARAM__", param).replace("__LOCALE_ARG__", arg);
    for (marker, key, message) in FLASH_MESSAGES {
        let value = if i18n { format!("t!(locale, \"{key}\")") } else { format!("\"{message}\"") };
        text = text.replace(marker, &value);
    }
    // Com idiomas, o `Current<User>` sem login responde no idioma da requisição (ADR 0340); sem
    // eles, vale a mensagem padrão do framework, a mesma em português.
    text = text.replace("__SIGN_IN_REQUIRED__", if i18n { SIGN_IN_REQUIRED_I18N } else { "" });
    // As mensagens de erro vão onde se espera um `&str` (ADR 0318).
    for (marker, key, message) in ERROR_MESSAGES {
        let value = if i18n { format!("&t!(locale, \"{key}\")") } else { format!("\"{message}\"") };
        text = text.replace(marker, &value);
    }
    Ok(text)
}

/// Põe o usuário logado nas props compartilhadas (ADR 0264), só se `src/shared/layouts.rs` ainda é
/// o que o `rors new` gerou: um arquivo editado fica como está, com um aviso.
fn plan_shared_user(plan: &mut Plan, root: &Path, warnings: &mut Vec<String>) -> Result<()> {
    match plan.current(root, SHARED_LAYOUTS)? {
        Some(text) if text == crate::templates::SHARED_LAYOUTS_RS => {
            plan.put(root, SHARED_LAYOUTS, SHARED_LAYOUTS_RS.to_owned());
            plan_app_layout(plan, root, warnings)?;
        }
        Some(_) => warnings.push(format!(
            "{SHARED_LAYOUTS} foi alterado e ficou como está: para o layout ver o usuário logado, acrescente ao \
             `SharedProps` um campo lido com `MaybeCurrent<User>`, só com o que o usuário pode ver (o `id` e o \
             `email`, nunca o `User` inteiro)"
        )),
        None => {}
    }
    Ok(())
}

/// Troca o `AppLayout.tsx` pelo que mostra quem está logado e o "Sair" (ADR 0269), só se ainda é
/// o do `rors new`; só é chamada quando o `SharedProps` ganhou o `user`, que o layout novo lê.
fn plan_app_layout(plan: &mut Plan, root: &Path, warnings: &mut Vec<String>) -> Result<()> {
    match plan.current(root, APP_LAYOUT)? {
        Some(text) if text == crate::templates::APP_LAYOUT_TSX => {
            plan.put(root, APP_LAYOUT, APP_LAYOUT_TSX.to_owned());
        }
        Some(_) => warnings.push(format!(
            "{APP_LAYOUT} foi alterado e ficou como está: para mostrar quem está logado, leia `user` de \
             `useShared<Partial<SharedProps>>()` e saia com `useForm(routes.accounts.sign_out(), {{}})`"
        )),
        None => {}
    }
    Ok(())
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
    if let Some(updated) = with_builder_calls(&lib, &BUILDER_CALLS, "a autenticação")? {
        plan.put(root, LIB_RS, updated);
    }

    let users_doc = "Tabela `users` das contas (gerada por `rors generate auth`).";
    plan_migration(&mut plan, root, "create_users", USERS_MIGRATION, users_doc, now)?;
    if existing_migrations(root)?.iter().any(|(_, label)| label == "create_rors_sessions") {
        warnings.push("a migration `create_rors_sessions` já existe e foi mantida".to_owned());
    } else {
        let doc = "Tabela `rors_sessions` das sessões de navegador (gerada por `rors generate auth`).";
        plan_migration(&mut plan, root, "create_rors_sessions", SESSIONS_MIGRATION, doc, now)?;
    }
    let resets_doc = "Tabela `password_resets` dos links de redefinição de senha (gerada por `rors generate auth`).";
    plan_migration(&mut plan, root, "create_password_resets", PASSWORD_RESETS_MIGRATION, resets_doc, now)?;
    if !existing_migrations(root)?.iter().any(|(_, label)| label == "create_rors_jobs") {
        let doc = "Fila dos jobs em segundo plano, como o envio de e-mails (gerada por `rors generate auth`).";
        plan_migration(&mut plan, root, "create_rors_jobs", JOBS_MIGRATION, doc, now)?;
    }

    plan.create(root, &format!("{SLICE}/mod.rs"), MOD_RS.to_owned())?;
    if !root.join(format!("{SLICE}/slice.toml")).exists() {
        let text = crate::generate::slice_toml(root, "accounts");
        let md = crate::slice_agents::new_file("accounts", &text);
        plan.create(root, &format!("{SLICE}/slice.toml"), text)?;
        if let Some(md) = md
            && !root.join(format!("{SLICE}/AGENTS.md")).exists()
        {
            plan.create(root, &format!("{SLICE}/AGENTS.md"), md)?;
        }
    }
    plan.create(root, &format!("{SLICE}/records.rs"), RECORDS_RS.to_owned())?;
    let pages = root.join(RORS_REACT).is_file();
    // As mensagens das actions de conta no `.ftl` de cada idioma, lidas com `t!` (ADRs 0310 e
    // 0318): as do flash, só com páginas, e as de erro, em todo projeto com idiomas.
    let locales = project_locales(root, &lib)?;
    for locale in &locales {
        plan.create(root, &format!("{LOCALES_DIR}/{locale}/{ACCOUNTS_FTL}"), accounts_ftl(locale, pages))?;
    }
    if locales.is_empty() {
        warnings.push(
            "o app não registra idiomas (`.i18n(rors::locales!())` e config/locales/): as mensagens das actions de \
             conta ficam em português no código"
                .to_owned(),
        );
    }
    let i18n = !locales.is_empty();
    let (actions_flash, reset_flash) = if pages { (ACTIONS_FLASH, PASSWORD_RESET_FLASH) } else { (&[][..], &[][..]) };
    let actions = with_flash(ACTIONS_RS, actions_flash, i18n)?;
    let password_reset = with_flash(PASSWORD_RESET_RS, reset_flash, i18n)?;
    plan.create(root, &format!("{SLICE}/actions.rs"), actions)?;
    plan.create(root, &format!("{SLICE}/password_reset.rs"), password_reset)?;
    plan.create(root, &format!("{SLICE}/templates/password_reset.txt"), PASSWORD_RESET_TXT.to_owned())?;
    plan.create(root, &format!("{SLICE}/templates/password_reset.html"), PASSWORD_RESET_HTML.to_owned())?;
    let features = plan.current(root, FEATURES_MOD)?.unwrap_or_default();
    plan.put(root, FEATURES_MOD, append_line(&features, "pub mod accounts;", "pub mod "));
    let mut test = ACCOUNTS_TEST_RS.replace("__CRATE__", crate_name);
    test.push_str(&errors_language_test(&locales));
    if pages {
        plan_pages(&mut plan, root)?;
        test.push_str(PAGES_TEST);
        test.push_str(&flash_language_test(&locales));
        warnings.push(
            "rode `rors contracts` depois de compilar: as páginas novas usam `routes.accounts.*` e `AuthPageProps`"
                .to_owned(),
        );
    } else if root.join("web/package.json").is_file() {
        warnings.push(format!(
            "web/ existe, mas sem o `@rors/react` ({RORS_REACT}, criado pelo `rors new` desde o M4.10): \
             as páginas de login e cadastro não foram geradas"
        ));
    }
    plan.create(root, TEST_RS, test)?;
    plan_shared_user(&mut plan, root, &mut warnings)?;

    plan_config(&mut plan, root, &mut warnings)?;
    let gitignore = plan.current(root, GITIGNORE)?.unwrap_or_default();
    if !gitignore.lines().any(|l| matches!(l.trim(), "/tmp" | "/tmp/" | "tmp/" | "/tmp/mails" | "/tmp/mails/")) {
        plan.put(root, GITIGNORE, format!("{}\n/tmp/mails/\n", gitignore.trim_end()).trim_start().to_owned());
    }
    warnings.push(
        "em produção, defina `RORS__APP__URL` (https), `RORS__MAILER__FROM` e o SMTP \
         (`RORS__MAILER__DELIVERY=smtp`, `RORS__MAILER__SMTP__HOST`…), e rode o worker (`<app> worker`) \
         para enviar os e-mails de redefinição de senha"
            .to_owned(),
    );
    Ok(AuthPlan { plan, warnings })
}

/// `lib.rs` com as chamadas `calls` que faltam (`.jobs()`, `.mailer()`…) depois de
/// `.database()`, e os `use` delas. `None` quando já tem tudo. `who` diz quem precisa do banco.
pub(super) fn with_builder_calls(lib: &str, calls: &[(&str, Option<&str>)], who: &str) -> Result<Option<String>> {
    // A chamada no código, não num comentário.
    let has = |call: &str| lib.lines().any(|l| !l.trim_start().starts_with("//") && l.contains(call));
    let missing: Vec<_> = calls.iter().filter(|(call, _)| !has(call)).collect();
    if missing.is_empty() {
        return Ok(None);
    }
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
            "{LIB_RS} não chama `.database()` em `App::builder()`; {who} precisa do banco. \
             Acrescente `.database()` e rode o gerador de novo"
        );
    };
    let end = at + ".database()".len();
    // Na linha seguinte, com o mesmo recuo, quando `.database()` está sozinho na linha.
    let line_head = lib.get(..at).and_then(|head| head.rsplit('\n').next()).unwrap_or_default();
    let calls: String = missing
        .iter()
        .map(|(call, _)| if line_head.trim().is_empty() { format!("\n{line_head}{call}") } else { (*call).to_owned() })
        .collect();
    let mut updated = format!("{}{calls}{}", lib.get(..end).unwrap_or_default(), lib.get(end..).unwrap_or_default());
    // `lib.rs` não passa pelo rustfmt do gerador: cada `use` entra já em ordem alfabética.
    for import in missing.iter().filter_map(|(_, import)| *import) {
        if !updated.lines().any(|l| l.trim() == import) {
            updated = append_line(&updated, import, "use ");
        }
    }
    Ok(Some(updated))
}

/// Páginas de login, cadastro, troca e redefinição de senha e as actions que as servem.
fn plan_pages(plan: &mut Plan, root: &Path) -> Result<()> {
    plan.create(root, &format!("{SLICE}/pages.rs"), PAGES_RS.to_owned())?;
    let module = plan.current(root, &format!("{SLICE}/mod.rs"))?.unwrap_or_default();
    plan.put(root, &format!("{SLICE}/mod.rs"), append_line(&module, "mod pages;", "mod "));
    plan.create(root, "web/src/pages/accounts/SignIn.tsx", SIGN_IN_TSX.to_owned())?;
    plan.create(root, "web/src/pages/accounts/SignUp.tsx", SIGN_UP_TSX.to_owned())?;
    plan.create(root, "web/src/pages/accounts/ForgotPassword.tsx", FORGOT_PASSWORD_TSX.to_owned())?;
    plan.create(root, "web/src/pages/accounts/ResetPassword.tsx", RESET_PASSWORD_TSX.to_owned())?;
    plan.create(root, "web/src/pages/accounts/ChangePassword.tsx", CHANGE_PASSWORD_TSX.to_owned())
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
             `POST /registration`, `PUT /password` e `PUT /password/reset` (ex.: `10/min` por IP) e \
             `POST /password/reset` (ex.: `5/min`)"
                .to_owned(),
        );
    } else {
        default = format!("{}\n{RATE_LIMIT_CONFIG}", default.trim_end());
    }
    plan.put(root, CONFIG_DEFAULT, default.trim_start().to_owned());

    let mut test = plan.current(root, CONFIG_TEST)?.unwrap_or_default();
    append_section(&mut test, CONFIG_TEST, "[security.password]", TEST_CONFIG, warnings);
    append_section(&mut test, CONFIG_TEST, "[app]", APP_URL_CONFIG, warnings);
    append_section(&mut test, CONFIG_TEST, "[mailer]", MAILER_CONFIG, warnings);
    plan.put(root, CONFIG_TEST, test.trim_start().to_owned());

    let mut development = plan.current(root, CONFIG_DEVELOPMENT)?.unwrap_or_default();
    append_section(&mut development, CONFIG_DEVELOPMENT, "[app]", APP_URL_CONFIG, warnings);
    append_section(&mut development, CONFIG_DEVELOPMENT, "[mailer]", MAILER_CONFIG, warnings);
    append_section(&mut development, CONFIG_DEVELOPMENT, "[jobs]", DEV_JOBS_CONFIG, warnings);
    plan.put(root, CONFIG_DEVELOPMENT, development.trim_start().to_owned());
    Ok(())
}

/// Acrescenta `block` a `text` se a seção ainda não existe; senão, avisa e mantém a do projeto.
fn append_section(text: &mut String, file: &str, section: &str, block: &str, warnings: &mut Vec<String>) {
    if text.lines().any(|l| l.trim() == section) {
        warnings.push(format!(
            "`{section}` já existe em {file} e foi mantida: confira se tem o que o trecho abaixo define{}",
            block
                .lines()
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .fold(String::new(), |acc, l| acc + "\n  " + l)
        ));
    } else {
        *text = format!("{}\n{block}", text.trim_end());
    }
}
