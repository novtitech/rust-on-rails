//! Readiness (ADR 0029): se esta instância deve receber tráfego agora.
//!
//! Pronta quando o banco responde, não há migration pendente e o processo não está desligando.
//! A resposta traz só o nome e o estado de cada verificação; os detalhes vão para o log.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rors_core::{Ctx, DatabaseAdmin, MigrationState};
use serde::Serialize;

/// Por quanto tempo um resultado vale: muitas sondas seguidas não viram consultas ao banco.
const CACHE_FOR: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Serialize)]
struct Check {
    name: &'static str,
    /// `ok`, `fail`, `timeout`, `pending` ou `shutting_down`.
    status: &'static str,
}

#[derive(Debug, Clone, Serialize)]
struct Report {
    status: &'static str,
    checks: Vec<Check>,
}

impl Report {
    fn ready(&self) -> bool {
        self.checks.iter().all(|c| c.status == "ok")
    }
}

/// Estado do readiness, compartilhado entre a rota e o desligamento.
#[derive(Debug)]
pub(crate) struct Readiness {
    timeout: Duration,
    shutting_down: AtomicBool,
    cache: Mutex<Option<(Instant, Report)>>,
}

impl Readiness {
    pub(crate) fn new(timeout: Duration) -> Self {
        Self { timeout, shutting_down: AtomicBool::new(false), cache: Mutex::new(None) }
    }

    /// Chamado ao receber o sinal de desligamento: a partir daqui, `503`.
    pub(crate) fn begin_shutdown(&self) {
        self.shutting_down.store(true, Ordering::Relaxed);
    }

    pub(crate) async fn respond(&self, ctx: &Ctx) -> Response {
        let report = self.evaluate(ctx).await;
        let status = if report.ready() { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
        let mut response = (status, Json(report)).into_response();
        response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    }

    async fn evaluate(&self, ctx: &Ctx) -> Report {
        if self.shutting_down.load(Ordering::Relaxed) {
            return Report { status: "not_ready", checks: vec![Check { name: "shutdown", status: "shutting_down" }] };
        }
        if let Some((at, report)) = self.cache.lock().unwrap_or_else(PoisonError::into_inner).as_ref()
            && at.elapsed() < CACHE_FOR
        {
            return report.clone();
        }
        let mut checks = Vec::new();
        if let Some(db) = ctx.try_get::<dyn DatabaseAdmin>() {
            self.check_database(db.as_ref(), &mut checks).await;
        }
        let mut report = Report { status: "ready", checks };
        if !report.ready() {
            report.status = "not_ready";
        }
        *self.cache.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), report.clone()));
        report
    }

    async fn check_database(&self, db: &dyn DatabaseAdmin, checks: &mut Vec<Check>) {
        let status = match tokio::time::timeout(self.timeout, db.check()).await {
            Ok(Ok(())) => "ok",
            Ok(Err(e)) => {
                tracing::warn!(target: "rors.ready", check = "database", error = %e, "banco inacessível");
                "fail"
            }
            Err(_) => "timeout",
        };
        checks.push(Check { name: "database", status });
        if status != "ok" {
            return;
        }
        // Só `Pending` conta: uma migration que está no banco e não no código é o binário antigo
        // de um deploy em andamento, que ainda deve servir.
        let status = match tokio::time::timeout(self.timeout, db.status()).await {
            Ok(Ok(list)) if list.iter().any(|m| m.state == MigrationState::Pending) => {
                tracing::warn!(target: "rors.ready", check = "migrations", "há migrations pendentes; rode `db migrate`");
                "pending"
            }
            Ok(Ok(_)) => "ok",
            Ok(Err(e)) => {
                tracing::warn!(target: "rors.ready", check = "migrations", error = %e, "não foi possível ler as migrations");
                "fail"
            }
            Err(_) => "timeout",
        };
        checks.push(Check { name: "migrations", status });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rors_core::admin::{AdminFuture, MigrationInfo};
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    #[derive(Default)]
    struct FakeDb {
        down: bool,
        pending: bool,
        slow: bool,
        calls: AtomicUsize,
    }

    impl DatabaseAdmin for FakeDb {
        fn describe(&self) -> String {
            "fake".into()
        }
        fn check(&self) -> AdminFuture<'_, ()> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move {
                if self.slow {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
                if self.down { Err("conexão recusada".into()) } else { Ok(()) }
            })
        }
        fn migrate(&self) -> AdminFuture<'_, Vec<MigrationInfo>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn rollback(&self, _steps: u32) -> AdminFuture<'_, Vec<MigrationInfo>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn status(&self) -> AdminFuture<'_, Vec<MigrationInfo>> {
            let state = if self.pending { MigrationState::Pending } else { MigrationState::MissingFromCode };
            Box::pin(async move { Ok(vec![MigrationInfo::new(20260101000000, "x", state)]) })
        }
    }

    fn ctx_with(db: FakeDb) -> (Ctx, Arc<FakeDb>) {
        let db = Arc::new(db);
        let mut services = rors_core::Services::default();
        services.insert::<dyn DatabaseAdmin>(db.clone());
        let config = rors_core::ConfigLoader::new(std::env::temp_dir()).env("test").load().unwrap();
        (Ctx::new(config, services), db)
    }

    fn statuses(report: &Report) -> Vec<(&str, &str)> {
        report.checks.iter().map(|c| (c.name, c.status)).collect()
    }

    #[tokio::test]
    async fn ready_with_the_database_up_even_with_migrations_only_in_the_database() {
        let (ctx, _) = ctx_with(FakeDb::default());
        let report = Readiness::new(Duration::from_secs(1)).evaluate(&ctx).await;
        assert_eq!(statuses(&report), [("database", "ok"), ("migrations", "ok")]);
        assert!(report.ready());
    }

    #[tokio::test]
    async fn not_ready_when_the_database_fails_is_slow_or_migrations_are_pending() {
        let (ctx, _) = ctx_with(FakeDb { down: true, ..FakeDb::default() });
        assert_eq!(statuses(&Readiness::new(Duration::from_secs(1)).evaluate(&ctx).await), [("database", "fail")]);
        let (ctx, _) = ctx_with(FakeDb { slow: true, ..FakeDb::default() });
        let report = Readiness::new(Duration::from_millis(50)).evaluate(&ctx).await;
        assert_eq!(statuses(&report), [("database", "timeout")]);
        let (ctx, _) = ctx_with(FakeDb { pending: true, ..FakeDb::default() });
        let report = Readiness::new(Duration::from_secs(1)).evaluate(&ctx).await;
        assert_eq!(statuses(&report), [("database", "ok"), ("migrations", "pending")]);
        assert_eq!(report.status, "not_ready");
    }

    #[tokio::test]
    async fn results_are_cached_briefly_and_shutdown_wins() {
        let (ctx, db) = ctx_with(FakeDb::default());
        let readiness = Readiness::new(Duration::from_secs(1));
        readiness.evaluate(&ctx).await;
        readiness.evaluate(&ctx).await;
        assert_eq!(db.calls.load(Ordering::Relaxed), 1, "a segunda sonda usa o resultado guardado");
        readiness.begin_shutdown();
        assert_eq!(statuses(&readiness.evaluate(&ctx).await), [("shutdown", "shutting_down")]);
    }
}
