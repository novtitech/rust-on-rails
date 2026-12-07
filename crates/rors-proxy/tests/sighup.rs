//! O `SIGHUP` do `systemctl reload rors-proxy` (o `ExecReload` da unidade) nunca encerra o
//! proxy, nem sem HTTPS (ADR 0063).
#![cfg(unix)]
#![expect(clippy::expect_used, clippy::unwrap_used, reason = "testes: falhar cedo é o comportamento desejado")]

use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::PermissionsExt as _;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

fn signal(pid: u32, name: &str) {
    let status = Command::new("kill").args([format!("-{name}"), pid.to_string()]).status().expect("kill");
    assert!(status.success());
}

#[test]
fn a_plain_http_proxy_survives_a_reload_signal() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let d = dir.path().display();
    let config = dir.path().join("proxy.toml");
    std::fs::write(
        &config,
        format!(
            "[server]\nhttp = \"127.0.0.1:0\"\ncontrol = \"{d}/control.sock\"\nstate = \"{d}/state.json\"\n\n\
             [[apps]]\nname = \"loja\"\nhosts = [\"loja.test\"]\nupstream = \"127.0.0.1:9\"\n"
        ),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_rors-proxy"))
        .args(["run", "--config"])
        .arg(&config)
        .env("RUST_LOG", "info")
        .env("NO_COLOR", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("sobe o rors-proxy");
    let (tx, rx) = mpsc::channel();
    let stdout = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let wait_for = |needle: &str| loop {
        let line = rx.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| panic!("sem `{needle}` no log"));
        if line.contains(needle) {
            break;
        }
    };
    wait_for("rors-proxy iniciado");
    signal(child.id(), "HUP");
    wait_for("não há certificados a recarregar");
    assert!(child.try_wait().unwrap().is_none(), "o SIGHUP não pode encerrar o proxy");
    signal(child.id(), "TERM");
    assert!(child.wait().unwrap().success());
}
