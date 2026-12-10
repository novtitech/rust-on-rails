//! Subprocessos com prazo e saída limitada (`rors verify` e as ferramentas do `rors mcp`).

use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Quanto de cada saída (stdout e stderr) é guardado: o final, onde ficam os erros.
pub(crate) const MAX_OUTPUT: usize = 4 * 1024 * 1024;

/// Executa `cmd` com stdin vazio e stdout/stderr capturados. `Ok(None)` se passar de `timeout`
/// (o processo é encerrado). Os pipes são lidos em threads, para que um filho verboso não
/// trave, e cada um guarda só os últimos [`MAX_OUTPUT`] bytes.
pub(crate) fn output_with_timeout(cmd: Command, timeout: Duration) -> std::io::Result<Option<Output>> {
    output_with_stdin(cmd, Stdio::null(), timeout)
}

/// Como [`output_with_timeout`], com `stdin` dado (por exemplo, a saída de outro processo).
pub(crate) fn output_with_stdin(mut cmd: Command, stdin: Stdio, timeout: Duration) -> std::io::Result<Option<Output>> {
    let mut child = cmd.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let out = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            let stdout = out.join().unwrap_or_default();
            let stderr = err.join().unwrap_or_default();
            return Ok(Some(Output { status, stdout, stderr }));
        }
        if Instant::now() >= deadline {
            // Pode ter terminado entre as duas chamadas: o erro do `kill` não importa, e o
            // `wait` recolhe o processo de qualquer forma. As threads de leitura não são
            // esperadas: um neto (o app do `cargo run`) pode manter os pipes abertos; elas
            // terminam quando ele sair.
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn drain(pipe: Option<Box<dyn Read + Send>>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let Some(mut pipe) = pipe else { return kept };
        let mut chunk = vec![0_u8; 64 * 1024];
        // Erro de leitura só encurta a saída mostrada.
        while let Ok(n) = pipe.read(&mut chunk) {
            let Some(read) = chunk.get(..n).filter(|r| !r.is_empty()) else { break };
            kept.extend_from_slice(read);
            if kept.len() > MAX_OUTPUT {
                let excess = kept.len() - MAX_OUTPUT;
                kept.drain(..excess);
            }
        }
        kept
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut cmd = if cfg!(windows) { Command::new("powershell") } else { Command::new("sh") };
        cmd.args(if cfg!(windows) { ["-Command", script] } else { ["-c", script] });
        cmd
    }

    #[test]
    fn slow_commands_are_killed_at_the_deadline() {
        let start = Instant::now();
        let sleep = if cfg!(windows) { "Start-Sleep 30" } else { "sleep 30" };
        assert!(output_with_timeout(shell(sleep), Duration::from_millis(200)).unwrap().is_none());
        assert!(start.elapsed() < Duration::from_secs(10));
        // O prazo só precisa ser curto no comando que deve ser encerrado. Aqui ele é folgado e o
        // Windows usa o `cmd`: o `powershell` chegou a levar mais de 10 s para iniciar no CI.
        let echo = if cfg!(windows) {
            let mut cmd = Command::new("cmd");
            cmd.args(["/C", "echo ola"]);
            cmd
        } else {
            shell("echo ola")
        };
        let out = output_with_timeout(echo, Duration::from_secs(60)).unwrap().unwrap();
        assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("ola"));
    }

    #[cfg(unix)]
    #[test]
    fn only_the_tail_of_huge_outputs_is_kept() {
        let out = output_with_timeout(shell("head -c 6000000 /dev/zero; echo FIM"), Duration::from_secs(30))
            .unwrap()
            .unwrap();
        assert_eq!(out.stdout.len(), MAX_OUTPUT);
        assert!(String::from_utf8_lossy(&out.stdout).ends_with("FIM\n"));
    }
}
