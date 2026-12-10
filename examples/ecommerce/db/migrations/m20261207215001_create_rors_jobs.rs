use rors::prelude::*;

/// Fila dos jobs em segundo plano, como o envio de e-mails (gerada por `rors generate auth`).
#[migration("20261207215001_create_rors_jobs")]
fn create_rors_jobs(m: &mut Migration) {
    rors::jobs::create_jobs_table(m);
    rors::jobs::add_job_uniqueness(m);
    rors::jobs::create_job_schedules_table(m);
}
