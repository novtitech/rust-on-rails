# 7. CLI `rors`

## 7.1 Princípios da CLI

1. **Todo gerador gera uma fatia coerente:** código Rust, migration, página TS, teste e policy. Nunca um arquivo solto.
2. **`--dry-run` em todo comando que escreve arquivos**, mostrando o diff antes de aplicar.
3. **Idempotência:** rodar o gerador de novo não duplica código. Ele detecta o que já existe e só oferece o que falta.
4. **Templates sobrescrevíveis** em `.rors/templates/` (estilo `lib/templates` do Rails).
5. **Saída legível por máquina:** `--json` em todos os comandos de leitura (`routes`, `db status`, `check`), útil para CI e IDEs.
6. **O binário da aplicação não depende da CLI:** em produção, só existe `./ecommerce <papel>`.

## 7.2 Mapa de comandos

```text
rors
├── new <nome>                     cria um projeto
├── generate (g)                   geradores
│   ├── scaffold   <Recurso> campos…   fatia completa: migration + record + 7 actions + páginas + policy + testes
│   ├── resource   <Recurso> campos…   como scaffold, sem páginas
│   ├── model      <Record> campos…    migration + record + factory + teste
│   ├── action     <fatia> <nome>      uma action (command ou query)
│   ├── controller <Recurso> [ações]   alias amigável → gera actions (avisa sobre a convenção)
│   ├── api        <Recurso>           endpoints JSON versionados + OpenAPI + cliente TS
│   ├── migration  <NomeEmCamel> [campos…]
│   ├── auth                           autenticação completa (código no projeto)
│   ├── policy     <Record>
│   ├── job        <Nome>
│   ├── mailer     <Nome> [métodos]
│   ├── channel    <Nome>
│   ├── event      <fatia> <Nome>
│   ├── port       <fatia> <Nome>      trait + adapter + fake (sobe a fatia para o nível 3)
│   ├── page       <fatia/Pagina>
│   ├── slice      <nome>
│   ├── graphql    <Record>            tipo, queries, mutations (rors-graphql)
│   ├── flag       <Nome>              feature flag tipada (rors-flags)
│   ├── message    <Nome>              mensagem tipada (CloudEvents) para integração
│   ├── consumer   <Mensagem> --group  consumer com retry, DLQ e inbox
│   ├── saga       <Nome>              orquestração com compensações
│   ├── aggregate  <Nome>              agregado event-sourced (rors-es)
│   ├── document   <Nome>              documento MongoDB · `wide_row` Cassandra · `kv` Redis
│   ├── rbac                           papéis, permissões e enum Permission
│   ├── data_migration <Nome>          backfill em lotes, retomável
│   ├── decision   "<título>"          ADR em docs/decisions/ (memória de decisões)
│   ├── monitoring [--grafana --prometheus]  dashboards, alertas, ServiceMonitor
│   ├── otel-collector                 configuração do Collector
│   ├── ci         github|gitlab|azure-devops
│   └── sdk        --lang <linguagem>  cliente a partir do OpenAPI
├── db
│   ├── create | drop | migrate | rollback [--steps N] | redo | reset | status
│   ├── seed | setup                   setup = create + migrate + seed
│   ├── lint                           detecta migrations perigosas
│   └── console                        psql/mysql/sqlite3/sqlcmd com a URL certa
├── server (s)                     ambiente de desenvolvimento completo
├── console (c)                    REPL com a app carregada (experimental)
├── routes                         lista as rotas (filtro: -g products)
├── test                           Rust + TS + policies + boundaries
├── check                          tipos, rotas, sql, i18n, boundaries, authz, crypto, security, config, flags
├── verify [--json] [--all]        definição de pronto: fmt + lint + check + testes impactados + TS + migrations + IA
├── fix                            aplica correções automáticas dos diagnósticos
├── impact <arquivos|--diff>       fatias, rotas e testes afetados por uma mudança
├── explain <alvo>                 mostra a expansão de convenções/macros
├── lint | fmt                     clippy + regras RoRs | rustfmt + prettier
├── build                          binário de release com assets embutidos
├── deploy                         publica a aplicação
├── jobs                           status | retry <id> | discard <id> | pause <fila>
├── credentials edit|show [--env]  segredos criptografados
├── add <engine>                   instala uma engine/plugin
├── extract crate <fatia>          move a fatia para crates/
├── upgrade                        atualiza o framework com codemods
│   └── defaults --to <versão>     adota os novos padrões (com --dry-run e --only)
├── feature list|enable|disable <módulo>   liga e desliga módulos (transacional, mostra o impacto)
├── config
│   ├── show [chave] --origin      valor efetivo e de onde ele veio
│   ├── explain <chave>            documentação, tipo, padrão e se é recarregável
│   └── schema                     JSON Schema dos arquivos de configuração
├── eject <componente>             copia a implementação do framework para o projeto
├── flags list|check               feature flags da aplicação (dono, expiração, uso)
├── doctor                         diagnostica ambiente e toolchain
├── mcp [--transport stdio|http]   servidor MCP do projeto (ver 14-ia-nativa.md)
├── ai
│   ├── sync                       atualiza AGENTS.md e os adaptadores (Claude, Copilot, Cursor…)
│   ├── context "<tarefa>"         pacote de contexto mínimo para uma tarefa
│   ├── skills list                árvore efetiva de skills (framework → org → projeto → fatia)
│   ├── memory check|compact       obsolescência e consolidação da memória do projeto
│   ├── eval                       avaliações das features de IA da aplicação
│   └── report                     o que foi gerado por IA, revisado e aprovado
├── crypto
│   ├── inventory                  CBOM (CycloneDX) de todo uso criptográfico
│   ├── audit                      algoritmos vulneráveis a ataques quânticos, conexões sem PQ, chaves fracas
│   ├── rotate --key <nome>        rotação com re-embrulho em background
│   └── migrate --to pq|cnsa2      plano e jobs de migração criptográfica
├── messaging
│   ├── provision                  cria exchanges, filas, tópicos e consumers no broker a partir do código
│   ├── spec                       gera o AsyncAPI 3
│   └── dlq list|inspect|replay|purge
├── es replay <projeção>           reconstrói um read model a partir do event store
├── security scan                  cargo-audit, cargo-deny, pnpm audit, checks, DAST opcional
├── observability up|down          Grafana + Prometheus + Tempo + Loki locais
└── ops                            operação: log-level, profile, jobs em produção (com autenticação)
```

