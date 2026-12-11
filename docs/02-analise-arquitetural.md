# 2. Análise arquitetural: por que o RoRs não é MVC

## 2.1 Limitações do MVC em aplicações modernas

O MVC do Rails foi desenhado em 2004 para aplicações que renderizavam HTML no servidor e tinham um banco relacional. Em aplicações de 2026, ele mostra estas fraquezas:

| # | Limitação | Sintoma no mundo real |
|---|-----------|-----------------------|
| L1 | **Organização por camada técnica, não por negócio** | Uma feature ("checkout") fica espalhada em `models/`, `controllers/`, `views/`, `jobs/`, `mailers/`, `helpers/`. Times grandes geram conflitos de merge em todas as pastas |
| L2 | **"Fat model" / "fat controller"** | Não há lugar canônico para regra de negócio. O resultado são `User` com 3.000 linhas ou controllers com lógica de domínio |
| L3 | **Model acoplado à persistência (Active Record)** | Regra de negócio não é testável sem banco, e testes ficam lentos |
| L4 | **Callbacks como mecanismo de efeito colateral** | `after_save :send_email` cria dependências invisíveis, ordem frágil e e-mails enviados mesmo quando a transação faz rollback |
| L5 | **A "View" deixou de ser do servidor** | Com React/SPA/mobile, o "V" virou outro sistema. O controller passa a ser um serializador de JSON sem contrato tipado |
| L6 | **Sem modelo para tempo real e eventos** | WebSockets, filas e streams viraram anexos (Action Cable, Sidekiq), sem integração arquitetural |
| L7 | **Leituras e escritas tratadas igualmente** | O mesmo model atende a telas complexas de leitura e a comandos transacionais, e as queries ficam engessadas pelo ORM |
| L8 | **Encaixe ruim em Rust** | Grafos de objetos mutáveis com referências cíclicas (`order.customer.orders`), estado global e herança brigam com ownership e borrowing |

> **Conclusão:** o MVC continua ótimo para **começar**, mas não oferece **um caminho para crescer**. O problema não é o MVC em si, e sim a falta de um próximo passo.

## 2.2 Comparação das alternativas

Escala: ●○○○○ (ruim) a ●●●●● (excelente). "Encaixe em Rust" mede quão natural a arquitetura é com ownership, traits e async.

| Arquitetura | Simplicidade | Escalabilidade (código e times) | Testabilidade | Produtividade inicial | Performance | Encaixe em Rust |
|-------------|:-:|:-:|:-:|:-:|:-:|:-:|
| MVC | ●●●●● | ●●○○○ | ●●○○○ | ●●●●● | ●●●●○ | ●●●○○ |
| MVVM | ●●●○○ | ●●●○○ | ●●●○○ | ●●●○○ | ●●●●○ | ●●○○○ |
| Clean Architecture | ●●○○○ | ●●●●○ | ●●●●● | ●●○○○ | ●●●○○ | ●●●○○ |
| Hexagonal (Ports & Adapters) | ●●●○○ | ●●●●○ | ●●●●● | ●●●○○ | ●●●●○ | ●●●●○ |
| Onion | ●●○○○ | ●●●●○ | ●●●●● | ●●○○○ | ●●●○○ | ●●●○○ |
| CQRS | ●●●○○ | ●●●●○ | ●●●●○ | ●●●○○ | ●●●●● | ●●●●○ |
| Vertical Slice | ●●●●○ | ●●●●● | ●●●●○ | ●●●●● | ●●●●○ | ●●●●● |
| Event-Driven | ●●○○○ | ●●●●● | ●●●○○ | ●●○○○ | ●●●●● | ●●●●○ |

### Análise individual

**MVC.** Tem a menor curva de aprendizado e é perfeito para CRUD. Sofre de L1 a L8 conforme o sistema cresce. Em Rust, o "model gordo" com associações navegáveis colide com o borrow checker.

