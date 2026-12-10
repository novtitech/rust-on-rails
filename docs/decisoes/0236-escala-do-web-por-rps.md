# 0236. Escala do web por requisições por segundo no `rors deploy k8s`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0224](0224-deploy-k8s-kustomize.md), [ADR 0225](0225-keda-no-worker.md), [ADR 0217](0217-generate-monitoring-prometheus.md), [docs/11 §11.4](../11-deploy.md#114-suporte-nativo-por-alvo)

## Contexto

O `rors deploy k8s` (ADR 0224) escala o web com um `HorizontalPodAutoscaler` por CPU, e a docs/11 planeja a escala também por requisições por segundo. Um app que espera o banco ou uma API externa recebe mais requisições sem gastar mais CPU, e o HPA por CPU não sobe réplicas a tempo.

O HPA só lê uma métrica de requisições por meio de um adaptador de métricas customizadas (como o `prometheus-adapter`), configurado no cluster com regras próprias. O KEDA, que o `--keda` já usa para o worker (ADR 0225), tem um scaler de Prometheus que lê uma consulta PromQL direto. O `/metrics` publica `http_server_request_duration_seconds_count`, e o `ServiceMonitor` do `rors g monitoring --prometheus` põe o nome do app no rótulo `job` (ADR 0217).

## Decisão

1. **`--rps <alvo> --prometheus <url>`**, sempre juntos, trocam o `hpa.yaml` por um `ScaledObject` do KEDA em `keda-web.yaml`:
   - dois gatilhos: CPU a 70% (o mesmo do HPA) e Prometheus;
   - a consulta é `sum(rate(http_server_request_duration_seconds_count{job="<app>"}[2m]))`;
   - `threshold: <alvo>` dá uma réplica a cada `<alvo>` requisições por segundo;
   - de 2 a 10 réplicas, como o HPA.

   O KEDA cria o HPA do web a partir do `ScaledObject`. Por isso o `hpa.yaml` sai: dois HPAs no mesmo Deployment brigariam pelas réplicas.
2. **Independente do `--keda`.** O `--keda` escala o worker pela fila e exige `.jobs()` e PostgreSQL. A escala do web só exige o KEDA instalado e um Prometheus que raspe o app.
3. **Entrada conferida antes de qualquer arquivo:**
   - o alvo vai de 1 a 100.000 requisições por segundo por réplica;
   - o endereço é `http(s)://host[:porta][/caminho]`, com até 200 caracteres e sem usuário nem senha, porque ele fica no repositório;
   - o endereço só pode ter caracteres que dispensam escape no YAML; a barra final sai.
4. **Fora deste incremento:**
   - autenticação no Prometheus (`TriggerAuthentication` com token ou TLS do cliente);
   - os limites de réplicas configuráveis (os do web chegaram no ADR 0300);
   - o HPA por métricas customizadas sem o KEDA.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| HPA com métrica `External` ou `Pods` | Exige um adaptador de métricas no cluster, configurado fora do projeto, com regras que o gerador não controla |
| HPA para a CPU e `ScaledObject` só para as requisições | Dois HPAs no mesmo Deployment (o KEDA cria um) disputam as réplicas |
| Exigir o `--keda` | O `--keda` é do worker e exige jobs e PostgreSQL; um app só HTTP não poderia escalar por requisições |
| Contar só as requisições bem-sucedidas | Uma rajada de erros também ocupa as réplicas; a contagem total é a carga real |

## Consequências

- **Positivas:**
  - o web sobe réplicas pela carga de requisições, mesmo com pouca CPU;
  - a métrica e o rótulo são os que o próprio framework publica e o `ServiceMonitor` gerado raspa.
- **Negativas:**
  - depende do KEDA e de um Prometheus com o `ServiceMonitor` do app. Sem dados, o gatilho do Prometheus não sobe réplicas, e vale só a CPU;
  - o endereço do Prometheus fica no repositório.
- **Verificação:**
  - os manifestos gerados num projeto real foram lidos como YAML;
  - a consulta lida volta como `sum(rate(http_server_request_duration_seconds_count{job="genk8s"}[2m]))`;
  - o KEDA, o Prometheus e o cluster não foram testados nesta mudança.
