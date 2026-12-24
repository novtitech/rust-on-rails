# 11. Deploy

## 11.1 O artefato: um binário, vários papéis

O `rors build` produz um **binário estático** (Linux musl ou glibc, amd64 e arm64) contendo código, assets fingerprintados e pré-comprimidos, migrations, locales e templates. Toda estratégia de deploy é uma forma diferente de executar esse mesmo artefato:

> **Estado (M6.4, [ADR 0031](decisoes/0031-rors-build.md)):** o `rors build` roda o `rors verify`, o `npm run build` (com `web/`) e o `cargo build --release`. Ele monta `target/rors/<app>/` com o binário, `rors.toml`, `config/*.toml`, `public/build` e um `build-manifest.json` com o SHA-256 de cada arquivo, o commit e as versões. Para rodar, entre na pasta (ou defina `RORS_ROOT`) com `RORS_ENV=production`. Migrations e locales já vão no binário; os assets e a configuração ficam ao lado dele. O binário estático (musl) e o multi-arch são planejados. Os papéis são `serve`, `worker`, `scheduler`, `db migrate` e `all`, que aplica as migrations pendentes e sobe o servidor com o worker (e o agendador) no mesmo processo, qualquer que seja `jobs.worker_in_server` ([ADR 0190](decisoes/0190-papel-all.md)). O agendador dos jobs com `cron` roda por padrão dentro do `worker` (`jobs.scheduler_in_worker`), e o `scheduler` é opcional: vários processos agendando enfileiram cada horário uma vez só ([ADR 0046](decisoes/0046-jobs-agendados-cron.md)).

| Papel | Comando | Escala | Observação |
|-------|---------|--------|------------|
| `web` | `./ecommerce serve` | Horizontal (stateless) | HTTP, Bridge, API, GraphQL, Cable, SSE, MCP |
| `worker` | `./ecommerce worker --queues default,mailers` | Por profundidade de fila | Jobs e assinantes assíncronos |
| `scheduler` | `./ecommerce scheduler` | Opcional: o `worker` já agenda; várias instâncias não repetem horários | Cron (M5.9); despacho do outbox planejado |
| `migrate` | `./ecommerce migrate` | Uma vez por release | Roda antes de o tráfego ir para a nova versão |
| `all` | `./ecommerce all` | Vertical | Apps pequenos: migrations, HTTP, worker e agendador em um processo |

> **Estado ([ADR 0231](decisoes/0231-worker-queues.md)):** o `--queues` existe e sobrescreve `jobs.queues` só no processo, com a mesma validação de nomes. O papel `migrate` é `./ecommerce db migrate`.

O shutdown é gracioso: ao receber `SIGTERM`, `/ready` passa a falhar, as requisições em andamento são drenadas, as conexões Cable recebem um aviso de reconexão e os jobs em execução terminam ou voltam para a fila.

## 11.2 Pipeline de release

```mermaid
flowchart LR
    B[rors build<br/>check + test + lint] --> S[Assinar<br/>ML-DSA+Ed25519 · SBOM · CBOM]
    S --> P[Publicar<br/>registry / artefato]
    P --> M[Release<br/>./app db migrate]
    M --> D[Deploy<br/>rolling · blue/green · canary]
    D --> V{Verificar<br/>/ready · smoke · SLO}
    V -- ok --> OK[Promover]
    V -- falha --> RB[Rollback automático]
```

- **Migrations compatíveis com a versão anterior** são exigidas pelo lint (expand/contract, ver [Camada de dados](04-camada-de-dados.md)). Assim, o rollback de código nunca precisa reverter o schema.
- **Verificação pós-deploy:** health, smoke tests declarados (`config/deploy.toml → smoke = ["GET /up", "GET /products"]`) e observação do SLO por N minutos. Uma degradação dispara rollback automático.

  > **Estado ([ADR 0230](decisoes/0230-testes-de-fumaca-no-deploy.md)):** no `rors deploy onprem`, `[onprem] smoke` roda os testes de fumaça (`GET`) na porta da release nova, depois do `/ready`, e uma falha volta o host ou impede a troca no `rors-proxy`. Cada teste pode exigir o status exato e um texto no corpo (`"GET /products 200 Lista de produtos"`, [ADR 0298](decisoes/0298-status-e-texto-nos-testes-de-fumaca.md)). A observação do SLO e os testes nos demais alvos são planejados.
- **Ambientes de preview por PR:** `rors deploy preview --pr 123` cria um ambiente efêmero (Fly, Railway, namespace k8s ou Cloud Run com tag de revisão) com banco semeado, que é destruído quando o PR é fechado.
- **CI gerado:** `rors g ci github|gitlab|azure-devops` cria o workflow com cache de compilação (`sccache`), testes, `rors check`, build multi-arch e deploy.

## 11.3 Configuração unificada

```toml
# config/deploy.toml
[defaults]
image = "ghcr.io/acme/ecommerce"
strategy = "rolling"                 # rolling | blue_green | canary
smoke = ["GET /up", "GET /products"]
guard = "slo"                        # bloqueia o deploy se o error budget estiver esgotado
roles = { web = { min = 2, max = 20 }, worker = { min = 1, max = 10, scale_on = "queue_depth" }, scheduler = { count = 1 } }

[production]
target = "aws"
region = "sa-east-1"

[staging]
target = "fly"
app = "ecommerce-staging"

[onprem]
target = "vps"
hosts = ["10.0.0.11", "10.0.0.12"]
```

Os segredos são referenciados, nunca copiados: `secret://aws-sm/…`, `secret://azure-kv/…`, `secret://gcp-sm/…`, `secret://vault/…` ou o arquivo `credentials/<env>.age`.

## 11.4 Suporte nativo por alvo

### Docker