**MVVM.** É um padrão de **UI com data binding**, não de backend. No servidor ele não tem papel, mas no frontend os hooks e stores do React já cumprem a função de ViewModel. *Veredito: pertence ao frontend, não ao framework de servidor.*

**Clean / Onion.** Excelentes para isolar domínio, mas o custo em Rust é alto: cada camada exige traits, `Arc<dyn Trait>`, conversões entre DTOs e muito boilerplate. Para um CRUD, isso é pura cerimônia e viola o objetivo de produtividade.

**Hexagonal.** Tem o mesmo benefício central (domínio isolado de I/O) com menos camadas. Em Rust, uma *porta* é só uma `trait` e um *adaptador* é uma `impl`. Funciona muito bem **nas fronteiras** (pagamento, e-mail, storage, APIs externas), mas aplicá-la a **tudo** volta ao problema da Clean Architecture.

**CQRS.** Separar comandos (escrita) de queries (leitura) combina com as limitações L7 e com a performance: leituras podem usar SQL cru, projeções e réplicas. O CQRS **completo** (stores separados, consistência eventual) é caro, mas o CQRS **leve** (handlers separados, mesmo banco) quase não tem custo.

**Vertical Slice.** Organiza o código por *caso de uso*: cada fatia contém tudo de que precisa, resolvendo L1 e L2. Mapeia diretamente para o sistema de módulos e crates do Rust: uma fatia pode virar uma **crate**, o que melhora a compilação incremental e paralela. O risco é a duplicação entre fatias e a ausência de regras de fronteira.

**Event-Driven.** É a base para escalar horizontalmente e integrar sistemas. A consistência eventual e a depuração mais difícil tornam a adoção **desde o início** um erro para a maioria das aplicações.

## 2.3 Decisão: *Progressive Slices Architecture* (PSA)

O RoRs adota uma arquitetura **composta e progressiva**:

> **Vertical Slices** como princípio de organização
> \+ **CQRS leve** (toda ação é um *Command* ou uma *Query*)
> \+ **Ports & Adapters apenas nas fronteiras de I/O externo**
> \+ **Eventos de domínio com Transactional Outbox** como mecanismo de desacoplamento
> \+ **Regras de fronteira verificadas pela CLI**

```mermaid
flowchart TB
    subgraph APP["Aplicação RoRs (monólito modular)"]
        direction LR
        subgraph S1["Fatia: catalog"]
            A1[Actions<br/>commands/queries] --> D1[Domain<br/>regras puras]
            A1 --> R1[(Records)]
            A1 -.-> P1{{Ports}}
        end
        subgraph S2["Fatia: orders"]
            A2[Actions] --> D2[Domain]
            A2 --> R2[(Records)]
            A2 -.-> P2{{Ports}}
        end
        subgraph S3["Fatia: accounts"]
            A3[Actions] --> R3[(Records)]
        end
        S2 -- "Evento: OrderPlaced" --> BUS((Event Bus<br/>+ Outbox))
        BUS --> S1
    end
    P2 -.-> AD1[Adapter: Stripe]
    P1 -.-> AD2[Adapter: S3 Storage]
    BUS -. "nível 5" .-> EXT[(RabbitMQ · Kafka · NATS<br/>SQS · Service Bus · Pub/Sub…)]
```

### Os 5 níveis de evolução de uma fatia

A regra de ouro é **começar no nível 1 e subir só quando houver dor concreta**. O gerador padrão (`rors generate scaffold`) produz código de nível 1.

