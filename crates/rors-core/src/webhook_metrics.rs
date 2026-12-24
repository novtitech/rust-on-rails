//! Contadores dos webhooks enviados deste processo, para o `/metrics` (ADR 0427).
//!
//! O `rors-webhooks` registra cada tentativa de entrega com [`record`]; o `/metrics` lê
//! [`snapshot`]. Os rótulos são o nome do destino, que vem de `[outgoing_webhooks.<nome>]`, e o
//! motivo da falha, de uma lista fixa ([`Failure`]). A URL, o evento e o corpo nunca viram
//! rótulo. A cardinalidade é a dos destinos da configuração vezes os motivos, com teto de
//! [`MAX_SERIES`] séries.

use std::sync::{Mutex, PoisonError};

/// Teto de séries: uma série nova acima dele é descartada (os destinos vêm da configuração, então
/// o teto só pesa com uma configuração fora do comum).
pub const MAX_SERIES: usize = 1024;

/// Por que uma tentativa de entrega falhou, o rótulo `reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Failure {
    /// O host resolveu para um endereço que não é público (`RORS-HOOK-002`).
    PrivateAddress,
    /// O host não resolveu.
    Dns,
    /// A conexão TCP falhou.
    Connect,
    /// O TLS com quem recebe falhou.
    Tls,
    /// A conversa HTTP falhou ou quem recebe não respondeu.
    Http,
    /// O prazo do destino estourou.
    Timeout,
    /// Quem recebe respondeu fora de 2xx.
    Status,
    /// A URL, o cabeçalho ou a requisição eram inválidos.
    Invalid,
}

impl Failure {
    /// O valor do rótulo `reason`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PrivateAddress => "private_address",
            Self::Dns => "dns",
            Self::Connect => "connect",
            Self::Tls => "tls",
            Self::Http => "http",
            Self::Timeout => "timeout",
            Self::Status => "status",
            Self::Invalid => "invalid",
        }
    }
}

/// O resultado de uma tentativa de entrega.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Delivered,
    Failed(Failure),
}

/// Uma série em um instante: entregas (`reason` vazio) ou falhas de um motivo, para um destino.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct WebhookStats {
    pub destination: String,
    /// `None` nas entregas concluídas; o motivo nas falhas.
    pub failure: Option<Failure>,
    pub count: u64,
}

static SERIES: Mutex<Vec<WebhookStats>> = Mutex::new(Vec::new());

/// Registra uma tentativa de entrega ao destino `destination`.
pub fn record(destination: &str, outcome: Outcome) {
    let failure = match outcome {
        Outcome::Delivered => None,
        Outcome::Failed(reason) => Some(reason),
    };
    // Um pânico com a trava não deixa os contadores inválidos: cada atualização é completa.
    let mut series = SERIES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(stats) = series.iter_mut().find(|s| s.destination == destination && s.failure == failure) {
        stats.count = stats.count.saturating_add(1);
    } else if series.len() < MAX_SERIES {
        series.push(WebhookStats { destination: destination.to_owned(), failure, count: 1 });
    }
}

/// As séries deste processo, em ordem de destino e motivo (entregas antes das falhas).
pub fn snapshot() -> Vec<WebhookStats> {
    let mut series = SERIES.lock().unwrap_or_else(PoisonError::into_inner).clone();
    series.sort_by(|a, b| (&a.destination, a.failure).cmp(&(&b.destination, b.failure)));
    series
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempts_are_counted_per_destination_and_reason() {
        // Destinos só deste teste: os contadores são do processo.
        record("teste_b", Outcome::Delivered);
        record("teste_a", Outcome::Failed(Failure::Timeout));
        record("teste_a", Outcome::Delivered);
        record("teste_a", Outcome::Delivered);
        record("teste_a", Outcome::Failed(Failure::Timeout));
        record("teste_a", Outcome::Failed(Failure::PrivateAddress));
        let seen: Vec<_> = snapshot()
            .into_iter()
            .filter(|s| s.destination.starts_with("teste_"))
            .map(|s| (s.destination, s.failure.map(Failure::as_str), s.count))
            .collect();
        let expected = [
            ("teste_a".to_owned(), None, 2),
            ("teste_a".to_owned(), Some("private_address"), 1),
            ("teste_a".to_owned(), Some("timeout"), 2),
            ("teste_b".to_owned(), None, 1),
        ];
        assert_eq!(seen, expected);
    }
}
