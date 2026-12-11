# 0357. Eventos de domínio no dashboard de jobs

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0356](0356-metricas-dos-eventos-de-dominio.md), [ADR 0218](0218-generate-monitoring-grafana.md), [docs/10](../10-observabilidade.md)

## Contexto

O [ADR 0356](0356-metricas-dos-eventos-de-dominio.md) publicou no `/metrics` as publicações e as entregas dos eventos de domínio e deixou os painéis de fora. O `rors g monitoring --grafana` ([ADR 0218](0218-generate-monitoring-grafana.md)) gera um dashboard de jobs, e as entregas dos eventos são jobs.

## Decisão

1. **O dashboard `jobs.json` ganha dois painéis:**
   - "Eventos publicados por segundo": `sum by (event) (rate(rors_events_emitted_total{job="<app>"}[$__rate_interval]))`;
   - "Entregas de eventos por segundo, por assinante": duas séries por par de evento e assinante, as entregas concluídas (`rors_events_delivered_total`) e as falhas (`rors_events_failed_total`).
2. **As taxas são somadas nas instâncias (`sum`),** porque cada processo conta só o que fez, como o "Enfileirados por segundo".
3. **Os painéis ficam no dashboard de jobs, não num dashboard novo.** As entregas são jobs, e a falha de uma entrega aparece também nas falhas do job `rors.DeliverEvent`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um dashboard `events.json` | Mais um arquivo, um `ConfigMap` e um `uid` para dois painéis que dependem da mesma fila |
| Um alerta para as falhas de entrega | As falhas que esgotam as tentativas já aparecem nas falhas dos jobs; um alerta por assinante fica para quando houver uma regra de taxa que faça sentido |

## Consequências

- **Positivas:**
  - o dashboard mostra que evento sai, e que assinante falha, sem consulta escrita à mão.
- **Negativas e riscos:**
  - os painéis ficam vazios num app sem eventos.
- **Migração e compatibilidade:**
  - o `rors g monitoring` não sobrescreve arquivos: um projeto que já gerou o `jobs.json` precisa apagá-lo e gerar de novo para ver os painéis.

## Verificação

- **Teste unitário em `crates/rors-cli/src/monitoring/grafana.rs`:** `the_jobs_dashboard_shows_the_domain_events_and_their_deliveries` confere as consultas e a unidade dos dois painéis. O `every_query_selects_a_published_metric_of_the_app` confere que as três séries estão entre as que o `/metrics` publica.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - um nome de série que o `/metrics` não publica;
  - as falhas agrupadas sem o assinante.