## 7.3 Comandos principais em detalhe

### `rors new ecommerce`

```bash
rors new ecommerce                                  # PostgreSQL + React + Bridge (padrão)
rors new ecommerce --db mysql|mariadb|sqlite|sqlserver
rors new ecommerce --frontend react|leptos|htmx|none
rors new ecommerce --api                            # só API (sem web/, sem sessões/CSRF)
rors new ecommerce --ssr --islands
rors new ecommerce --jobs db|redis --cable pg|redis|nats
rors new ecommerce --preset fullstack|api|minimal|enterprise|microservice|worker|@org/preset
```

Saída:
```text
  create  ecommerce/Cargo.toml
  create  ecommerce/rors.toml
  create  ecommerce/app/src/{main,lib,app,routes,config}.rs
  create  ecommerce/db/migrations/m20261205115800_create_rors_infra.rs
  create  ecommerce/config/{default,development,test,production,database,jobs,deploy}.toml
  create  ecommerce/web/ (vite + react + ts + tailwind)
  create  ecommerce/deploy/{Dockerfile,docker-compose.yml}
     run  cargo fetch
     run  pnpm install
     run  git init && git add -A
  ✔ Pronto! Próximos passos:
      cd ecommerce
      rors db setup
      rors server
```

### `rors generate model Product`

```bash
rors g model Product name:string:120 slug:string:uniq price:decimal{12,2} \
    stock:integer:default=0 published:boolean category:references --in catalog
```