> **Estado (M6.3, [ADR 0030](decisoes/0030-dockerfile-gerado.md)):** existe o `rors generate dockerfile [--dry-run] [--json]`. Ele cria um `Dockerfile` e um `.dockerignore` e nunca sobrescreve os que já existem. O `rors new` já cria os dois, e o compose de desenvolvimento com `--db postgres`, a menos que receba `--no-docker` ([ADR 0445](decisoes/0445-docker-no-rors-new.md)).
> - **Build:** multi-stage com `cargo-chef` 0.1.78 sobre `rust:1.94-slim-bookworm`, mais um estágio `node:22-bookworm-slim` com `npm run build` quando há `web/package.json`.
> - **Imagem final:** `gcr.io/distroless/cc-debian12:nonroot`, com usuário `65532`, `RORS_ENV=production`, `ENTRYPOINT` no binário e `CMD ["serve"]`. A mesma imagem roda `db migrate` e `worker`. `/data` pertence ao usuário da imagem, para um volume com o SQLite, e a imagem funciona com `--read-only`.
> - **Sem `HEALTHCHECK`:** a imagem não tem shell nem `curl`, e o mesmo `HEALTHCHECK` marcaria o worker, que não serve HTTP, como doente. Aponte a sonda do orquestrador para `GET /ready`. Onde a sonda é um comando dentro do contêiner, como o `healthcheck` do Docker Compose, use `["/app/<app>", "health"]` só no serviço web ([ADR 0466](decisoes/0466-comando-health.md)): o próprio binário faz o `GET` em `web.ready_path` na instância do contêiner e sai com 0 só com `200`. Ele lê só a configuração, sem subir o app nem abrir o banco, e fala só HTTP (com `server.tls`, falha dizendo isso). Para a sonda de *liveness*, a que reinicia o processo, use `["/app/<app>", "health", "--live"]` ([ADR 0478](decisoes/0478-health-live.md)): sonda o `web.health_path` (`/up`), que responde `200` mesmo com o banco fora do ar ou migrations pendentes. Assim, uma queda do banco não reinicia todas as instâncias ao mesmo tempo.
> - **`.dockerignore`:** deixa de fora `.env*`, chaves, bancos locais, `target` e `node_modules`.
> - **Avisos:** dependências com `path` fora do projeto, que o build não enxerga, e a falta do `Cargo.lock`.
>
> O `rors build --docker` roda o build e o `docker build` com esse `Dockerfile` ([ADR 0031](decisoes/0031-rors-build.md)), com o commit em `--build-arg RORS_BUILD_COMMIT` para o `rors_build_info` ([ADR 0248](decisoes/0248-commit-na-imagem-docker.md)) e os rótulos OCI `title`, `version` e `revision` na imagem ([ADR 0249](decisoes/0249-rotulos-oci-na-imagem.md)). O `rors generate compose` cria o `deploy/docker-compose.yml` de desenvolvimento ([ADR 0147](decisoes/0147-docker-compose-de-desenvolvimento.md)):
> - **Mailpit:** sempre, no `127.0.0.1:1025` (SMTP) e `127.0.0.1:8025` (interface);
> - **PostgreSQL 17:** quando `config/development.toml` aponta para um PostgreSQL local, com o banco da URL. Usuário e senha vêm de `PGUSER` e `PGPASSWORD` do shell, e sem elas o compose não sobe.
>
> Redis e a stack de observabilidade entram quando o framework tiver o que ligar a eles. O pacote do `rors build` já traz o SBOM e o CBOM CycloneDX (`sbom.cdx.json` e `cbom.cdx.json`, ADRs [0234](decisoes/0234-sbom-no-rors-build.md) e [0235](decisoes/0235-cbom-no-rors-build.md)). O `rors build --target` gera o pacote para outra plataforma, como `x86_64-unknown-linux-musl` ([ADR 0238](decisoes/0238-rors-build-target.md)). Continuam planejados musl e multi-arch na imagem, as attestations de SBOM e proveniência na imagem e a assinatura.

`rors build --docker` (ou `rors g dockerfile` para personalizar):
- multi-stage com `cargo-chef`, que cacheia dependências e reduz builds incrementais de minutos para segundos;
- imagem final **distroless** (ou `scratch` com musl), usuário não-root e filesystem somente leitura. A imagem tem tipicamente dezenas de MB;
- multi-arch (`linux/amd64`, `linux/arm64`);
- attestations de **SBOM e proveniência** (BuildKit), assinatura compatível com Sigstore/cosign e assinatura PQ do RoRs;
- `deploy/docker-compose.yml` para desenvolvimento: PostgreSQL, Redis (opcional), Mailpit e a stack de observabilidade.

### Kubernetes

`rors deploy --target k8s` aplica direto, ou `--eject helm|kustomize` grava os manifests em `deploy/k8s/`.

