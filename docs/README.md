# Rust on Rails (RoRs): Documento de Arquitetura

> Framework full stack para Rust com a produtividade do Ruby on Rails, sem abrir mão de performance, segurança de memória, concorrência e tipagem forte. Projetado para ser usado por humanos e, principalmente, por agentes de IA.

## Índice

| # | Documento | Conteúdo | Entregável do briefing |
|---|-----------|----------|------------------------|
| 1 | [Visão geral](01-visao-geral.md) | Objetivos, filosofia, diferenciais, não-objetivos, riscos | 1 |
| 2 | [Análise arquitetural](02-analise-arquitetural.md) | Limitações do MVC, comparação de 8 arquiteturas, decisão (PSA) | Filosofia |
| 3 | [Arquitetura interna](03-arquitetura-interna.md) | Camadas, crates, fluxo de requisição, módulos, equivalentes do Rails, hot reload | 2 |
| 4 | [Camada de dados / ORM](04-camada-de-dados.md) | Sintaxe, query builder, relacionamentos, lazy/eager loading, migrations, 5 bancos SQL, NoSQL | 5 + Banco de dados |
| 5 | [Frontend](05-frontend.md) | Integração React, CSR, SSR, streaming, Server Components, islands, bundling, Leptos | 7 + Stack |
| 6 | [Estrutura de pastas](06-estrutura-de-pastas.md) | Projeto gerado completo, convenções de nomes, `rors.toml` | 3 |
| 7 | [CLI](07-cli.md) | Todos os comandos `rors` | 4 |
| 8 | [Sistema web](08-sistema-web.md) | Rotas, middleware, actions (controllers), REST, GraphQL, WebSockets, SSE | 6 |
| 9 | [Segurança](09-seguranca.md) | CSRF, XSS, SQLi, rate limit, JWT, OAuth2, OIDC, RBAC, ABAC, **criptografia pós-quântica NIST** | 8 + PQC |
| 10 | [Observabilidade](10-observabilidade.md) | Logs estruturados, métricas, tracing, OpenTelemetry, Prometheus, Grafana, SLOs | 9 |
| 11 | [Deploy](11-deploy.md) | Docker, Kubernetes, AWS, Azure, GCP, Fly.io, Railway, VPS Linux | 10 |
| 12 | [Comparativo](12-comparativo.md) | Rails, Laravel, NestJS, Phoenix, Spring Boot, ASP.NET Core, Axum, Actix Web | 11 |
| 13 | [Roadmap](13-roadmap.md) | MVP, 1.0, 2.0, 3.0, governança e KPIs | 12 |
| 14 | [IA nativa](14-ia-nativa.md) | MCP, skills, papéis de agente, memória, verificação, guardrails, `rors-ai` | Requisito de IA |
| 15 | [NoSQL e Event Store](15-nosql-e-event-store.md) | Redis, MongoDB, Cassandra/ScyllaDB, ClickHouse, KurrentDB/EventStoreDB, event sourcing | Banco de dados (NoSQL) |
| 16 | [Mensageria](16-mensageria.md) | RabbitMQ, Kafka, NATS, Redis Streams, SQS/SNS, Service Bus, Pub/Sub, Pulsar, MQTT; outbox, inbox, sagas, AsyncAPI | Integração |
| 17 | [Configuração e modularidade](17-configuracao-e-modularidade.md) | Padrões por preset, módulos ativáveis, configuração em camadas, substituição de componentes, `eject`, feature flags | Configurabilidade |

Decisões registradas individualmente (ADRs): [`decisoes/`](decisoes/README.md).

## Decisões-chave (resumo)

