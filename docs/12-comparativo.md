# 12. Comparativo competitivo

> **Nota de honestidade:** as comparações de performance usam **faixas qualitativas** baseadas em características conhecidas de cada runtime (compilação nativa vs. JIT vs. interpretado, presença de GC, modelo de concorrência) e na tendência histórica de benchmarks públicos como o TechEmpower. Números absolutos dependem da carga. O overhead do próprio framework já tem medição reproduzível, o `rors-bench` ([ADR 0056](decisoes/0056-benchmark-de-overhead.md)): cerca de 10 µs por requisição com a pilha padrão, contra 0,6 µs do Axum puro, em processo e numa thread. A comparação com outros runtimes, por rede e sob carga, continua por fazer (ver [Roadmap](13-roadmap.md)).

## 12.1 Visão geral

Escala: ●○○○○ (fraco) a ●●●●● (excelente).

| Critério | Rails | Laravel | NestJS | Phoenix | Spring Boot | ASP.NET Core | Axum | Actix Web | **RoRs (meta)** |
|----------|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|:-:|
| Linguagem / runtime | Ruby (YJIT) | PHP (FPM/Octane) | TS (Node) | Elixir (BEAM) | Java/Kotlin (JVM) | C# (.NET) | Rust | Rust | Rust |
| Produtividade em CRUD | ●●●●● | ●●●●● | ●●●○○ | ●●●●○ | ●●●○○ | ●●●●○ | ●●○○○ | ●●○○○ | ●●●●● |
| Convenções e geradores | ●●●●● | ●●●●● | ●●●○○ | ●●●●○ | ●●●○○ | ●●●○○ | ●○○○○ | ●○○○○ | ●●●●● |
| Throughput bruto | ●●○○○ | ●●○○○ | ●●●○○ | ●●●○○ | ●●●●○ | ●●●●● | ●●●●● | ●●●●● | ●●●●● |
| Latência p99 previsível (sem pausas de GC) | ●●○○○ | ●●●○○ | ●●○○○ | ●●●●○ | ●●●○○ | ●●●○○ | ●●●●● | ●●●●● | ●●●●● |
| Memória por instância | ●●○○○ | ●●●○○ | ●●●○○ | ●●●○○ | ●●○○○ | ●●●○○ | ●●●●● | ●●●●● | ●●●●○ |
| Segurança de memória e de concorrência | ●●●○○ | ●●●○○ | ●●●○○ | ●●●●○ | ●●●●○ | ●●●●○ | ●●●●● | ●●●●● | ●●●●● |
| Tipos de ponta a ponta (DB → UI) | ●○○○○ | ●○○○○ | ●●●○○ | ●●○○○ | ●●○○○ | ●●●○○ | ●●○○○ | ●●○○○ | ●●●●● |
| Tempo real e concorrência massiva | ●●●○○ | ●●○○○ | ●●●○○ | ●●●●● | ●●●○○ | ●●●●○ | ●●●●○ | ●●●●○ | ●●●●● |
| Maturidade do ecossistema | ●●●●● | ●●●●● | ●●●●○ | ●●●○○ | ●●●●● | ●●●●● | ●●●○○ | ●●●○○ | ●●○○○ |
| Curva de aprendizado (facilidade) | ●●●●● | ●●●●● | ●●●●○ | ●●●○○ | ●●●○○ | ●●●○○ | ●●○○○ | ●●○○○ | ●●●○○ |
| Ciclo de iteração (compilar/recarregar) | ●●●●● | ●●●●● | ●●●●○ | ●●●●● | ●●●○○ | ●●●○○ | ●●○○○ | ●●○○○ | ●●●○○ |
| Recursos enterprise prontos | ●●●○○ | ●●●○○ | ●●●○○ | ●●○○○ | ●●●●● | ●●●●● | ●○○○○ | ●○○○○ | ●●●●○ |
| Simplicidade de deploy | ●●●○○ | ●●●○○ | ●●●○○ | ●●●●○ | ●●●○○ | ●●●●○ | ●●●●● | ●●●●● | ●●●●● |
| Prontidão para agentes de IA (MCP, skills, verificação) | ●●○○○ | ●●●○○ | ●●○○○ | ●●○○○ | ●●○○○ | ●●○○○ | ●○○○○ | ●○○○○ | ●●●●● |
| Criptografia pós-quântica integrada | ●○○○○ | ●○○○○ | ●●○○○ | ●○○○○ | ●●○○○ | ●●○○○ | ●●○○○ | ●●○○○ | ●●●●● |

