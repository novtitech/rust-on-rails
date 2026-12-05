//! `rors`: CLI do Rust on Rails.

mod generate;
mod templates;
mod verify;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "rors", version, about = "Rust on Rails: produtividade de Rails com o compilador do Rust")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Cria um novo projeto
    New {
        /// Nome do projeto (vira o nome do crate em snake_case)
        name: String,
        /// fullstack | api | minimal | @org/preset
        #[arg(long, default_value = "fullstack")]
        preset: String,
        /// Diretório de destino (padrão: ./<nome>)
        #[arg(long)]
        path: Option<PathBuf>,
        /// Usa o framework a partir deste caminho local (crates/rors)
        #[arg(long)]
        rors_path: Option<PathBuf>,
        /// Não inicializa um repositório git
        #[arg(long)]
        no_git: bool,
    },
    /// Geradores
    #[command(alias = "g", subcommand)]
    Generate(GenerateCmd),
    /// Sobe o servidor de desenvolvimento
    #[command(alias = "s")]
    Server {
        #[arg(long)]
        port: Option<u16>,
        #[arg(long)]
        env: Option<String>,
    },
    /// Lista as rotas da aplicação
    Routes {
        #[arg(long)]
        json: bool,
    },
    /// Configuração efetiva, origem dos valores e documentação das chaves
    #[command(subcommand)]
    Config(ConfigCmd),
    /// Banco de dados: migrations
    #[command(subcommand)]
    Db(DbCmd),
    /// Definição de pronto: formatação, lint, testes e configuração
    Verify {
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Verifica o ambiente de desenvolvimento
    Doctor,
}

