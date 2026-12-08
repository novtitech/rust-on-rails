use rors::prelude::*;

/// Coluna da prioridade de jobs (`#[job(priority = N)]`, ADR 0080).
#[migration("20261208110000_add_job_priority")]
fn add_job_priority(m: &mut Migration) {
    rors::jobs::add_job_priority(m);
}
