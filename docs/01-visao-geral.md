# 1. Visão geral do Rust on Rails (RoRs)

> **Em uma frase:** o RoRs é a camada de convenções, geradores e integração que faltava sobre o ecossistema Rust (Tokio, Hyper/Axum, Tower, SQLx, Tracing). Ele entrega a produtividade do Rails, gera um único binário nativo e mantém tipos verificados do banco até o componente React.

---

## 1.1 Objetivos

| # | Objetivo | Métrica de sucesso |
|---|----------|--------------------|
| O1 | **Do zero ao CRUD em produção em minutos** | `rors new` → `rors generate scaffold` → `rors deploy` em menos de 15 min |
| O2 | **Esconder a complexidade acidental do Rust** (lifetimes, `Pin`, `Box<dyn>`, traits assíncronas) | 90% do código de aplicação não declara nenhum lifetime nem `dyn` |
| O3 | **Tipos de ponta a ponta** | Renomear uma coluna quebra a compilação do Rust **e** do TypeScript |
| O4 | **Performance de framework de baixo nível** | Overhead do framework próximo ao do Axum puro, e sem alocação por requisição nos caminhos internos do framework |
| O5 | **Arquitetura que cresce com o sistema** | A mesma aplicação começa como CRUD e evolui para módulos isolados ou serviços sem reescrita |
| O6 | **Operação simples** | Um binário estático com assets, migrations e todos os papéis (web, worker, scheduler) |
| O7 | **Pronto para ambientes empresariais** | Auth, autorização, auditoria, multi-tenant, telemetria OpenTelemetry e segredos criptografados incluídos |
| O8 | **Feito para agentes de IA** | Todo projeto nasce com MCP, skills, papéis de agente, memória versionada e `rors verify`. Medido pelo RoRs-Bench ([IA nativa](14-ia-nativa.md)) |
| O9 | **Seguro contra ameaças quânticas** | Criptografia híbrida pós-quântica (NIST FIPS 203/204/205) por padrão, com agilidade de algoritmo ([Segurança](09-seguranca.md#99-criptografia-pós-quântica-nist)) |

## 1.2 Filosofia

### P1 — Convenção sobre configuração, mas com "mágica explicável"
O Rails ficou famoso pela mágica e também é criticado por ela. No RoRs, toda convenção vem de **macros determinísticas**, e o resultado de cada uma pode ser inspecionado:

```bash
rors explain action catalog::create_product   # mostra o código expandido, a rota, os middlewares e a policy aplicada
rors explain model Product                    # colunas, associações, índices e queries geradas
```

Não existe reflexão em tempo de execução, `method_missing` ou monkey-patching. Tudo o que é convenção é resolvido na compilação.

### P2 — Complexidade progressiva
A aplicação começa no nível de complexidade mais baixo possível e só **sobe de nível quando a dor aparece**: um CRUD não precisa de portas, adaptadores e eventos. Veja a [Análise Arquitetural](02-analise-arquitetural.md).

### P3 — O compilador é o primeiro testador
Tudo o que for possível verificar na compilação é verificado lá:
- rotas inexistentes (`redirect_to!(products.show, id = ..)`);
- chaves de I18n ausentes (`t!("catalog.created")`);
- colunas e tipos SQL (`sql!(...)` e o query builder tipado);
- props de páginas React (tipos TS gerados a partir de structs Rust);
- policies de autorização não aplicadas (lint `rors check`).

### P4 — Fronteiras explícitas
Dependências implícitas são a maior fonte de dívida técnica em apps Rails grandes: callbacks de model, globais, concerns. No RoRs:
- não existe conexão global; o executor (`&db`, `&tx`) é passado explicitamente;
- não existem callbacks de persistência; efeitos colaterais viram **eventos de domínio** ou **jobs**;
- fatias (features) só se comunicam pela API pública e por eventos, e `rors check boundaries` garante isso.

### P5 — Não reinventar a roda
O RoRs **integra e padroniza** o que o ecossistema já faz bem, do mesmo jeito que o Rails fica sobre o Rack:

| Responsabilidade | Base escolhida |
|------------------|----------------|
| Runtime assíncrono | `tokio` |
| HTTP | `hyper` + `axum` (roteamento) + `tower` / `tower-http` (middleware) |
| Drivers SQL | `sqlx` (PostgreSQL, MySQL/MariaDB, SQLite) e `tiberius` (SQL Server) |
| Geração de SQL multi-dialeto | `sea-query` (internamente, abaixo da DSL tipada) |
| Observabilidade | `tracing` + `opentelemetry` |
| Serialização | `serde` |
| Tipos TS a partir do Rust | `specta` |
| Templates de servidor (e-mail, HTML) | `askama` (verificado em compilação) |
| I18n | Project Fluent (`fluent-rs`) |

### P6 — Padrões fortes, controle total
Todo recurso vem com um padrão seguro e produtivo, e **tudo pode ser configurado, ativado, desativado ou substituído**:
- módulos são Cargo features (`cable = false` tira o WebSocket do binário);
- a configuração é tipada, em camadas (global → ambiente → fatia → action → tenant), e a origem de cada valor é consultável;
- componentes centrais são traits substituíveis, e `rors eject` copia a implementação para o projeto;
- padrões são versionados (`defaults_version`), então um upgrade nunca muda o comportamento sem aviso;
- desativar uma proteção de segurança é permitido, mas sempre com justificativa registrada.

Detalhes em [Configuração e modularidade](17-configuracao-e-modularidade.md).

### P7 — Um binário, vários papéis
```bash
./ecommerce serve       # HTTP + WebSockets
./ecommerce worker      # jobs
./ecommerce scheduler   # tarefas agendadas (cron)
./ecommerce migrate     # migrations embutidas
./ecommerce all         # tudo em um processo (ideal para apps pequenos)
```

## 1.3 Diferenciais competitivos

### Comparação com o mercado

| Capacidade | Rails | Laravel | Phoenix | Loco.rs | Axum puro | **RoRs** |
|------------|:-----:|:-------:|:-------:|:-------:|:---------:|:--------:|
| Geradores e scaffolding completos | ✅ | ✅ | ✅ | ✅ | ❌ | ✅ |
| Segurança de memória sem GC | ❌ | ❌ | ❌ (BEAM com GC por processo) | ✅ | ✅ | ✅ |
| Tipos banco → backend → frontend | ❌ | ❌ | parcial | ❌ | ❌ | ✅ |
| SQL verificado na compilação | ❌ | ❌ | ❌ | ❌ | via SQLx | ✅ |
| Arquitetura progressiva com fronteiras verificadas | via Packwerk | ❌ | contexts (convenção) | ❌ | ❌ | ✅ |
| Jobs transacionais no próprio banco | Solid Queue | ❌ (padrão Redis) | Oban | ❌ | ❌ | ✅ |
| Deploy como binário único | ❌ | ❌ | release | ✅ | ✅ | ✅ com assets embutidos |
| Hot reload de código de servidor | ✅ | ✅ | ✅ | reinício | reinício | hot-patch + reinício rápido |
| SQL Server de primeira classe | ✅ | ✅ | parcial | ❌ | manual | ✅ |
| MCP, skills e verificação para agentes incluídos | parcial | parcial | ❌ | ❌ | ❌ | ✅ |
| Criptografia pós-quântica como política integrada | ❌ | ❌ | ❌ | ❌ | manual | ✅ |

Comparação detalhada com Rails, Laravel, NestJS, Phoenix, Spring Boot, ASP.NET Core, Axum e Actix Web em [Comparativo](12-comparativo.md).

### Os 9 diferenciais do RoRs

1. **Contratos tipados de ponta a ponta.** Um `#[derive(Contract)]` gera tipos TS, helpers de rota tipados (`routes.products.show({ id })`) e formulários com erros de validação tipados. A API REST deixa de ser um contrato informal.
2. **Camada de dados em três níveis no mesmo executor.** A ergonomia do Active Record (`Product::find`), a segurança do Diesel (query builder tipado) e a liberdade do SQLx (`sql!` verificado), todos compartilhando tipos, transações e telemetria. Detalhes em [Camada de Dados](04-camada-de-dados.md).
3. **Progressive Slices Architecture.** Organização por funcionalidade com regras de fronteira verificadas, CQRS leve e caminho natural para eventos e microsserviços.
4. **Transactional Outbox nativo.** Eventos, jobs e e-mails enfileirados dentro da mesma transação do banco, então não existe "salvou o pedido mas não mandou o e-mail".
5. **Hot reload realista para Rust.** Hot-patching de funções no modo dev (técnica de *binary patching* à la `subsecond`) com reinício incremental como fallback, preservando o socket e as conexões. O frontend tem HMR instantâneo via Vite.
6. **Painel de desenvolvimento (`/_rors`).** Requisições, queries com detecção de N+1, jobs, e-mails (preview), eventos, rotas e traces, tudo em um lugar, como Telescope + Web Console + letter_opener.
7. **Enterprise por padrão.** Multi-tenancy, auditoria, segredos criptografados, rate limiting, OpenTelemetry, réplicas de leitura e health checks já vêm prontos.
8. **IA nativa.** Servidor MCP do projeto, biblioteca de skills e papéis de agente extensível por camadas, memória do projeto versionada e revisável, `rors verify` com diagnósticos estruturados e zonas protegidas com aprovação humana. Os times personalizam (design system, domínio) em vez de construir do zero.
9. **Pós-quântico por padrão.** TLS híbrido X25519MLKEM768, `rors-crypto` com perfis `hybrid`/`pq`/`cnsa2`/`fips`, inventário criptográfico (CBOM) e rotação sem downtime.

## 1.4 Não-objetivos (o que o RoRs **não** tenta ser)

- **Não é um framework "sem Rust".** O desenvolvedor ainda escreve Rust. O RoRs reduz o atrito, mas não esconde o modelo de ownership.
- **Não é um ORM que esconde o SQL.** O SQL é cidadão de primeira classe.
- **Não substitui um service mesh nem um orquestrador.** Ele gera os artefatos de deploy, mas não opera a infraestrutura.
- **Não promete microsserviços desde o dia 1.** Começa como monólito modular, por decisão de projeto.

## 1.5 Riscos e mitigação

| Risco | Mitigação |
|-------|-----------|
| Tempo de compilação do Rust prejudica o ciclo de desenvolvimento | Backend Cranelift no dev, linker `mold`/`lld`, workspace dividido por fatias, hot-patching e cache de macros |
| Macros procedurais demais tornam os erros ilegíveis | Macros pequenas e composáveis, mensagens de erro com `Span` preciso, `rors explain` |
| Escopo gigante (é um "Rails inteiro") | Roadmap em fases ([MVP → 3.0](13-roadmap.md)). Integrar crates maduros em vez de reescrevê-los |
| Agentes de IA geram código inseguro ou fora do padrão | Tipos como barreira, `rors verify` obrigatório, zonas protegidas e aprovação humana ([IA nativa](14-ia-nativa.md)) |
| Algoritmos pós-quânticos ainda são jovens | Modo híbrido por padrão (clássico + PQ) e agilidade de algoritmo para trocar sem migração de dados |
| Sobreposição com o Loco.rs | Diferenciação clara (contratos tipados, camada de dados própria, arquitetura progressiva). Avaliar compatibilidade ou contribuição antes de duplicar esforço |