#[derive(Debug, Subcommand)]
enum GenerateCmd {
    /// Nova fatia vertical em src/features/<nome>
    Slice { name: String },
    /// Nova action em uma fatia existente
    Action {
        slice: String,
        function: String,
        #[arg(long, default_value = "GET")]
        method: String,
        #[arg(long)]
        path: Option<String>,
        /// Nome da rota (padrão: <fatia>.<função>)
        #[arg(long)]
        name: Option<String>,
    },
    /// Alias de compatibilidade com o Rails: no RoRs não há controllers
    Controller {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigCmd {
    /// Valor efetivo (todas as chaves ou uma)
    Show {
        key: Option<String>,
        #[arg(long)]
        origin: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// Documentação de uma chave
    Explain { key: String },
    /// Valida configuração, serviços e rotas sem subir o servidor
    Check {
        #[arg(long)]
        env: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum DbCmd {
    /// Aplica as migrations pendentes
    Migrate {
        #[arg(long)]
        env: Option<String>,
    },
    /// Desfaz as últimas migrations aplicadas
    Rollback {
        /// Quantas migrations desfazer
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        steps: u32,
        #[arg(long)]
        env: Option<String>,
    },
    /// Estado de cada migration
    Status {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("✗ {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        Cmd::New { name, preset, path, rors_path, no_git } => cmd_new(&name, &preset, path, rors_path, no_git),
        Cmd::Generate(g) => cmd_generate(g),
        Cmd::Server { port, env } => {
            let root = project_root()?;
            let mut args = vec!["serve".to_owned()];
            push_opt(&mut args, "--port", port.map(|p| p.to_string()));
            push_opt(&mut args, "--env", env);
            cargo_run(&root, &args, false)
        }
        Cmd::Routes { json } => {
            let root = project_root()?;
            let mut args = vec!["routes".to_owned()];
            if json {
                args.push("--json".into());
            }
            cargo_run(&root, &args, true)
        }
        Cmd::Config(c) => {
            let root = project_root()?;
            let args = match c {
                ConfigCmd::Show { key, origin, json, env } => {
                    let mut a = vec!["config".to_owned(), "show".to_owned()];
                    a.extend(key);
                    if origin {
                        a.push("--origin".into());
                    }
                    if json {
                        a.push("--json".into());
                    }
                    push_opt(&mut a, "--env", env);
                    a
                }
                ConfigCmd::Explain { key } => vec!["config".into(), "explain".into(), key],
                ConfigCmd::Check { env } => {
                    let mut a = vec!["config".to_owned(), "check".to_owned()];
                    push_opt(&mut a, "--env", env);
                    a
                }
            };
            cargo_run(&root, &args, true)
        }
        Cmd::Db(c) => {
            let root = project_root()?;
            let args = match c {
                DbCmd::Migrate { env } => {
                    let mut a = vec!["db".to_owned(), "migrate".to_owned()];
                    push_opt(&mut a, "--env", env);
                    a
                }
                DbCmd::Rollback { steps, env } => {
                    let mut a = vec!["db".to_owned(), "rollback".to_owned(), "--steps".to_owned(), steps.to_string()];
                    push_opt(&mut a, "--env", env);
                    a
                }
                DbCmd::Status { json, env } => {
                    let mut a = vec!["db".to_owned(), "status".to_owned()];
                    if json {
                        a.push("--json".into());
                    }
                    push_opt(&mut a, "--env", env);
                    a
                }
            };
            cargo_run(&root, &args, true)
        }
        Cmd::Verify { json } => verify::run(&project_root()?, json),
        Cmd::Doctor => Ok(doctor()),
    }
}

fn push_opt(args: &mut Vec<String>, flag: &str, value: Option<String>) {
    if let Some(v) = value {
        args.push(flag.to_owned());
        args.push(v);
    }
}

/// Procura `rors.toml` a partir do diretório atual, subindo até a raiz.
fn project_root() -> Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    cwd.ancestors()
        .find(|dir| dir.join("rors.toml").is_file() && dir.join("Cargo.toml").is_file())
        .map(Path::to_path_buf)
        .context("nenhum projeto RoRs encontrado (rors.toml) neste diretório ou acima; crie um com `rors new <nome>`")
}

fn cargo_run(root: &Path, args: &[String], quiet: bool) -> Result<ExitCode> {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root).arg("run");
    if quiet {
        cmd.arg("--quiet");
    }
    cmd.arg("--").args(args);
    let status = cmd.status().context("não foi possível executar `cargo` (está no PATH?)")?;
    Ok(status.code().and_then(|c| u8::try_from(c).ok()).map_or(ExitCode::FAILURE, ExitCode::from))
}

/// Caminho local do framework, quando esta CLI foi compilada a partir do repositório.
fn local_rors_path() -> Option<PathBuf> {
    let candidate = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?.join("rors");
    candidate.join("Cargo.toml").is_file().then_some(candidate)
}

fn print_changes(root: &Path, changes: &[generate::Change]) {
    for c in changes {
        let action = match c.action {
            "create" => "  create",
            _ => "  update",
        };
        println!("{action}  {}", root.join(&c.path).display().to_string().replace('\\', "/"));
    }
}

fn cmd_new(
    name: &str,
    preset: &str,
    path: Option<PathBuf>,
    rors_path: Option<PathBuf>,
    no_git: bool,
) -> Result<ExitCode> {
    let dir = path.unwrap_or_else(|| PathBuf::from(name));
    let rors_path = rors_path.or_else(local_rors_path);
    let rors_dep = generate::rors_dependency(rors_path.as_deref());
    let changes = generate::new_project(&dir, &generate::NewProject { name, preset, rors_dep })?;
    print_changes(&dir, &changes);

    if !no_git && !dir.join(".git").exists() {
        let ok = Command::new("git").current_dir(&dir).args(["init", "--quiet"]).status().is_ok_and(|s| s.success());
        println!("     {}  git init", if ok { "run" } else { "skip" });
    }
    if rors_path.is_none() {
        println!(
            "\n  ⚠ O rors ainda não está publicado no crates.io. Use --rors-path <caminho>/crates/rors\n    ou edite a dependência em Cargo.toml."
        );
    }
    println!(
        "\n  ✔ Pronto! Próximos passos:\n      cd {}\n      rors server\n      rors verify",
        dir.display().to_string().replace('\\', "/")
    );
    Ok(ExitCode::SUCCESS)
}

fn cmd_generate(g: GenerateCmd) -> Result<ExitCode> {
    let root = project_root()?;
    let changes = match g {
        GenerateCmd::Slice { name } => generate::slice(&root, &name)?,
        GenerateCmd::Action { slice, function, method, path, name } => generate::action(
            &root,
            &generate::NewAction {
                slice: &slice,
                function: &function,
                method: &method,
                path: path.as_deref(),
                route_name: name.as_deref(),
            },
        )?,
        GenerateCmd::Controller { args } => {
            let resource = args.first().map_or("recurso", String::as_str);
            bail!(
                "no RoRs não existem controllers: cada caso de uso é uma action (uma função).\n  \
                 Use:\n    rors generate slice <fatia>\n    rors generate action <fatia> <funcao> --method GET --path /{}\n  \
                 (o `generate scaffold` completo chega com o rors-record)",
                heck::ToKebabCase::to_kebab_case(resource)
            )
        }
    };
    print_changes(&root, &changes);
    Ok(ExitCode::SUCCESS)
}

fn tool_version(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").trim().to_owned())
}

fn doctor() -> ExitCode {
    let checks: [(&str, &str, &[&str], bool); 6] = [
        ("cargo", "cargo", &["--version"], true),
        ("rustc", "rustc", &["--version"], true),
        ("rustfmt", "cargo", &["fmt", "--version"], false),
        ("clippy", "cargo", &["clippy", "--version"], false),
        ("git", "git", &["--version"], false),
        ("node (frontend, versões futuras)", "node", &["--version"], false),
    ];
    let mut failed = false;
    println!("rors {} · diagnóstico do ambiente\n", env!("CARGO_PKG_VERSION"));
    for (label, program, args, required) in checks {
        match tool_version(program, args) {
            Some(v) => println!("  ✔ {label:<34} {v}"),
            None if required => {
                failed = true;
                println!("  ✗ {label:<34} não encontrado (obrigatório)");
            }
            None => println!("  ⚠ {label:<34} não encontrado (opcional)"),
        }
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}
