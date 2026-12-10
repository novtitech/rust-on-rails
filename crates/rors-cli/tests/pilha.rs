//! O `rors` roda com a pilha de 1 MiB que a thread principal tem no Windows.
//!
//! No Linux a thread principal tem 8 MiB; o `ulimit -s` reproduz aqui o limite do Windows, onde
//! o `Cli::parse` de um build de depuração estourava a pilha antes de qualquer saída.

#![cfg(unix)]

use std::process::Command;

#[test]
fn the_cli_runs_with_the_one_mib_main_stack_of_windows() {
    let out = Command::new("sh")
        .args(["-c", "ulimit -s 1024 && exec \"$0\" --version", env!("CARGO_BIN_EXE_rors")])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("rors "));
}
