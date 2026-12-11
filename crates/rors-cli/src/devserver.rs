//! `rors server`: servidor de desenvolvimento que recompila e reinicia a aplicação ao salvar,
//! sem fechar o socket (ADR 0051).
//!
//! A CLI escuta no endereço da aplicação (`server.host`/`server.port`) e repassa cada conexão TCP
//! para o processo da aplicação, que roda numa porta local livre. Ao salvar um arquivo, a CLI roda
//! o `cargo build`; se compilar, troca o processo. Enquanto a versão nova sobe, as conexões novas
//! esperam em vez de receber "conexão recusada". Se não compilar, a versão anterior continua no ar.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context as _, Result, bail};

/// Pastas e arquivos observados, relativos à raiz do projeto. `web/` fica com o Vite.
const WATCHED_DIRS: [&str; 3] = ["src", "config", "db/migrations"];
const WATCHED_FILES: [&str; 4] = ["db/schema.rs", "build.rs", "Cargo.toml", "Cargo.lock"];

/// Mais arquivos observados: além disso, o resto é ignorado (projeto anômalo, link para `/`…).
const MAX_FILES: usize = 50_000;

/// Intervalo entre as varreduras e o tempo sem mudanças antes de recompilar.
const POLL: Duration = Duration::from_millis(400);
const SETTLE: Duration = Duration::from_millis(250);

/// Quanto uma conexão espera a aplicação subir antes de desistir.
const CONNECT_PATIENCE: Duration = Duration::from_secs(120);

/// Quanto a aplicação tem para encerrar depois de cada pedido (fim da entrada, `SIGTERM`).
const STOP_GRACE: Duration = Duration::from_secs(10);

/// Mesma variável do `rors-web` (ADR 0051): com `stdin`, a aplicação encerra quando a entrada
/// padrão chega ao fim.
const SUPERVISOR_ENV: &str = "RORS_DEV_SUPERVISOR";

/// Para onde as conexões vão agora.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Upstream {
    /// Compilando ou subindo: as conexões esperam.
    Starting,
    /// A aplicação escuta nesta porta local.
    Ready(u16),
    /// Sem aplicação no ar (a primeira compilação falhou ou ela parou): as conexões recebem `503`.
    Down,
}

type Shared = Arc<Mutex<Upstream>>;

fn current(state: &Shared) -> Upstream {
    *state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn set(state: &Shared, value: Upstream) {
    *state.lock().unwrap_or_else(PoisonError::into_inner) = value;
}

/// Opções de `rors server`.
#[derive(Debug)]
pub(crate) struct Options {
    pub root: PathBuf,
    pub port: Option<u16>,
    pub env: Option<String>,
    pub worker: Worker,
}

/// O worker de jobs embutido no `serve` da aplicação.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Worker {
    /// Como a configuração manda (`jobs.worker_in_server`, que o `rors g job` liga em
    /// `development`).
    FromConfig,
    /// `--no-worker`: desligado, qualquer que seja a configuração.
    Off,
}

impl Worker {
    /// A variável que a aplicação recebe, se houver.
    pub(crate) fn env(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::FromConfig => None,
            Self::Off => Some(("RORS__JOBS__WORKER_IN_SERVER", "false")),
        }
    }
}