Notas sobre a tabela:
- Laravel tem ferramentas oficiais voltadas a agentes de IA no ecossistema recente, daí a nota acima dos demais em "prontidão para IA".
- Java, .NET, Node e Rust têm suporte pós-quântico nas bibliotecas de TLS e cripto de cada plataforma, mas nenhum framework o expõe como **política integrada** (perfis, inventário, auditoria).

## 12.2 Análise por framework

### Ruby on Rails
| Vantagens | Limitações |
|-----------|------------|
| Produtividade lendária, convenções maduras, geradores, ecossistema de gems | Desempenho e memória por processo, GVL limita paralelismo em CPU |
| Rails 8 reduziu dependências (Solid Queue/Cache/Cable, Kamal, autenticação gerada) | Sem tipos estáticos, erros só em tempo de execução |
| Comunidade e documentação excelentes | Callbacks e "mágica" dificultam bases grandes e agentes de IA |

**O que o RoRs herda:** convenções, geradores, Solid Queue (fila no banco), Kamal (deploy por SSH) e autenticação gerada no projeto.
**Onde o RoRs vence:** performance, tipos de ponta a ponta, segurança e arquitetura progressiva.
**Onde perde:** maturidade, ecossistema e velocidade de iteração (Ruby recarrega instantaneamente).

### Laravel
| Vantagens | Limitações |
|-----------|------------|
| Ecossistema "baterias incluídas" (Horizon, Sanctum, Reverb, Livewire, Inertia), documentação excelente | Modelo de execução PHP (Octane melhora, mas muda a semântica de estado) |
| Inertia.js trouxe o melhor modelo para React/Vue dirigido pelo servidor | Tipagem gradual e fraca nas bordas, Eloquent com mágica de atributos |
| Comunidade enorme e hospedagem barata em qualquer lugar | Concorrência e tempo real dependem de componentes externos |

**O que o RoRs herda:** o protocolo Inertia (Bridge), a ergonomia de "baterias incluídas" e o painel de desenvolvimento (estilo Telescope).
**Onde vence:** performance, memória, tipos e concorrência nativa. **Onde perde:** curva de aprendizado e hospedagem compartilhada barata.

### NestJS
| Vantagens | Limitações |
|-----------|------------|
| TypeScript no back e no front, arquitetura modular inspirada no Angular | Decorators e DI em tempo de execução: muitos erros só aparecem no boot |
| Ecossistema npm gigantesco | Não vem com ORM, jobs, mailer etc.: muitas escolhas a fazer |
| GraphQL, microsserviços e WebSockets bem integrados | Desempenho limitado pelo event loop single-thread, e GC no p99 |

**Onde o RoRs vence:** convenção sobre configuração, performance e segurança de tipos verificada em compilação, não em tempo de execução. **Onde perde:** "uma linguagem só" (Node usa TS dos dois lados, enquanto o RoRs pede Rust + TS, exceto com Leptos).

### Phoenix (Elixir)
| Vantagens | Limitações |
|-----------|------------|
| BEAM: concorrência massiva, tolerância a falhas (supervisores), distribuição nativa | Throughput em CPU inferior a código nativo |
| LiveView: UI em tempo real sem escrever JS | Ecossistema e mercado de trabalho menores |
| Contexts e Ecto (changesets, sem callbacks): ótimo design | Tipagem dinâmica, embora o sistema de tipos gradual esteja evoluindo |

**O que o RoRs herda:** changesets, ausência de callbacks, Presence e a ideia de contexts (fatias).
**Onde vence:** performance de CPU, memória e tipos estáticos. **Onde perde:** supervisão e distribuição nativas da BEAM, que o Tokio não replica totalmente, e a maturidade do LiveView.

### Spring Boot
| Vantagens | Limitações |
|-----------|------------|
| Padrão de facto no enterprise Java, ecossistema imenso (Spring Security, Data, Cloud) | Verboso, configuração extensa e curva de aprendizado alta |
| Virtual threads (Java 21+) melhoraram muito a concorrência | Consumo de memória e tempo de inicialização da JVM (GraalVM native ajuda, com restrições) |
| Ferramentas de observabilidade e segurança muito maduras | Mágica de anotações e proxies difícil de depurar |

**Onde o RoRs vence:** memória, inicialização, produtividade em CRUD e simplicidade de deploy. **Onde perde:** amplitude do ecossistema enterprise (integrações legadas, mensageria, batch).