> **Estado:** existe o `rors deploy k8s --eject kustomize` ([ADR 0224](decisoes/0224-deploy-k8s-kustomize.md)): Deployments `web` e `worker` (o agendador roda no worker), a migração num `Job` em `deploy/k8s/migrate/` aplicado antes do resto, probes, HPA por CPU, PDB, `topologySpreadConstraints`, `Service`, `Ingress` com TLS, `NetworkPolicy` e `securityContext` restritivo; o `ServiceMonitor` sai do `rors g monitoring --prometheus`. O `--keda` escala o worker pela fila `rors_jobs` com o scaler de PostgreSQL ([ADR 0225](decisoes/0225-keda-no-worker.md)), e o `--worker <nome>=<filas>` separa os workers por grupo de filas, cada um com a sua escala ([ADR 0232](decisoes/0232-grupos-de-worker-no-k8s.md)), e os dashboards do Grafana viram `ConfigMap`s com o `rors g monitoring --grafana` ([ADR 0226](decisoes/0226-dashboards-como-configmap.md)). Com `--rps <alvo> --prometheus <url>`, o web escala também por requisições por segundo: um `ScaledObject` do KEDA com CPU e a taxa de `http_server_request_duration_seconds_count` do app no Prometheus, no lugar do HPA ([ADR 0236](decisoes/0236-escala-do-web-por-rps.md)). `--web-replicas <min>-<max>` troca os limites do web, de 2 a 10 por padrão, no HPA ou no `ScaledObject`; o mínimo é 2, por causa do `PodDisruptionBudget` ([ADR 0300](decisoes/0300-limites-de-replicas-do-web-no-k8s.md)). Com `--keda`, `--worker-replicas <min>-<max>` troca os limites de todos os `ScaledObject` do worker, de 1 a 10 por padrão; o mínimo é 1, porque o agendador do cron roda no worker ([ADR 0301](decisoes/0301-limites-de-replicas-do-worker-no-keda.md)); `--worker-replicas <grupo>:1-100`, repetível, troca os de um grupo do `--worker` ([ADR 0315](decisoes/0315-replicas-por-grupo-de-worker.md)). `--web-resources` e `--worker-resources` trocam os recursos do contêiner (`cpu=250m,memory=256Mi,memory-limit=1Gi`; a chave ausente fica com o padrão 100m, 128Mi e 512Mi, sem limite de CPU), e o pedido de memória acima do limite é recusado antes de gerar ([ADR 0302](decisoes/0302-recursos-dos-conteineres-no-k8s.md)); a memória aceita os sufixos binários (`Ki`, `Mi`, `Gi`, `Ti`) e os decimais (`k`, `M`, `G`, `T`) do Kubernetes, de 1Mi a 1024Gi, e o número sem sufixo é recusado ([ADR 0321](decisoes/0321-unidades-de-memoria-no-k8s.md)); `--worker-resources <grupo>:…`, repetível, troca os de um grupo do `--worker` ([ADR 0314](decisoes/0314-recursos-por-grupo-de-worker.md)). O `Job` da migração pede os mesmos recursos do web, para rodar num namespace com `ResourceQuota` ([ADR 0304](decisoes/0304-recursos-do-job-da-migracao.md)), ou os do `--migrate-resources`, no mesmo formato ([ADR 0311](decisoes/0311-recursos-proprios-da-migracao.md)). O `Job` tem prazo: `activeDeadlineSeconds` de 10 minutos por padrão, ou o do `--migrate-timeout` (de 1m a 24h, em `s`, `m` ou `h`), e passado o prazo o Kubernetes encerra o pod e marca o `Job` como falho ([ADR 0338](decisoes/0338-prazo-do-job-da-migracao.md)). Com `--rollouts --prometheus <url>`, o web vira um `Rollout` do Argo Rollouts em canary (20%, 50% e 100%, com pausas de 5 min, ou os passos do `--canary-steps 10:5m,25:10m,50:10m`, [ADR 0306](decisoes/0306-passos-do-canary.md), em que a pausa `manual` espera o `kubectl argo rollouts promote`, [ADR 0312](decisoes/0312-pausa-manual-no-canary.md)), e um `AnalysisTemplate` aborta a troca se a fração de erros de um SLO de `config/slo.toml` (pela regra `slo:sli_error:ratio_rate5m` do `rors g monitoring --slo`) passar do limite do alerta de burn rate rápido ([ADR 0237](decisoes/0237-canary-com-argo-rollouts.md)). São planejados: aplicar no cluster direto, Helm, o scaler de Redis, anotações OTel e a divisão do tráfego do canary pelo Ingress ou Gateway. Com `--gateway`, o domínio vai por um `HTTPRoute` do Gateway API no lugar do `Ingress` ([ADR 0228](decisoes/0228-gateway-api.md)); `--gateway infra/publico:https` prende a rota ao listener `https` pelo `sectionName` ([ADR 0323](decisoes/0323-listener-do-gateway.md)). Com `--external-secrets`, os Secrets do app vêm do gerenciador de segredos por `ExternalSecret`s em `deploy/k8s/secrets/`, aplicados antes da migração ([ADR 0229](decisoes/0229-external-secrets.md)). A imagem pode ser fixada por digest (`--image registro/app@sha256:…`, [ADR 0227](decisoes/0227-imagem-por-digest.md)).

| Recurso gerado | Detalhe |
|----------------|---------|
| `Deployment` por papel | `web`, `worker`, `scheduler` (`replicas: 1` + lock no banco) |
| Migração | `Job` como hook `pre-upgrade` do Helm |
| Probes | `livenessProbe: /up`, `readinessProbe: /ready`, `startupProbe` |
| Escala do web | `HorizontalPodAutoscaler` (CPU e RPS via métricas customizadas) |
| Escala do worker | `ScaledObject` do **KEDA** com o scaler de PostgreSQL (query de profundidade de fila) ou Redis |
| Disponibilidade | `PodDisruptionBudget`, `topologySpreadConstraints` |
| Rede | `Service`, `Ingress` ou Gateway API, `NetworkPolicy` (só web recebe tráfego externo) |
| Segredos | `ExternalSecret` (External Secrets Operator) apontando para o gerenciador de nuvem |
| Observabilidade | `ServiceMonitor`, anotações OTel, dashboards Grafana como `ConfigMap` |
| Segurança | `securityContext` restritivo (non-root, sem escalada, seccomp `RuntimeDefault`), compatível com Pod Security `restricted` |
| Canary | Integração opcional com Argo Rollouts, usando a análise de SLO do RoRs |

### AWS

| Necessidade | Serviço padrão | Alternativa |
|-------------|----------------|-------------|
| Computação | **ECS on Fargate** (um serviço por papel) | EKS (via alvo k8s) |
| Banco | RDS / Aurora (PostgreSQL, MySQL, MariaDB, SQL Server) | — |
| Cache, pub/sub | ElastiCache (Valkey/Redis) | Banco (padrão RoRs) |
| Mensageria | Amazon MQ (RabbitMQ), MSK (Kafka), SQS/SNS | Bus no banco |
| NoSQL | DocumentDB, Keyspaces, DynamoDB | — |
| Arquivos | S3 + CloudFront (assets via `--assets cdn`) | — |
| E-mail | SES | — |
| Segredos e chaves | Secrets Manager + KMS | SSM Parameter Store |
| Balanceamento | ALB (HTTP/2, WebSocket) | — |
| Observabilidade | ADOT Collector → CloudWatch / X-Ray | Grafana gerenciado |
| Escala do worker | Application Auto Scaling por métrica de fila | — |

### Azure

| Necessidade | Serviço padrão | Alternativa |
|-------------|----------------|-------------|
| Computação | **Azure Container Apps** (escala por KEDA embutida, inclusive por fila) | AKS (via alvo k8s) |
| Banco | Azure Database for PostgreSQL / MySQL (Flexible Server), **Azure SQL** | — |
| Cache, pub/sub | Azure Managed Redis | Banco |
| Mensageria | Service Bus, Event Hubs (API Kafka) | Bus no banco |
| NoSQL | Cosmos DB (API MongoDB / NoSQL) | — |
| Arquivos | Blob Storage + Front Door | — |
| E-mail | Azure Communication Services Email | SMTP externo |
| Segredos e chaves | Key Vault (+ Managed Identity, sem segredos estáticos) | — |
| Observabilidade | Azure Monitor / Application Insights via OTLP | Grafana gerenciado |

O suporte de primeira classe ao **SQL Server / Azure SQL** torna o RoRs uma opção natural para empresas que já estão no ecossistema Microsoft.

### GCP

| Necessidade | Serviço padrão | Alternativa |
|-------------|----------------|-------------|
| Computação | **Cloud Run** (web com WebSocket/SSE, worker com CPU sempre alocada e instâncias mínimas) | GKE (via alvo k8s) |
| Migração | Cloud Run Job executado antes da nova revisão | — |
| Banco | Cloud SQL (PostgreSQL, MySQL, SQL Server) via conector com IAM | AlloyDB |
| Cache, pub/sub | Memorystore | Banco |
| Mensageria | Pub/Sub, Managed Service for Apache Kafka | Bus no banco |
| Arquivos | Cloud Storage + Cloud CDN | — |
| Segredos | Secret Manager + Workload Identity | — |
| Observabilidade | Cloud Trace / Monitoring / Logging via OTLP | Grafana gerenciado |
| Rollout | Divisão de tráfego por revisão (canary nativo) | — |

