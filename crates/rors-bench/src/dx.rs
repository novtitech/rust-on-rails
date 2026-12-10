//! `rors-bench dx`: tempos do fluxo de desenvolvimento dos critérios de saída do MVP (docs/13
//! §13.3, ADR 0059), medidos com o binário `rors` de verdade num projeto novo:
//!
//! - **CRUD:** `rors new` → `rors g scaffold` (N Records) → `rors db setup` → `rors contracts` →
//!   `rors server` até o `GET /products` responder `200`;
//! - **reinício:** com o servidor no ar, `rors g action` cria uma rota nova (mudança estrutural)
//!   e mede-se o tempo até ela responder (qualquer status que não seja `404` ou `503`).
//!
//! Mede o tempo de máquina: o tempo de quem digita os comandos e o `npm install` ficam de fora.
//!
//! ```text
//! cargo run --release -p rors-bench -- dx --rors target/debug/rors --rors-path crates/rors \
//!     [--records N] [--restarts N] [--target-dir DIR] [--keep] [--json]
//! ```

use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

const USAGE: &str = "uso: rors-bench dx --rors <binário> --rors-path <crates/rors> [--records N] [--restarts N] \
                     [--target-dir DIR] [--keep] [--json]";

/// Nomes dos Records gerados; depois do décimo, os nomes ganham um número.
const RECORDS: [&str; 10] =
    ["Product", "Category", "Customer", "Order", "Invoice", "Supplier", "Warehouse", "Shipment", "Review", "Coupon"];

/// Quanto o servidor tem para responder depois de subir, e uma rota nova depois de salva.
const SERVER_PATIENCE: Duration = Duration::from_secs(600);
const RESTART_PATIENCE: Duration = Duration::from_secs(300);

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Options {
    rors: PathBuf,
    rors_path: PathBuf,
    records: usize,
    restarts: usize,
    target_dir: Option<PathBuf>,
    keep: bool,
    pub(crate) json: bool,
}

pub(crate) fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let (mut rors, mut rors_path, mut target_dir) = (None, None, None);
    let (mut records, mut restarts, mut keep, mut json) = (10, 3, false, false);
    let mut args = args.into_iter();
    let number = |value: Option<String>, flag: &str, range: std::ops::RangeInclusive<usize>| {
        value.and_then(|v| v.parse().ok()).filter(|n| range.contains(n)).ok_or(format!(
            "{flag} exige um número entre {} e {}; {USAGE}",
            range.start(),
            range.end()
        ))
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--rors" => rors = Some(PathBuf::from(args.next().ok_or(format!("--rors exige o binário; {USAGE}"))?)),
            "--rors-path" => {
                rors_path = Some(PathBuf::from(args.next().ok_or(format!("--rors-path exige a pasta; {USAGE}"))?));
            }
            "--target-dir" => {
                target_dir = Some(PathBuf::from(args.next().ok_or(format!("--target-dir exige a pasta; {USAGE}"))?));
            }
            "--records" => records = number(args.next(), "--records", 1..=50)?,
            "--restarts" => restarts = number(args.next(), "--restarts", 1..=10)?,
            "--keep" => keep = true,
            "--json" => json = true,
            "-h" | "--help" => return Err(USAGE.to_owned()),
            other => return Err(format!("opção desconhecida `{other}`; {USAGE}")),
        }
    }
    let absolute = |p: PathBuf| std::path::absolute(&p).map_err(|e| format!("{}: {e}", p.display()));
    Ok(Options {
        rors: absolute(rors.ok_or(format!("falta --rors; {USAGE}"))?)?,
        rors_path: absolute(rors_path.ok_or(format!("falta --rors-path; {USAGE}"))?)?,
        records,
        restarts,
        target_dir: target_dir.map(absolute).transpose()?,
        keep,
        json,
    })
}

#[derive(Debug, Serialize)]
struct Step {
    step: String,
    seconds: f64,
}

#[derive(Debug, Serialize)]
pub(crate) struct Report {
    tool: &'static str,
    rors_version: &'static str,
    records: usize,
    /// Linhas dos arquivos `.rs` em `src/` do projeto gerado, para situar o "projeto médio".
    project_rust_lines: usize,
    /// `true` quando a pasta de compilação começou vazia (sem `--target-dir`).
    cold_build: bool,
    steps: Vec<Step>,
    /// Soma das etapas do CRUD, de `rors new` à primeira resposta.
    crud_seconds: f64,
    restarts_seconds: Vec<f64>,
    restart_median_seconds: f64,
    /// Onde ficou o projeto, com `--keep`.
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<PathBuf>,
}

