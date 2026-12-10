//! Consultas ao banco feitas durante uma requisição, agrupadas pelo SQL (ADR 0036).
//!
//! A camada web abre um escopo por requisição ([`QueryLog::scope`]) e a camada de dados
//! registra cada consulta com [`record`]. Fora de um escopo, [`record`] não faz nada, e
//! [`is_active`] deixa quem registra evitar até a cópia do SQL.
//!
//! O SQL é o do Record, com marcadores (`?`, `$1`): os valores nunca são guardados.
//! Consultas em tasks criadas com `tokio::spawn` ficam fora do escopo.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::Serialize;

/// Modelos de SQL distintos guardados por requisição; os demais só entram nos totais.
pub const MAX_TEMPLATES: usize = 50;

/// SQL guardado com no máximo este número de bytes.
pub const MAX_SQL: usize = 1024;

tokio::task_local! {
    static CURRENT: Arc<QueryLog>;
}

/// Coletor de uma requisição.
#[derive(Debug, Default)]
pub struct QueryLog {
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    order: Vec<String>,
    templates: HashMap<String, Template>,
    count: u64,
    total: Duration,
    untracked: u64,
}

#[derive(Debug, Default, Clone, Copy)]
struct Template {
    count: u64,
    total: Duration,
    errors: u64,
}

/// Uma consulta repetida, com o mesmo SQL.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct QueryTemplate {
    pub sql: String,
    /// Quantas vezes rodou.
    pub count: u64,
    /// Tempo somado, em ms.
    pub total_ms: f64,
    /// Execuções que falharam.
    pub errors: u64,
    /// `SELECT` repetido pelo menos o limite de vezes: provável N+1.
    pub n_plus_one: bool,
}

/// Resumo das consultas de uma requisição.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[non_exhaustive]
pub struct QuerySummary {
    /// Consultas executadas.
    pub count: u64,
    /// Tempo somado, em ms.
    pub total_ms: f64,
    /// Por SQL, na ordem da primeira execução (até [`MAX_TEMPLATES`]).
    pub templates: Vec<QueryTemplate>,
    /// Consultas de modelos além de [`MAX_TEMPLATES`], só contadas no total.
    pub untracked: u64,
}

impl QuerySummary {
    /// Os modelos marcados como N+1.
    pub fn n_plus_one(&self) -> impl Iterator<Item = &QueryTemplate> {
        self.templates.iter().filter(|t| t.n_plus_one)
    }
}

/// Se a execução atual está dentro de um escopo que registra consultas.
pub fn is_active() -> bool {
    CURRENT.try_with(|_| ()).is_ok()
}

/// Registra uma consulta no escopo atual; fora de um escopo, não faz nada.
pub fn record(sql: &str, elapsed: Duration, ok: bool) {
    // `Err` só fora de um escopo: nada a registrar.
    let _ = CURRENT.try_with(|log| log.push(sql, elapsed, ok));
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1_000_000.0).round() / 1000.0
}

/// Corta `s` em até `max` bytes, sem partir um caractere.
fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    format!("{}…", s.get(..end).unwrap_or_default())
}

fn is_select(sql: &str) -> bool {
    let head = sql.trim_start().get(..6).unwrap_or_default();
    head.eq_ignore_ascii_case("select")
}

impl QueryLog {
    /// Coletor vazio.
    pub fn new() -> Self {
        Self::default()
    }

    /// Roda `future` com este coletor como o escopo atual.
    pub async fn scope<F: Future>(self: Arc<Self>, future: F) -> F::Output {
        CURRENT.scope(self, future).await
    }

    fn push(&self, sql: &str, elapsed: Duration, ok: bool) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.count = inner.count.saturating_add(1);
        inner.total = inner.total.saturating_add(elapsed);
        let sql = truncate(sql.trim(), MAX_SQL);
        if !inner.templates.contains_key(&sql) {
            if inner.templates.len() >= MAX_TEMPLATES {
                inner.untracked = inner.untracked.saturating_add(1);
                return;
            }
            inner.order.push(sql.clone());
        }
        let t = inner.templates.entry(sql).or_default();
        t.count = t.count.saturating_add(1);
        t.total = t.total.saturating_add(elapsed);
        if !ok {
            t.errors = t.errors.saturating_add(1);
        }
    }

    /// O resumo até agora; `threshold` é o número de execuções do mesmo `SELECT` que marca um
    /// provável N+1 (`0` não marca nenhum).
    pub fn summary(&self, threshold: u64) -> QuerySummary {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let templates = inner
            .order
            .iter()
            .filter_map(|sql| {
                let t = inner.templates.get(sql)?;
                Some(QueryTemplate {
                    sql: sql.clone(),
                    count: t.count,
                    total_ms: ms(t.total),
                    errors: t.errors,
                    n_plus_one: threshold > 0 && t.count >= threshold && is_select(sql),
                })
            })
            .collect();
        QuerySummary { count: inner.count, total_ms: ms(inner.total), templates, untracked: inner.untracked }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn queries_are_grouped_by_sql_inside_the_scope_only() {
        record("SELECT 1", Duration::from_millis(1), true);
        assert!(!is_active());

        let log = Arc::new(QueryLog::new());
        Arc::clone(&log)
            .scope(async {
                assert!(is_active());
                for _ in 0..3 {
                    record("SELECT * FROM t WHERE id = ?", Duration::from_millis(2), true);
                }
                record("  INSERT INTO t (a) VALUES (?)", Duration::from_millis(1), false);
            })
            .await;

        let s = log.summary(3);
        assert_eq!(s.count, 4);
        assert_eq!(s.total_ms, 7.0);
        assert_eq!(s.templates.len(), 2);
        let select = &s.templates[0];
        assert_eq!((select.count, select.total_ms, select.n_plus_one), (3, 6.0, true));
        let insert = &s.templates[1];
        assert_eq!(insert.sql, "INSERT INTO t (a) VALUES (?)");
        assert_eq!((insert.errors, insert.n_plus_one), (1, false));
        assert_eq!(s.n_plus_one().count(), 1);

        assert!(!log.summary(4).templates[0].n_plus_one, "abaixo do limite");
        assert!(!log.summary(0).templates[0].n_plus_one, "0 desliga");
    }

    #[tokio::test]
    async fn templates_and_sql_are_bounded() {
        let log = Arc::new(QueryLog::new());
        Arc::clone(&log)
            .scope(async {
                for i in 0..(MAX_TEMPLATES + 5) {
                    record(&format!("SELECT {i}"), Duration::ZERO, true);
                }
                record(&"x".repeat(MAX_SQL * 2), Duration::ZERO, true);
            })
            .await;
        let s = log.summary(2);
        assert_eq!(s.templates.len(), MAX_TEMPLATES);
        assert_eq!(s.untracked, 6);
        assert_eq!(s.count, u64::try_from(MAX_TEMPLATES).unwrap() + 6);
        assert!(truncate(&"é".repeat(MAX_SQL), 5).len() <= 5 + "…".len());
    }

    #[test]
    fn select_detection_ignores_case_and_space() {
        assert!(is_select("  select * from t"));
        assert!(is_select("SELECT 1"));
        assert!(!is_select("UPDATE t SET a = 1"));
        assert!(!is_select("sel"));
    }
}