### Fly.io

- Gera o `fly.toml` com **process groups** (`web`, `worker`, `scheduler`) a partir dos papéis.
- `release_command = "./ecommerce migrate"`.
- Os segredos ficam nos secrets do Fly, e os health checks usam `/up` e `/ready`.
- Multirregião: réplicas de leitura próximas dos usuários com o roteamento de leitura do `rors-record` e escrita no primário.
- Storage compatível com S3 (Tigris) configurado no `rors-storage`: o serviço `s3` existe ([ADR 0443](decisoes/0443-servico-s3.md)); a geração da configuração pelo `rors deploy` é planejada. Para o envio direto do navegador ([ADR 0453](decisoes/0453-envio-direto-ao-bucket.md)), o bucket precisa de uma regra de CORS que aceite `PUT` da origem do app com os cabeçalhos `Content-Type` e `If-None-Match`, e de uma regra de ciclo de vida que apague o prefixo `.rors-uploads/` depois de 1 dia. Ali ficam só os envios ainda não confirmados; a confirmação copia o arquivo para a chave final, que a regra não alcança. Não crie regra de expiração no prefixo das chaves do app (`<tabela>/<campo>/`), que apagaria os arquivos confirmados. No bucket, configure também a regra de ciclo de vida `AbortIncompleteMultipartUpload` (por exemplo, 1 dia): o `rors-storage` cancela os envios em partes que falham ou são abandonados, e a regra apaga o que sobrar se o processo morrer no meio do envio ([ADR 0448](decisoes/0448-envio-em-partes-do-s3.md)).

### Coolify

> **Estado ([ADR 0467](decisoes/0467-deploy-coolify.md)):** `rors deploy coolify --eject compose [--image registro/app:tag] [--with-postgres] [--with-mailpit] [--with-seaweedfs] [--dry-run] [--json]` grava `deploy/coolify/docker-compose.yml`, um Docker Compose padrão (o `docker compose config` o valida) que o Coolify lê do repositório. Nada é sobrescrito nem enviado ao Coolify; fazer o deploy pela API dele é planejado.
> - **No Coolify:** um recurso do repositório com o build pack "Docker Compose", `Base Directory` em `/deploy/coolify` e `Docker Compose Location` em `/docker-compose.yml`. O build sobe dois níveis (`context: ../..`) e usa o `Dockerfile` do projeto (sem ele, o comando recusa e manda rodar o `rors generate dockerfile`, ou passar `--image`).
> - **Serviços:**
>   - `migrate` roda `db migrate` e termina, com `restart: "no"`, que o Coolify deixa fora do estado do recurso;
>   - `web` sobe depois dele, recebe o domínio do Coolify (`SERVICE_URL_WEB_<porta>`, e `RORS__APP__URL` vem dele; o domínio precisa começar com `https://`, porque `production` recusa um `app.url` `http` com `RORS-CFG-002`, e o Coolify gera `http://<serviço>.<ip>.sslip.io` quando o servidor não tem um Wildcard Domain `https`; o `expose` com a porta do app diz ao Coolify para onde rotear o domínio, sem publicá-la no host) e tem o `healthcheck` pelo próprio binário (`<app> health`, [ADR 0466](decisoes/0466-comando-health.md)). O Coolify só troca o tráfego quando ele responde `200`, o que inclui as migrations aplicadas;
>   - `worker`, com `.jobs()` no app, também depois da migração;
>   - com `--with-postgres`, um PostgreSQL 17 no mesmo recurso, com o usuário e a senha que o Coolify gera, e a URL do banco montada com eles.
> - **Banco:** o PostgreSQL do `--with-postgres` não tem TLS, então o compose leva `RORS__DATABASE__ALLOW_INSECURE_TLS=true` (sem ela, `production` recusaria a URL com `RORS-DB-011`); o tráfego fica na rede interna do recurso. Com a feature `postgres` e sem `--with-postgres`, `RORS__DATABASE__URL` é obrigatória (`${…:?}`), e o Coolify a pede na aba "Environment Variables". No SQLite, o banco fica no volume `app-data`, montado em `/data` nos três serviços.
> - **Segredos:** nunca entram no arquivo. Cada um vira uma linha `- RORS__SECAO__CHAVE=${RORS__SECAO__CHAVE:?}` no `environment` dos serviços que o usam, e o valor fica no Coolify.
> - **Arquivos num S3 do mesmo servidor:** um SeaweedFS ou MinIO na rede interna fala HTTP (`http://seaweedfs:8333`). Em `production`, o `rors-storage` só o aceita com `RORS__STORAGE__S3__ALLOW_INSECURE_HTTP=true`, e só para um nome sem ponto que começa por letra, `localhost` ou IP privado ([ADR 0468](decisoes/0468-s3-http-na-rede-interna.md)). Nesse caso não há URLs assinadas (`presigned_download` e `presigned_upload` devolvem `None`), e os downloads e os envios passam pelo app, a menos que o bucket tenha um domínio no Coolify: com `RORS__STORAGE__S3__PUBLIC_ENDPOINT=https://arquivos.loja.com`, as URLs são assinadas para esse host, que o Traefik repassa ao bucket mantendo o `Host` ([ADR 0472](decisoes/0472-endpoint-publico-das-urls-assinadas.md)). Com um certificado de uma CA própria no bucket, o `https://` interno funciona com `RORS__STORAGE__S3__CA_FILE` apontando para o PEM da CA, que passa a ser a única em que o cliente confia ([ADR 0475](decisoes/0475-ca-propria-do-s3.md)).
> - **SeaweedFS no recurso ([ADR 0474](decisoes/0474-seaweedfs-no-compose-do-coolify.md)):** com `.storage()` no app, `--with-seaweedfs` faz tudo isso no compose:
>   - sobe um SeaweedFS (`chrislusf/seaweedfs:4.59`) com o volume `seaweedfs-data` e um domínio do Coolify (`SERVICE_URL_SEAWEEDFS_8333`);
>   - dá acesso só à chave que o Coolify gera (`SERVICE_USER_SEAWEEDFS` e `SERVICE_PASSWORD_SEAWEEDFS`): sem ela, leitura e escrita respondem `403`, ao contrário do modelo de SeaweedFS do Coolify, que libera leitura anônima;
>   - cria o bucket com o nome do app pelo serviço `seaweedfs-init`, que termina, e aceita o bucket que já existe;
>   - aponta o app para ele: endpoint interno com `ALLOW_INSECURE_HTTP`, `PATH_STYLE` e `PUBLIC_ENDPOINT=${SERVICE_URL_SEAWEEDFS}`, para as URLs assinadas. O `web` e o `worker` só sobem depois do bucket criado.
> - **E-mail ([ADR 0470](decisoes/0470-email-no-compose-do-coolify.md)):** com `.mailer()` no app, o compose leva `RORS__MAILER__DELIVERY=smtp`, e `RORS__MAILER__FROM` e `RORS__MAILER__SMTP__HOST` ficam obrigatórios (`${…:?}`), a menos que a configuração versionada já os defina. A porta (padrão 587), o usuário e a senha entram como variáveis opcionais, nas mesmas condições ([ADR 0482](decisoes/0482-porta-e-credenciais-do-smtp-no-compose.md)): vazios, valem como um SMTP sem autenticação, e a senha nunca é escrita no arquivo. `--with-mailpit` sobe um Mailpit no recurso e aponta o SMTP para ele; a interface ganha um domínio e pede o usuário e a senha que o Coolify gera (`MP_UI_AUTH`), porque mostra os links de redefinição de senha.
> - **E-mail num Mailpit do mesmo servidor:** ele fala SMTP sem TLS. Em `production`, o mailer só o aceita com `RORS__MAILER__SMTP__TLS=none` e `RORS__MAILER__SMTP__ALLOW_INSECURE_PLAINTEXT=true`, para um nome sem ponto (`mailpit`), `localhost` ou IP privado, e sem usuário nem senha ([ADR 0469](decisoes/0469-smtp-sem-tls-na-rede-interna.md)). Um servidor SMTP com certificado de uma CA própria usa `starttls` ou `tls` normalmente, com `RORS__MAILER__SMTP__CA_FILE` apontando para o PEM da CA ([ADR 0476](decisoes/0476-ca-propria-do-smtp.md)).
> - **Proxy:** o Traefik do Coolify termina o TLS e fala HTTP com o app. O `web` confia no `X-Forwarded-For` das redes privadas (`RORS__SECURITY__RATE_LIMIT__TRUSTED_PROXIES`), onde o Docker põe o proxy, para o limite de requisições usar o IP do cliente, a menos que a configuração versionada já liste os proxies ([ADR 0471](decisoes/0471-proxies-confiaveis-no-compose-do-coolify.md)). O compose não publica a porta do app; quem a publicar deve listar só a rede do proxy.

