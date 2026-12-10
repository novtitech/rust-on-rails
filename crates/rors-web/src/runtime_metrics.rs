//! Métricas do runtime Tokio e do processo no `/metrics` (ADR 0165).
//!
//! O runtime vem da API estável do Tokio (`RuntimeMetrics`). A memória residente e o tempo de CPU
//! do processo vêm do `/proc/self` e só existem no Linux; nos demais sistemas, as séries são
//! omitidas, e não publicadas com zero. O início do processo (`process_start_time_seconds`,
//! ADR 0245) é marcado no boot e existe em todo sistema.

use std::fmt::Write as _;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// Quando o processo subiu, em segundos desde a época Unix: marcado no boot com o `/metrics`.
static STARTED: OnceLock<f64> = OnceLock::new();

/// Marca o início do processo; só a primeira chamada vale.
pub(crate) fn mark_start() {
    // Um relógio antes de 1970 não tem início a publicar.
    if let Ok(since) = SystemTime::now().duration_since(UNIX_EPOCH) {
        let _ = STARTED.set(since.as_secs_f64()); // Já marcado: o primeiro valor fica.
    }
}

/// Tiques por segundo dos tempos de `/proc/self/stat` (`USER_HZ`): o kernel expõe 100 ao
/// espaço do usuário em todas as arquiteturas suportadas, independente do `HZ` interno.
const USER_HZ: f64 = 100.0;

/// As séries do runtime e do processo, no formato de exposição do Prometheus.
pub(crate) async fn render() -> String {
    let mut out = String::new();
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        let m = handle.metrics();
        gauge(&mut out, "rors_runtime_workers", "Threads de trabalho do runtime Tokio.", m.num_workers());
        gauge(&mut out, "rors_runtime_alive_tasks", "Tarefas vivas no runtime Tokio.", m.num_alive_tasks());
        gauge(
            &mut out,
            "rors_runtime_global_queue_depth",
            "Tarefas na fila global do runtime Tokio, esperando uma thread.",
            m.global_queue_depth(),
        );
    }
    if let Some(started) = STARTED.get() {
        let _ = writeln!(out, "# HELP process_start_time_seconds Início do processo, em segundos desde a época Unix.");
        let _ = writeln!(out, "# TYPE process_start_time_seconds gauge");
        let _ = writeln!(out, "process_start_time_seconds {started}");
    }
    // A leitura do `/proc` é I/O síncrono: fora das threads do runtime.
    let process = tokio::task::spawn_blocking(read_process).await.ok().flatten();
    if let Some(process) = process {
        let _ = writeln!(out, "# HELP process_resident_memory_bytes Memória residente do processo.");
        let _ = writeln!(out, "# TYPE process_resident_memory_bytes gauge");
        let _ = writeln!(out, "process_resident_memory_bytes {}", process.resident_bytes);
        let _ = writeln!(out, "# HELP process_cpu_seconds_total Tempo de CPU do processo (usuário e sistema).");
        let _ = writeln!(out, "# TYPE process_cpu_seconds_total counter");
        let _ = writeln!(out, "process_cpu_seconds_total {}", process.cpu_seconds);
    }
    out
}

fn gauge(out: &mut String, name: &str, help: &str, value: usize) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} gauge");
    let _ = writeln!(out, "{name} {value}");
}

/// Memória e CPU do processo.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Process {
    resident_bytes: u64,
    cpu_seconds: f64,
}

#[cfg(target_os = "linux")]
fn read_process() -> Option<Process> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    Some(Process { resident_bytes: resident_bytes(&status)?, cpu_seconds: cpu_seconds(&stat)? })
}

#[cfg(not(target_os = "linux"))]
fn read_process() -> Option<Process> {
    None
}

/// `VmRSS` de `/proc/self/status`, em bytes (o arquivo traz kB).
#[cfg_attr(not(any(target_os = "linux", test)), expect(dead_code, reason = "só o Linux tem `/proc`"))]
fn resident_bytes(status: &str) -> Option<u64> {
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
    let mut parts = line.split_whitespace();
    let kib: u64 = parts.next()?.parse().ok()?;
    (parts.next()? == "kB").then_some(())?;
    kib.checked_mul(1024)
}

/// `utime + stime` de `/proc/self/stat`, em segundos. O nome do programa (2º campo) vem entre
/// parênteses e pode ter espaços: os campos são contados depois do último `)`.
#[cfg_attr(not(any(target_os = "linux", test)), expect(dead_code, reason = "só o Linux tem `/proc`"))]
fn cpu_seconds(stat: &str) -> Option<f64> {
    let (_, rest) = stat.rsplit_once(')')?;
    // Depois do `)`: estado (3º campo) … `utime` (14º) e `stime` (15º).
    let mut fields = rest.split_whitespace().skip(11);
    let utime: u64 = fields.next()?.parse().ok()?;
    let stime: u64 = fields.next()?.parse().ok()?;
    #[expect(clippy::cast_precision_loss, reason = "tiques de CPU cabem com folga na mantissa de um f64")]
    let ticks = utime.saturating_add(stime) as f64;
    Some(ticks / USER_HZ)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resident_memory_comes_from_vm_rss_in_kilobytes() {
        let status = "Name:\trors\nVmPeak:\t  9000 kB\nVmRSS:\t    2048 kB\nThreads:\t4\n";
        assert_eq!(resident_bytes(status), Some(2048 * 1024));
        assert_eq!(resident_bytes("Name:\tx\n"), None);
        assert_eq!(resident_bytes("VmRSS:\t 12 MB\n"), None, "só kB");
        assert_eq!(resident_bytes("VmRSS:\t abc kB\n"), None);
    }

    #[test]
    fn cpu_time_adds_user_and_system_ticks_after_the_program_name() {
        // O nome pode ter espaços e `)`: os campos contam depois do último `)`.
        let stat = "4242 (meu app) x) S 1 4242 4242 0 -1 4194560 300 0 0 0 250 50 0 0 20 0 4 0 100 0";
        assert_eq!(cpu_seconds(stat), Some(3.0));
        assert_eq!(cpu_seconds("4242 (app) S 1 2"), None, "campos faltando");
        assert_eq!(cpu_seconds("sem parênteses"), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_runtime_series_are_rendered_and_the_process_ones_only_on_linux() {
        let text = render().await;
        assert!(text.contains("rors_runtime_workers 2\n"), "{text}");
        assert!(text.contains("# TYPE rors_runtime_alive_tasks gauge"), "{text}");
        assert!(text.contains("rors_runtime_global_queue_depth "), "{text}");
        assert_eq!(text.contains("process_resident_memory_bytes "), cfg!(target_os = "linux"), "{text}");
        assert_eq!(text.contains("process_cpu_seconds_total "), cfg!(target_os = "linux"), "{text}");
    }

    #[tokio::test]
    async fn the_start_time_is_marked_once_at_boot() {
        mark_start();
        let first = *STARTED.get().expect("marcado");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64();
        assert!(first > 1.7e9 && first <= now, "{first}");
        mark_start();
        assert_eq!(STARTED.get(), Some(&first), "o primeiro valor fica");
        let text = render().await;
        assert!(text.contains("# TYPE process_start_time_seconds gauge\n"), "{text}");
        assert!(text.contains(&format!("process_start_time_seconds {first}\n")), "{text}");
    }
}
