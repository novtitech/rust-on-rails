//! Consultas por requisição e detector de N+1 (ADR 0036).

use std::sync::Arc;

use axum::extract::{MatchedPath, Request};
use axum::response::{IntoResponse, Response};
use rors_core::NPlusOneMode;
use rors_core::query_log::{QueryLog, QuerySummary};

use crate::AppError;
use crate::metrics::{HttpMetrics, method_label};
use crate::middleware::{Inner, Next};

/// Camada que abre o coletor de consultas de cada requisição.
#[derive(Debug)]
pub(crate) struct QueryTracking {
    /// Já resolvido pelo ambiente: `Warn`, `Raise` ou `Off` (só para o painel).
    mode: NPlusOneMode,
    threshold: u64,
    /// Conta os N+1 em `rors_db_n_plus_one_total`, com `/metrics` ligado (ADR 0084).
    metrics: Option<Arc<HttpMetrics>>,
}

impl QueryTracking {
    pub(crate) fn new(mode: NPlusOneMode, threshold: u64, metrics: Option<Arc<HttpMetrics>>) -> Self {
        Self { mode, threshold, metrics }
    }

    pub(crate) async fn track<S: Inner>(self: Arc<Self>, req: Request, next: Next<S>) -> Response {
        let method = req.method().clone();
        let matched = req.extensions().get::<MatchedPath>().cloned();
        let route = matched.as_ref().map_or_else(|| req.uri().path().to_owned(), |p| p.as_str().to_owned());
        let log = Arc::new(QueryLog::new());
        let mut response = Arc::clone(&log).scope(next.run(req)).await;
        let summary = log.summary(self.threshold);
        if let Some(metrics) = &self.metrics
            && matches!(self.mode, NPlusOneMode::Warn | NPlusOneMode::Raise)
        {
            let found = u64::try_from(summary.n_plus_one().count()).unwrap_or(u64::MAX);
            if found > 0 {
                // Sem rota registrada, o caminho real ficaria fora do rótulo (cardinalidade).
                metrics.record_n_plus_one(method_label(&method), matched.as_ref().map(MatchedPath::as_str), found);
            }
        }
        if let Some(message) = self.check(&summary, method.as_str(), &route)
            && self.mode == NPlusOneMode::Raise
        {
            response = AppError::internal(message).with_code("RORS-DB-020").into_response();
        }
        // Para o painel, que fica por fora desta camada.
        response.extensions_mut().insert(summary);
        response
    }

    /// Avisa no log cada N+1 e devolve a mensagem do primeiro; `None` sem N+1 ou com o modo
    /// `Off`.
    fn check(&self, summary: &QuerySummary, method: &str, route: &str) -> Option<String> {
        if !matches!(self.mode, NPlusOneMode::Warn | NPlusOneMode::Raise) {
            return None;
        }
        let mut first = None;
        for t in summary.n_plus_one() {
            tracing::warn!(
                target: "rors.n_plus_one",
                code = "RORS-DB-020",
                method,
                route,
                sql = %t.sql,
                count = t.count,
                "provável N+1"
            );
            first.get_or_insert_with(|| {
                format!(
                    "Provável N+1 em {method} {route}: `{}` rodou {} vezes nesta requisição. Carregue a \
                     associação para a lista inteira com `.with(tabela::associacao)` ou busque os registros \
                     de uma vez com `eq_any` (docs/04 §4.9); se a repetição é intencional, ajuste \
                     `database.n_plus_one_threshold`.",
                    t.sql, t.count
                )
            });
        }
        first
    }
}