### Railway

- Gera o `railway.toml` com um serviço por papel, build pelo Dockerfile gerado, comando de pré-deploy para as migrations e health check em `/ready`.
- Provisiona PostgreSQL/MySQL/Redis pelos templates da plataforma e injeta as variáveis de conexão.
- Ambientes de preview por PR mapeados para os ambientes do Railway.

### VPS Linux (on-premises ou qualquer provedor)

Deploy via SSH, inspirado no Kamal, sem exigir Kubernetes:

> **Estado (M6.5, [ADR 0032](decisoes/0032-unidades-systemd.md)):** existe o `rors generate systemd [--path /srv/<app>] [--proxy-ports 3001,3002]`. Ele cria `deploy/systemd/<app>.service` (`serve`), `<app>-worker.service` (`worker`) e `<app>-migrate.service` (`db migrate` da próxima release) e nunca sobrescreve. Com `--worker <nome>=<filas>` ([ADR 0233](decisoes/0233-grupos-de-worker-no-systemd.md)), uma `<app>-worker-<nome>.service` com `worker --queues <filas>` por grupo substitui a `<app>-worker.service`; o `--bootstrap` instala e habilita cada uma, e o deploy as reinicia pelo nome exato.
> - **Layout no servidor:** `<path>/releases/<versão>` com o pacote do `rors build` e `<path>/current` como link para a release ativa.
> - **Execução:** usuário de sistema com o nome do app, segredos em `/etc/<app>/env` (`0600`, por `EnvironmentFile`), dados em `/var/lib/<app>` (`StateDirectory`) e `SIGTERM` com 30 s para o desligamento gracioso.
> - **Hardening:** `NoNewPrivileges`, sem capabilities (portas a partir de 1024), `ProtectSystem=strict`, `ProtectHome`, `PrivateTmp`, `PrivateDevices`, proteções de kernel, `MemoryDenyWriteExecute`, `RestrictAddressFamilies` e `SystemCallFilter=@system-service`.
>
> Os passos de instalação estão comentados no topo de cada unidade.
>
> **Estado (M6.6, [ADR 0033](decisoes/0033-deploy-onprem.md)):** existe o `rors deploy onprem [--rollback] [--skip-build] [--skip-verify] [--allow-dirty] [--json]`, configurado em `config/deploy.toml` (`[onprem]`). Um build com mudanças não commitadas é recusado antes de compilar, e um pacote marcado `dirty` no `--skip-build` também; `--allow-dirty` aceita ([ADR 0313](decisoes/0313-deploy-recusa-build-com-mudancas.md)). Em cada host, em ordem, ele:
> 1. confere as ferramentas, a pasta de releases e, ao enviar um pacote, se a arquitetura do servidor (`uname -m`) roda o binário e, com um pacote `gnu`, se o servidor tem a glibc ([ADR 0324](decisoes/0324-glibc-no-preflight.md)); `[onprem] target` escolhe a plataforma do build ([ADR 0239](decisoes/0239-plataforma-no-deploy-onprem.md));
> 2. envia o pacote do `rors build` por `tar` sobre `ssh` para `<path>/releases/<data>-<versão>` e confere o SHA-256 de cada arquivo contra o `build-manifest.json`;
> 3. no primeiro host, roda as migrations pela `<app>-migrate.service`. Se falharem, nada é trocado;
> 4. troca o link `current` de forma atômica, reinicia o serviço e espera o `/ready` e, com `smoke`, os testes de fumaça ([ADR 0230](decisoes/0230-testes-de-fumaca-no-deploy.md)). Se algum falha, volta para a release anterior; com o `rors-proxy`, os testes rodam antes da troca do tráfego;
> 5. apaga as releases além de `keep_releases`.
>
> Um host que falha interrompe os seguintes. `--rollback` volta cada host para a release anterior, sem migrations. A troca tem uma janela curta de indisponibilidade no reinício; sem essa janela, use o `rors-proxy` (M6.12, abaixo). Os acessórios e o modo contêiner continuam planejados.
>
> **Estado (M6.17, [ADR 0058](decisoes/0058-bootstrap-do-host.md)):** `rors deploy onprem --bootstrap --admin <usuário> [--dry-run] [--json]` prepara cada host antes do primeiro deploy. Conecta como `--admin` (root ou com `sudo -n`), envia `deploy/systemd/` e roda como root um script idempotente que:
> - cria o usuário de sistema do app;
> - cria `<path>/releases` (e `slots`, com o proxy) para o usuário do deploy, e `/etc/<app>/env` vazio com `0600`;
> - instala as unidades que faltam e a regra do sudoers, conferida por `visudo -cf`, em `/etc/sudoers.d/rors-<app>`;
> - habilita o serviço.
>
> Nada é sobrescrito nem tem dono trocado, e um link no lugar de uma pasta é recusado: o que difere do gerado é mantido e aparece como `aviso`. Só vão as unidades geradas (outra exige `--accept-units <sha256>` com o hash mostrado pelo `--dry-run`), e nomes e caminhos de sistema são recusados. O usuário do deploy (a parte `usuario@` de cada host) precisa existir com a chave SSH. Os logs vão para o journald, sem logrotate.
>
> **Firewall e node exporter (M6.20, [ADR 0065](decisoes/0065-firewall-e-node-exporter-no-bootstrap.md)):** opcionais, por seção do `config/deploy.toml`:
> - `[onprem.firewall]` (`tool = "ufw"` ou `"firewalld"`) libera o SSH (`ssh_port`, 22) e as portas públicas (`ports`; padrão 80 e 443 com `[onprem.proxy]`, senão a `port` do app). Só acrescenta regras e nunca apaga as existentes. Ativa o firewall só com `activate = true`; sem isso, um firewall inativo gera aviso.
> - A política vem do repositório, então só é aplicada com `--accept-firewall <sha256>`. O `--dry-run` mostra a política e o hash.
> - Se a conexão SSH do bootstrap usa outra porta que não o `ssh_port`, o script para antes de qualquer mudança. As portas do blue/green nunca abrem.
> - `[onprem.node_exporter]` exige o firewall e `allow_from` (as redes do Prometheus, no máximo `/8` em IPv4 e `/32` em IPv6). Libera a porta (9100) só para essas redes, e só instala (`apt-get install prometheus-node-exporter`) ou habilita o serviço com o firewall ativo e negando a entrada por padrão.
>
> ```toml
> [onprem.firewall]
> tool = "ufw"
> activate = true
>
> [onprem.node_exporter]
> allow_from = ["10.0.0.5/32"]
> ```
>
> **Estado (M6.11, [ADR 0038](decisoes/0038-rors-proxy.md)):** existe o binário `rors-proxy`, um proxy reverso HTTP/1.1 por host com troca blue/green. O `rors deploy onprem` o usa com `[onprem.proxy]` (M6.12, abaixo). O HTTP/2 é planejado.
> - **WebSocket ([ADR 0325](decisoes/0325-websocket-no-rors-proxy.md)):** um `GET` com `Connection: upgrade` e `Upgrade: websocket` vira um túnel com o upstream ativo depois do `101` dele. O túnel:
>   - conta nos limites de conexões e fecha parado além do `server.idle_timeout` (o app manda pings);
>   - fica no upstream em que nasceu depois de um `switch`, contado na coluna `TÚNEIS` do `status` ([ADR 0327](decisoes/0327-tuneis-no-status-do-proxy.md));
>   - fecha na hora no desligamento.
>
>   Outros `Upgrade` (`h2c`) continuam saindo, e um `101` para outro protocolo vira `502`.
> - **Encaminhamento:** o app é escolhido pelo `Host`. O proxy escreve `X-Forwarded-For`, `-Proto` e `-Host` e descarta os que vieram do cliente; no app, use `security.rate_limit.trusted_proxies = ["127.0.0.1"]`. Um upstream que não responde dá `502`; um que passa do prazo, `504`. Exige um único `Host`, coerente com a URI (senão `400`), e recusa `CONNECT` (`405`).
> - **Limites:** `server.max_connections` (10000), `server.max_connections_per_ip` (256), `server.header_timeout` (10 s) e `server.idle_timeout` (60 s, fecha também o cliente que para de ler). Avisa no início se o `LimitNOFILE` não comporta `max_connections`.
> - **Troca:** `rors-proxy switch <app> <IP:porta>` só troca quando o `/ready` do upstream novo responde `200` (senão, `RORS-PROXY-002`, e o tráfego fica onde estava). Grava `server.state` antes de trocar e deixa as requisições em andamento terminarem no upstream anterior.
> - **Controle:** socket Unix `server.control` com permissão `0660`, para o dono e o grupo do deploy, numa pasta sem acesso para outros (`install -d -m 0750 -g deploy /run/rors-proxy`). Não substitui o socket de outro proxy em execução. `rors-proxy status [--json]` mostra o upstream ativo e as requisições em andamento.
> - **Desligamento:** no `SIGTERM`, espera as requisições em andamento por até `server.drain_timeout`.
> - **HTTPS (M6.14, [ADR 0041](decisoes/0041-https-no-proxy.md)):** com `server.https`, cada app precisa de `tls_cert` e `tls_key` (absolutos; o certificado cobre todos os `hosts`, conferido no início e pelo `rors-proxy check`). O certificado é escolhido pelo SNI; um `Host` de outro app na mesma conexão recebe `421`. A troca de chaves prefere X25519MLKEM768 (`server.key_exchange = "hybrid_only"` exige). O HTTP responde `308` para o HTTPS (`server.redirect_http = false` desliga). Guarde as chaves com dono `root`, grupo `rors-proxy-tls` e modo `0640` (a unidade dá esse grupo ao proxy por `SupplementaryGroups`). O proxy não sobe se a chave pode ser lida por outros usuários ou pelo grupo do socket de controle, onde está o usuário do deploy.
> - **Renovação sem reinício (M6.18, [ADR 0063](decisoes/0063-recarga-de-certificados-no-proxy.md)):** `systemctl reload rors-proxy` (`SIGHUP`) relê o certificado e a chave de cada app, com as mesmas conferências do início, e troca todos de uma vez; as conexões abertas continuam com o certificado do handshake. Com erro, os certificados em uso continuam e o log diz o app e o arquivo. Num `certbot`, use `--deploy-hook "systemctl reload rors-proxy"`.
> - **ACME (M6.19, [ADR 0064](decisoes/0064-acme-no-proxy.md)):** com `acme = true` no app (no lugar de `tls_cert` e `tls_key`) e a seção `[acme]`, o proxy pede o certificado por HTTP-01 e o renova sozinho. Ele responde o desafio em `/.well-known/acme-challenge/` na própria porta 80, antes do `308`.
>   - `[acme]` exige `server.https`, `contact = "mailto:…"` e `terms_of_service_agreed = true`. O `directory` padrão é o da Let's Encrypt em produção; para testar, use o de *staging*.
>   - A conta e os certificados ficam em `acme.dir` (`/var/lib/rors-proxy/acme`, dentro do `StateDirectory` da unidade), em pastas `0700` e arquivos `0600`.
>   - O proxy confere os certificados no início e a cada `acme.check_interval` (12 h). Pede um certificado novo quando falta, quando vence dentro de `acme.renew_before` (30 dias) ou quando não cobre os `hosts`, e troca sem reiniciar.
>   - Uma falha (`RORS-PROXY-006` no log) mantém o certificado em uso. A nova tentativa espera `check_interval` e dobra a cada falha seguida, até 24 h; um `systemctl restart` tenta na hora. Sem certificado utilizável, só aquele app fica sem HTTPS.
>   - Os hosts de um app ACME precisam ser nomes de domínio públicos. Um `acme.dir` fora de `/var/lib/rors-proxy` precisa de `ReadWritePaths=` na unidade.
> - **Serviço (M6.13, [ADR 0040](decisoes/0040-unidade-systemd-do-proxy.md)):** `rors-proxy unit > /etc/systemd/system/rors-proxy.service` imprime a unidade, com os passos de instalação no topo: usuário `rors-proxy`, só `CAP_NET_BIND_SERVICE`, socket em `/run/rors-proxy` (`RuntimeDirectory`, `0750`), estado em `/var/lib/rors-proxy`, `rors-proxy check` antes de subir, `ExecReload` com `SIGHUP` para os certificados e `TimeoutStopSec=45`. Ponha o usuário do deploy no grupo `rors-proxy` (socket), nunca no `rors-proxy-tls` (chaves).

