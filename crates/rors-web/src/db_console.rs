//! `db console`: abre o cliente do banco (`psql` ou `sqlite3`) com a conexão do app (ADR 0069).
//!
//! A senha nunca vai para a linha de comando, que qualquer usuário da máquina lê no `ps`:
//! sai da URL e entra no ambiente do processo filho (`PGPASSWORD`). Fora de `development` e
//! `test`, o console abre somente leitura, salvo `--write`.

use std::path::Path;
use std::process::ExitCode;

/// Um programa a executar, com argumentos e variáveis de ambiente.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Program {
    pub(crate) program: &'static str,
    pub(crate) args: Vec<String>,
    pub(crate) env: Vec<(&'static str, String)>,
}

/// Se o console grava ou só lê.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    ReadWrite,
    ReadOnly,
}

impl Access {
    /// Somente leitura fora de `development` e `test`, salvo `--write`.
    pub(crate) fn for_env(env: &str, write: bool) -> Self {
        if write || matches!(env, "development" | "test") { Self::ReadWrite } else { Self::ReadOnly }
    }
}

/// O comando que abre o console para `url`; `Err` com a explicação se a URL não tem console.
pub(crate) fn program(url: &str, root: &Path, access: Access) -> Result<Program, String> {
    let url = url.trim();
    if let Some(rest) = url.strip_prefix("sqlite://").or_else(|| url.strip_prefix("sqlite:")) {
        return sqlite(rest, root, access);
    }
    if url.starts_with("postgres://") || url.starts_with("postgresql://") {
        return postgres(url, access);
    }
    Err("o console só abre bancos `sqlite:` e `postgres:`".into())
}

fn sqlite(rest: &str, root: &Path, access: Access) -> Result<Program, String> {
    let file = rest.split_once('?').map_or(rest, |(file, _)| file);
    if file.is_empty() || file.starts_with(':') || file.starts_with("file:") {
        return Err("banco SQLite em memória não tem console: ele só existe dentro do processo do app".into());
    }
    let path = Path::new(file);
    let path = if path.is_relative() { root.join(path) } else { path.to_path_buf() };
    // Um caminho que ainda começa com `-` seria lido como opção do `sqlite3`.
    let path = if path.is_absolute() { path } else { Path::new(".").join(path) };
    let mut args = Vec::new();
    if access == Access::ReadOnly {
        args.push("-readonly".to_owned());
    }
    args.push(path.display().to_string());
    Ok(Program { program: "sqlite3", args, env: Vec::new() })
}

/// Opção do PostgreSQL que abre cada transação somente leitura.
const READ_ONLY_OPTION: &str = "-c default_transaction_read_only=on";

/// `psql <url sem senha>`, com a senha em `PGPASSWORD`.
///
/// A URL é lida pelo crate `url`, o mesmo parser do `sqlx`: o console conecta no mesmo destino
/// que o app, e um `@` na consulta não muda onde termina o *userinfo*. Parâmetros cujo nome
/// contém `password` (o critério de `mask_url`) saem dos argumentos. A trava de leitura vai no
/// `options` da própria URL: o libpq ignora `PGOPTIONS` quando a URL já define `options`.
fn postgres(raw: &str, access: Access) -> Result<Program, String> {
    let invalid = || "`database.url` não é uma URL PostgreSQL válida".to_owned();
    let mut url = url::Url::parse(raw).map_err(|_| invalid())?;
    let mut password = url.password().map(percent_decode).filter(|p| !p.is_empty());
    url.set_password(None).map_err(|()| invalid())?;

    let mut kept = Vec::new();
    let mut options = None;
    for (name, value) in url.query_pairs() {
        let lower = name.to_ascii_lowercase();
        if lower.contains("password") {
            if lower == "password" && password.is_none() && !value.is_empty() {
                password = Some(value.into_owned());
            }
        } else if lower == "options" {
            options = Some(value.into_owned());
        } else {
            kept.push((name.into_owned(), value.into_owned()));
        }
    }
    if access == Access::ReadOnly {
        options = Some(match options {
            Some(existing) if !existing.trim().is_empty() => format!("{existing} {READ_ONLY_OPTION}"),
            _ => READ_ONLY_OPTION.to_owned(),
        });
    }
    if let Some(options) = options {
        kept.push(("options".to_owned(), options));
    }
    // Codificado à mão: o libpq decodifica `%XX`, mas não lê `+` como espaço.
    let query: Vec<String> = kept.iter().map(|(n, v)| format!("{}={}", encode(n), encode(v))).collect();
    url.set_query((!query.is_empty()).then(|| query.join("&")).as_deref());

    let env = password.map(|p| vec![("PGPASSWORD", p)]).unwrap_or_default();
    Ok(Program { program: "psql", args: vec![url.to_string()], env })
}

