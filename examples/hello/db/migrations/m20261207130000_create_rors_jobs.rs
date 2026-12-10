use rors::prelude::*;

/// Fila dos jobs em segundo plano (`.jobs()`, ADR 0022).
#[migration("20261207130000_create_rors_jobs")]
fn create_rors_jobs(m: &mut Migration) {
    rors::jobs::create_jobs_table(m);
}
