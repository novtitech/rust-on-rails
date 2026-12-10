# 6. Estrutura de pastas

Este é o projeto gerado por `rors new ecommerce` depois de `rors generate auth` e `rors generate scaffold Product ...`.

```text
ecommerce/
├── Cargo.toml                      # workspace: app + crates/* (fatias extraídas)
├── rors.toml                       # configuração do framework (versão, frontend, dialeto, convenções)
├── rust-toolchain.toml             # toolchain fixada (reprodutibilidade)
├── .cargo/config.toml              # dev: backend Cranelift + linker mold/lld
├── .env.example                    # variáveis de ambiente documentadas
├── .gitignore
├── README.md
├── AGENTS.md                       # contexto para agentes de IA (seções geradas + livres)
├── CLAUDE.md                       # adaptador gerado por `rors ai sync` (importa AGENTS.md)
├── .github/copilot-instructions.md # adaptador gerado
├── .claude/                        # skills, agentes, permissões e MCP gerados (não editar à mão)
├── .mcp.json                       # registro do servidor `rors mcp` para ferramentas compatíveis
├── CODEOWNERS                      # gerado a partir das zonas protegidas ([ai.protected])
│
├── app/                            # crate principal da aplicação
│   ├── Cargo.toml
│   ├── build.rs                    # recompila quando config/locales muda; gera contratos TS
│   └── src/
│       ├── main.rs                 # CLI do binário: serve | worker | scheduler | migrate | all
│       ├── lib.rs
│       ├── app.rs                  # composição: fatias, providers (ports → adapters), config
│       ├── routes.rs               # montagem de fatias, escopos, grupos de middleware
│       ├── config.rs               # struct AppConfig tipada (validada no boot)
│       │
│       ├── features/               # ← VERTICAL SLICES: o coração da aplicação
│       │   ├── accounts/           # gerada por `rors generate auth` (zona protegida)
│       │   │   ├── mod.rs          # API pública da fatia
│       │   │   ├── slice.toml      # opcional (criado pelos geradores de fatia): nível, depends_on e public (`rors check boundaries`)
│       │   │   ├── AGENTS.md       # propósito, invariantes, glossário (gerado + humano)
│       │   │   ├── records.rs      # User, Session, Passkey, Identity
│       │   │   ├── actions/
│       │   │   │   ├── sign_up.rs
│       │   │   │   ├── sign_in.rs
│       │   │   │   ├── sign_out.rs
│       │   │   │   ├── reset_password.rs
│       │   │   │   └── passkeys.rs
│       │   │   ├── policies.rs
│       │   │   ├── mailers.rs      # AccountMailer: confirmação, reset
│       │   │   ├── templates/      # Askama: e-mails (html + txt)
│       │   │   └── tests/
│       │   │
│       │   ├── catalog/            # nível 1–2: CRUD + domínio
│       │   │   ├── mod.rs
│       │   │   ├── slice.toml
│       │   │   ├── AGENTS.md
│       │   │   ├── records.rs      # Product, Category (+ escopos)
│       │   │   ├── forms.rs        # changesets: ProductForm
│       │   │   ├── domain.rs       # regras puras: precificação, disponibilidade
│       │   │   ├── actions/
│       │   │   │   ├── list_products.rs     # Query
│       │   │   │   ├── show_product.rs      # Query
│       │   │   │   ├── new_product.rs       # Query (formulário)
│       │   │   │   ├── create_product.rs    # Command
│       │   │   │   ├── edit_product.rs      # Query
│       │   │   │   ├── update_product.rs    # Command
│       │   │   │   └── delete_product.rs    # Command
│       │   │   ├── api/            # `rors generate api Product`: JSON /api/v1
│       │   │   │   ├── mod.rs
│       │   │   │   └── products.rs
│       │   │   ├── policies.rs     # ProductPolicy
│       │   │   ├── events.rs       # ProductCreated, PriceChanged
│       │   │   ├── templates/      # Askama (páginas Islands, se houver)
│       │   │   └── tests/
│       │   │       ├── actions_test.rs
│       │   │       ├── domain_test.rs
│       │   │       └── policy_test.rs
│       │   │
│       │   └── orders/             # nível 3–4: portas + eventos
│       │       ├── mod.rs
│       │       ├── slice.toml
│       │       ├── records.rs      # Order, OrderItem
│       │       ├── domain.rs       # máquina de estados do pedido (pura)
│       │       ├── ports.rs        # trait PaymentGateway
│       │       ├── actions/
│       │       ├── events.rs       # OrderPlaced, OrderPaid, OrderShipped
│       │       ├── subscribers.rs  # reage a eventos de outras fatias
│       │       ├── jobs.rs         # SendOrderConfirmation, CapturePayment
│       │       ├── channels.rs     # OrderChannel (tempo real)
│       │       ├── mailers.rs
│       │       └── tests/
│       │
│       ├── infra/                  # ADAPTERS (implementações das ports)
│       │   ├── payments/
│       │   │   ├── stripe.rs
│       │   │   └── fake.rs         # usado em dev e testes
│       │   └── storage/
│       │       └── s3.rs
│       │
│       └── shared/                 # código transversal SEM regra de negócio
│           ├── money.rs
│           ├── layouts.rs          # dados comuns de layout (usuário atual, flash)
│           └── middleware.rs
│
├── crates/                         # fatias extraídas com `rors extract crate <fatia>`
│   └── (vazio no início)
│
├── db/
│   ├── migrations/
│   │   ├── mod.rs                                  # declara cada migration (incluído em src/lib.rs com #[path])
│   │   ├── m20261205115800_create_rors_infra.rs   # outbox, jobs, auditoria (gerada por `rors new`)
│   │   ├── m20261205115900_create_users.rs
│   │   ├── m20261205115901_create_sessions.rs
│   │   ├── m20261205120000_create_categories.rs
│   │   └── m20261205120100_create_products.rs
│   ├── schema.rs                   # GERADO: fonte de verdade dos tipos de coluna
│   └── seeds/
│       ├── mod.rs                  # `run(ctx)`, registrada com `.seeds(seeds::run)` (db seed/setup/reset)
│       ├── development.rs          # planejado
│       └── factories.rs            # factories geradas, compartilhadas por seeds e testes (ADR 0067)
│
├── config/
│   ├── default.toml                # valores base
│   ├── security.toml               # CSP, CORS, rate limit, perfil criptográfico (hybrid | pq | cnsa2 | fips)
│   ├── telemetry.toml              # OpenTelemetry, Prometheus, amostragem
│   ├── slo.toml                    # SLOs → alertas e guarda de deploy
│   ├── development.toml
│   ├── test.toml
│   ├── production.toml
│   ├── deploy.toml                 # alvos de `rors deploy`
│   ├── credentials/
│   │   ├── production.age          # segredos criptografados (versionado)
│   │   └── production.key          # NÃO versionado (no .gitignore)
│   └── locales/
│       ├── pt-BR/
│       │   ├── app.ftl
│       │   ├── accounts.ftl
│       │   └── catalog.ftl
│       └── en/
│           └── ...
│
├── web/                            # frontend (React + TS + Vite + Tailwind)
│   ├── package.json
│   ├── vite.config.ts              # plugin @rors/vite (manifest, aliases, SSR)
│   ├── tsconfig.json
│   ├── index.html
│   └── src/
│       ├── main.tsx                # boot do Bridge no cliente
│       ├── ssr.tsx                 # entrada SSR (se habilitado)
│       ├── styles/app.css          # @import "tailwindcss";
│       ├── layouts/
│       │   ├── AppLayout.tsx
│       │   └── AuthLayout.tsx
│       ├── pages/                  # espelha as fatias: "catalog/ProductsIndex" → arquivo abaixo
│       │   ├── accounts/
│       │   │   ├── SignIn.tsx
│       │   │   └── SignUp.tsx
│       │   ├── catalog/
│       │   │   ├── ProductsIndex.tsx
│       │   │   ├── ProductShow.tsx
│       │   │   └── ProductForm.tsx
│       │   └── orders/
│       ├── islands/                # componentes hidratados em páginas Askama
│       ├── components/
│       │   └── ui/                 # componentes estilo shadcn (código no projeto)
│       ├── hooks/
│       └── generated/              # GERADO: contracts.ts, routes.ts, channels.ts, i18n.ts
│
├── prompts/                        # prompts versionados das features de IA da aplicação (rors-ai)
├── evals/                          # datasets e avaliadores (`rors ai eval`)
│
├── docs/
│   └── decisions/                  # ADRs: memória de decisões para humanos e agentes
│
├── tests/                          # testes de integração ponta a ponta
│   ├── common/mod.rs               # TestApp compartilhado
│   ├── checkout_flow_test.rs
│   └── e2e/                        # Playwright (opcional)
│
├── deploy/
│   ├── Dockerfile                  # multi-stage → imagem distroless com binário único
│   ├── docker-compose.yml          # dev: postgres, redis (opcional), mailpit
│   └── k8s/                        # gerado por `rors deploy --target k8s --eject`
│
└── .rors/                          # cache do framework (no .gitignore, exceto templates/)
    ├── queries/                    # snapshot de validação do sql! para CI offline
    ├── templates/                  # overrides dos geradores (versionado)
    └── ai/                         # (versionado, exceto audit.jsonl)
        ├── skills/                 # skills do projeto (substituem ou estendem as oficiais)
        │   └── design-system/SKILL.md
        ├── agents/                 # papéis de agente personalizados
        ├── memory/                 # convenções, armadilhas (revisadas em PR)
        │   ├── conventions/
        │   └── gotchas/
        └── audit.jsonl             # log de chamadas MCP (no .gitignore)
```