/// Roda até o Ctrl-C. A aplicação encerra junto: pelo sinal, que chega ao grupo de processos, ou
/// pelo fim da entrada padrão dela quando a CLI some.
pub(crate) fn run(opts: &Options) -> Result<ExitCode> {
    let package = crate::generate::crate_name(&opts.root)?;
    println!("  ▸ compilando {package}…");
    let mut binary = loop {
        if let Some(binary) = build(&opts.root, &package)? {
            break binary;
        }
        println!("  ✗ a compilação falhou; corrija e salve para tentar de novo");
        let (path, _) = wait_for_change(&opts.root, &scan(&opts.root), &[]);
        println!("  ✎ {} → recompilando", path.display());
    };

    let (host, config_port) = app_address(&binary, opts.env.as_deref())?;
    let port = opts.port.unwrap_or(config_port);
    let listener = TcpListener::bind((host.as_str(), port)).with_context(|| {
        format!("não foi possível escutar em {host}:{port} (porta em uso?); use `rors server --port <outra>`")
    })?;
    let public = listener.local_addr().context("endereço do servidor")?;
    let state: Shared = Arc::new(Mutex::new(Upstream::Starting));
    let accept_state = Arc::clone(&state);
    thread::spawn(move || accept_loop(&listener, &accept_state));

    println!("  ▸ app      http://{}  (recompila ao salvar; a porta fica aberta nos reinícios)", display(public));
    let mut child = start(&binary, opts.env.as_deref(), opts.worker, &state)?;
    let mut snapshot = scan(&opts.root);
    loop {
        let (changed, next) = wait_for_change_or_exit(&opts.root, &snapshot, &mut child, &state);
        snapshot = next;
        let Some(changed) = changed else { continue };
        println!("  ✎ {} → recompilando", changed.display());
        let started = Instant::now();
        match build(&opts.root, &package)? {
            Some(new) => {
                binary = new;
                stop(&mut child);
                set(&state, Upstream::Starting);
                child = start(&binary, opts.env.as_deref(), opts.worker, &state)?;
                println!("  ✔ reiniciado em {:.1}s", started.elapsed().as_secs_f64());
            }
            None => println!("  ✗ a compilação falhou; a versão anterior continua no ar"),
        }
        // O que mudou durante a compilação entra na próxima volta.
        snapshot = scan(&opts.root);
    }
}

fn display(addr: SocketAddr) -> String {
    if addr.ip().is_unspecified() { format!("localhost:{}", addr.port()) } else { addr.to_string() }
}