/// Codifica tudo que não é caractere não reservado (RFC 3986).
fn encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b, hex) {
            (b'%', Some(decoded)) => {
                out.push(decoded);
                i += 3;
            }
            _ => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Executa o console com o terminal do usuário e devolve o código de saída dele.
pub(crate) async fn run(program: Program, masked_url: &str, access: Access) -> ExitCode {
    let mode = match access {
        Access::ReadWrite => "leitura e escrita",
        Access::ReadOnly => "somente leitura (`--write` para gravar)",
    };
    eprintln!("▸ {} · {masked_url} · {mode}", program.program);
    let name = program.program;
    let status = tokio::task::spawn_blocking(move || {
        let mut cmd = std::process::Command::new(program.program);
        cmd.args(&program.args);
        for (key, value) in &program.env {
            cmd.env(key, value);
        }
        cmd.status()
    })
    .await;
    match status {
        Ok(Ok(status)) => match status.code().and_then(|c| u8::try_from(c).ok()) {
            Some(code) => ExitCode::from(code),
            None => ExitCode::FAILURE,
        },
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!(
                "✗ [RORS-DB-025] `{name}` não está no PATH. Instale o cliente do banco (pacote `postgresql-client` ou \
                 `sqlite3`) e rode de novo"
            );
            ExitCode::FAILURE
        }
        Ok(Err(e)) => {
            eprintln!("✗ [RORS-DB-025] não foi possível executar `{name}`: {e}");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("✗ não foi possível executar `{name}`: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_postgres_password_goes_to_the_environment_never_to_the_arguments() {
        let p = program(
            "postgres://app:s3%40nh4@db.local:5433/loja?sslmode=verify-full",
            Path::new("/r"),
            Access::ReadWrite,
        )
        .unwrap();
        assert_eq!(p.program, "psql");
        assert_eq!(p.args, ["postgres://app@db.local:5433/loja?sslmode=verify-full"]);
        assert_eq!(p.env, [("PGPASSWORD", "s3@nh4".to_owned())]);
        assert!(!p.args.concat().contains("s3"));
    }

    #[test]
    fn a_password_query_parameter_also_leaves_the_arguments() {
        let p = program("postgresql://app@h/loja?password=x%26y&sslmode=require", Path::new("/r"), Access::ReadWrite)
            .unwrap();
        assert_eq!(p.args, ["postgresql://app@h/loja?sslmode=require"]);
        assert_eq!(p.env, [("PGPASSWORD", "x&y".to_owned())]);
        let p = program("postgres://h/loja?password=x", Path::new("/r"), Access::ReadWrite).unwrap();
        assert_eq!(p.args, ["postgres://h/loja"]);
    }

    #[test]
    fn outside_development_and_test_the_console_is_read_only_unless_write() {
        assert_eq!(Access::for_env("development", false), Access::ReadWrite);
        assert_eq!(Access::for_env("test", false), Access::ReadWrite);
        assert_eq!(Access::for_env("production", false), Access::ReadOnly);
        assert_eq!(Access::for_env("staging", false), Access::ReadOnly);
        assert_eq!(Access::for_env("production", true), Access::ReadWrite);

        let p = program("postgres://app@h/loja", Path::new("/r"), Access::ReadOnly).unwrap();
        assert_eq!(p.args, ["postgres://app@h/loja?options=-c%20default_transaction_read_only%3Don"]);
        assert!(p.env.is_empty());
        let s = program("sqlite://db/production.sqlite3", Path::new("/srv/app"), Access::ReadOnly).unwrap();
        assert_eq!(s.args.first().map(String::as_str), Some("-readonly"));
        assert_eq!(s.args.len(), 2);
        assert_eq!(s.args.last().map(Path::new), Some(Path::new("/srv/app/db/production.sqlite3")));
    }

    #[test]
    fn sqlite_files_are_relative_to_the_project_root_and_memory_has_no_console() {
        let s = program("sqlite://db/development.sqlite3?mode=rwc", Path::new("/p"), Access::ReadWrite).unwrap();
        assert_eq!(s.program, "sqlite3");
        // Comparados como `Path`: no Windows o `join` põe `\` entre as partes, e lá `/` e `\` são
        // o mesmo separador.
        assert_eq!(s.args.len(), 1);
        assert_eq!(s.args.first().map(Path::new), Some(Path::new("/p/db/development.sqlite3")));
        let s = program("sqlite:/var/lib/app.db", Path::new("/p"), Access::ReadWrite).unwrap();
        assert_eq!(s.args, ["/var/lib/app.db"]);
        for url in ["sqlite::memory:", "sqlite://", "sqlite:file:x?mode=memory"] {
            assert!(program(url, Path::new("/p"), Access::ReadWrite).unwrap_err().contains("memória"), "{url}");
        }
        assert!(program("mysql://h/x", Path::new("/p"), Access::ReadWrite).is_err());
    }

    /// Achado da auditoria: um `@` na consulta não pode mudar onde termina o *userinfo*.
    #[test]
    fn an_at_sign_in_the_query_keeps_the_password_out_of_the_arguments_and_the_host_intact() {
        let p = program("postgres://h/loja?password=s3@cr3t", Path::new("/r"), Access::ReadWrite).unwrap();
        assert_eq!(p.args, ["postgres://h/loja"]);
        assert_eq!(p.env, [("PGPASSWORD", "s3@cr3t".to_owned())]);

        let p = program("postgres://app:pw@h/loja?application_name=x@evil.example", Path::new("/r"), Access::ReadWrite)
            .unwrap();
        assert_eq!(p.args, ["postgres://app@h/loja?application_name=x%40evil.example"]);
        assert_eq!(p.env, [("PGPASSWORD", "pw".to_owned())]);
    }

    /// Achado da auditoria: com `options` na URL, o libpq ignora `PGOPTIONS`; a trava vai na URL.
    #[test]
    fn read_only_survives_an_options_parameter_in_the_url() {
        let p = program("postgres://app@h/loja?options=-c%20statement_timeout%3D5s", Path::new("/r"), Access::ReadOnly)
            .unwrap();
        assert_eq!(
            p.args,
            ["postgres://app@h/loja?options=-c%20statement_timeout%3D5s%20-c%20default_transaction_read_only%3Don"]
        );
        let p =
            program("postgres://app@h/loja?options=-c%20statement_timeout%3D5s", Path::new("/r"), Access::ReadWrite)
                .unwrap();
        assert_eq!(p.args, ["postgres://app@h/loja?options=-c%20statement_timeout%3D5s"]);
    }

    /// Achado da auditoria: todo parâmetro com `password` no nome é segredo, como no `mask_url`.
    #[test]
    fn every_password_like_parameter_leaves_the_arguments() {
        let p =
            program("postgres://app@h/loja?sslpassword=k3y&PASSWORD=a+b", Path::new("/r"), Access::ReadWrite).unwrap();
        assert_eq!(p.args, ["postgres://app@h/loja"]);
        assert_eq!(p.env, [("PGPASSWORD", "a b".to_owned())], "`+` é espaço, como no sqlx");
    }

    /// Achado da auditoria: um caminho relativo que começa com `-` não vira opção do `sqlite3`.
    #[test]
    fn a_sqlite_path_never_starts_with_a_dash() {
        let s = program("sqlite:-cmd", Path::new(""), Access::ReadWrite).unwrap();
        // Como `Path`: no Windows o `join` dá `.\-cmd`.
        assert_eq!(s.args.len(), 1);
        assert_eq!(s.args.first().map(Path::new), Some(Path::new("./-cmd")));
        assert!(s.args.iter().all(|a| !a.starts_with('-')));
    }
}
