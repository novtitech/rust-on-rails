use rors::prelude::*;

/// Tabela do agendador dos jobs com `cron` (ADR 0046).
#[migration("20261208100000_create_rors_job_schedules")]
fn create_rors_job_schedules(m: &mut Migration) {
    rors::jobs::create_job_schedules_table(m);
}