```toml
# /etc/rors-proxy/proxy.toml, com HTTPS por ACME
[server]
http = "0.0.0.0:80"
https = "0.0.0.0:443"

[acme]
contact = "mailto:ops@exemplo.com"
terms_of_service_agreed = true

[[apps]]
name = "loja"
hosts = ["loja.exemplo.com", "www.loja.exemplo.com"]
upstream = "127.0.0.1:3000"
acme = true
```

```toml
# /etc/rors-proxy/proxy.toml
[server]
http = "0.0.0.0:80"

[[apps]]
name = "loja"
hosts = ["loja.exemplo.com", "www.loja.exemplo.com"]
upstream = "127.0.0.1:3000"
```

Saída real, com o `examples/hello` em duas portas (3917 e 3918) atrás do proxy em `127.0.0.1:8088` (os comandos usaram `--socket` com o `server.control` do teste):

```text
$ rors-proxy check --config proxy.toml
✔ proxy.toml válido: 1 app(s), HTTP em 127.0.0.1:8088
  hello → 127.0.0.1:3917 (hello.test)
$ curl -s -H "Host: hello.test" localhost:8088/up
ok
$ rors-proxy status
APP                  UPSTREAM               ANDAMENTO  ATENDIDAS  HOSTS
hello                127.0.0.1:3917                 0          1  hello.test
$ rors-proxy switch hello 127.0.0.1:3918
✔ hello: 127.0.0.1:3917 → 127.0.0.1:3918
$ rors-proxy switch hello 127.0.0.1:3999 --timeout 2s
✗ [RORS-PROXY-002] o upstream 127.0.0.1:3999 não respondeu 200 no readiness em 2s; nada foi trocado
$ rors-proxy status --json
{
  "ok": true,
  "apps": [
    {
      "name": "hello",
      "hosts": [
        "hello.test"
      ],
      "upstream": "127.0.0.1:3918",
      "in_flight": 0,
      "requests": 1
    }
  ]
}
$ curl -s -o /dev/null -w "%{http_code}\n" -H "Host: outro.test" localhost:8088/
404
$ curl -s -o /dev/null -w "%{http_code}\n" -H "Host: hello.test" --request-target http://outro.test/ http://localhost:8088/
400
```

