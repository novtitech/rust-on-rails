# 0356. Métricas dos eventos de domínio

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0346](0346-eventos-de-dominio-pela-fila-de-jobs.md), [ADR 0347](0347-fila-por-assinante.md), [ADR 0112](0112-contadores-de-jobs.md), [docs/10](../10-observabilidade.md)

## Contexto

O docs/10 lista as métricas de negócio como "`#[metric]` em eventos de domínio: `orders_placed_total{payment_method}`". Os eventos chegaram no [ADR 0346](0346-eventos-de-dominio-pela-fila-de-jobs.md), entregues pela fila de jobs. O `/metrics` mostrava só o job `rors.DeliverEvent`, que junta as entregas de todos os eventos e assinantes: não dizia quantos pedidos foram pagos nem qual assinante está falhando.

## Decisão

1. **Três contadores do processo, publicados no `/metrics` junto dos de jobs** (com `.jobs()`, como no [ADR 0112](0112-contadores-de-jobs.md)):
   - `rors_events_emitted_total{event}`: as publicações (`emit`), com ou sem assinantes;
   - `rors_events_delivered_total{event,subscriber}`: as entregas que o assinante concluiu;
   - `rors_events_failed_total{event,subscriber}`: as tentativas de entrega que falharam.
2. **Os rótulos são o `Event::NAME` e o nome do assinante**, `&'static str` do código compilado. A cardinalidade é a do número de eventos e assinantes do binário, e nenhum dado do evento vira rótulo. Os valores passam pelo escape de rótulos do `/metrics`.
3. **Cada contador conta no processo que fez o trabalho.** A publicação conta no `emit`, também quando a transação é desfeita depois, como o `rors_jobs_enqueued_total`. A entrega conta no worker que a executou. Uma entrega cujo assinante sumiu do binário conta só no `rors_jobs_failed_total` do `rors.DeliverEvent`, porque o nome dela não é do código.
4. **O `#[metric]` com rótulos tirados dos campos do evento** (`payment_method`) fica para depois. O `rors_events_emitted_total` já dá a contagem por evento sem código, e um contador da aplicação (`rors::metrics::Counter`, [ADR 0212](0212-metricas-da-aplicacao.md)) cobre os rótulos de negócio, chamado dentro de um assinante.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só o contador do job `rors.DeliverEvent` | Junta todos os eventos e assinantes; não aponta o assinante que falha |
| Rótulos dos campos do evento já neste incremento | Exige escolher, na declaração, campos de cardinalidade baixa e validar isso na compilação; é o `#[metric]` planejado |
| Contar a publicação só depois do commit | O `emit` não sabe quando a transação do chamador termina; o contador dos jobs tem a mesma regra, documentada |

## Consequências

- **Positivas:**
  - cada evento tem a sua taxa de publicação, e cada assinante, as entregas e as falhas, sem código na aplicação.
- **Negativas e riscos:**
  - um `emit` numa transação desfeita conta como publicado.
- **Migração e compatibilidade:**
  - aditiva: séries novas no `/metrics`, que só aparecem depois da primeira publicação ou entrega.
- **Fora deste incremento:**
  - o `#[metric]` com rótulos dos campos do evento;
  - os painéis dos eventos nos dashboards gerados (chegaram no ADR 0357).

## Verificação

- **Teste unitário em `crates/rors-core/src/event_metrics.rs`:** `emissions_and_deliveries_are_counted_per_event_and_subscriber`.
- **Teste de ponta a ponta em `examples/hello/tests/metrics.rs`:** `emitted_events_and_their_deliveries_are_counted_by_event_and_subscriber` publica dois `AuditRequested`, roda as entregas e confere no `/metrics`:
  - as publicações;
  - as entregas de cada assinante;
  - a falha do assinante que recusa `falhar`;
  - a ausência dos dados do evento no texto.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o `emit` sem registrar a publicação;
  - a entrega sem registro;
  - o resultado da entrega invertido;
  - o `/metrics` sem os contadores de eventos.