pub(crate) fn run(opts: &Options) -> Result<Report, String> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let work = std::env::temp_dir().join(format!("rors-bench-dx-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let result = measure(opts, &work);
    if !opts.keep {
        // A pasta é deste processo (nome com pid e horário); falhar ao apagar não muda a medição.
        let _ = std::fs::remove_dir_all(&work);
    }
    result
}

fn measure(opts: &Options, work: &Path) -> Result<Report, String> {
    let project = work.join("loja");
    let target = opts.target_dir.clone().unwrap_or_else(|| work.join("target"));
    let rors = |dir: &Path, args: &[&str]| -> Result<f64, String> {
        let started = Instant::now();
        let mut cmd = rors_command(&opts.rors, &target);
        let out = cmd.current_dir(dir).args(args).output().map_err(|e| format!("rors {}: {e}", args.join(" ")))?;
        if !out.status.success() {
            return Err(format!(
                "`rors {}` falhou:\n{}{}",
                args.join(" "),
                tail(&String::from_utf8_lossy(&out.stdout)),
                tail(&String::from_utf8_lossy(&out.stderr))
            ));
        }
        Ok(started.elapsed().as_secs_f64())
    };

    let mut steps = Vec::new();
    let rors_path = opts.rors_path.to_string_lossy().into_owned();
    steps.push(step("new", rors(work, &["new", "loja", "--rors-path", &rors_path, "--no-git"])?));
    let mut scaffolds = 0.0;
    for i in 0..opts.records {
        let name = record_name(i);
        scaffolds += rors(&project, &["g", "scaffold", &name, "name:string", "price_cents:integer"])?;
    }
    steps.push(step(&format!("scaffold ×{}", opts.records), scaffolds));
    steps.push(step("db setup", rors(&project, &["db", "setup"])?));
    steps.push(step("contracts", rors(&project, &["contracts"])?));

    let port = free_port()?;
    let log = std::fs::File::create(work.join("server.log")).map_err(|e| format!("server.log: {e}"))?;
    let err_log = log.try_clone().map_err(|e| format!("server.log: {e}"))?;
    let started = Instant::now();
    let child = rors_command(&opts.rors, &target)
        .current_dir(&project)
        .args(["server", "--port", &port.to_string()])
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(err_log)
        .spawn()
        .map_err(|e| format!("rors server: {e}"))?;
    let mut server = Server(child);
    wait_for(port, "/products", SERVER_PATIENCE, |s| s == 200, &mut server.0)
        .map_err(|e| format!("{e} (log em {})", work.join("server.log").display()))?;
    steps.push(step("server até o primeiro 200", started.elapsed().as_secs_f64()));
    let crud_seconds = steps.iter().map(|s| s.seconds).sum();

    let mut restarts_seconds = Vec::new();
    for i in 0..opts.restarts {
        let (function, path) = (format!("extra_{i}"), format!("/products/extra-{i}"));
        let started = Instant::now();
        rors(&project, &["g", "action", "products", &function, "--path", &path])?;
        // A action gerada responde `501` até ser escrita: a rota existe, o reinício terminou.
        wait_for(port, &path, RESTART_PATIENCE, |s| s != 404 && s != 503, &mut server.0)?;
        restarts_seconds.push(started.elapsed().as_secs_f64());
    }
    drop(server);

    Ok(Report {
        tool: "rors-bench dx",
        rors_version: env!("CARGO_PKG_VERSION"),
        records: opts.records,
        project_rust_lines: rust_lines(&project.join("src")),
        cold_build: opts.target_dir.is_none(),
        steps,
        crud_seconds,
        restart_median_seconds: median(&restarts_seconds),
        restarts_seconds,
        project: opts.keep.then_some(project),
    })
}

/// `rors` com a pasta de compilação escolhida e sem as variáveis `RORS*` de quem mede.
pub(crate) fn rors_command(rors: &Path, target: &Path) -> Command {
    let mut cmd = Command::new(rors);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RORS") {
            cmd.env_remove(key);
        }
    }
    cmd.env("CARGO_TARGET_DIR", target);
    cmd
}

/// Encerra o `rors server` ao sair, inclusive por erro. A aplicação dele encerra junto, pelo fim da
/// entrada padrão (ADR 0051).
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        // Já encerrado: o erro não importa.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn step(name: &str, seconds: f64) -> Step {
    Step { step: name.to_owned(), seconds }
}

pub(crate) fn record_name(i: usize) -> String {
    let base = RECORDS.get(i % RECORDS.len()).copied().unwrap_or("Product");
    match i / RECORDS.len() {
        0 => base.to_owned(),
        n => format!("{base}{n}"),
    }
}

fn free_port() -> Result<u16, String> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| format!("porta livre: {e}"))
}

/// Espera `path` responder com um status aceito por `done`.
fn wait_for(
    port: u16,
    path: &str,
    patience: Duration,
    done: impl Fn(u16) -> bool,
    server: &mut Child,
) -> Result<(), String> {
    let deadline = Instant::now() + patience;
    let mut last = None;
    while Instant::now() < deadline {
        if let Ok(Some(status)) = server.try_wait() {
            return Err(format!("o `rors server` encerrou ({status})"));
        }
        last = http_status(port, path);
        if last.is_some_and(&done) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!("{path} não respondeu em {}s (último status: {last:?})", patience.as_secs()))
}