### ASP.NET Core
| Vantagens | Limitações |
|-----------|------------|
| Performance excelente entre runtimes gerenciados, presente no topo de benchmarks públicos | GC (bem otimizado, mas ainda presente) |
| Minimal APIs, Blazor, SignalR, Identity, EF Core: plataforma completa | Mais cerimônia que Rails e Laravel para CRUD |
| Ferramentas (Visual Studio, Rider) e suporte corporativo da Microsoft | Ecossistema mais centrado em Azure e SQL Server |

**Onde o RoRs vence:** segurança de memória sem GC, binário menor e convenções mais fortes. **Onde perde:** tooling de IDE, suporte comercial e maturidade do EF Core.
**Estratégia:** suporte de primeira classe a SQL Server e Azure para atrair empresas .NET.

### Axum
| Vantagens | Limitações |
|-----------|------------|
| Ergonômico, baseado em Tower, mantido pela equipe do Tokio | É uma **biblioteca**, não um framework full stack: sem ORM, migrations, jobs, auth, geradores |
| Performance de primeira linha | Cada time monta sua própria arquitetura, então não existe padrão |
| Ecossistema Tower reutilizável | Erros de tipo complexos para iniciantes |

**Relação:** o RoRs é construído **sobre** o Axum. Ele não compete com o Axum, e sim com o custo de montar tudo em volta dele.

### Actix Web
| Vantagens | Limitações |
|-----------|------------|
| Um dos frameworks mais rápidos em benchmarks públicos | Ecossistema de middleware próprio, menos integrado ao Tower |
| Maduro e estável | Também é só a camada web |
| Modelo de atores disponível | Menos alinhado ao ecossistema Tokio/Tower atual |

**Por que o RoRs escolheu Axum:** a integração com Tower (middleware compartilhado com `tonic`, `tower-http`, clientes) vale mais que pequenas diferenças de throughput.

## 12.3 Posicionamento

```mermaid
quadrantChart
    title Produtividade x Performance/Segurança
    x-axis Baixa performance e segurança --> Alta performance e segurança
    y-axis Baixa produtividade --> Alta produtividade
    quadrant-1 Alvo do RoRs
    quadrant-2 Produtivos, mas limitados
    quadrant-3 Nicho
    quadrant-4 Rápidos, mas trabalhosos
    Rails: [0.25, 0.9]
    Laravel: [0.3, 0.88]
    NestJS: [0.42, 0.62]
    Phoenix: [0.58, 0.78]
    Spring Boot: [0.62, 0.5]
    ASP.NET Core: [0.75, 0.6]
    Axum: [0.92, 0.3]
    Actix Web: [0.93, 0.27]
    RoRs: [0.9, 0.85]
```

## 12.4 O critério de qualidade: competir com Rails e Laravel

| Requisito | Como o RoRs atende | Risco residual |
|-----------|--------------------|----------------|
| **Produtividade igual** | Geradores completos, convenções, Bridge (sem API intermediária), auth gerada, jobs e mailer prontos, painel de dev, IA nativa | Compilação do Rust. Mitigação: hot-patching, Cranelift, crates por fatia, `rors verify` incremental |
| **Performance superior** | Código nativo, sem GC, Tokio, zero-copy, sem alocação no caminho quente do framework | O overhead sobre o Axum puro é medido pelo `rors-bench` (`cargo run --release -p rors-bench`): cerca de 10 µs por requisição com a pilha padrão, ainda com alocações por requisição ([ADR 0056](decisoes/0056-benchmark-de-overhead.md)). Falta provar sob carga, por rede, contra outros runtimes antes da 1.0 |
| **Segurança superior** | Rust elimina classes de bugs, segurança por tipo (SQL, HTML, mass assignment), checks obrigatórios, PQC por padrão | Erros de lógica de negócio continuam possíveis, e os testes de policy gerados ajudam |
| **Ecossistema** | Engines, integração com crates existentes, compatibilidade com Inertia (reuso dos adaptadores) | É o maior risco. Exige comunidade, documentação excelente e casos de referência |

**A aposta diferencial:** em um mundo onde **agentes de IA escrevem a maior parte do código**, a vantagem do Ruby e do PHP (escrever rápido) diminui, porque o agente escreve rápido em qualquer linguagem. Já a vantagem do Rust aumenta: o **compilador como verificador** captura erros que o agente cometeria e que, em linguagens dinâmicas, só apareceriam em produção. Um framework que **combina** o compilador do Rust com convenções fortes, geradores e ferramentas para agentes pode ser **mais produtivo que Rails e Laravel** quando o desenvolvimento é feito majoritariamente por IA.
