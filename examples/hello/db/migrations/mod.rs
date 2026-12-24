//! Migrations de schema, embutidas no binário (`hello db migrate`).
//!
//! Convenção: cada arquivo é `m<AAAAMMDDhhmmss>_<nome>.rs` (o `m` torna o nome um módulo Rust
//! válido), declarado abaixo, e registra uma função com `#[migration("AAAAMMDDhhmmss_nome")]`.
//! Um arquivo não declarado aqui não entra no binário.

mod m20261205120000_create_products;
mod m20261205130000_create_categories;
mod m20261205140000_add_parent_to_categories;
mod m20261207120000_create_rors_sessions;
mod m20261207130000_create_rors_jobs;
mod m20261207140000_create_audit_entries;
mod m20261208090000_add_job_uniqueness;
mod m20261208100000_create_rors_job_schedules;
mod m20261208110000_add_job_priority;
mod m20261209120000_create_rors_idempotency;
mod m20261211120000_create_rors_audits;
mod m20261212090000_add_job_tenant;
mod m20261224120000_create_rors_cache;