/// Status de um `GET` em JSON, ou `None` se a conexão falhou.
fn http_status(port: u16, path: &str) -> Option<u16> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(1)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok()?;
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut head = [0u8; 32];
    let mut len = 0;
    while len < head.len() {
        match stream.read(head.get_mut(len..)?) {
            Ok(0) | Err(_) => break,
            Ok(n) => len += n,
        }
    }
    parse_status(head.get(..len)?)
}

/// `HTTP/1.1 200 OK` → `200`.
pub(crate) fn parse_status(head: &[u8]) -> Option<u16> {
    let line = String::from_utf8_lossy(head.split(|b| *b == b'\r').next()?);
    let mut parts = line.split(' ');
    if !parts.next()?.starts_with("HTTP/1.") {
        return None;
    }
    let code = parts.next()?;
    if code.len() != 3 {
        return None;
    }
    code.parse().ok()
}

pub(crate) fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    match sorted.len() {
        0 => 0.0,
        n if n % 2 == 1 => sorted.get(n / 2).copied().unwrap_or(0.0),
        n => (sorted.get(n / 2 - 1).copied().unwrap_or(0.0) + sorted.get(n / 2).copied().unwrap_or(0.0)) / 2.0,
    }
}

fn rust_lines(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| {
            let path = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => rust_lines(&path),
                Ok(t) if t.is_file() && path.extension().is_some_and(|x| x == "rs") => {
                    std::fs::read_to_string(&path).map(|s| s.lines().count()).unwrap_or(0)
                }
                _ => 0,
            }
        })
        .sum()
}

pub(crate) fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(20);
    lines.get(start..).map(|l| l.join("\n")).unwrap_or_default() + "\n"
}

pub(crate) fn print(report: &Report) {
    let kind = if report.cold_build { "compilação do zero" } else { "pasta de compilação reaproveitada" };
    println!(
        "rors-bench dx {} · {} Records ({} linhas de Rust em src/) · {kind}\n",
        report.rors_version, report.records, report.project_rust_lines
    );
    println!("{:<28} {:>10}", "ETAPA", "SEGUNDOS");
    for s in &report.steps {
        println!("{:<28} {:>10.2}", s.step, s.seconds);
    }
    println!("{:<28} {:>10.2}\n", "CRUD (soma)", report.crud_seconds);
    let each: Vec<String> = report.restarts_seconds.iter().map(|s| format!("{s:.2}")).collect();
    println!("reinício após uma rota nova: mediana {:.2}s ({})", report.restart_median_seconds, each.join(", "));
    if let Some(project) = &report.project {
        println!("projeto mantido em {}", project.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn options_need_the_binary_and_the_framework_path() {
        let opts = parse_args(args(&["--rors", "/b/rors", "--rors-path", "/r/crates/rors", "--records", "3"]))
            .expect("válido");
        assert_eq!((opts.records, opts.restarts, opts.keep, opts.json), (3, 3, false, false));
        // Caminho absoluto da plataforma: no Windows, `/b/rors` ganha a unidade atual (`D:\b\rors`).
        assert_eq!(opts.rors, std::path::absolute("/b/rors").unwrap());
        assert!(parse_args(args(&["--rors-path", "/r"])).is_err_and(|e| e.contains("--rors")));
        assert!(parse_args(args(&["--rors", "/b", "--rors-path", "/r", "--records", "0"])).is_err());
        assert!(parse_args(args(&["--rors", "/b", "--rors-path", "/r", "--restarts", "11"])).is_err());
        assert!(parse_args(args(&["--nada"])).is_err_and(|e| e.contains("uso:")));
    }

    #[test]
    fn status_line_is_parsed_and_garbage_is_not() {
        assert_eq!(parse_status(b"HTTP/1.1 200 OK\r\ncontent-type"), Some(200));
        assert_eq!(parse_status(b"HTTP/1.1 501 Not Implemented"), Some(501));
        assert_eq!(parse_status(b"HTTP/1.0 404"), Some(404));
        assert_eq!(parse_status(b"SSH-2.0-OpenSSH"), None);
        assert_eq!(parse_status(b"HTTP/1.1 2000 OK"), None);
        assert_eq!(parse_status(b""), None);
    }

    #[test]
    fn record_names_are_unique_past_the_list() {
        let names: Vec<String> = (0..25).map(record_name).collect();
        let unique: std::collections::BTreeSet<&String> = names.iter().collect();
        assert_eq!(unique.len(), 25);
        assert_eq!(names.first().map(String::as_str), Some("Product"));
        assert_eq!(names.get(10).map(String::as_str), Some("Product1"));
    }

    #[test]
    fn median_of_odd_and_even_counts() {
        assert!((median(&[3.0, 1.0, 2.0]) - 2.0).abs() < f64::EPSILON);
        assert!((median(&[4.0, 1.0, 2.0, 3.0]) - 2.5).abs() < f64::EPSILON);
        assert!(median(&[]).abs() < f64::EPSILON);
    }
}
