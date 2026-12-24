# 16. Mensageria: RabbitMQ, Kafka, NATS e outros brokers

## 16.1 Três mecanismos, três propósitos

O RoRs separa três coisas que outros frameworks costumam misturar:

| Mecanismo | Módulo | Propósito | Escopo | Infraestrutura padrão |
|-----------|--------|-----------|--------|-----------------------|
| **Eventos de domínio** | `rors-events` | Desacoplar fatias **dentro** da aplicação | Processo / aplicação | Nenhuma (em memória + outbox no banco) |
| **Jobs** | `rors-jobs` | Executar trabalho assíncrono **da própria aplicação** (e-mail, relatório) | Aplicação | Tabela no banco |
| **Mensageria** | `rors-messaging` | Integrar **serviços e sistemas diferentes** | Entre sistemas | **Broker externo à escolha** |

Os três compartilham o **Transactional Outbox**: nada é publicado se a transação fizer rollback.

> **Estado:** os jobs existem desde o M5.1 ([ADR 0022](decisoes/0022-jobs-no-banco.md)): `#[derive(Job)]`, a fila na tabela `rors_jobs`, `enqueue(&mut tx)` na transação da action, tentativas com espera exponencial, `worker` e `jobs …` no binário da aplicação; `#[job(unique_for = "…")]` evita cópias de um job igual na fila desde o M5.8 ([ADR 0045](decisoes/0045-unicidade-de-jobs.md)), e `#[job(cron = "…")]` enfileira jobs recorrentes pelo agendador desde o M5.9 ([ADR 0046](decisoes/0046-jobs-agendados-cron.md)). `#[job(priority = N)]` (de -100 a 100) põe um job à frente dos de menor prioridade na mesma fila, com a coluna de `rors::jobs::add_job_priority(m)` ([ADR 0080](decisoes/0080-prioridade-de-jobs.md)). O job enfileirado (ou o evento publicado) dentro de `rors::record::tenant::with_tenant`, como numa requisição com tenant, grava o tenant na coluna de `rors::jobs::add_job_tenant(m)`, e o worker o executa no mesmo escopo; a unicidade é por tenant, e sem a coluna o enfileiramento num tenant é `RORS-JOB-010` ([ADR 0390](decisoes/0390-tenant-nos-jobs.md)). O `jobs failed` e o painel `/_rors` mostram o tenant de cada job falho que o tem ([ADR 0392](decisoes/0392-tenant-nos-jobs-falhos.md)). Ao remover um tenant, `rors::jobs::discard_tenant_jobs(id, &mut tx)` apaga da fila, na mesma transação, todos os jobs dele, inclusive os falhos e o que está rodando, que termina a tentativa atual e não volta; sem a coluna, é `RORS-JOB-011` ([ADR 0396](decisoes/0396-jobs-do-tenant-removido.md)). Pela CLI do app, o mesmo é `jobs discard --tenant <id>` ([ADR 0397](decisoes/0397-jobs-discard-tenant.md)). O `jobs failed --tenant <id>` lista só os jobs falhos de um tenant ([ADR 0398](decisoes/0398-jobs-failed-tenant.md)). O `jobs retry --tenant <id>` os devolve à fila de uma vez ([ADR 0399](decisoes/0399-jobs-retry-tenant.md)). O `jobs status --tenant <id>` conta, por fila, só os jobs do tenant ([ADR 0400](decisoes/0400-jobs-status-tenant.md)). No painel, `/_rors?tenant=<id>` mostra o mesmo na seção de jobs ([ADR 0401](decisoes/0401-painel-de-jobs-por-tenant.md)). A entrega é "pelo menos uma vez": jobs precisam ser idempotentes. Os eventos de domínio com outbox existem dentro do processo, pela fila de jobs ([ADR 0346](decisoes/0346-eventos-de-dominio-pela-fila-de-jobs.md), seção [16.4](#164-modelo-de-programação)); o crate `rors-events`, a publicação em brokers e o inbox são planejados para a 1.0.

```mermaid
flowchart LR
    A[Action] -->|tx.emit| OB[(Outbox<br/>mesma transação)]
    OB --> D[Dispatcher]
    D --> S[Assinantes internos]
    D --> J[Jobs]
    D --> PUB[Publisher]
    PUB --> RMQ[(RabbitMQ)]
    PUB --> KFK[(Kafka)]
    PUB --> NATS[(NATS JetStream)]
    PUB --> OTH[(SQS/SNS · Service Bus · Pub/Sub · Pulsar · Redis Streams · MQTT)]
    RMQ & KFK & NATS & OTH --> C[Consumers<br/>+ Inbox de deduplicação]
```

## 16.2 Brokers suportados

| Broker | Adaptador | Crate base | Melhor para | Fase |
|--------|-----------|------------|-------------|------|
| **PostgreSQL (bus interno)** | `messaging/pg` | sqlx | Desenvolvimento, apps pequenos, monólito modular. **Zero infraestrutura** | MVP |
| **RabbitMQ** | `messaging/rabbitmq` | `lapin` (AMQP 0-9-1) + `rabbitmq-stream-client` (Streams) | Roteamento rico (exchanges, routing keys), filas de trabalho, prioridade, RPC, integração corporativa | **1.0** |
| **Apache Kafka** | `messaging/kafka` | `rdkafka` (librdkafka) | Alto volume, retenção longa, replay, ordenação por partição, data pipelines | **1.0** |
| **NATS JetStream** | `messaging/nats` | `async-nats` (oficial) | Baixa latência, edge, multicloud, simplicidade operacional | **1.0** |
| **Redis Streams** | `messaging/redis` | `redis` / `fred` | Quem já tem Redis e precisa de um broker leve | **1.0** |
| **AWS SQS + SNS** | `messaging/aws` | `aws-sdk-sqs`, `aws-sdk-sns` | Serverless na AWS, fan-out via SNS | **1.0** |
| **Azure Service Bus** | `messaging/azure` | AMQP 1.0 (`fe2o3-amqp`) ou SDK oficial quando estável | Ecossistema Microsoft, sessões, transações | 2.0 |
| **Google Cloud Pub/Sub** | `messaging/gcp` | Cliente gRPC do Pub/Sub | Ecossistema GCP | 2.0 |
| **Apache Pulsar** | `messaging/pulsar` | `pulsar` | Multi-tenant nativo, geo-replicação, filas e streams no mesmo sistema | 2.0 |
| **MQTT** (Mosquitto, EMQX, HiveMQ) | `messaging/mqtt` | `rumqttc` | IoT e dispositivos | 2.0 |
| **AMQP 1.0** genérico (ActiveMQ Artemis, Qpid) | `messaging/amqp1` | `fe2o3-amqp` | Integração com legado Java/IBM | 3.0 |
| **Amazon EventBridge / Azure Event Grid** | `messaging/cloud-events` | SDKs oficiais | Eventos entre serviços gerenciados de nuvem | 3.0 |

Os adaptadores são **feature flags**, então só o broker usado é compilado.

## 16.3 Abstração por capacidades, não pelo menor denominador comum

Uma API única que finge que RabbitMQ e Kafka são iguais esconde diferenças importantes (ordenação, replay, roteamento). O `rors-messaging` tem:

1. **Um núcleo comum** usado em 90% dos casos: publicar uma mensagem tipada, consumir com retry, DLQ, idempotência e tracing.
2. **Capacidades declaradas** por adaptador e verificadas **em compilação** (trait bounds). Pedir um recurso que o broker não oferece não compila.
3. **Extensões específicas** acessíveis quando necessário (`.rabbitmq(|opts| …)`, `.kafka(|opts| …)`).

| Capacidade | RabbitMQ | Kafka | NATS JS | Redis Streams | SQS/SNS | Service Bus | Pub/Sub | Pulsar |
|------------|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| Consumer groups (competição) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Fan-out (pub/sub) | ✅ exchanges | ✅ grupos | ✅ | ✅ grupos | ✅ via SNS | ✅ tópicos | ✅ | ✅ |
| Ordenação por chave | ⚠️ fila única / consistent hash | ✅ partição | ✅ subject | ✅ por stream | ✅ FIFO + group id | ✅ sessões | ✅ ordering key | ✅ key_shared |
| Replay / retenção longa | ✅ Streams | ✅ | ✅ | ✅ (limitado) | ❌ | ❌ | ✅ (seek) | ✅ |
| Roteamento por padrão | ✅ topic/headers | ❌ | ✅ wildcards | ❌ | ✅ filtros SNS | ✅ filtros | ✅ filtros | ✅ |
| Entrega atrasada | ✅ (plugin) | ❌ (emulado) | ⚠️ (redelivery com atraso) | ❌ (emulado) | ✅ | ✅ | ❌ (emulado) | ✅ |
| Prioridade | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| DLQ nativa | ✅ DLX | ❌ (tópico DLQ) | ⚠️ (advisories + stream DLQ) | ❌ (stream DLQ) | ✅ | ✅ | ✅ | ✅ |
| Request/reply (RPC) | ✅ | ❌ | ✅ | ❌ | ❌ | ✅ | ❌ | ❌ |
| Transações no broker | ✅ | ✅ | ❌ | ✅ MULTI | ❌ | ✅ | ❌ | ✅ |

Onde aparece "emulado", o RoRs implementa o recurso no cliente (ex.: atraso via tabela de agendamento) e **documenta o custo**. O `rors explain broker kafka` lista o que é nativo e o que é emulado.

## 16.4 Modelo de programação

### Eventos de domínio (existe, ADR 0346)

Um evento é um tipo com `impl rors::jobs::Event`; cada assinante é uma função com `#[subscriber]`. O `emit` grava uma entrega `rors.DeliverEvent` por assinante, na fila dele (padrão `default`), na mesma transação da mudança: com rollback, ninguém recebe o evento. A falha de um assinante repete só a entrega dele. Copiado de `examples/hello/src/features/audit.rs`:

```rust
#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "rors::serde", deny_unknown_fields)]
pub struct AuditRequested {
    pub message: String,
}

impl rors::jobs::Event for AuditRequested {
    const NAME: &'static str = "audit.Requested";
}

#[subscriber(name = "audit.notify_requested", queue = "audit")]
async fn notify_requested(ctx: Ctx, event: AuditRequested) -> Result<(), JobError> {
    RecordAudit { message: format!("avisado: {}", event.message) }.perform(ctx).await
}

// Na action: as entregas só existem se a transação fizer commit.
let mut tx = db.begin().await?;
rors::jobs::emit(&AuditRequested { message: "pago".into() }, &mut tx).await?;
tx.commit().await?;
```

O nome do assinante fica gravado em cada entrega: sem `name = "…"`, é o caminho da função. Dois assinantes com o mesmo nome impedem o boot (`RORS-JOB-009`). `queue = "…"` põe as entregas do assinante noutra fila ([ADR 0347](decisoes/0347-fila-por-assinante.md)), para que um assinante lento não atrase os outros; o worker avisa quando a fila de um assinante não está em `jobs.queues`.

### Mensagens tipadas com envelope padrão

```rust
#[derive(Message, Serialize, Deserialize, Contract)]
#[message(
    name = "orders.order_placed",     // nome lógico, independente do broker
    version = 1,
    key = "order_id",                 // chave de ordenação e particionamento
)]
pub struct OrderPlaced {
    pub order_id: OrderId,
    pub customer_id: CustomerId,
    pub total: Money,
    pub items: Vec<OrderLine>,
}
```

O envelope segue o padrão **CloudEvents** (CNCF): `id`, `source`, `type`, `specversion`, `time`, `datacontenttype`, mais as extensões `traceparent` (tracing), `tenantid` e `dataversion`. Isso torna as mensagens legíveis por qualquer sistema compatível, mesmo fora do RoRs.

### Publicação (sempre via outbox)

```rust
let tx = ctx.db().begin().await?;
let order = Order::create(form, &tx).await?;
tx.publish(OrderPlaced::from(&order));      // grava no outbox, na mesma transação
tx.commit().await?;                         // o relay entrega ao broker depois do commit
```

Para casos sem transação (telemetria, por exemplo), existe `ctx.messaging().publish_now(...)`, que é explícito sobre não ter garantia transacional.

### Consumo

```rust
#[consumer(
    message = OrderPlaced,
    group = "billing",                // consumer group / fila durável
    concurrency = 16,                 // processamento paralelo respeitando a ordem por chave
    retry = "exponential(5, 1s..5m)",
    dlq = true,
)]
async fn create_invoice(msg: Received<OrderPlaced>, ctx: Ctx) -> Result<Ack> {
    let tx = ctx.db().begin().await?;
    Invoice::create_for(&msg.payload, &tx).await?;
    tx.commit().await?;
    Ok(Ack)
}
```

| Garantia | Como o RoRs entrega |
|----------|---------------------|
| **Pelo menos uma vez** | Ack só após o sucesso do handler (padrão em todos os brokers) |
| **Efetivamente uma vez** | **Inbox**: o ID da mensagem é gravado na mesma transação do handler, e duplicatas são descartadas automaticamente (`#[consumer(idempotent)]`, padrão) |
| **Ordem por chave** | Paralelismo por chave: mensagens com a mesma `key` são processadas em série, e chaves diferentes em paralelo |
| **Erros transitórios vs. permanentes** | `Err(Retry)` reagenda com backoff, `Err(Reject)` vai direto para a DLQ, panic é tratado como transitório com limite |
| **Backpressure** | Prefetch / `max.poll.records` / `max_ack_pending` derivados de `concurrency` |
| **Shutdown gracioso** | Para de buscar, termina as mensagens em voo, confirma offsets e fecha |

### Configuração por ambiente

O código de publicação e consumo **não muda** entre ambientes. Só o adaptador muda:

```toml
# config/messaging.toml
[default]
broker = "pg"                          # dev e testes: sem infraestrutura

[production]
broker = "rabbitmq"
url = "secret://aws-sm/prod/amqp_url"
tls = { pq_hybrid = true }

[production.rabbitmq]
exchange_type = "topic"                # orders.order_placed → exchange "orders", routing key "order_placed"
quorum_queues = true                   # filas replicadas (Raft)
publisher_confirms = true
prefetch = 32

[analytics]                            # ambiente com outro broker
broker = "kafka"
brokers = ["kafka-1:9092", "kafka-2:9092"]
[analytics.kafka]
acks = "all"
idempotent_producer = true
compression = "zstd"
```

Também é possível usar **vários brokers ao mesmo tempo**: cada mensagem é roteada para um destino (`#[message(broker = "kafka")]`), por exemplo comandos internos via RabbitMQ e eventos analíticos via Kafka.

## 16.5 Mapeamento de conceitos por broker

| Conceito RoRs | RabbitMQ | Kafka | NATS JetStream | SQS/SNS |
|---------------|----------|-------|----------------|---------|
| Nome da mensagem `orders.order_placed` | Exchange `orders` + routing key `order_placed` | Tópico `orders.order_placed` | Subject `orders.order_placed` | Tópico SNS `orders-order_placed` |
| `group = "billing"` | Fila `billing.orders.order_placed` vinculada ao exchange | Consumer group `billing` | Consumer durável `billing` | Fila SQS `billing-orders-order_placed` assinando o SNS |
| `key` | Header + exchange consistent-hash (opcional) | Chave da partição | Parte do subject | `MessageGroupId` (FIFO) |
| DLQ | DLX + fila `.dlq` | Tópico `.dlq` | Stream de DLQ | Redrive policy |
| Retry com atraso | Fila de espera com TTL ou plugin de atraso | Tópicos de retry escalonados | `nak` com atraso | Visibility timeout |

A topologia (exchanges, filas, tópicos, partições, consumers) é **declarada pelo código** e aplicada por `rors messaging provision` (ou exportada como IaC). Isso evita deriva entre o código e o broker.

## 16.6 Contratos de mensagens e evolução

| Recurso | Design |
|---------|--------|
| **AsyncAPI** | `rors messaging spec` gera um documento **AsyncAPI 3** (o equivalente ao OpenAPI para mensageria) com todas as mensagens, canais e versões |
| Formatos | JSON (padrão), **Protobuf** ou **Avro** por mensagem (`#[message(format = "avro")]`) |
| Schema Registry | Integração com Confluent / Apicurio / Redpanda Registry para Avro e Protobuf |
| Compatibilidade | `rors check messages` compara com o último contrato publicado e **bloqueia** mudanças incompatíveis sem nova `version` |
| Upcasting | Consumidores recebem a versão mais nova, e conversores tratam as versões antigas |
| Mensagens de outros sistemas | `rors g message --from-asyncapi spec.yaml` ou `--from-avro` gera os tipos Rust |

## 16.7 Padrões prontos

| Padrão | Uso | API |
|--------|-----|-----|
| **Transactional Outbox** | Publicar com garantia | `tx.publish(...)` (padrão) |
| **Inbox / consumidor idempotente** | Deduplicação | `#[consumer(idempotent)]` (padrão) |
| **Saga (orquestração)** | Processos longos entre serviços com compensação | `#[saga]` com passos e compensações, estado persistido |
| **Process manager / coreografia** | Reação a eventos de vários serviços | Consumers + estado em Record |
| **Request/Reply** | RPC assíncrono (RabbitMQ, NATS, Service Bus) | `ctx.messaging().request::<Q, R>(q).timeout(5s)` |
| **Competing consumers** | Escalar processamento | `concurrency` + réplicas do papel `worker` |
| **Claim check** | Mensagens grandes | `#[message(claim_check = "storage")]` guarda o payload no `rors-storage` e envia só a referência |
| **Event-carried state transfer** | Réplicas locais de dados de outro serviço | `#[projection(from_message = ...)]` para um Record local |

```rust
#[saga(name = "checkout")]
impl CheckoutSaga {
    step!(reserve_stock      => compensate release_stock);
    step!(charge_payment     => compensate refund_payment);
    step!(schedule_shipping  => compensate cancel_shipping);
}
```

## 16.8 Operação e observabilidade

| Aspecto | Design |
|---------|--------|
| Tracing | `traceparent` propagado no envelope, e o trace atravessa serviços e brokers |
| Métricas | `messaging.client.*` (convenções OTel): publicadas, consumidas, latência fim a fim, lag por grupo, mensagens na DLQ |
| Dashboards | Painel "Mensageria" no Grafana gerado, com lag, throughput, DLQ e falhas por consumer |
| Escala | Workers escalam por **lag** com KEDA (scalers para RabbitMQ, Kafka, NATS, SQS, Service Bus, Pub/Sub, Redis Streams) |
| DLQ | `rors messaging dlq list|inspect|replay|purge`, e também ferramenta MCP somente leitura para agentes investigarem falhas |
| Testes | `rors test` usa o bus em memória, com asserções `assert_published!(OrderPlaced { .. })`. Testes de integração sobem o broker real via Testcontainers |
| Segurança | TLS (com troca de chaves híbrida pós-quântica onde o broker suporta), SASL/mTLS, credenciais via `secret://`, ACL mínima gerada na provisão |

## 16.9 Serviços gerenciados por nuvem

| Broker | AWS | Azure | GCP | Outros |
|--------|-----|-------|-----|--------|
| RabbitMQ | Amazon MQ for RabbitMQ | (VM ou AKS com operador) | (GKE com operador) | CloudAMQP |
| Kafka | Amazon MSK | Event Hubs (API Kafka) | Managed Service for Apache Kafka | Confluent Cloud, Redpanda, Aiven |
| NATS | (EC2/EKS) | (AKS) | (GKE) | Synadia Cloud |
| Nativo da nuvem | SQS + SNS | Service Bus | Pub/Sub | — |

O `rors deploy` pode provisionar o broker gerenciado correspondente ao alvo, ou apontar para um existente (ver [Deploy](11-deploy.md)).

## 16.10 Qual broker escolher

| Cenário | Recomendação |
|---------|--------------|
| Monólito modular, início de projeto | **Bus no PostgreSQL**. Migrar depois é só configuração |
| Integração corporativa, roteamento por regras, filas de trabalho, prioridade | **RabbitMQ** |
| Alto volume, replay, data pipeline, analytics, event streaming | **Kafka** (ou Redpanda) |
| Baixa latência, edge, multicloud, operação simples | **NATS JetStream** |
| Totalmente gerenciado em uma nuvem | **SQS/SNS**, **Service Bus** ou **Pub/Sub** |
| IoT | **MQTT** com ponte para Kafka ou NATS |
| Event sourcing | Event store ([KurrentDB ou PostgreSQL](15-nosql-e-event-store.md#157-event-store-e-event-sourcing-rors-es)) + publicação em broker para integração |
