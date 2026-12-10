# 0224. `rors deploy k8s --eject kustomize`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0029](0029-readiness.md), [ADR 0030](0030-dockerfile-gerado.md), [ADR 0217](0217-generate-monitoring-prometheus.md), [docs/11 §Kubernetes](../11-deploy.md#kubernetes)

## Contexto

A docs/11 planeja o alvo Kubernetes com dois caminhos: aplicar direto no cluster ou ejetar os manifests para `deploy/k8s/`. Já existem as peças de que os manifests dependem: a imagem distroless sem root do `rors generate dockerfile` (usuário 65532, `ENTRYPOINT` no binário), os papéis `serve`, `worker` e `db migrate`, o `/up` e o `/ready`, e o `ServiceMonitor` do `rors g monitoring --prometheus`, que procura um `Service` pelo rótulo `app.kubernetes.io/name` com a porta `http`. Escrever esses manifests à mão é onde costumam ficar o `latest`, o container como root e a migração rodando em cada réplica.

## Decisão

1. **`rors deploy k8s --eject kustomize [--image <registro/app:tag>] [--host <domínio>] [--dry-run] [--json]`** grava em `deploy/k8s/`:

   | Arquivo | Conteúdo |
   |---|---|
   | `deployment-web.yaml` | `serve`, sem `replicas` (quem decide é o HPA, e o `kubectl apply` não desfaz a escala), porta `http` = a do projeto (`config/production.toml`, senão `rors.toml`, senão 3000); `startupProbe` e `livenessProbe` no `web.health_path` (padrão `/up`) e `readinessProbe` no `/ready`; `topologySpreadConstraints`; `requests`/`limits` |
   | `deployment-worker.yaml` | `worker` (com o agendador), 1 réplica; só quando `src/lib.rs` chama `.jobs()` |
   | `service.yaml` | `<app>`, rótulo `app.kubernetes.io/name`, porta 80 → `http` (o que o `ServiceMonitor` procura) |
   | `hpa.yaml` | web por CPU a 70%, de 2 a 10 réplicas |
   | `pdb.yaml` | `minAvailable: 1` no web |
   | `networkpolicy.yaml` | só o web recebe tráfego, e só na porta `http`; worker e migração não recebem nenhum |
   | `ingress.yaml` | só com `--host`, com TLS do Secret `<app>-tls` |
   | `kustomization.yaml` | os recursos e o transformador `images` com a tag fixa |
   | `migrate/job.yaml` e `migrate/kustomization.yaml` | `db migrate` num `Job` à parte (`backoffLimit: 0`, `ttlSecondsAfterFinished: 86400`) |

2. **Pod Security `restricted` em todo pod:** `runAsNonRoot`, usuário e grupo 65532 (o da imagem), seccomp `RuntimeDefault`, sem escalada de privilégio, `capabilities.drop: [ALL]`, raiz somente leitura e um `emptyDir` em `/tmp`.
3. **Segredos fora do repositório:** o app lê os `RORS__*` do Secret `<app>-env` por `envFrom`, e o `RORS__METRICS__TOKEN` do Secret opcional `<app>-metrics`. O comentário do `kustomization.yaml` mostra como criar o Secret, sem valores.
4. **A migração é um passo, não um efeito colateral:** ela fica numa Kustomization própria, aplicada e esperada antes do resto (os comandos estão no comentário do `job.yaml`). Assim nenhuma réplica migra ao subir, e uma migração que falha para o deploy antes de trocar a versão.
5. **Tag fixa:** `--image` exige `registro/app:tag` com tag e recusa `latest` e caracteres que quebrariam o YAML; o digest (`@sha256:…`) chegou depois ([ADR 0227](0227-imagem-por-digest.md)). Sem `--image`, a imagem é `<app>:<versão do Cargo.toml>`. O nome do app segue o RFC 1123 (até 50 caracteres, para caber nos sufixos); o `--host` exige rótulos DNS em minúsculas.
6. **Não sobrescreve:** como os outros geradores, um arquivo que já existe faz o comando parar sem escrever nada.
7. **Sem `--eject`, erro:** aplicar no cluster direto é planejado; o comando diz para usar `--eject kustomize` e o `kubectl apply -k`.
8. **Fora deste incremento:** Helm, o `ScaledObject` do KEDA para o worker, `ExternalSecret`, Gateway API, escala por RPS, anotações OTel, dashboards como `ConfigMap`, Argo Rollouts, imagem por digest e o `apply` no cluster.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Helm primeiro | Kustomize é YAML puro, revisável linha a linha e embutido no `kubectl`; o chart vem depois, sobre os mesmos recursos |
| Migração num `initContainer` do web | Cada réplica tentaria migrar, e uma migração lenta seguraria o rollout inteiro |
| Migração como hook do Helm | Depende do Helm, que fica para depois |
| Aceitar `latest` | O cluster não saberia qual versão roda nem voltaria para a anterior com segurança |
| Gerar o Secret com valores | Segredo no repositório; o Secret é criado fora, pelo cluster ou por um gerenciador |
| Worker sempre presente | Um Deployment sem fila para consumir só gasta recursos e confunde |

## Consequências

- Um projeto com Dockerfile gerado vai ao Kubernetes com manifests que passam no Pod Security `restricted` e são coletados pelo `ServiceMonitor` gerado.
- A ordem migração → deploy fica explícita no próprio repositório.
- Os manifests foram conferidos como YAML e pela coerência entre seletores e rótulos; `kubectl` e `kustomize` não rodaram no desenvolvimento deste incremento.
- A saída do banco e do SMTP fica liberada pela `NetworkPolicy`: restringi-la depende da rede de cada cluster.
