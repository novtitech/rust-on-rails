//! Contadores dos eventos de domínio deste processo, para o `/metrics` (ADR 0356).
//!
//! O `rors-jobs` registra cada evento publicado com [`emitted`] e cada entrega a um assinante com
//! [`delivered`]; o `/metrics` lê [`snapshot`]. Os rótulos são o `Event::NAME` e o nome do
//! assinante, ambos `&'static str` do código compilado: a cardinalidade é a do número de eventos
//! e assinantes do binário, e nenhum dado do evento entra. Registrar só aloca na primeira vez de
//! cada série.

use std::sync::{Mutex, PoisonError};

/// Os contadores de um evento, em um instante.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EventStats {
    pub event: &'static str,
    /// Publicações (`emit`) deste processo, com ou sem assinantes.
    pub emitted: u64,
}

/// Os contadores das entregas de um evento a um assinante, em um instante.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SubscriberStats {
    pub event: &'static str,
    pub subscriber: &'static str,
    /// Entregas que o assinante concluiu neste processo.
    pub delivered: u64,
    /// Tentativas de entrega que falharam neste processo (o assinante devolveu erro ou os dados
    /// não eram do evento).
    pub failed: u64,
}

/// O resultado de uma tentativa de entrega.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Failed,
}

static EVENTS: Mutex<Vec<EventStats>> = Mutex::new(Vec::new());
static SUBSCRIBERS: Mutex<Vec<SubscriberStats>> = Mutex::new(Vec::new());

/// Registra um evento publicado.
pub fn emitted(event: &'static str) {
    // Um pânico com a trava não deixa os contadores inválidos: cada atualização é completa.
    let mut series = EVENTS.lock().unwrap_or_else(PoisonError::into_inner);
    match series.iter_mut().find(|s| s.event == event) {
        Some(stats) => stats.emitted = stats.emitted.saturating_add(1),
        None => series.push(EventStats { event, emitted: 1 }),
    }
}

/// Registra uma tentativa de entrega de `event` ao assinante `subscriber`.
pub fn delivered(event: &'static str, subscriber: &'static str, outcome: Outcome) {
    let mut series = SUBSCRIBERS.lock().unwrap_or_else(PoisonError::into_inner);
    let index = series.iter().position(|s| s.event == event && s.subscriber == subscriber).unwrap_or_else(|| {
        series.push(SubscriberStats { event, subscriber, delivered: 0, failed: 0 });
        series.len().saturating_sub(1)
    });
    if let Some(stats) = series.get_mut(index) {
        match outcome {
            Outcome::Done => stats.delivered = stats.delivered.saturating_add(1),
            Outcome::Failed => stats.failed = stats.failed.saturating_add(1),
        }
    }
}

/// Os eventos que este processo publicou e as entregas que fez, em ordem de nome.
pub fn snapshot() -> (Vec<EventStats>, Vec<SubscriberStats>) {
    let mut events = EVENTS.lock().unwrap_or_else(PoisonError::into_inner).clone();
    events.sort_by(|a, b| a.event.cmp(b.event));
    let mut subscribers = SUBSCRIBERS.lock().unwrap_or_else(PoisonError::into_inner).clone();
    subscribers.sort_by(|a, b| (a.event, a.subscriber).cmp(&(b.event, b.subscriber)));
    (events, subscribers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emissions_and_deliveries_are_counted_per_event_and_subscriber() {
        // Nomes só deste teste: os contadores são do processo.
        emitted("teste.A");
        emitted("teste.A");
        emitted("teste.B");
        delivered("teste.A", "teste::um", Outcome::Done);
        delivered("teste.A", "teste::um", Outcome::Failed);
        delivered("teste.A", "teste::um", Outcome::Done);
        delivered("teste.A", "teste::dois", Outcome::Failed);
        let (events, subscribers) = snapshot();
        let events: Vec<_> =
            events.into_iter().filter(|s| s.event.starts_with("teste.")).map(|s| (s.event, s.emitted)).collect();
        assert_eq!(events, [("teste.A", 2), ("teste.B", 1)]);
        let subscribers: Vec<_> = subscribers
            .into_iter()
            .filter(|s| s.event.starts_with("teste."))
            .map(|s| (s.subscriber, s.delivered, s.failed))
            .collect();
        assert_eq!(subscribers, [("teste::dois", 0, 1), ("teste::um", 2, 1)]);
    }
}