| Tema | Decisão | Justificativa curta |
|------|---------|---------------------|
| Arquitetura | **Progressive Slices Architecture**: Vertical Slices + CQRS leve + Ports & Adapters nas fronteiras + eventos com outbox | Começa tão simples quanto o Rails e tem um caminho explícito, em 5 níveis, até sistemas distribuídos |
| Unidade de código HTTP | **Action** (uma função por caso de uso) em vez de controller | Evita "fat controllers", e cada action é classificada como Command ou Query |
| Base HTTP | Hyper + Axum + Tower | Maduros, rápidos e com o ecossistema de middleware do Tower |
| ORM | `rors-record` com 3 níveis (Active Record, query builder tipado, `sql!`) no mesmo executor | Junta a ergonomia do AR, a segurança do Diesel e a liberdade do SQLx |
| Carregamento de associações | Lazy **explícito** (`.await` visível) + eager por `preload`/`join_load`, e `.with()` com garantia em compilação | N+1 visível no código, detectado em dev e bloqueado em teste |
| Drivers | sqlx (PG, MySQL, MariaDB, SQLite) + tiberius (SQL Server) | O sqlx não suporta SQL Server desde a 0.7 |
| Efeitos colaterais | Sem callbacks: eventos de domínio + jobs via **Transactional Outbox** | Nada é enviado se a transação fizer rollback |
| Frontend padrão | React + TS + Vite + Tailwind via **Bridge** (compatível com o protocolo Inertia) | Sem API intermediária, tipos gerados do Rust e adaptador maduro reutilizado |
| SSR / RSC | SSR opcional por página com streaming. RSC experimental na 2.0 | Benefício sem acoplar todo o deploy a Node |
| Alternativa Rust | **Leptos** como opção de primeira classe | Tecnicamente superior para times 100% Rust, com ecossistema menor |
| NoSQL | Um módulo por família (Redis, MongoDB, Cassandra, ClickHouse, event store), sem forçar tudo em uma API relacional | Cada API reflete as garantias reais do banco |
| Mensageria | `rors-messaging` com núcleo comum + capacidades por broker verificadas em compilação; PostgreSQL no dev, RabbitMQ/Kafka/NATS/nuvem em produção | Trocar de broker é configuração, sem perder recursos específicos |
| GraphQL | Módulo opcional sobre `async-graphql` com DataLoader automático | REST + Bridge cobre a maioria dos casos |
| Autorização | Policy como ponto único de decisão: RBAC + ABAC em Rust, Cedar opcional | Regras verificadas em compilação, ou externalizadas sem deploy |
| Criptografia | **Híbrida pós-quântica por padrão** (X25519MLKEM768 no TLS, ML-KEM/ML-DSA/SLH-DSA via `rors-crypto`) com agilidade de algoritmo | Proteção contra "harvest now, decrypt later" e conformidade com o cronograma NIST |
| Observabilidade | OpenTelemetry nativo + Prometheus + dashboards Grafana gerados + SLOs como código | Instrumentação zero-config e correlação total por `trace_id` |
| Deploy | Binário único com papéis e 8 alvos nativos | Operação mínima, rollback trivial e IaC exportável |
| IA | **MCP, skills, papéis de agente, memória versionada, `rors verify` e zonas protegidas incluídos** | Nenhum projeto precisa recriar a infraestrutura de desenvolvimento com IA |
| Configurabilidade | **Padrões fortes, controle total**: presets, módulos como Cargo features, config tipada em camadas com origem rastreável, traits substituíveis, `defaults_version`, feature flags OpenFeature | Produtivo sem configurar nada, e nada imposto ao projeto |
| I18n | Project Fluent com chaves verificadas em compilação | Gramática rica (plural, gênero), e chave ausente vira erro de build |

## Fases

Resumo do [Roadmap](13-roadmap.md):

| Fase | Foco |
|------|------|
| **MVP** | Fatia vertical completa (web, ORM, Bridge, jobs, auth, CLI, MCP, verify, TLS PQ, Docker/VPS) e um e-commerce de referência |
| **1.0** | API estável e LTS, 5 bancos SQL, Redis, RabbitMQ/Kafka/NATS/Redis Streams/SQS, event store em PostgreSQL, módulos de produto, SSR, `rors-crypto`, observabilidade completa, 8 alvos de deploy, IA completa (skills, memória, `rors-ai`) |
| **2.0** | MongoDB, Cassandra/ScyllaDB, ClickHouse, KurrentDB, Service Bus/Pub/Sub/Pulsar/MQTT, sagas, GraphQL, Leptos, `rors-identity`, Cedar, HTTP/3 |
| **3.0** | DynamoDB, Cosmos DB, AMQP 1.0, multiplataforma (Dioxus), edge/WASI, ciclo autônomo supervisionado de agentes |