/// `cargo build`, com os erros renderizados no terminal. `None` se não compilou.
fn build(root: &Path, package: &str) -> Result<Option<PathBuf>> {
    let output = Command::new("cargo")
        .current_dir(root)
        .args(["build", "--message-format=json-render-diagnostics"])
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .context("não foi possível executar `cargo` (está no PATH?)")?;
    if !output.status.success() {
        return Ok(None);
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    match executable(&stdout, package) {
        Some(path) => Ok(Some(path)),
        None => bail!("o `cargo build` não produziu o binário `{package}` (src/main.rs)"),
    }
}

#[derive(serde::Deserialize)]
struct CargoMessage {
    reason: String,
    target: Option<CargoTarget>,
    executable: Option<PathBuf>,
}

#[derive(serde::Deserialize)]
struct CargoTarget {
    name: String,
    kind: Vec<String>,
}

/// O executável do pacote nas mensagens JSON do `cargo build`.
pub(crate) fn executable(messages: &str, package: &str) -> Option<PathBuf> {
    let bins: Vec<(String, PathBuf)> = messages
        .lines()
        .filter_map(|line| serde_json::from_str::<CargoMessage>(line).ok())
        .filter(|m| m.reason == "compiler-artifact")
        .filter_map(|m| {
            let target = m.target?;
            target.kind.iter().any(|k| k == "bin").then_some((target.name, m.executable?))
        })
        .collect();
    let wanted = package.replace('_', "-");
    bins.iter()
        .find(|(name, _)| *name == package || *name == wanted)
        .or_else(|| if bins.len() == 1 { bins.first() } else { None })
        .map(|(_, path)| path.clone())
}

/// `server.host` e `server.port` efetivos, lidos do próprio binário.
fn app_address(binary: &Path, env: Option<&str>) -> Result<(String, u16)> {
    let mut cmd = Command::new(binary);
    cmd.args(["config", "show", "--json"]);
    if let Some(env) = env {
        cmd.args(["--env", env]);
    }
    let output = cmd.output().with_context(|| format!("executando {}", binary.display()))?;
    if !output.status.success() {
        bail!("a aplicação não iniciou: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    parse_address(&String::from_utf8_lossy(&output.stdout))
}

#[derive(serde::Deserialize)]
struct ConfigEntry {
    key: String,
    value: String,
}

/// `server.host` e `server.port` na saída de `config show --json`.
pub(crate) fn parse_address(json: &str) -> Result<(String, u16)> {
    let entries: Vec<ConfigEntry> = serde_json::from_str(json).context("saída de `config show --json`")?;
    let value = |key: &str| entries.iter().find(|e| e.key == key).map(|e| e.value.trim_matches('"').to_owned());
    let host = value("server.host").unwrap_or_else(|| "127.0.0.1".to_owned());
    let port = value("server.port").and_then(|p| p.parse().ok()).unwrap_or(3000);
    Ok((host, port))
}

/// Sobe a aplicação numa porta local livre. O estado passa a `Ready` quando ela aceita conexões.
fn start(binary: &Path, env: Option<&str>, worker: Worker, state: &Shared) -> Result<Child> {
    let port = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).context("porta local livre")?.port();
    let mut cmd = Command::new(binary);
    cmd.arg("serve").env("RORS__SERVER__HOST", "127.0.0.1").env("RORS__SERVER__PORT", port.to_string());
    if let Some((key, value)) = worker.env() {
        cmd.env(key, value);
    }
    // A CLI segura a outra ponta da entrada padrão da aplicação: se a CLI sumir por qualquer
    // motivo (`SIGTERM` só nela, `SIGKILL`, a IDE parando a tarefa), o sistema fecha o pipe e a
    // aplicação encerra sozinha, em vez de ficar órfã com a porta e o banco.
    cmd.env(SUPERVISOR_ENV, "stdin").stdin(Stdio::piped());
    if let Some(env) = env {
        cmd.args(["--env", env]);
    }
    let child = cmd.spawn().with_context(|| format!("executando {}", binary.display()))?;
    set(state, Upstream::Ready(port));
    Ok(child)
}

/// Pede para a aplicação encerrar com o desligamento gracioso dela e, depois do prazo, encerra à
/// força. O pedido é fechar a entrada padrão (vale em qualquer sistema); um `SIGTERM` cobre a
/// aplicação compilada com uma versão do framework anterior a isso.
fn stop(child: &mut Child) {
    drop(child.stdin.take());
    if exited_within(child, STOP_GRACE) {
        return;
    }
    #[cfg(unix)]
    {
        // `kill -TERM`: o std só envia `SIGKILL`, e o projeto não usa `unsafe`.
        let asked = Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if asked && exited_within(child, STOP_GRACE) {
            return;
        }
    }
    // Já encerrado ou sem `kill`: o erro de "processo não existe" não importa aqui.
    let _ = child.kill();
    let _ = child.wait();
}

fn exited_within(child: &mut Child, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    false
}

/// Arquivos observados e a assinatura (data e tamanho) de cada um.
pub(crate) type Snapshot = BTreeMap<PathBuf, (Option<SystemTime>, u64)>;

pub(crate) fn scan(root: &Path) -> Snapshot {
    scan_with(root, &[])
}

/// Como [`scan`], com mais pastas (o `rors test --watch` observa também `tests/`).
pub(crate) fn scan_with(root: &Path, extra: &[&str]) -> Snapshot {
    let mut files = Snapshot::new();
    let mut pending: Vec<PathBuf> = WATCHED_DIRS.iter().chain(extra).map(|d| root.join(d)).collect();
    for file in WATCHED_FILES {
        add(&mut files, root, &root.join(file));
    }
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            if files.len() >= MAX_FILES {
                return files;
            }
            let path = entry.path();
            // `file_type` não segue links simbólicos: um link para fora não é varrido.
            match entry.file_type() {
                Ok(t) if t.is_dir() => pending.push(path),
                Ok(t) if t.is_file() => add(&mut files, root, &path),
                _ => {}
            }
        }
    }
    files
}

fn add(files: &mut Snapshot, root: &Path, path: &Path) {
    if let Ok(meta) = std::fs::symlink_metadata(path)
        && meta.is_file()
    {
        let rel = path.strip_prefix(root).unwrap_or(path).to_path_buf();
        files.insert(rel, (meta.modified().ok(), meta.len()));
    }
}

/// O primeiro arquivo criado, alterado ou apagado entre duas varreduras.
pub(crate) fn changed(before: &Snapshot, after: &Snapshot) -> Option<PathBuf> {
    after
        .iter()
        .find(|(path, sig)| before.get(*path) != Some(*sig))
        .map(|(path, _)| path.clone())
        .or_else(|| before.keys().find(|path| !after.contains_key(*path)).cloned())
}

