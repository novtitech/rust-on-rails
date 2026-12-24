//! `rors generate port <fatia> <Nome>` (ADR 0215): a porta (trait) em `<fatia>/ports.rs`, o
//! adaptador e o falso em `src/infra/<nome>/`, o registro no `App::builder()` e um teste que
//! troca o adaptador pelo falso. A fatia sobe para o nível 3 (docs/02 §2.3).

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Result, bail};
use heck::ToSnakeCase as _;

use super::auth::LIB_RS;
use super::fields::check_camel;
use super::{Plan, append_line};
use crate::generate::validate_ident;

/// O que o gerador recebe da linha de comando ou do MCP.
#[derive(Debug, Clone, Copy)]
pub struct PortOpts<'a> {
    pub slice: &'a str,
    /// Nome da trait em CamelCase, como `PaymentGateway`.
    pub name: &'a str,
    pub crate_name: &'a str,
}

/// O plano e o que o gerador não conseguiu fazer.
#[derive(Debug)]
pub struct PortPlan {
    pub plan: Plan,
    pub warnings: Vec<String>,
}

/// O nível de uma fatia com portas (docs/02 §2.3).
const PORT_LEVEL: u8 = 3;
const FEATURES_MOD: &str = "pub mod features;\n";
const ROOT_CALL: &str = ".root(rors::project_root!())";

/// Planeja a porta `opts.name` na fatia existente `opts.slice`.
///
/// # Errors
///
/// Fatia inexistente, nome inválido, porta, adaptador ou teste que já existem.
pub fn port(root: &Path, opts: &PortOpts<'_>) -> Result<PortPlan> {
    validate_ident("nome de fatia", opts.slice)?;
    check_camel("nome de porta", opts.name)?;
    let (slice, name) = (opts.slice, opts.name);
    let dir = format!("src/features/{slice}");
    if !root.join(&dir).join("mod.rs").is_file() {
        bail!("a fatia `{slice}` não existe ({dir}/mod.rs); crie com `rors generate slice {slice}`");
    }
    let snake = name.to_snake_case();
    let mut plan = Plan::default();
    let mut warnings = Vec::new();

    let ports = format!("{dir}/ports.rs");
    let code = plan.current(root, &ports)?.unwrap_or_else(|| PORTS_HEADER.to_owned());
    if code.contains(&format!("pub trait {name} ")) || code.contains(&format!("pub trait {name}:")) {
        bail!("a porta `{name}` já existe em {ports}; nada foi alterado");
    }
    plan.put(root, &ports, format!("{}\n{}", code.trim_end(), trait_code(slice, name, &snake)));

    let slice_mod = format!("{dir}/mod.rs");
    let mut module = plan.current(root, &slice_mod)?.unwrap_or_default();
    if !module.lines().any(|l| l.trim() == "mod ports;" || l.trim() == "pub mod ports;") {
        module = append_line(&module, "mod ports;", "mod ");
    }
    module = append_line(&module, &format!("pub use ports::{name};"), "pub use ");
    plan.put(root, &slice_mod, module);

    plan.create(root, &format!("src/infra/{snake}/mod.rs"), adapter_code(slice, name, &snake))?;
    plan.create(root, &format!("src/infra/{snake}/fake.rs"), fake_code(slice, name))?;
    let infra = plan.current(root, "src/infra/mod.rs")?.unwrap_or_else(|| INFRA_HEADER.to_owned());
    plan.put(root, "src/infra/mod.rs", append_line(&infra, &format!("pub mod {snake};"), "pub mod "));
    plan.create(root, &format!("tests/port_{snake}.rs"), test_code(opts, &snake))?;

    let lib = plan.current(root, LIB_RS)?.unwrap_or_default();
    match wire(&lib, slice, name, &snake) {
        Some(updated) => {
            // O gerador não passa o rustfmt no `lib.rs` (ele seguiria os `mod` da crate inteira):
            // formata só este texto, e só se ele já estava formatado.
            let formatted = match (rustfmt(root, &lib), rustfmt(root, &updated)) {
                (Some(before), Some(after)) if before == lib => after,
                _ => {
                    warnings.push(format!("rode `cargo fmt`: as linhas novas de {LIB_RS} não foram formatadas"));
                    updated
                }
            };
            plan.put(root, LIB_RS, formatted);
        }
        None => warnings.push(format!(
            "não encontrei `pub mod features;` e `{ROOT_CALL}` em {LIB_RS}; ligue a porta à mão:\n    \
             pub mod infra;\n    \
             .provide::<dyn features::{slice}::{name}>(std::sync::Arc::new(infra::{snake}::{name}Adapter))\n    \
             .require::<dyn features::{slice}::{name}>()"
        )),
    }

    let toml = format!("{dir}/slice.toml");
    if let Some(current) = plan.current(root, &toml)? {
        match with_level(&current) {
            Level::Raised(updated) => {
                raise_agents(&mut plan, root, &dir, slice, &current, &updated, &mut warnings)?;
                plan.put(root, &toml, updated);
            }
            Level::Kept => {}
            Level::Unknown => warnings.push(format!(
                "não encontrei `level = <n>` em {toml}; com uma porta, a fatia é de nível {PORT_LEVEL} (docs/02 §2.3)"
            )),
        }
    }
    Ok(PortPlan { plan, warnings })
}