Essa saída é de antes dos túneis WebSocket. Desde o [ADR 0327](decisoes/0327-tuneis-no-status-do-proxy.md), o `status` tem a coluna `TÚNEIS` e o campo `tunnels` do `--json`: os WebSockets abertos do app, que continuam contando no upstream antigo depois de um `switch` até fecharem. Saída real, com um cliente WebSocket aberto:

```text
APP                  UPSTREAM               ANDAMENTO  ATENDIDAS  TÚNEIS  HOSTS
loja                 127.0.0.1:38521                0          1       1  localhost
```

Com HTTPS (`server.https = "127.0.0.1:8443"`, certificado do `openssl req -x509` para `loja.test` e `www.loja.test`), saída real:

```text
$ rors-proxy check --config proxy.toml
✔ proxy.toml válido: 1 app(s), HTTP em 127.0.0.1:8090, HTTPS em 127.0.0.1:8443
  loja → 127.0.0.1:3917 (loja.test, www.loja.test)
$ curl -s --cacert loja.pem --resolve loja.test:8443:127.0.0.1 https://loja.test:8443/up
ok
$ curl -s -o /dev/null -w "%{http_code} %{redirect_url}\n" -H "Host: loja.test" http://127.0.0.1:8090/up
308 https://loja.test:8443/up
$ openssl s_client -connect 127.0.0.1:8443 -servername loja.test -CAfile loja.pem </dev/null 2>/dev/null | grep -E "Negotiated TLS1.3 group|Verify return code"
Negotiated TLS1.3 group: X25519MLKEM768
Verify return code: 0 (ok)
```

Com a chave em `0640` e do mesmo grupo da pasta do socket de controle, o proxy não sobe:

```text
$ rors-proxy check --config proxy.toml
✗ [RORS-PROXY-001] HTTPS: app `loja`: a chave /tmp/claude-1000/s/134839847195/scratchpad/tlscheck/loja.key pode ser lida pelo grupo do socket de controle, onde fica o usuário do deploy; ponha as chaves num grupo só do proxy (`chgrp rors-proxy-tls`, `SupplementaryGroups=rors-proxy-tls`) ou use `chmod 600`
```