/// Espera uma mudança e que os arquivos parem de mudar (um editor grava em etapas).
pub(crate) fn wait_for_change(root: &Path, snapshot: &Snapshot, extra: &[&str]) -> (PathBuf, Snapshot) {
    let mut current = snapshot.clone();
    loop {
        thread::sleep(POLL);
        let next = scan_with(root, extra);
        if let Some(path) = changed(&current, &next) {
            return (path, settle(root, next, extra));
        }
        current = next;
    }
}

fn settle(root: &Path, mut last: Snapshot, extra: &[&str]) -> Snapshot {
    loop {
        thread::sleep(SETTLE);
        let next = scan_with(root, extra);
        if changed(&last, &next).is_none() {
            return next;
        }
        last = next;
    }
}

/// Como [`wait_for_change`], mas também percebe a aplicação que parou sozinha.
fn wait_for_change_or_exit(
    root: &Path,
    snapshot: &Snapshot,
    child: &mut Child,
    state: &Shared,
) -> (Option<PathBuf>, Snapshot) {
    let mut current = snapshot.clone();
    loop {
        thread::sleep(POLL);
        if current_is_up(state)
            && let Ok(Some(status)) = child.try_wait()
        {
            set(state, Upstream::Down);
            // Saída limpa é o Ctrl-C, que chega também à CLI: só uma falha merece aviso.
            if !status.success() {
                println!("  ✗ a aplicação parou ({status}); salve um arquivo para recompilar e subir de novo");
            }
        }
        let next = scan(root);
        if let Some(path) = changed(&current, &next) {
            return (Some(path), settle(root, next, &[]));
        }
        current = next;
    }
}

fn current_is_up(state: &Shared) -> bool {
    matches!(current(state), Upstream::Ready(_))
}

/// Aceita conexões e repassa cada uma numa thread.
pub(crate) fn accept_loop(listener: &TcpListener, state: &Shared) {
    for stream in listener.incoming().flatten() {
        let state = Arc::clone(state);
        thread::spawn(move || forward(stream, &state, CONNECT_PATIENCE));
    }
}

/// Liga o cliente à aplicação, esperando por ela até `patience`.
pub(crate) fn forward(client: TcpStream, state: &Shared, patience: Duration) {
    let deadline = Instant::now() + patience;
    let upstream = loop {
        match current(state) {
            Upstream::Ready(port) => {
                if let Ok(upstream) = TcpStream::connect(("127.0.0.1", port)) {
                    break upstream;
                }
            }
            Upstream::Down => return unavailable(client),
            Upstream::Starting => {}
        }
        if Instant::now() >= deadline {
            return unavailable(client);
        }
        thread::sleep(Duration::from_millis(50));
    };
    pipe(client, upstream);
}