/// `lib.rs` com `pub mod infra;` e o adaptador registrado e exigido no `App::builder()`, ou
/// `None` se faltar uma das âncoras do `rors new`.
fn wire(lib: &str, slice: &str, name: &str, snake: &str) -> Option<String> {
    let mut lib = lib.to_owned();
    if !lib.lines().any(|l| l.trim() == "pub mod infra;") {
        let at = lib.find(FEATURES_MOD)? + FEATURES_MOD.len();
        lib.insert_str(at, "pub mod infra;\n");
    }
    // A chamada no código, não num comentário; com o mesmo recuo, na linha seguinte.
    let line = lib.lines().find(|l| !l.trim_start().starts_with("//") && l.trim() == ROOT_CALL)?.to_owned();
    let indent = line.get(..line.len().saturating_sub(line.trim_start().len())).unwrap_or_default();
    let port = format!("dyn features::{slice}::{name}");
    let calls = format!(
        "\n{indent}.provide::<{port}>(std::sync::Arc::new(infra::{snake}::{name}Adapter))\n\
         {indent}.require::<{port}>()"
    );
    let at = lib.find(&line)? + line.len();
    lib.insert_str(at, &calls);
    Some(lib)
}

/// O bloco gerado do `AGENTS.md` da fatia acompanha o nível novo, como o `rors ai sync` faria;
/// um bloco editado à mão fica como está, com aviso.
fn raise_agents(
    plan: &mut Plan,
    root: &Path,
    dir: &str,
    slice: &str,
    old_toml: &str,
    new_toml: &str,
    warnings: &mut Vec<String>,
) -> Result<()> {
    let agents = format!("{dir}/AGENTS.md");
    let Some(text) = plan.current(root, &agents)? else { return Ok(()) };
    let blocks = crate::slice_agents::block(slice, old_toml).zip(crate::slice_agents::block(slice, new_toml));
    match blocks {
        Some((old, new)) if text.contains(&old) => plan.put(root, &agents, text.replacen(&old, &new, 1)),
        _ => warnings
            .push(format!("rode `rors ai sync`: o bloco gerado de {agents} não acompanhou o nível {PORT_LEVEL}")),
    }
    Ok(())
}

/// `text` formatado pelo rustfmt pela entrada padrão, que não segue os `mod` do arquivo, com o
/// `rustfmt.toml` do projeto. `None` sem o rustfmt ou com erro de sintaxe.
pub(super) fn rustfmt(root: &Path, text: &str) -> Option<String> {
    let mut child = Command::new("rustfmt")
        .args(["--edition", &crate::project_edition(root)])
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // O rustfmt lê a entrada inteira antes de escrever: gravar tudo e fechar não trava.
    child.stdin.take()?.write_all(text.as_bytes()).ok()?;
    let output = child.wait_with_output().ok()?;
    output.status.success().then(|| String::from_utf8(output.stdout).ok()).flatten()
}

enum Level {
    Raised(String),
    Kept,
    Unknown,
}

/// Sobe `level = <n>` do `slice.toml` para o nível das portas, sem baixar um nível maior.
fn with_level(toml: &str) -> Level {
    let mut found = None;
    let lines: Vec<String> = toml
        .lines()
        .map(|line| {
            let value = line.trim().strip_prefix("level").map(str::trim_start).and_then(|r| r.strip_prefix('='));
            match value.map(str::trim).and_then(|v| v.parse::<u8>().ok()) {
                Some(level) if found.is_none() => {
                    found = Some(level);
                    if level < PORT_LEVEL { format!("level = {PORT_LEVEL}") } else { line.to_owned() }
                }
                _ => line.to_owned(),
            }
        })
        .collect();
    match found {
        Some(level) if level < PORT_LEVEL => Level::Raised(lines.join("\n") + "\n"),
        Some(_) => Level::Kept,
        None => Level::Unknown,
    }
}

const PORTS_HEADER: &str = "//! Portas da fatia (geradas por `rors generate port`): o que ela pede de fora, sem saber\n\
                            //! quem faz. Os adaptadores ficam em `src/infra/` e entram no app em `src/lib.rs`\n\
                            //! (docs/02 §2.3, nível 3).\n";

