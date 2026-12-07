# 0034. Métricas de filas de jobs e do pool do banco, coletadas no scrape (M6.7)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/10 §10.3](../10-observabilidade.md#103-métricas), [ADR 0022](0022-jobs-no-banco.md), [ADR 0028](0028-metricas-prometheus.md)

## Contexto

O `/metrics` (ADR 0028) mede só o HTTP. O docs/10 pede também a saturação dos jobs (`rors_jobs_queue_depth`, `rors_jobs_queue_latency`) e o uso do pool de conexões (`db.client.connection.count{state}`). São as métricas que dizem se o worker está dando conta e se o pool está no limite.

O worker costuma rodar num processo separado (`<app> worker`, `<app>-worker.service`), que não tem servidor HTTP. Contadores na memória do worker nunca seriam lidos pelo Prometheus, e os do processo web não veem os jobs que outro processo executa.

A fila já está no banco (`rors_jobs`, ADR 0022), e o `JobsAdmin::status` já agrupa os jobs por fila e estado para o `<app> jobs status`.

## Decisão

1. **Coleta na hora do scrape.** O `GET /metrics` passa a acrescentar:

   | Métrica | Tipo | Rótulos | Origem |
   |---------|------|---------|--------|
   | `rors_jobs_queue_depth` | gauge | `queue`, `state` (`ready`, `scheduled`, `running`, `failed`) | `JobsAdmin::status`, uma consulta agrupada em `rors_jobs` |
   | `rors_jobs_queue_latency_seconds` | gauge | `queue` | Espera do job pronto mais antigo (`0` sem jobs prontos) |
   | `rors_metrics_collector_success` | gauge | `collector="jobs"` | `1` se a consulta funcionou, `0` se falhou ou passou do prazo |
   | `db_client_connection_count` | gauge | `db_client_connection_state` (`idle`, `used`) | Pool de conexões deste processo |
   | `db_client_connection_max` | gauge | — | `database.pool.max_connections` |

   - As métricas de jobs vêm do banco, então valem para todos os workers, de qualquer processo.
   - Os nomes do pool seguem as convenções semânticas do OpenTelemetry (`db.client.connection.count` e o atributo `db.client.connection.state`).
   - Sem `.jobs()`, não há métricas de jobs. Sem banco, não há métricas do pool.
2. **Contratos novos no `rors-core`:**
   - `QueueStatus.oldest_ready_at_ms`, preenchido por um `MIN(run_at)` dos prontos na mesma consulta, com `with_oldest_ready_at_ms`. O `jobs status --json` ganha o campo quando há jobs prontos;
   - `PoolStats` (`open`, `idle`, `max`, `used()`);
   - `DatabaseAdmin::pool_stats`, com implementação padrão `None`, implementado no `rors-record` pelo pool do `sqlx`.
3. **Limites:**
   - a consulta dos jobs usa o prazo do `web.ready_timeout` (padrão 3 s). Passou do prazo ou falhou: `rors_metrics_collector_success{collector="jobs"} 0`, sem as séries dos jobs, e o motivo vai só para o log `rors.metrics`, nunca para a resposta;
   - a coleta só roda depois da checagem de acesso: quem recebe `404` não gera consultas;
   - no máximo 100 filas entram nas métricas.
4. **Fora deste incremento:**
   - `db.client.operation.duration` e `db.client.connection.wait_time`, que exigem medir cada consulta;
   - os contadores `rors_jobs_enqueued_total`, `rors_jobs_failed_total` e `rors_jobs_duration`, que precisam de um caminho do worker até o Prometheus (OTLP ou pushgateway);
   - o detector de N+1;
   - o painel `/_rors`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Contadores na memória do worker | O worker em outro processo não é lido pelo Prometheus. Ficaria certo só com o worker dentro do `serve` |
| Servidor `/metrics` no processo do worker | Mais uma porta e mais uma configuração de acesso para cada worker. Fica para o OTLP, que resolve para todos os papéis |
| Atualizar os gauges dos jobs em segundo plano (a cada N s) | Consulta o banco mesmo sem ninguém lendo, e o valor fica atrasado. No scrape, a frequência é a do Prometheus |
| Prazo próprio em `[metrics]` | Mais uma chave para o mesmo fim. O `web.ready_timeout` já limita as checagens do banco no `/ready` |

## Consequências

- **Positivas:**
  - fila crescendo, jobs falhos e espera alta aparecem no Prometheus sem código no app;
  - o pool perto do máximo também aparece, antes de virar `RORS-DB` por tempo de espera;
  - um alerta em `rors_metrics_collector_success == 0` avisa que a coleta falhou.
- **Negativas e riscos:**
  - cada scrape faz uma consulta agrupada em `rors_jobs`, que usa o índice `(queue, run_at)` e é barata com a fila pequena. Com centenas de milhares de jobs parados, ela cresce junto, o que já é um sinal de problema;
  - o pool é o deste processo. Com várias instâncias, some no Prometheus (`sum by (instance)`).
- **Migração e compatibilidade:**
  - `QueueStatus` ganhou um campo. Ele é `#[non_exhaustive]` e é montado com `QueueStatus::new`, que preenche o campo com `None`;
  - `DatabaseAdmin` ganhou um método com implementação padrão;
  - o `endpoint` do `/metrics` agora é assíncrono, um detalhe interno.