| Arquivo | Conteúdo |
|---------|----------|
| `db/migrations/m<ts>_create_products.rs` | `create_table` com colunas, índices e FKs |
| `app/src/features/catalog/records.rs` | `#[derive(Record)] struct Product` (+ `ProductId`), associação `belongs_to(Category)` |
| `db/seeds/factories.rs` | `factory!(Product { name: fake::Name, ... })` |
| `app/src/features/catalog/tests/product_test.rs` | Teste de persistência e validações |

**Convenções:** sem `--in`, a fatia se chama `products` (plural do record). `references` cria `category_id` + FK + índice + associação. A CLI pergunta se deve rodar `rors db migrate`.

**Tipos de campo:** `string[:limite]`, `text`, `integer`, `bigint`, `decimal{p,s}`, `money`, `boolean`, `date`, `datetime`, `uuid`, `json<Tipo>`, `enum{a,b,c}` (gera enum Rust + tipo no banco), `references`, `attachment` (rors-storage). Modificadores: `:uniq`, `:index`, `:null`, `:default=x`.

### `rors generate controller Product`

No RoRs não existem controllers, mas o comando existe para quem vem do Rails:

```bash
rors g controller Product index show
```
```text
  ℹ  No RoRs, controllers são substituídos por Actions (uma função por caso de uso).
     Gerando o equivalente em app/src/features/products/actions/:
  create  list_products.rs   GET  /products       → products.index
  create  show_product.rs    GET  /products/:id   → products.show
  create  web/src/pages/products/{ProductsIndex,ProductShow}.tsx
  create  app/src/features/products/tests/actions_test.rs
  dica   use `rors g action` ou `rors g scaffold` da próxima vez.
```

### `rors generate migration CreateProducts`

O nome é interpretado por convenção, como no Rails:

| Padrão do nome | Gera |
|----------------|------|
| `CreateProducts name:string …` | `create_table("products")` |
| `AddSkuToProducts sku:string:uniq` | `add_column` + índice |
| `RemovePublishedFromProducts published:boolean` | `remove_column` (reversível, porque o tipo foi informado) |
| `AddIndexToProducts name` | `add_index` (com `CONCURRENTLY` no PostgreSQL) |
| `RenameStockToQuantityInProducts` | Sugere a estratégia expand/contract e gera as 2 migrations |
| Qualquer outro | Migration vazia com `change` |

### `rors generate api Product`

```bash
rors g api Product --version v1 --auth token
```
- `app/src/features/products/api/products.rs`: `index`, `show`, `create`, `update`, `destroy` em `/api/v1/products`, com paginação por cursor, filtros (`?filter[price][gt]=10`) e `application/problem+json` nos erros.
- Serializers dedicados (`ProductResource`), para que o modelo de persistência nunca vaze para a API.
- Autenticação por token de API (`--auth token`), JWT (`--auth jwt`) ou sessão.
- Atualiza o `openapi.json` e o `web/src/generated/api-client.ts`.
- Rate limit padrão por token e testes de contrato (snapshot do OpenAPI).

### `rors generate auth`

```bash
rors g auth                                   # e-mail + senha + confirmação + reset + sessões
rors g auth --passkeys --mfa totp --oauth google,github,microsoft --magic-link
```

Gera a fatia `accounts` **com o código no projeto**, como o gerador de autenticação do Rails 8 e diferente de uma "caixa-preta" estilo Devise:
- Records `User`, `Session` (sessões revogáveis, lista de dispositivos), `Passkey`, `Identity` (OAuth);
- actions de cadastro, login, logout, confirmação de e-mail, reset de senha, troca de senha e MFA;
- extractor `Current<User>` e middleware `require_login()`;
- mailers e templates (pt-BR e en);
- páginas `SignIn`, `SignUp`, `ForgotPassword`, `MfaChallenge`;
- políticas de segurança: Argon2id, rate limit, proteção contra enumeração de contas e invalidação de sessões após troca de senha;
- testes cobrindo todos os fluxos.

### `rors server`