## Convenções de nomes

| Elemento | Convenção | Exemplo |
|----------|-----------|---------|
| Fatia | substantivo de negócio, plural ou contexto | `catalog`, `orders`, `accounts` |
| Record | singular, PascalCase | `Product` → tabela `products` |
| ID tipado | `<Record>Id` | `ProductId` |
| Action | `verbo_substantivo` | `create_product` → rota nomeada `products.create` |
| Página | `<fatia>/<Recurso><Ação>` | `catalog/ProductsIndex` → `web/src/pages/catalog/ProductsIndex.tsx` |
| Changeset | `<Record>Form` | `ProductForm` |
| Policy | `<Record>Policy` | `ProductPolicy` |
| Evento | passado, sem sufixo | `OrderPlaced` |
| Job | imperativo | `SendOrderConfirmation` |
| Migration | `m<timestamp>_<verbo>_<objeto>.rs`, declarado em `db/migrations/mod.rs` | `m20261205120100_create_products.rs` |
| Chave I18n | `<fatia>-<contexto>-<mensagem>` | `catalog-product-created` |

## `rors.toml`

```toml
[app]
name = "ecommerce"
rors = "0.1"
defaults_version = "0.1"      # padrões congelados nesta versão (ver 17-configuracao-e-modularidade.md)
preset = "fullstack"

[conventions]
primary_key = "uuid_v7"        # ou "bigint"
default_locale = "pt-BR"
time_zone = "America/Sao_Paulo"

[database]                     # ADR 0003; em produção a URL vem de RORS__DATABASE__URL
url = "postgres://localhost/minha_loja_development"

[frontend]                     # ADR 0015: kind, entry, build_dir, dev_server, root_id, lang
kind = "react"                 # react | none (leptos e htmx planejados)
ssr = false                    # planejado (ainda não aceito)
islands = true                 # planejado (ainda não aceito)

[features]                     # módulos ativáveis (Cargo features): `rors feature enable|disable <nome>`
cable = true
graphql = false
messaging = false
kv = false
ssr = false
ai_runtime = false

[architecture]
enforce_boundaries = true      # violação falha o `rors verify` (false: só aviso; sem a chave: falha no CI). Só do rors.toml (ADR 0057)
default_slice_level = 1        # `level` do slice.toml criado por `rors generate slice`

[security]
crypto_profile = "hybrid"      # X25519MLKEM768 / ML-DSA híbrido por padrão

[ai]
enabled = true
adapters = ["agents-md", "claude", "copilot", "cursor"]
# seções completas ([ai.permissions], [ai.protected], [ai.memory]…) em 14-ia-nativa.md
```