| Nível | Nome | Quando subir | O que muda no código |
|:-----:|------|--------------|----------------------|
| **1** | **CRUD** | Ponto de partida | `Action → Record`. Sem abstrações. Equivalente ao Rails "clássico" |
| **2** | **Domínio** | Regras de negócio com mais que validações | Extração para `domain.rs`: funções e structs **puras, sem I/O**, testáveis sem banco |
| **3** | **Portas** | Integração externa (pagamento, ERP, storage) ou necessidade de fakes | `ports.rs` com `trait`, adaptador em `infra/`, fake gerado para testes (`rors g port <fatia> <Nome>`, [ADR 0215](decisoes/0215-generate-port.md)) |
| **4** | **Eventos** | Uma fatia precisa reagir a outra | Eventos de domínio publicados via outbox. As fatias deixam de se importar mutuamente |
| **5** | **Distribuição** | Escala ou time independente | Outbox publicado em broker ([RabbitMQ, Kafka, NATS e outros](16-mensageria.md)), fatia extraída para serviço, read models dedicados (ClickHouse, Redis) e, quando o histórico é requisito, [event sourcing](15-nosql-e-event-store.md#157-event-store-e-event-sourcing-rors-es) |

### Por que essa escolha atende ao equilíbrio pedido

| Critério | Como a PSA atende |
|----------|-------------------|
| **Simplicidade** | O nível 1 é tão simples quanto o Rails. Ninguém é obrigado a criar interfaces para um CRUD |
| **Escalabilidade** | Fatias isoladas permitem times independentes, crates separadas e extração para serviços sem reescrita |
| **Testabilidade** | Domínio puro (nível 2) testa em microssegundos, portas (nível 3) têm fakes gerados e os testes de integração usam transação com rollback |
| **Produtividade** | Uma feature fica em uma pasta, e os geradores produzem a fatia completa (action, record, página, teste, policy) |
| **Performance** | Queries (CQRS leve) usam SQL otimizado e réplicas sem passar por agregados. Não há `dyn` nem alocação no caminho quente do nível 1 |

### O que aconteceu com o M, o V e o C?

| MVC (Rails) | Equivalente no RoRs | Observação |
|-------------|---------------------|------------|
| Model (persistência) | **Record** | Mapeamento de tabela, associações, escopos. Sem callbacks |
| Model (regra de negócio) | **Domain** (nível 2+) | Código puro, sem I/O |
| Controller | **Action** | Uma função por caso de uso (comando ou query). Sem classe com 7 métodos |
| View | **Page** (React) ou **Template** (Askama) | Props tipadas e geradas a partir do Rust |
| Callbacks | **Domain Events** + **Jobs** | Explícitos, transacionais e testáveis |
| Concerns / Helpers | **Traits** e funções em `shared/` | Composição em vez de mixins |

## 2.4 Regras de fronteira (verificadas por `rors check boundaries`)

Inspiradas no Packwerk (Shopify), mas verificadas estaticamente. Disponível desde o M3.5 ([ADR 0055](decisoes/0055-check-boundaries.md)): as regras 1, 3 e 4 e os ciclos são conferidos por `rors check boundaries` (códigos `RORS-ARCH-001` a `RORS-ARCH-006`), e o `slice.toml` é opcional (o `rors generate slice` o cria, e `[architecture] enforce_boundaries` decide se a violação falha o `rors verify`, [ADR 0057](decisoes/0057-architecture-e-slice-toml-gerado.md)). A regra 2 é coberta na prática pela 1, porque um Record só chega a outra fatia se for reexportado. O erro de build da regra 5 vem quando a fatia vira crate (planejado):

1. Uma fatia **só importa a API pública** de outra fatia (`pub use` em `mod.rs`, declarado em `slice.toml`).
2. Uma fatia **não acessa Records de outra fatia** para escrita. Para reagir, ela **assina eventos**.
3. `domain.rs` **não depende** de `rors::record`, `rors::web` ou qualquer I/O (verificado pelo grafo de imports).
4. Adaptadores (`infra/`) só são referenciados pela composição da aplicação (`app.rs`), nunca diretamente pelas actions.
5. Dependências cíclicas entre fatias são **erro de build**, e não só aviso, quando a fatia vira crate (o Cargo garante isso).

```toml
# app/src/features/orders/slice.toml
[slice]
name = "orders"
level = 4                     # documenta o nível atual
depends_on = ["catalog", "accounts"]
public = ["OrderId", "OrderPlaced", "OrderSummary"]
```