const INFRA_HEADER: &str = "//! Adaptadores: as implementações das portas das fatias, registradas no `App::builder()` de\n\
                            //! `src/lib.rs`. Só a composição usa `crate::infra`; as fatias pedem a porta ao `Ctx`.\n";

fn trait_code(slice: &str, name: &str, snake: &str) -> String {
    format!(
        r"
/// Porta `{name}` da fatia `{slice}`. Uma action a recebe com `ctx.get::<dyn {name}>()`; o
/// adaptador fica em `src/infra/{snake}/` e o falso, para testes, em `Fake{name}`.
///
/// Uma operação assíncrona devolve o future numa `Box`, para a porta continuar usável como
/// `dyn {name}`:
///
/// ```ignore
/// fn fetch(&self, id: i64)
///     -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send + '_>>;
/// ```
pub trait {name}: Send + Sync {{
    /// Nome do adaptador em uso, para logs e diagnóstico.
    fn adapter(&self) -> &'static str;
}}
"
    )
}

fn adapter_code(slice: &str, name: &str, snake: &str) -> String {
    format!(
        r#"//! Adaptadores de `{name}`, a porta da fatia `{slice}`.

mod fake;

pub use fake::Fake{name};

use crate::features::{slice}::{name};

/// O adaptador de `{name}` que o app usa (registrado em `src/lib.rs`). Implemente aqui as
/// operações com o cliente do serviço externo; a configuração dele vem de `[settings]` ou do
/// ambiente (`RORS__SECAO__CHAVE`), nunca de um segredo no código.
#[derive(Debug, Default)]
pub struct {name}Adapter;

impl {name} for {name}Adapter {{
    fn adapter(&self) -> &'static str {{
        "{snake}"
    }}
}}
"#
    )
}

fn fake_code(slice: &str, name: &str) -> String {
    format!(
        r#"//! O falso de `{name}` (porta da fatia `{slice}`), para testes e desenvolvimento.

use crate::features::{slice}::{name};

/// Responde sem rede nem efeitos. A cada operação nova da porta, implemente-a aqui com uma
/// resposta fixa, ou guarde as chamadas num `Mutex` para o teste conferir.
#[derive(Debug, Default)]
pub struct Fake{name};

impl {name} for Fake{name} {{
    fn adapter(&self) -> &'static str {{
        "fake"
    }}
}}
"#
    )
}

