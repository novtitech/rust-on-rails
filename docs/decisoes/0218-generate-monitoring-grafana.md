# 0218. `rors generate monitoring --grafana`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0217](0217-generate-monitoring-prometheus.md), [ADR 0034](0034-metricas-de-jobs-e-banco.md), [ADR 0111](0111-duracao-das-operacoes-no-banco.md), [ADR 0112](0112-contadores-de-jobs.md), [ADR 0165](0165-metricas-de-runtime.md), [docs/10 §10.7](../10-observabilidade.md#107-grafana)

## Contexto

O `rors g monitoring --prometheus` (ADR 0217) gera as regras e os alertas, mas cada time ainda montava os dashboards do Grafana à mão, painel a painel, com o risco de errar o nome de uma métrica ou de somar em dobro uma série que toda instância publica. A docs/10 §10.7 planeja `rors g monitoring --grafana` com dashboards como código, em JSON provisionável.

## Decisão

1. **`rors generate monitoring --grafana [--dry-run] [--json]`** cria, sem sobrescrever:
   - `deploy/monitoring/grafana/dashboards/overview.json`, `database.json`, `jobs.json` e `runtime.json`;
   - `deploy/monitoring/grafana/provisioning/dashboards.yaml`: provisionamento por arquivo, com `allowUiUpdates: false` e `disableDeletion: true`, para que a fonte da verdade seja o JSON do repositório.

   `--prometheus` e `--grafana` podem vir juntos; sem nenhum dos dois, o comando pede a escolha. Um gera sem depender do outro.
2. **Os quatro dashboards**, sobre as métricas que o `/metrics` publica hoje:

   | Dashboard | Painéis |
   |---|---|
   | Visão geral | requisições por segundo, fração de `5xx` e p99 por rota modelo; p50, p95 e p99 do app; respostas por status; requisições em andamento |
   | Banco | conexões do pool por estado e o máximo; uso do pool por instância; operações por segundo e p95 por operação; prováveis N+1 por rota |
   | Jobs | profundidade por fila e estado; espera do job pronto mais antigo; enfileirados e falhas por segundo; p95 da duração por job; sucesso da coleta |
   | Runtime | instâncias no ar; memória e CPU do processo; tarefas vivas, fila global e workers do Tokio |
3. **Seletor com o `job` do app**, o mesmo das regras do ADR 0217, montado num só lugar do gerador. As séries das filas vêm do banco e toda instância as publica, por isso os painéis usam `max`, não `sum`. O nome do job chega como `exported_job`.
4. **Fonte de dados por variável:** cada painel usa `${datasource}`, uma variável do tipo `datasource` filtrada para Prometheus, e o dashboard não traz o `uid` de uma fonte de dados de um ambiente.
5. **`uid` estável e curto:** `<app>-<dashboard>`, com o nome do app cortado para o `uid` caber nos 40 caracteres do Grafana. Os dashboards se ligam pela tag do app.
6. **Fora deste incremento:**
   - os dashboards de SLOs e error budget (dependem de `config/slo.toml`, §10.8);
   - os de tempo real, segurança e IA (dependem de métricas que o `/metrics` ainda não publica);
   - deploys anotados (os reinícios chegaram no [ADR 0245](0245-reinicios-anotados-nos-dashboards.md)), o `ConfigMap` para o sidecar do Grafana no Kubernetes e o `rors observability up`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um só dashboard com tudo | Fica lento e difícil de ler; o Grafana liga os quatro pela tag |
| `uid` de uma fonte de dados fixa | Quebra em todo Grafana que não tenha essa fonte com o mesmo `uid` |
| Painéis de SLO com metas fixas | Mostrariam um error budget de uma meta que o time não escolheu |
| `ConfigMap` com o JSON | Seria uma segunda cópia de cada dashboard para manter igual; fica para quando o deploy em Kubernetes for gerado |

## Consequências

- Um projeto ganha os dashboards no primeiro deploy, sem montar painel à mão.
- Uma métrica renomeada no `/metrics` precisa acompanhar o gerador; o teste da lista de métricas aponta a divergência, como no ADR 0217.
- Os testes conferem a estrutura: JSON válido, `uid` único e curto, painéis na grade sem sobreposição, e toda consulta sobre uma métrica publicada com o `job` do app. Os dashboards não foram carregados num Grafana no ambiente desta mudança.
