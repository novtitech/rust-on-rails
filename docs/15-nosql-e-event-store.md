# 15. Bancos NoSQL e Event Store

A [Camada de dados](04-camada-de-dados.md) cobre os bancos relacionais. Este documento cobre os demais modelos de armazenamento: chave-valor (**Redis**), documentos (**MongoDB**), colunas largas (**Cassandra/ScyllaDB**), analítico (**ClickHouse**) e **event store** (KurrentDB/EventStoreDB e PostgreSQL).

## 15.1 Princípio: uma família, um módulo

> *Abstração comum apenas onde a semântica é comum.*

Forçar todos os bancos em uma única API de ORM gera abstrações vazadas. Cassandra sem `JOIN`, Redis sem queries ad hoc e um event store só com append **não são** bancos relacionais com outra sintaxe. Por isso, cada família tem seu módulo, com a API que reflete as garantias reais do banco.

O que **todos** os módulos compartilham:

| Convenção comum | Como aparece em todos os módulos |
|-----------------|----------------------------------|
| Derive declarativo | `#[derive(Record)]`, `#[derive(KvRecord)]`, `#[derive(Document)]`, `#[derive(WideRow)]`, `#[derive(Aggregate)]` |
| Executor explícito | `&db`, `&kv`, `&docs`, `&wide`, `&events`, sem conexão global |
| Tipos compartilhados | `Contract`, IDs tipados, `Money`, `Timestamp` funcionam em qualquer backend |
| Telemetria | Spans e métricas com as convenções do OpenTelemetry (`db.system = redis`, `mongodb`, `cassandra`…) |
| Configuração | `config/database.toml`, com segredos via `secret://` |
| Testes | Containers efêmeros no `rors test` (Testcontainers) ou fakes em memória gerados |
| Migrations | DSL de migrations do `rors-record` com um "dialeto" por família (CQL, índices do Mongo, validações de schema) |
| Health | Incluídos no `/ready` |
| Integração com eventos | O outbox pode projetar eventos para qualquer um deles (read models) |

## 15.2 Matriz geral de armazenamento

| Banco | Módulo | Modelo | Papel típico | Driver Rust base | Compatíveis | Fase |
|-------|--------|--------|--------------|------------------|-------------|------|
| PostgreSQL, MySQL, MariaDB, SQLite, SQL Server | `rors-record` | Relacional | Fonte de verdade | sqlx, tiberius | Aurora, Azure SQL, Cloud SQL, CockroachDB (PG wire, parcial) | MVP / 1.0 |
| **Redis** | `rors-kv` | Chave-valor e estruturas | Cache, sessões, rate limit, locks, pub/sub, filas, streams | `redis` / `fred` | **Valkey**, Dragonfly, ElastiCache, Azure Managed Redis, Memorystore | **1.0** |
| **MongoDB** | `rors-document` | Documentos | Catálogos flexíveis, conteúdo, dados semiestruturados | `mongodb` (oficial) | Azure Cosmos DB for MongoDB, Amazon DocumentDB (compatibilidade parcial), FerretDB | 2.0 |
| **Cassandra / ScyllaDB** | `rors-wide` | Colunas largas | Séries temporais, escrita massiva, alta disponibilidade multi-DC | `scylla` (compatível com Cassandra) | Apache Cassandra 4/5, ScyllaDB, DataStax Astra, Amazon Keyspaces (parcial) | 2.0 |
| **ClickHouse** | `rors-analytics` | Colunar analítico | Read models, relatórios, eventos e telemetria de negócio | `clickhouse` (oficial) | ClickHouse Cloud | 2.0 |
| **KurrentDB (EventStoreDB)** | `rors-es` | Event store | Event sourcing com streams, assinaturas e projeções | Cliente gRPC oficial | KurrentDB / EventStoreDB | 2.0 |
| **PostgreSQL como event store** | `rors-es` | Event store em tabela append-only | Event sourcing sem infraestrutura extra | sqlx | Qualquer PostgreSQL | **1.0** |
| DynamoDB, Cosmos DB (NoSQL API) | `rors-wide` / `rors-document` | Chave-partição | Serverless nas nuvens | SDKs oficiais | — | 3.0 |
| OpenSearch / Elasticsearch, Meilisearch | `rors-search` | Busca textual | Busca e facetas | Clientes oficiais | — | 2.0 |
| Vetores (pgvector, Qdrant) | `rors-ai` | Vetorial | RAG, similaridade | sqlx, `qdrant-client` | — | 1.0 (pgvector) / 2.0 |