Com um certificado só para `loja.test`, o proxy não sobe:

```text
$ rors-proxy check --config proxy.toml
✗ [RORS-PROXY-001] HTTPS: app `loja`: o certificado /tmp/claude-1000/s/134839847195/scratchpad/tlscheck/loja.pem não cobre o host `www.loja.test` (invalid peer certificate: certificate not valid for name "www.loja.test"; certificate is only valid for DnsName("loja.test"))
```

Numa tentativa anterior, o mesmo `switch` para a porta 3918 foi recusado com `RORS-PROXY-002`. O banco daquela instância tinha migrations pendentes, e o `/ready` respondia `503`: é o caso que a troca protege.

> **Estado (M6.12, [ADR 0039](decisoes/0039-deploy-sem-janela-pelo-proxy.md)):** existe o deploy sem janela de indisponibilidade pelo `rors-proxy`.
> - **Unidades:** `rors generate systemd --proxy-ports 3001,3002` gera `<app>@.service` no lugar de `<app>.service`. Cada instância (`<app>@3001.service`) escuta em `127.0.0.1:<porta>` e roda a release de `<path>/slots/<porta>`. O sudo do deploy, no topo da unidade, lista as duas instâncias sem curingas.
> - **Configuração:** `[onprem.proxy]` com `ports` (obrigatória), `app` (o nome no `proxy.toml`, padrão: o do pacote) e `socket` (padrão `/run/rors-proxy/control.sock`). O usuário do SSH precisa de acesso ao socket.
> - **Etapas:** depois do envio, da conferência e das migrations, a release sobe na porta livre (`slot`, `start`), o `/ready` é conferido (`ready`), o `rors-proxy` troca (`proxy`), `current` passa a apontar para ela (`switch`) e a porta antiga é desligada (`stop`). Se algo falha antes da troca, a instância nova é desligada (`cleanup`) e o tráfego fica onde estava. `--rollback` faz o mesmo com a release pronta anterior.

```toml
# config/deploy.toml
[onprem]
hosts = ["deploy@app1.exemplo.com"]

[onprem.proxy]
ports = [3001, 3002]
```

Saída real de um projeto do `rors new --preset api`. O `ssh` e o `sudo systemctl` foram substituídos por scripts que rodam os comandos na própria máquina e sobem o binário como o systemd faria; os scripts de cada etapa, o `rors-proxy`, o `curl` e o app são os de verdade. Durante o segundo deploy, um laço de `curl` pelo proxy fez 406 requisições, todas com `200`:

```text
$ rors deploy onprem --skip-build

  release 20261207T143240Z-0.1.0
  ▸ deploy@servidor
    preflight ✔ 0.1s
    upload    ✔ 0.1s
    verify    ✔ 0.1s
    migrate   ✔ 0.1s
    slot      ✔ 0.1s
    start     ✔ 0.1s
    ready     ✔ 0.1s
    proxy     ✔ 0.1s
    switch    ✔ 0.1s
    stop      ✔ 0.1s
    mark      ✔ 0.1s

  ✔ deploy concluído em 1 host(s)
```

Com uma release que não fica pronta (`ready_timeout = "3s"`), o proxy não é tocado:

```text
$ rors deploy onprem --skip-build

  release 20261207T143250Z-0.1.0
  ▸ deploy@servidor
    preflight ✔ 0.1s
    upload    ✔ 0.1s
    verify    ✔ 0.1s
    migrate   ✔ 0.1s
    slot      ✔ 0.1s
    start     ✔ 0.1s
    ready     ✗ 3.1s
o /ready não respondeu 200 em 3s; veja: journalctl -u loja@3002.service
curl: (7) Failed to connect to 127.0.0.1 port 3002 after 0 ms: Could not connect to server
curl: (7) Failed to connect to 127.0.0.1 port 3002 after 0 ms: Could not connect to server
curl: (7) Failed to connect to 127.0.0.1 port 3002 after 0 ms: Could not connect to server
    cleanup   ✔ 0.1s

  ✗ deploy@servidor: a release não ficou pronta (/ready); o tráfego continua em 127.0.0.1:3001
```

```bash
rors deploy onprem              # build → envio → troca (sem downtime com [onprem.proxy])
rors deploy onprem --rollback
rors deploy onprem accessory up postgres   # serviços auxiliares em containers
```

| Recurso | Detalhe |
|---------|---------|
| Execução | Container Docker/Podman **ou** binário puro com unidades **systemd** geradas (com hardening: `ProtectSystem`, `NoNewPrivileges`, usuário dedicado) |
| Proxy | `rors-proxy` (Rust): TLS automático via ACME, HTTP/2, troca blue/green por host após `/ready` e TLS híbrido pós-quântico |
| Bootstrap | `rors deploy onprem --bootstrap --admin root` prepara o host: usuário, diretórios, `/etc/<app>/env`, unidades, sudoers conferido e `enable` (M6.17), e, opcionalmente, o firewall (`ufw` ou `firewalld`) e o node exporter só para as redes do Prometheus (M6.20) |
| Ambientes isolados | Suporte a deploy **air-gapped**: `rors build --bundle` gera um pacote assinado para transferir sem acesso à internet |

## 11.5 Infraestrutura como código

`rors deploy --target aws|azure|gcp --eject terraform` gera módulos **OpenTofu/Terraform** com tudo o que o alvo precisa (rede, banco, cache, storage, segredos, computação, observabilidade). Assim, os times de plataforma podem revisar, adaptar e assumir a infraestrutura, e o RoRs passa a fazer só o deploy da aplicação.

## 11.6 Resumo por alvo

| Alvo | Complexidade operacional | Melhor para | Escala do worker | Zero downtime |
|------|--------------------------|-------------|------------------|---------------|
| VPS Linux | Baixa | Custo mínimo, on-premises, air-gapped | Manual ou por host | ✅ proxy blue/green |
| Fly.io | Muito baixa | Multirregião, times pequenos | Por process group | ✅ |
| Railway | Muito baixa | Protótipos, previews | Por serviço | ✅ |
| Coolify | Baixa | Self-hosting com interface, um ou poucos servidores | Manual (réplicas do serviço) | ✅ troca depois do `health` |
| Docker (genérico) | Variável | Qualquer orquestrador | Depende | Depende |
| AWS / Azure / GCP | Média | Empresas já na nuvem | KEDA / auto scaling por fila | ✅ |
| Kubernetes | Alta | Plataformas internas, multi-time | KEDA por fila | ✅ rolling/canary |
