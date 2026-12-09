# 0225. Worker escalado pela fila com o KEDA

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0022](0022-jobs-no-banco.md), [ADR 0046](0046-jobs-agendados-cron.md), [ADR 0224](0224-deploy-k8s-kustomize.md), [docs/11 §Kubernetes](../11-deploy.md#kubernetes)

## Contexto

O `rors deploy k8s --eject kustomize` (ADR 0224) gera o worker com uma réplica fixa. A docs/11 planeja escalar o worker pela profundidade da fila com o `ScaledObject` do KEDA e o scaler de PostgreSQL. A CPU não serve de sinal: um worker esperando o banco ou uma API externa fica ocioso de CPU com a fila crescendo. A fila já é uma tabela, `rors_jobs`, com `run_at` em milissegundos, e o worker pega os jobs com `failed_at IS NULL AND run_at <= agora`.

## Decisão

1. **`rors deploy k8s --eject kustomize --keda`** grava também `deploy/k8s/keda.yaml`, com dois recursos:
   - um `TriggerAuthentication`, que lê a conexão (`connection`) do Secret `<app>-keda`;
   - um `ScaledObject`, que aponta para o `<app>-worker`, com o scaler `postgresql`.

   O `keda.yaml` entra na `kustomization.yaml`, e o Deployment do worker sai sem `replicas`: quem decide é o KEDA, e o `kubectl apply` não desfaz a escala.
2. **A métrica é a fila, com o critério do worker:**

   ```sql
   SELECT COUNT(*) FROM rors_jobs WHERE failed_at IS NULL AND run_at <= (EXTRACT(EPOCH FROM now()) * 1000)::bigint AND queue IN ('default', 'mailers')
   ```

   Só as filas que o worker atende (`jobs.queues`, de `config/production.toml`, senão do `rors.toml`, senão `default` e `mailers`) entram na contagem. Um job numa fila sem worker não pede réplicas que nunca o pegariam. Os nomes seguem a regra do `rors-jobs` (letras minúsculas, dígitos, `_` e `-`), e um `jobs.queues` inválido é recusado.

   A métrica conta os jobs prontos e os em execução. Os em execução contam para o KEDA não encolher o worker no meio de um job. Ficam de fora os agendados para depois e os falhos, que ninguém vai pegar.
3. **Uma réplica a cada `jobs.concurrency` jobs:** o `targetQueryValue` vem de `jobs.concurrency`, lido de `config/production.toml`, senão do `rors.toml`, senão o padrão 5. Um valor fora de 1 a 1000 também vira 5.
4. **De 1 a 10 réplicas, nunca zero:** o agendador dos jobs com cron roda no worker (`jobs.scheduler_in_worker`). Com zero réplicas, nenhum horário entraria na fila. Várias réplicas não duplicam os horários: cada um entra na fila uma vez só (ADR 0046). Por isso o comentário do worker não pede mais uma réplica só.
5. **A conexão do KEDA é separada da do app:** o operador do KEDA só precisa ler uma tabela. O comentário do `keda.yaml` sugere um usuário com `GRANT SELECT ON rors_jobs` e o Secret `<app>-keda`, sem valores no arquivo.
6. **Recusas:**
   - sem `.jobs()` no app não há fila, e o comando para;
   - sem a feature `postgres` da `rors` também: o scaler é de PostgreSQL, e no SQLite o worker é um só.
7. **Fora deste incremento:**
   - o scaler de Redis;
   - um `ScaledObject` por fila;
   - escalar a zero com o agendador num Deployment à parte;
   - o `ScaledJob`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| HPA por CPU no worker | A CPU não mede a fila: um worker que espera I/O não escala com a fila cheia |
| Métrica do Prometheus (`rors_jobs_queue_depth`) com o scaler `prometheus` | Exige o Prometheus no caminho da escala; o banco é a fonte da verdade e já está lá |
| Contar só os prontos (`locked_at IS NULL`) | Com a fila esvaziando, o KEDA encolheria réplicas com jobs em execução |
| `minReplicaCount: 0` | Os jobs com cron parariam de entrar na fila |
| Reusar o Secret `<app>-env` | O operador do KEDA leria todos os segredos do app para contar linhas de uma tabela |

## Consequências

- A fila manda nas réplicas do worker, de 1 a 10, sem ninguém mexer no `replicas`.
- A consulta usa o índice de `failed_at` e roda a cada 15 segundos; numa fila grande ela conta todas as linhas pendentes, e isso tem custo no banco.
- A consulta foi conferida num PostgreSQL real. O KEDA não rodou no desenvolvimento deste incremento, e os manifests foram conferidos como YAML.