/// `503` em texto: a aplicação não está no ar (a compilação falhou ou ela parou).
fn unavailable(mut client: TcpStream) {
    // Lê o pedido antes de responder: fechar com bytes não lidos faria o sistema mandar um
    // RST, e o cliente perderia a resposta.
    let _ = client.set_read_timeout(Some(Duration::from_millis(200)));
    let mut request = [0u8; 8 * 1024];
    let _ = client.read(&mut request);
    let body = "a aplicação não está no ar: veja o erro no terminal do `rors server` e salve para tentar de novo\n";
    let response = format!(
        "HTTP/1.1 503 Service Unavailable\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: {}\r\n\
         retry-after: 1\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    // O cliente pode já ter desistido: não há a quem avisar.
    let _ = client.write_all(response.as_bytes());
    let _ = client.shutdown(Shutdown::Both);
}

/// Copia os bytes nos dois sentidos até um lado fechar.
fn pipe(client: TcpStream, upstream: TcpStream) {
    let (Ok(client_read), Ok(upstream_read)) = (client.try_clone(), upstream.try_clone()) else { return };
    let to_app = thread::spawn(move || copy(client_read, upstream));
    copy(upstream_read, client);
    let _ = to_app.join();
}

fn copy(mut from: TcpStream, mut to: TcpStream) {
    let mut buf = [0u8; 16 * 1024];
    loop {
        match from.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let Some(chunk) = buf.get(..n) else { break };
                if to.write_all(chunk).is_err() {
                    break;
                }
            }
        }
    }
    // Fim de um sentido: o outro lado recebe o EOF.
    let _ = to.shutdown(Shutdown::Write);
    let _ = from.shutdown(Shutdown::Read);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O `start` de um script que o teste acabou de gravar. Outro teste pode fazer `fork`
    /// enquanto o arquivo ainda está aberto para escrita aqui; até o filho dele fazer o próprio
    /// `exec`, executar o script falha com `ETXTBSY`. Só esse erro é tentado de novo.
    #[cfg(unix)]
    fn start_script(app: &Path, worker: Worker, state: &Shared) -> Child {
        let busy = |e: &anyhow::Error| {
            e.chain().any(|c| {
                c.downcast_ref::<std::io::Error>().is_some_and(|io| io.kind() == std::io::ErrorKind::ExecutableFileBusy)
            })
        };
        let mut attempts = 0;
        loop {
            match start(app, None, worker, state) {
                Err(e) if busy(&e) && attempts < 100 => {
                    attempts += 1;
                    std::thread::sleep(Duration::from_millis(10));
                }
                other => return other.unwrap(),
            }
        }
    }

    /// A aplicação recebe `RORS_DEV_SUPERVISOR=stdin` e a entrada num pipe que a CLI segura:
    /// fechar a entrada é o pedido de encerramento. O script falso sai com `0` só se encontrou a
    /// variável e a entrada chegou ao fim; um `SIGTERM` o encerraria por sinal, sem sucesso.
    #[cfg(unix)]
    #[test]
    fn the_app_is_supervised_through_its_standard_input() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("app");
        std::fs::write(&app, "#!/bin/sh\n[ \"$RORS_DEV_SUPERVISOR\" = stdin ] || exit 3\ncat >/dev/null\nexit 0\n")
            .unwrap();
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
        let state: Shared = Arc::new(Mutex::new(Upstream::Starting));
        let mut child = start_script(&app, Worker::FromConfig, &state);
        assert!(child.stdin.is_some(), "a CLI segura a outra ponta");
        let started = Instant::now();
        stop(&mut child);
        assert!(started.elapsed() < STOP_GRACE, "encerrou pelo fim da entrada, sem esperar o prazo");
        assert_eq!(child.wait().unwrap().code(), Some(0));
    }

    /// `--no-worker` desliga o worker pela variável, que vence a configuração; sem a opção, a
    /// aplicação não recebe a variável e segue o `jobs.worker_in_server` dela.
    #[cfg(unix)]
    #[test]
    fn no_worker_turns_the_embedded_worker_off_for_the_app() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        for (worker, expected) in [(Worker::Off, "false"), (Worker::FromConfig, "unset")] {
            let app = dir.path().join(expected);
            let script = format!(
                "#!/bin/sh\ncat >/dev/null\n[ \"${{RORS__JOBS__WORKER_IN_SERVER-unset}}\" = {expected} ] || exit 3\nexit 0\n"
            );
            std::fs::write(&app, script).unwrap();
            std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
            let state: Shared = Arc::new(Mutex::new(Upstream::Starting));
            let mut child = start_script(&app, worker, &state);
            stop(&mut child);
            assert_eq!(child.wait().unwrap().code(), Some(0), "{worker:?}");
        }
    }

    #[test]
    fn the_package_binary_comes_from_the_cargo_messages() {
        let messages = r#"{"reason":"compiler-artifact","target":{"name":"loja","kind":["lib"]},"executable":null}
{"reason":"compiler-artifact","target":{"name":"helper","kind":["bin"]},"executable":"/t/debug/helper"}
{"reason":"compiler-artifact","target":{"name":"loja","kind":["bin"]},"executable":"/t/debug/loja"}
{"reason":"build-finished","success":true}"#;
        assert_eq!(executable(messages, "loja"), Some(PathBuf::from("/t/debug/loja")));
        let one = r#"{"reason":"compiler-artifact","target":{"name":"minha-loja","kind":["bin"]},"executable":"/t/m"}"#;
        assert_eq!(executable(one, "minha_loja"), Some(PathBuf::from("/t/m")));
        assert_eq!(executable("not json\n", "loja"), None);
    }

    #[test]
    fn the_address_comes_from_config_show() {
        let json = r#"[{"key":"server.host","value":"\"0.0.0.0\"","source":"padrão"},
                      {"key":"server.port","value":"4000","source":"config/development.toml"}]"#;
        assert_eq!(parse_address(json).unwrap(), ("0.0.0.0".to_owned(), 4000));
        assert_eq!(parse_address("[]").unwrap(), ("127.0.0.1".to_owned(), 3000));
        assert!(parse_address("x").is_err());
    }

    #[test]
    fn scans_see_created_changed_and_removed_files_but_not_the_rest() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("src/features")).unwrap();
        std::fs::create_dir_all(root.join("web/src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "a").unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]").unwrap();
        let first = scan(root);
        assert!(first.contains_key(Path::new("src/lib.rs")) && first.contains_key(Path::new("Cargo.toml")));

        std::fs::write(root.join("web/src/App.tsx"), "x").unwrap();
        assert_eq!(changed(&first, &scan(root)), None, "web/ é do Vite");

        std::fs::write(root.join("src/features/mod.rs"), "pub mod a;").unwrap();
        assert_eq!(changed(&first, &scan(root)), Some(PathBuf::from("src/features/mod.rs")));
        let second = scan(root);
        std::fs::write(root.join("src/lib.rs"), "ab").unwrap();
        assert_eq!(changed(&second, &scan(root)), Some(PathBuf::from("src/lib.rs")));
        let third = scan(root);
        std::fs::remove_file(root.join("src/features/mod.rs")).unwrap();
        assert_eq!(changed(&third, &scan(root)), Some(PathBuf::from("src/features/mod.rs")));
    }

    fn proxy(state: &Shared) -> SocketAddr {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::clone(state);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = Arc::clone(&state);
                thread::spawn(move || forward(stream, &state, Duration::from_secs(5)));
            }
        });
        addr
    }

    /// Aplicação de mentira: responde `ok:` e o que recebeu, e fecha.
    fn echo_app() -> u16 {
        let app = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = app.local_addr().unwrap().port();
        thread::spawn(move || {
            for mut stream in app.incoming().flatten() {
                let mut buf = [0u8; 64];
                let n = stream.read(&mut buf).unwrap();
                stream.write_all(b"ok:").unwrap();
                stream.write_all(&buf[..n]).unwrap();
            }
        });
        port
    }

    fn ask(addr: SocketAddr, message: &[u8]) -> String {
        let mut client = TcpStream::connect(addr).unwrap();
        client.write_all(message).unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        reply
    }

    #[test]
    fn a_connection_made_while_the_app_starts_waits_for_it() {
        let state: Shared = Arc::new(Mutex::new(Upstream::Starting));
        let addr = proxy(&state);
        let later = Arc::clone(&state);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            set(&later, Upstream::Ready(echo_app()));
        });
        assert_eq!(ask(addr, b"oi"), "ok:oi");
    }

    #[test]
    fn a_ready_port_that_does_not_answer_yet_is_retried() {
        // A porta é escolhida antes de a aplicação escutar nela.
        let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let state: Shared = Arc::new(Mutex::new(Upstream::Ready(port)));
        let addr = proxy(&state);
        let later = Arc::clone(&state);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            // Solta, a porta volta para o sistema: no Windows, outra conexão da suíte (que roda
            // em paralelo) pode tê-la pegado nesse meio tempo (`AddrInUse`). Aí a aplicação
            // escuta numa porta nova; as tentativas na primeira, que não responde, são as mesmas.
            let app = TcpListener::bind(("127.0.0.1", port)).unwrap_or_else(|_| {
                let app = TcpListener::bind(("127.0.0.1", 0)).unwrap();
                set(&later, Upstream::Ready(app.local_addr().unwrap().port()));
                app
            });
            let (mut stream, _) = app.accept().unwrap();
            let mut buf = [0u8; 8];
            let n = stream.read(&mut buf).unwrap();
            stream.write_all(&buf[..n]).unwrap();
        });
        assert_eq!(ask(addr, b"eco"), "eco");
    }

    #[test]
    fn without_an_app_the_connection_gets_a_503() {
        let state: Shared = Arc::new(Mutex::new(Upstream::Down));
        let reply = ask(proxy(&state), b"GET / HTTP/1.1\r\n\r\n");
        // Mensagens fixas: o que veio da rede não vai para a saída do teste.
        assert!(reply.starts_with("HTTP/1.1 503 Service Unavailable\r\n"), "a resposta não começa com o status 503");
        assert!(reply.contains("rors server"), "a resposta 503 não sugere o `rors server`");
    }
}