## 15.3 Redis (`rors-kv`)

Redis é tratado como **infraestrutura de primeira classe a partir da 1.0**, por ser o banco não relacional mais usado em aplicações web. Ele continua **opcional**: tudo o que o Redis faz no RoRs tem um equivalente no banco relacional, então apps pequenos não precisam dele.

### Papéis no framework

| Papel | Sem Redis (padrão) | Com Redis |
|-------|--------------------|-----------|
| Cache | Memória local (moka) / tabela | `rors-cache` com Redis, invalidação por tags |
| Sessões | Cookie criptografado / tabela | Store Redis com TTL |
| Rate limit distribuído | Tabela | GCRA atômico via script Lua |
| Pub/sub do Cable | PG `LISTEN/NOTIFY` | Redis Pub/Sub (ou Sharded Pub/Sub em cluster) |
| Fila de jobs | Tabela com `SKIP LOCKED` | Redis Streams com consumer groups |
| Locks distribuídos | Advisory locks do PostgreSQL | Lock com fencing token (ver nota) |
| Broker de mensagens | Outbox → bus no PG | **Redis Streams** como broker leve ([Mensageria](16-mensageria.md)) |

### API tipada

```rust
// Estruturas de dados com tipos, chaves com namespace e TTL declarados
#[derive(KvRecord, Serialize, Deserialize)]
#[kv(key = "cart:{user_id}", ttl = "7d", encoding = "msgpack")]
pub struct Cart { pub user_id: UserId, pub items: Vec<CartItem> }

Cart::put(&cart, &ctx.kv).await?;
let cart = Cart::get(user_id, &ctx.kv).await?;                 // Option<Cart>

// Estruturas nativas tipadas
let ranking = ctx.kv.sorted_set::<ProductId>("ranking:vendas");
ranking.incr(product.id, 1.0).await?;
let top = ranking.top(10).await?;                                // Vec<(ProductId, f64)>

// Cache com tags e proteção contra stampede (single-flight)
let page = ctx.cache().fetch(("catalog", filter.hash()), "10m", || async { load_page(&filter).await })
    .tags(["catalog"]).await?;
ctx.cache().invalidate_tag("catalog").await?;                    // disparado pelo evento ProductUpdated
```

### Topologias suportadas

Standalone, **Sentinel** (failover) e **Cluster** (com roteamento de slots e hash tags automáticas em chaves que precisam ficar no mesmo slot), além de TLS e ACL.

> **Nota sobre locks:** locks distribuídos em Redis não garantem exclusão mútua sob falhas (pausas de processo, relógio). O `rors-kv` gera um **fencing token** monotônico, e as operações protegidas validam esse token no banco. Para exclusão estrita, o padrão continua sendo o advisory lock do PostgreSQL.

## 15.4 MongoDB (`rors-document`)

```rust
#[derive(Document, Serialize, Deserialize, Contract)]
#[document(collection = "products", validate = true)]   // gera $jsonSchema a partir do tipo
pub struct ProductDoc {
    #[document(id)] pub id: ProductId,
    pub name: String,
    pub attributes: BTreeMap<String, AttrValue>,         // atributos variáveis por categoria
    pub variants: Vec<Variant>,                          // documentos embutidos
    #[document(reference)] pub brand_id: BrandId,        // referência a outro documento
    #[document(index(unique))] pub sku: String,
}

let docs = ProductDoc::find(doc! { "attributes.cor": "azul" })   // filtro BSON, ou o builder tipado abaixo
    .sort(product_doc::name.asc())
    .limit(20)
    .all(&ctx.docs).await?;

let docs = ProductDoc::query()
    .filter(product_doc::variants.elem_match(variant::stock.gt(0)))
    .all(&ctx.docs).await?;

// Aggregation pipeline tipado
let stats = ProductDoc::aggregate()
    .unwind(product_doc::variants)
    .group(product_doc::brand_id, |g| g.sum("estoque", variant::stock))
    .run::<BrandStock>(&ctx.docs).await?;
```