```text
$ rors server
  RoRs 0.1.0 · ecommerce · development
  ▸ app      http://localhost:3000          (hot-patch ativo)
  ▸ vite     http://localhost:5173          (HMR)
  ▸ painel   http://localhost:3000/_rors    requisições · queries · N+1 · jobs · e-mails · eventos · rotas
  ▸ worker   2 filas (default, mailers) em processo
  ▸ e-mail   capturados em /_rors/mail      (nenhum e-mail real é enviado)
  [12:01:03] GET /products 200 in 4.1ms (db: 2 queries, 1.3ms)
  [12:01:09] ✎ catalog/actions/list_products.rs → hot-patch aplicado em 0.9s
```

Opções: `--port`, `--no-worker`, `--ssr`, `--https` (certificado local), `--open`, `--tunnel` (expõe uma URL pública temporária para webhooks).

### `rors build`

```bash
rors build                                  # release para a plataforma atual
rors build --target x86_64-unknown-linux-musl --docker
```

Pipeline (falha rápido):
1. `rors check`: tipos, rotas, SQL, I18n, boundaries, autorização e providers;
2. `rors db lint` nas migrations pendentes;
3. geração dos contratos TS → `tsc --noEmit`;
4. `vite build` (cliente + bundle SSR, se habilitado);
5. `cargo build --release` com assets, migrations e locales **embutidos**;
6. artefato: `target/rors/ecommerce` (binário único) + `build-manifest.json` (versão, commit, hash dos assets) + imagem Docker distroless opcional.

### `rors deploy`

```bash
rors deploy                          # usa o alvo padrão de config/deploy.toml
rors deploy production --target ssh|docker|fly|k8s
rors deploy rollback                 # volta para a release anterior
rors deploy status | logs | exec "migrate"
```

```toml
# config/deploy.toml
[production]
target = "ssh"                       # deploy em VMs, estilo Kamal
hosts  = ["web1.example.com", "web2.example.com"]
roles  = { web = ["web1", "web2"], worker = ["web2"], scheduler = ["web2"] }
proxy  = { tls = "auto", health = "/up" }       # zero-downtime: sobe a nova versão, valida /up e troca
release = ["migrate"]                # roda antes de trocar o tráfego
env.secret = ["DATABASE_URL", "STRIPE_KEY"]     # lidos de config/credentials/production.age

[staging]
target = "fly"
app = "ecommerce-staging"
```

| Alvo | O que faz |
|------|-----------|
| `ssh` | Envia o binário ou a imagem, gerencia os papéis com systemd ou containers e faz troca sem downtime atrás do proxy embutido |
| `docker` | Build e push da imagem para o registry configurado |
| `fly` | Gera o `fly.toml` e faz o deploy com processos por papel |
| `k8s` | Gera Deployments por papel, Job de migração, Service, Ingress e HPA (`--eject` grava os manifests em `deploy/k8s/`) |

### Outros comandos úteis

```bash
rors routes -g products                  # filtra rotas
rors explain action products.create      # rota, middlewares, policy, código expandido
rors explain model Product               # colunas, associações, índices, SQL das queries comuns
rors check boundaries                    # verifica as regras de fronteira entre fatias
rors test --slice catalog --watch        # testes de uma fatia em modo watch
rors jobs status                         # filas, latência, falhas
rors credentials edit --env production   # abre o editor com os segredos descriptografados
rors extract crate catalog               # fatia → crate do workspace
rors upgrade                             # atualiza o framework e aplica codemods
rors doctor                              # verifica toolchain, linker, node/pnpm, banco e portas
```

## 7.4 Fluxo típico: do zero ao deploy

```bash
rors new ecommerce && cd ecommerce
rors db setup
rors g auth --passkeys
rors g scaffold Category name:string:uniq --in catalog
rors g scaffold Product name:string price:money stock:integer category:references --in catalog
rors g api Product --in catalog
rors db migrate
rors server                    # desenvolve com hot reload
rors verify                    # a mesma definição de pronto usada por agentes e pelo CI
rors build
rors deploy production
```
