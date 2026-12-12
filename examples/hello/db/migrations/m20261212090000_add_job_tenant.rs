use rors::prelude::*;

/// Coluna do tenant dos jobs (ADR 0390): o job enfileirado numa requisição com tenant roda nele.
#[migration("20261212090000_add_job_tenant")]
fn add_job_tenant(m: &mut Migration) {
    rors::jobs::add_job_tenant(m);
}