| Recurso | Design |
|---------|--------|
| Schema | Validação `$jsonSchema` **gerada do tipo Rust** e aplicada por migration, o que mantém o banco e o código alinhados |
| Migrations | Índices, validações e transformações de documentos em lote (`rors g migration --mongo`) |
| Transações | Multi-documento em replica set (`ctx.docs.begin()`), com a mesma semântica de RAII do relacional |
| Change Streams | Viram **eventos de domínio** no RoRs (`#[document(change_events)]`), com retomada via resume token |
| Embutir vs. referenciar | Decisão explícita no tipo (`Vec<Variant>` embutido vs. `#[document(reference)]`), e o eager loading de referências usa `$lookup` ou consulta em lote |
| Multi-tenant | Filtro automático por campo, ou banco por tenant |

## 15.5 Cassandra e ScyllaDB (`rors-wide`)

O Cassandra exige **modelar pela consulta**: cada tabela atende a um padrão de acesso. O RoRs transforma essa regra em **verificação de compilação**.

```rust
#[derive(WideRow, Serialize, Deserialize)]
#[wide(table = "sensor_readings", compaction = "time_window(1d)", ttl = "90d")]
pub struct SensorReading {
    #[partition_key] pub device_id: DeviceId,
    #[partition_key] pub day: Date,                  // bucket diário evita partições gigantes
    #[clustering_key(desc)] pub at: Timestamp,
    pub temperature: f32,
    pub humidity: f32,
}

// ✅ compila: filtra pela chave de partição completa e ordena pela clustering key
let rows = SensorReading::query()
    .partition((device_id, today))
    .clustering(sensor_readings::at.gt(one_hour_ago))
    .consistency(Consistency::LocalQuorum)
    .all(&ctx.wide).await?;

// ❌ não compila: falta a chave de partição (seria um full scan no cluster)
// SensorReading::query().filter(sensor_readings::temperature.gt(30.0))
```

| Recurso | Design |
|---------|--------|
| Driver | `scylla` (Rust nativo, *shard-aware* no ScyllaDB e *token-aware* no Cassandra) |
| Consistência | Configurável por query e por padrão do record (`ONE`, `LOCAL_QUORUM`, `QUORUM`…) |
| Escrita condicional | Lightweight transactions (`.if_not_exists()`, `.if_(...)`) explícitas, porque têm custo alto |
| Lotes | `batch` apenas para a **mesma partição** (o RoRs avisa em lotes multipartição) |
| Contadores, TTL, coleções | Tipos dedicados (`Counter`, `#[wide(ttl)]`, `Set<T>`, `Map<K,V>`) |
| Migrations | CQL versionado (`rors g migration --cql`) com verificação de compatibilidade de schema |
| Lint de modelagem | Alerta de partições sem bucket temporal e de índices secundários em colunas de alta cardinalidade |
| Multi-DC | Política de balanceamento *DC-aware* configurada em `database.toml` |

## 15.6 ClickHouse (`rors-analytics`)

- `#[derive(AnalyticsRow)]` com engine declarada (`MergeTree`, `ReplacingMergeTree`, `AggregatingMergeTree`), ordenação e partição.
- **Inserção em lote assíncrona** (buffer por tamanho e tempo), porque o ClickHouse não é feito para inserções unitárias.
- `sql!` com dialeto ClickHouse, validado contra o schema.
- **Projeções a partir do outbox:** `#[projection(to = "clickhouse")]` transforma eventos de domínio em linhas analíticas, alimentando dashboards e o CQRS completo do nível 5.

## 15.7 Event Store e Event Sourcing (`rors-es`)

### Quando usar

