use rors::prelude::*;

/// Colunas da unicidade de jobs (`#[job(unique_for = "…")]`, ADR 0045).
#[migration("20261208090000_add_job_uniqueness")]
fn add_job_uniqueness(m: &mut Migration) {
    rors::jobs::add_job_uniqueness(m);
}
