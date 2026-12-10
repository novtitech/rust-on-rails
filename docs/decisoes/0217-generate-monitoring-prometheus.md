# 0217. `rors generate monitoring --prometheus`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0028](0028-metricas-prometheus.md), [ADR 0034](0034-metricas-de-jobs-e-banco.md), [ADR 0111](0111-duracao-das-operacoes-no-banco.md), [docs/10 §10.6](../10-observabilidade.md#106-prometheus)

## Contexto

O `/metrics` publica a duração das requisições por rota modelo, as filas de jobs, o pool e as operações do banco e o runtime. Cada time ainda precisava escrever, do zero, as regras do Prometheus que transformam isso em taxa, erro, latência e alertas, e o `ServiceMonitor` que coleta o `/metrics` com o token. É fácil errar o nome de uma métrica ou de um rótulo, e o alerta nunca dispara. A docs/10 §10.6 planeja `rors g monitoring --prometheus` com o `ServiceMonitor`, as regras de gravação e as de alerta.

## Decisão

1. **`rors generate monitoring --prometheus [--dry-run] [--json]`** cria, sem sobrescrever:
   - `deploy/monitoring/prometheus/rules.yml`: regras para o `rule_files` do Prometheus;
   - `deploy/monitoring/kubernetes/service-monitor.yaml`: o `ServiceMonitor` do Prometheus Operator;
   - `deploy/monitoring/kubernetes/prometheus-rule.yaml`: o `PrometheusRule` com as mesmas regras.
2. **Regras de gravação** por rota modelo: a taxa de requisições, a fração de `5xx` e a latência p50, p95 e p99, a partir de `http_server_request_duration_seconds`.
3. **Alertas** com limites de partida, para o time ajustar:

   | Alerta | Condição | Severidade |
   |---|---|---|
   | `RorsTargetDown` | `up == 0` por 5 min | `critical` |
   | `RorsHighErrorRate` | mais de 5% de `5xx` por 10 min | `critical` |
   | `RorsHighLatency` | p99 acima de 1 s por 10 min | `warning` |
   | `RorsJobsFailing` | mais de 5 falhas em 30 min numa fila | `warning` |
   | `RorsJobsQueueStuck` | o job pronto mais antigo espera mais de 5 min | `warning` |
   | `RorsDbPoolSaturated` | mais de 90% das conexões em uso por 10 min | `warning` |
   | `RorsMetricsCollectorFailing` | o `/metrics` não lê as filas por 10 min | `warning` |

   Cada alerta tem um resumo e uma descrição em pt-BR que dizem por onde começar.
4. **Só métricas que existem:** as regras usam só nomes e rótulos que o `/metrics` publica hoje, e um teste confere a lista. O `job` das regras é o nome da crate com `-` no lugar de `_`, o mesmo que o `ServiceMonitor` dá ao alvo (`jobLabel: app.kubernetes.io/name`). O nome do job de `rors_jobs_failed_total` chega ao Prometheus como `exported_job`, porque o `job` é do alvo do scrape.
5. **Token fora do arquivo:** o `ServiceMonitor` lê o bearer do Secret `<app>-metrics` (chave `token`), e o comentário mostra como criá-lo com o mesmo valor de `RORS__METRICS__TOKEN`. Nenhum segredo entra no repositório.
6. **Fora deste incremento:** os dashboards do Grafana (`--grafana`) e os alertas de burn rate dos SLOs de `config/slo.toml` (§10.8), que dependem de o arquivo de SLOs existir. Sem `--prometheus`, o comando diz o que escolher.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só o `PrometheusRule` | Quem roda o Prometheus fora do Kubernetes (systemd, Compose) usa o `rules.yml`; as duas cópias saem do mesmo texto |
| Alertas de burn rate fixos, sem `config/slo.toml` | Um SLO inventado pelo gerador alertaria sobre uma meta que o time não escolheu |
| Seletor sem `job` | Regras de dois apps no mesmo Prometheus se misturariam |
| Conferir as regras com o `promtool` nos testes | Exigiria o binário do Prometheus no CI do framework; o teste confere a estrutura e as métricas, e o próximo passo do comando é o `promtool check rules` |

## Consequências

- Um projeto ganha alertas úteis no primeiro deploy, sobre as métricas que o framework já publica.
- Uma métrica renomeada no `/metrics` precisa acompanhar o gerador; o teste da lista de métricas aponta a divergência.
- As duas cópias das regras precisam mudar juntas, e o comentário do `PrometheusRule` diz isso.
- As regras foram conferidas como YAML. O `promtool` não rodou no ambiente desta mudança: o próximo passo do comando pede que o time o rode.