fn test_code(opts: &PortOpts<'_>, snake: &str) -> String {
    let (name, krate, slice) = (opts.name, opts.crate_name, opts.slice);
    format!(
        r#"//! Porta `{name}` da fatia `{slice}` (gerado por `rors generate port`).

use std::sync::Arc;

use {krate}::features::{slice}::{name};
use {krate}::infra::{snake}::Fake{name};
use rors::testing::TestApp;

#[tokio::test]
async fn the_app_boots_with_the_{snake}_adapter() {{
    let app = TestApp::new({krate}::app());
    assert_eq!(app.ctx().get::<dyn {name}>().adapter(), "{snake}");
}}

#[tokio::test]
async fn tests_swap_{snake}_for_the_fake() {{
    let app = TestApp::new({krate}::app().provide::<dyn {name}>(Arc::new(Fake{name})));
    assert_eq!(app.ctx().get::<dyn {name}>().adapter(), "fake");
}}
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIB: &str = "//! App.\n\npub mod features;\n\npub fn app() -> rors::AppBuilder {\n    \
                       rors::App::builder()\n        .root(rors::project_root!())\n        .settings::<Settings>()\n}\n";

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let slice = dir.path().join("src/features/orders");
        std::fs::create_dir_all(&slice).unwrap();
        std::fs::write(slice.join("mod.rs"), "//! Fatia `orders`.\n\nmod actions;\n").unwrap();
        let toml = "[slice]\nname = \"orders\"\nlevel = 1\n";
        std::fs::write(slice.join("slice.toml"), toml).unwrap();
        let agents = crate::slice_agents::new_file("orders", toml).unwrap() + "Notas do time.\n";
        std::fs::write(slice.join("AGENTS.md"), agents).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), LIB).unwrap();
        dir
    }

    fn opts() -> PortOpts<'static> {
        PortOpts { slice: "orders", name: "PaymentGateway", crate_name: "loja" }
    }

    #[test]
    fn the_port_the_adapters_the_wiring_and_the_test_are_planned() {
        let dir = project();
        let PortPlan { plan, warnings } = port(dir.path(), &opts()).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let ports = plan.content("src/features/orders/ports.rs").unwrap();
        assert!(ports.contains("pub trait PaymentGateway: Send + Sync {"), "{ports}");
        let module = plan.content("src/features/orders/mod.rs").unwrap();
        assert!(module.contains("mod ports;") && module.contains("pub use ports::PaymentGateway;"), "{module}");
        let adapter = plan.content("src/infra/payment_gateway/mod.rs").unwrap();
        assert!(adapter.contains("impl PaymentGateway for PaymentGatewayAdapter"), "{adapter}");
        assert!(plan.content("src/infra/payment_gateway/fake.rs").unwrap().contains("pub struct FakePaymentGateway;"));
        assert!(plan.content("src/infra/mod.rs").unwrap().contains("pub mod payment_gateway;"));
        let lib = plan.content("src/lib.rs").unwrap();
        assert!(lib.contains("pub mod features;\npub mod infra;\n"), "{lib}");
        // Com o rustfmt, a linha longa é quebrada (com vírgula no fim); sem espaços e vírgulas, a
        // cadeia é a mesma.
        let chain: String = lib.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
        assert!(
            chain.contains(
                ".root(rors::project_root!()).provide::<dynfeatures::orders::PaymentGateway>(\
                 std::sync::Arc::new(infra::payment_gateway::PaymentGatewayAdapter)).require::<dynfeatures::orders::\
                 PaymentGateway>().settings::<Settings>()"
            ),
            "{lib}"
        );
        assert!(lib.lines().all(|l| l.len() <= 100), "formatado: {lib}");
        let test = plan.content("tests/port_payment_gateway.rs").unwrap();
        assert!(test.contains("use loja::infra::payment_gateway::FakePaymentGateway;"), "{test}");
        assert_eq!(plan.content("src/features/orders/slice.toml").unwrap(), "[slice]\nname = \"orders\"\nlevel = 3\n");
        let agents = plan.content("src/features/orders/AGENTS.md").unwrap();
        assert!(agents.contains("**Nível:** 3 (") && agents.ends_with("Notas do time.\n"), "{agents}");
    }

    #[test]
    fn a_second_port_joins_the_existing_files_once() {
        let dir = project();
        port(dir.path(), &opts()).unwrap().plan.apply(dir.path(), false).unwrap();
        let second = PortOpts { name: "Shipping", ..opts() };
        let PortPlan { plan, .. } = port(dir.path(), &second).unwrap();
        let ports = plan.content("src/features/orders/ports.rs").unwrap();
        assert!(ports.contains("pub trait PaymentGateway") && ports.contains("pub trait Shipping"), "{ports}");
        assert_eq!(ports.matches("//! Portas da fatia").count(), 1);
        let module = plan.content("src/features/orders/mod.rs").unwrap();
        assert_eq!(module.matches("mod ports;").count(), 1, "{module}");
        let lib = plan.content("src/lib.rs").unwrap();
        assert_eq!(lib.matches("pub mod infra;").count(), 1, "{lib}");
        assert!(lib.contains("infra::shipping::ShippingAdapter"), "{lib}");
        assert!(plan.content("src/features/orders/slice.toml").is_none(), "o nível 3 fica como está");

        let err = port(dir.path(), &opts()).unwrap_err().to_string();
        assert!(err.contains("já existe"), "{err}");
        // Mesmo sem o adaptador e o teste, a trait repetida é recusada.
        std::fs::remove_dir_all(dir.path().join("src/infra/payment_gateway")).unwrap();
        std::fs::remove_file(dir.path().join("tests/port_payment_gateway.rs")).unwrap();
        let err = port(dir.path(), &opts()).unwrap_err().to_string();
        assert!(err.contains("a porta `PaymentGateway` já existe"), "{err}");
    }

    #[test]
    fn a_missing_slice_or_an_invalid_name_is_refused() {
        let dir = project();
        let err = port(dir.path(), &PortOpts { slice: "billing", ..opts() }).unwrap_err().to_string();
        assert!(err.contains("rors generate slice billing"), "{err}");
        assert!(port(dir.path(), &PortOpts { name: "payment_gateway", ..opts() }).is_err());
        assert!(port(dir.path(), &PortOpts { slice: "../x", ..opts() }).is_err());
    }

    #[test]
    fn without_the_anchors_the_wiring_becomes_a_warning() {
        let dir = project();
        std::fs::write(dir.path().join("src/lib.rs"), "pub mod features;\n").unwrap();
        let PortPlan { plan, warnings } = port(dir.path(), &opts()).unwrap();
        assert!(plan.content("src/lib.rs").is_none(), "nada pela metade");
        assert!(warnings.iter().any(|w| w.contains(".require::<dyn features::orders::PaymentGateway>()")));
    }

    #[test]
    fn the_level_only_goes_up() {
        assert!(matches!(with_level("[slice]\nlevel = 2\n"), Level::Raised(t) if t == "[slice]\nlevel = 3\n"));
        assert!(matches!(with_level("[slice]\nlevel=4\n"), Level::Kept));
        assert!(matches!(with_level("[slice]\nname = \"x\"\n"), Level::Unknown));
    }
}