O event sourcing é **opt-in por fatia**, nunca o padrão. Ele vale a pena quando:
- o **histórico** é requisito de negócio (financeiro, contábil, auditoria regulatória);
- é preciso reconstruir o estado em qualquer ponto no tempo;
- vários read models diferentes derivam do mesmo fluxo de fatos.

Para CRUD comum, o custo (versionamento de eventos, projeções, consistência eventual) não compensa. A [Análise Arquitetural](02-analise-arquitetural.md) trata isso como uma variação dos níveis 4 e 5.

### Modelo de programação

```rust
#[derive(Aggregate, Default)]
#[aggregate(stream = "account-{id}", snapshot_every = 100)]
pub struct Account { id: AccountId, balance: Money, status: AccountStatus }

#[derive(DomainEvent, Serialize, Deserialize, Contract)]
#[event(version = 2)]                     // versões antigas convertidas por upcasters
pub enum AccountEvent {
    Opened { owner: UserId },
    Deposited { amount: Money },
    Withdrawn { amount: Money },
    Frozen { reason: String },
}

impl Aggregate for Account {
    type Event = AccountEvent;
    type Command = AccountCommand;
    type Error = AccountError;

    // Decisão: pura, sem I/O, fácil de testar
    fn decide(&self, cmd: AccountCommand) -> Result<Vec<AccountEvent>, AccountError> {
        match cmd {
            AccountCommand::Withdraw { amount } if amount > self.balance => Err(AccountError::InsufficientFunds),
            AccountCommand::Withdraw { amount } => Ok(vec![AccountEvent::Withdrawn { amount }]),
            // …
        }
    }

    // Evolução: aplica um evento ao estado
    fn apply(&mut self, e: &AccountEvent) {
        match e {
            AccountEvent::Deposited { amount } => self.balance += *amount,
            AccountEvent::Withdrawn { amount } => self.balance -= *amount,
            // …
        }
    }
}

// Na action: carrega o stream, decide e grava com concorrência otimista (versão esperada do stream)
let events = ctx.events().handle::<Account>(account_id, AccountCommand::Withdraw { amount }).await?;
```

```rust
// Teste do agregado no estilo given/when/then, sem banco
AggregateTest::<Account>::given([Opened { owner }, Deposited { amount: brl(100) }])
    .when(Withdraw { amount: brl(150) })
    .then_err(AccountError::InsufficientFunds);
```

### Backends

| Backend | Quando usar | Recursos |
|---------|-------------|----------|
| **PostgreSQL** (padrão, 1.0) | Começar sem nova infraestrutura | Tabela append-only, versão por stream com constraint única (concorrência otimista), assinaturas por posição global, snapshots em tabela |
| **KurrentDB / EventStoreDB** (2.0) | Event sourcing como peça central, muitos streams, projeções no servidor | Cliente gRPC, *expected revision*, assinaturas *catch-up* e persistentes, projeções do servidor, `$all` filtrado |
| Outros (adaptador) | Requisitos específicos | Trait `EventStore` pública para implementações da comunidade |

### Projeções e assinaturas

```rust
#[projection(from = AccountEvent, checkpoint = "db")]
async fn account_balance_view(e: Envelope<AccountEvent>, tx: &Tx) -> Result<()> {
    // Read model relacional: idempotente pela posição do evento
    AccountBalance::upsert_from(&e, tx).await
}
```

- **Checkpoints** transacionais junto com o read model: exatamente uma vez efetivo.
- **Rebuild**: `rors es replay account_balance_view` reconstrói o read model do zero, em paralelo com o antigo, e depois troca.
- **Destinos:** tabelas relacionais, ClickHouse, Redis, OpenSearch, ou **publicação em brokers** ([Mensageria](16-mensageria.md)).
- **Versionamento:** `#[event(version = N)]` + upcasters testados. O `rors check events` impede uma mudança incompatível sem nova versão.
- **GDPR/LGPD em event sourcing:** dados pessoais em eventos usam **crypto-shredding** (`#[encrypted(per_subject)]`). Apagar a chave do titular torna os dados ilegíveis sem reescrever o histórico imutável.
