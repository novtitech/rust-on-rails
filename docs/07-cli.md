# 7. CLI `rors`

Este documento descreve a CLI completa planejada (7.1 a 7.4) e, na seção 7.5, o que já está disponível.

**Sumário:** [7.1 Princípios](#71-princípios-da-cli) · [7.2 Mapa de comandos](#72-mapa-de-comandos) · [7.3 Comandos principais](#73-comandos-principais-em-detalhe) · [7.4 Fluxo típico](#74-fluxo-típico-do-zero-ao-deploy) · [7.5 Disponível hoje](#75-disponível-hoje-m33)

## 7.1 Princípios da CLI

1. **Todo gerador gera uma fatia coerente:** código Rust, migration, página TS, teste e policy. Nunca um arquivo solto.
2. **`--dry-run` em todo comando que escreve arquivos**, mostrando o diff antes de aplicar. Hoje os geradores de dados mostram a lista de arquivos, sem o diff.
3. **Idempotência:** rodar o gerador de novo não duplica código. Ele detecta o que já existe e só oferece o que falta. Hoje o gerador recusa o que já existe, sem escrever nada (ADR 0007).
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
│   ├── job        <fatia> <Nome>      job com teste, `.jobs()` e a fila, se faltarem (M5.13)
│   ├── mailer     <fatia> <email>…    e-mails com templates de texto e HTML (M5.12)
│   ├── channel    <Nome>
│   ├── event      <fatia> <Nome>
│   ├── port       <fatia> <Nome>      trait + adapter + fake (sobe a fatia para o nível 3; ADR 0215)
│   ├── page       <fatia/Pagina>      página React pelo Bridge, com action, props e teste (ADR 0216)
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
│   ├── rename_column <Record> <campo> <nova>  expand e migrate de uma renomeação (ADR 0413)
│   ├── decision   "<título>"          ADR em docs/decisions/ com o número seguinte (ADR 0214)
│   ├── monitoring [--grafana --prometheus --slo]  dashboards, alertas, ServiceMonitor, SLOs (ADRs 0217 a 0219)
│   ├── otel-collector                 configuração do Collector
│   ├── ci         github|gitlab|azure-devops
│   └── sdk        --lang <linguagem>  cliente a partir do OpenAPI
├── db
│   ├── create | drop | migrate | rollback [--steps N] | redo | reset | status
│   ├── seed | setup                   setup = create + migrate + seed (M2.8)
│   ├── lint                           detecta migrations perigosas
│   └── console [--write]              psql ou sqlite3 com a URL do app; só leitura fora de development/test (ADR 0069)
├── server (s)                     ambiente de desenvolvimento completo (recompila ao salvar sem fechar a porta: M6.15)
├── console (c)                    REPL com a app carregada (experimental)
├── routes                         lista as rotas (filtro: -g products)
├── test                           Rust + TS + policies + boundaries (hoje: Rust, `npm test` e boundaries, por fatia, com watch: M6.16)
├── check                          tipos, rotas, sql, i18n, boundaries, authz, crypto, security, config, flags
├── verify [--json] [--all]        definição de pronto: fmt + lint + check + testes impactados + TS + migrations + IA
├── fix                            aplica correções automáticas dos diagnósticos (hoje: `fmt` e `clippy --fix`)
├── impact [arquivos|--diff [ref]]  fatias, rotas e testes afetados por uma mudança (ADR 0083)
├── explain <alvo>                 código de erro, chave, `action <nome>` e `model <Record>` (M3.4)
├── lint | fmt                     clippy + regras RoRs | rustfmt + prettier (hoje: `lint [--json]` com clippy e fronteiras)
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
│   ├── adapters list|add <nome>   adaptadores do framework e do projeto (.rors/ai/adapters/)
│   ├── context "<tarefa>"         pacote de contexto mínimo para uma tarefa
│   ├── skills list                árvore efetiva de skills (framework → org → projeto → fatia); hoje: `rors ai skills`
│   ├── memory check|compact       obsolescência e consolidação da memória do projeto
│   ├── eval                       avaliações das features de IA da aplicação
│   └── report                     o que foi gerado por IA, revisado e aprovado
├── crypto
│   ├── inventory                  CBOM (CycloneDX) de todo uso criptográfico (hoje: crates do Cargo.lock, ADR 0221)
│   ├── audit                      algoritmos vulneráveis a ataques quânticos, conexões sem PQ, chaves fracas
│   ├── rotate --key <nome>        rotação com re-embrulho em background
│   └── migrate --to pq|cnsa2      plano e jobs de migração criptográfica
├── messaging
│   ├── provision                  cria exchanges, filas, tópicos e consumers no broker a partir do código
│   ├── spec                       gera o AsyncAPI 3
│   └── dlq list|inspect|replay|purge
├── es replay <projeção>           reconstrói um read model a partir do event store
├── security scan                  cargo-audit, cargo-deny, pnpm audit, checks, DAST opcional (hoje: sem DAST, ADRs 0223 e 0241)
├── observability up|down          Grafana + Prometheus + Tempo + Loki locais
└── ops                            operação: log-level, profile, jobs em produção (com autenticação)
```

## 7.3 Comandos principais em detalhe

### `rors new ecommerce`

> Planejado. Hoje o `rors new` cria o projeto com SQLite, e `--db postgres|none` muda o banco (seção 7.5). O preset `fullstack` (padrão) cria `web/` com React, Vite, Tailwind e `@inertiajs/react`; `--preset api` e `--preset minimal` não criam ([ADR 0017](decisoes/0017-frontend-no-rors-new.md)). Com `web/package.json`, o `rors verify` ganha as etapas `contracts` (`contracts --check`, sem gravar; `web/src/generated` desatualizado é `warning`) e `web` (`npm run typecheck`; sem `node_modules` ou sem npm é `warning`, e `failed` com a variável `CI` definida). No CI, use também `rors contracts --check`, que falha. Todo projeto novo traz `config/locales/pt-BR/app.ftl` e `config/locales/en/app.ftl`, um `build.rs` e `.i18n(rors::locales!())` ([ADR 0026](decisoes/0026-i18n-fluent.md)). `--api` e `--microservice` são atalhos de `--preset api` e `--preset microservice`, e juntos com `--preset` são recusados. O preset `microservice` cria a API sem `web/` com a fila de jobs ligada (`.jobs()` e a migration `create_rors_jobs`) e exige banco; a autenticação JWT e a mensageria do docs/17 são planejadas ([ADR 0446](decisoes/0446-atalhos-api-e-microservice.md)). Todo projeto novo também traz o `Dockerfile` e o `.dockerignore` na raiz e, com `--db postgres`, o `deploy/docker-compose.yml` de desenvolvimento; `--no-docker` deixa os três de fora ([ADR 0445](decisoes/0445-docker-no-rors-new.md)).

```bash
rors new ecommerce                                  # PostgreSQL + React + Bridge (padrão)
rors new ecommerce --db mysql|mariadb|sqlite|sqlserver
rors new ecommerce --frontend react|leptos|htmx|none
rors new ecommerce --api                            # atalho de --preset api: só API, sem web/
rors new pagamentos --microservice                  # atalho de --preset microservice: API com a fila de jobs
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
  create  ecommerce/{Dockerfile,.dockerignore}
  create  ecommerce/deploy/docker-compose.yml   # com --db postgres
     run  cargo fetch
     run  pnpm install
     run  git init && git add -A
  ✔ Pronto! Próximos passos:
      cd ecommerce
      rors db setup
      rors server
```

### `rors generate model Product`

> O `enum{a,b}` existe ([ADR 0076](decisoes/0076-enums-gravados-como-texto.md)), gravado como texto, sem tipo no banco. O tipo `json` existe ([ADR 0365](decisoes/0365-tipo-json-nos-geradores.md)), e o `uuid` também ([ADR 0418](decisoes/0418-tipo-uuid-nos-geradores.md)). O `attachment` existe ([ADR 0437](decisoes/0437-tipo-attachment-nos-geradores.md)): `contract:attachment` vira a coluna `contract_key`, uma `string` de até 512 bytes com a chave do arquivo no `rors-storage`, conferida no changeset por uma função gerada (`#[validate(custom = contract_key_is_an_upload)]`) que chama `StorageKey::check_in(key, "leases/contract")`: a chave precisa ser de um arquivo enviado em `<tabela>/<campo>/`, e outra dá `422` ([ADR 0439](decisoes/0439-chave-do-attachment-presa-ao-campo.md)). A factory gera uma chave válida por linha nesse prefixo, e o teste do `generate api` manda uma chave de exemplo nele. No `scaffold`, cada `attachment` ganha a action de upload `POST /<recurso>/uploads/<campo>`, com a policy das escritas, e a de download `GET /<recurso>/{id}/<campo>`, com `Range`. No serviço `s3`, a de download redireciona para uma URL pré-assinada que vale 5 minutos, e o navegador baixa direto do bucket ([ADR 0450](decisoes/0450-download-pre-assinado-no-scaffold.md)). O formulário ganha um campo de arquivo, que envia pelo `uploadFile` do `@rors/react` ao escolher e guarda a chave devolvida. Cada `attachment` também ganha `POST /<recurso>/uploads/<campo>/direct` e `/confirm`, com a mesma policy: no `s3`, o `uploadFile` pede a URL, envia o arquivo direto ao bucket e confirma; no `disk` e no `memory`, a URL vem `null`, e o arquivo vai pela action de upload. O `web/src/rors/upload.ts` antigo, sem o envio direto, é trocado pelo atual só se estiver intacto; editado, fica, e o formulário envia só pela action de upload ([ADR 0454](decisoes/0454-envio-direto-no-scaffold.md)). Além disso, a página Show ganha o link "Baixar". Com `'foto:attachment{png,jpeg}'` (entre aspas, por causa do shell), o campo aceita só esses tipos, conferidos pelos primeiros bytes: o `scaffold` gera a constante `MEMBERS_PHOTO_KINDS`, que as actions passam ao `put_upload_as`, ao `start_direct_upload_as` e ao `finish_direct_upload_as` (outro conteúdo recebe `415`), e o campo de arquivo ganha `accept="image/png,image/jpeg"`. Os nomes válidos são `pdf`, `png`, `jpeg` (ou `jpg`), `gif`, `webp` e `zip`; no `model`, no `resource` e no `migration`, que não geram upload, a lista é recusada ([ADR 0458](decisoes/0458-tipos-aceitos-no-attachment.md)). O projeto recebe `.storage()`, o `memory` em `config/test.toml` e `/storage` no `.gitignore`. No scaffold com dono (`--owner`), cada usuário envia para a própria pasta, `<tabela>/<campo>/<id>/`: o cadastro e a alteração só aceitam chaves dela (`422` no campo pela função gerada `<tabela>_files_of`), e só o dono baixa (o de outro usuário é `404`); o `rors g api` recusa um Record com dono e arquivo ([ADR 0459](decisoes/0459-upload-no-scaffold-com-dono.md)). Os uploads órfãos (enviados e nunca gravados num registro, ou que um descarte não apagou) saem pelo job agendado `DiscardOrphan<Record>Files` em `<fatia>/jobs.rs`, todo dia às 04:17 (UTC). Ele chama `discard_orphan_<tabela>_files(ctx, now)`, que lista o prefixo de cada campo e descarta os arquivos mais velhos que `<TABELA>_ORPHAN_AGE` (um dia) que nenhum registro aponta (com `with_deleted()`, por causa do `soft_delete`). Uma trava para a limpeza com erro quando, passados `<TABELA>_ORPHAN_GUARD` (100) órfãos, mais da metade dos arquivos antigos não tem registro: é o banco vazio, restaurado ou de outro ambiente apontando para o mesmo storage (cada ambiente precisa da própria pasta ou do próprio bucket). Se o projeto ainda não tem a fila de jobs, o scaffold liga `.jobs()` e gera a migration `create_rors_jobs`, e a CLI lembra o `rors db migrate` e o worker ([ADR 0461](decisoes/0461-limpeza-dos-uploads-orfaos.md)). A coluna do `attachment` é única, também num Record com tenant, de modo que cada arquivo pertence a um registro só; no `scaffold`, a alteração descarta do storage o arquivo substituído, e a exclusão, os do registro, com `ctx.storage().discard(&chave)`, que nunca falha e manda o erro para o log ([ADR 0441](decisoes/0441-arquivo-unico-e-descartado.md)). Os tipos `decimal` e `money` e a pergunta sobre `rors db migrate` são planejados. As factories existem como funções geradas, não como `factory!` ([ADR 0067](decisoes/0067-factories-geradas.md)). O que existe hoje está na seção 7.5.

```bash
rors g model Product name:string:120 slug:string:uniq price:decimal{12,2} \
    stock:integer:default=0 published:boolean category:references --in catalog
```

| Arquivo | Conteúdo |
|---------|----------|
| `db/migrations/m<ts>_create_products.rs` | `create_table` com colunas, índices e FKs |
| `app/src/features/catalog/records.rs` | `#[derive(Record)] struct Product` (+ `ProductId`), associação `belongs_to(Category)` |
| `db/seeds/factories.rs` | `product_form(n)` e `create_product(n, exec)` com dados fictícios válidos ([ADR 0067](decisoes/0067-factories-geradas.md)) |
| `app/src/features/catalog/tests/product_test.rs` | Teste de persistência e validações |

**Com `--tenant`** ([ADR 0405](decisoes/0405-model-com-tenant.md)), depois do `rors g tenant`, o Record é de uma organização: a coluna `organization_id` (FK com `ON DELETE CASCADE` e índice), `#[record(.., tenant = "organization_id", belongs_to(Organization))]`, o changeset sem a coluna (o `create` a preenche com o tenant do escopo), cada `:uniq` como índice único com a organização e o teste gravando dentro de `with_tenant`. No `resource` ([ADR 0411](decisoes/0411-resource-com-tenant.md)), cada uma das cinco actions pede login (`Current<User>`, `401` sem ele) e chama `require_organization()?`, gerada uma vez por `actions.rs`: sem a organização do subdomínio no escopo, `404` "Nenhuma organização neste endereço.". O filtro do Record faz o resto, e o id de outra organização é `404`. O teste HTTP usa duas organizações (`acme.localhost` e `globex.localhost`). Todo membro lê e altera; onde só alguns podem, chame `authorize!(..)`. O `scaffold` recusa o `--tenant`.

**Convenções:** sem `--in`, a fatia se chama `products` (plural do record). `references` cria `category_id` + FK + índice + associação. A CLI pergunta se deve rodar `rors db migrate`.

**Tipos de campo:** `string[:limite]`, `text`, `integer`, `bigint`, `decimal{p,s}`, `money`, `boolean`, `date`, `datetime`, `uuid`, `json<Tipo>`, `enum{a,b,c}` (gera enum Rust + tipo no banco), `references`, `attachment` ou `attachment{png,jpeg}` (rors-storage). Modificadores: `:uniq`, `:index`, `:null`, `:default=x`.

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

O nome é interpretado por convenção, como no Rails. A tabela abaixo é o plano; o comportamento de hoje (sem `CONCURRENTLY`, com `RemoveXFromY` irreversível e sem renomeação) está na seção 7.5.

| Padrão do nome | Gera |
|----------------|------|
| `CreateProducts name:string …` | `create_table("products")` |
| `AddSkuToProducts sku:string:uniq` | `add_column` + índice |
| `RemovePublishedFromProducts published:boolean` | `remove_column` (reversível, porque o tipo foi informado) |
| `AddIndexToProducts name` | `add_index` (com `CONCURRENTLY` no PostgreSQL) |
| `RenameStockToQuantityInProducts` | Sugere a estratégia expand/contract e gera as 2 migrations |
| Qualquer outro | Migration vazia com `change` |

### `rors generate data_migration BackfillProductSlugs`

Disponível desde o [ADR 0104](decisoes/0104-generate-data-migration.md). Cria `db/data_migrations/d<carimbo>_backfill_product_slugs.rs` com a função `#[rors::data_migration]` e o exemplo de lote no comentário, registra o módulo em `db/data_migrations/mod.rs` (criado na primeira vez) e, na primeira vez, declara `mod data_migrations;` em `src/lib.rs`, logo depois de `mod migrations;`. Até ser escrita, a função gerada devolve `RORS-DB-035`: o `rors db data` para nela sem gravar nada, e ela nunca fica marcada como concluída vazia. Aceita `--dry-run` e `--json`, e também `rors g data-migration`; no MCP, `kind: "data_migration"`.

### `rors generate rename_column Product stock quantity`

Disponível desde o [ADR 0413](decisoes/0413-generate-rename-column.md). Gera as fases "expand" e "migrate" do expand/contract ([docs/04 §4.11](04-camada-de-dados.md#411-migrations)):

- a migration `add_quantity_to_products`, com a coluna nova anulável e o tipo do campo (`String` vira `text`);
- `dual_write(stock = "quantity")` no `#[record(..)]` de `Product`, com o `records.rs` formatado;
- a migration de dados `backfill_products_quantity`, já escrita, que copia `stock` para `quantity` em lotes de 500 com `rors db data`.

Recusa um campo que não existe, a coluna nova que já é campo, o `id`, a coluna do tenant e uma fase "expand" já gerada. Também recusa referências, enums e newtypes, dizendo o passo a passo manual. Os índices da coluna antiga não são copiados: o aviso final pede para recriá-los. A fase "contract" fica à mão por enquanto. Aceita `--dry-run` e `--json`, e também `rors g rename-column`. No MCP, `kind: "rename_column"` com `name`, `field` e `column` ([ADR 0414](decisoes/0414-rename-column-no-mcp.md)), e a receita está no `AGENTS.md` gerado.

`--phase switch` ([ADR 0415](decisoes/0415-fase-switch-do-rename-column.md)) gera a fase 3, num deploy depois do `rors db data`. Em `records.rs`, o campo `stock` passa a se chamar `quantity` no Record e nos Changesets dele (`#[changeset(for = Product)]`) e nos literais desses Changesets em `db/seeds/factories.rs`, e `dual_write(stock = "quantity")` vira `dual_write(quantity = "stock")`. O Record lê a coluna nova e continua gravando a antiga, que a versão anterior ainda lê durante a troca. Não gera migration. Recusa um Record sem a fase "expand" desta coluna nova e uma fase "switch" já gerada. O próximo passo é o `cargo check`, que aponta os usos de `.stock` nas actions e nos testes. A chave JSON dos Changesets muda; `#[serde(rename = "stock")]` no campo mantém a chave antiga. No MCP, `phase: "switch"`.

### `rors generate page orders/Checkout`

Disponível desde o [ADR 0216](decisoes/0216-generate-page.md), para uma fatia que já existe de um projeto com `web/` (preset `fullstack`). Em `src/features/orders/pages.rs`, criado ou estendido, gera as props `CheckoutProps` (`Serialize` e `Contract`) e a action `GET /orders/checkout` (`orders.checkout`), que devolve `Page::new("orders/Checkout", ..)`. Também cria o componente `web/src/pages/orders/Checkout.tsx`, com as props tipadas de `@/generated/contracts`, e o teste `tests/page_orders_checkout.rs`, que visita a página como o Inertia e confere o componente. `--path /carrinho` troca o caminho, que aceita minúsculas, dígitos, `-`, `_` e `/`, sem parâmetros: páginas com `{id}` são escritas à mão, como no `scaffold`. A página nasce pública, e o gerador avisa para exigir o login antes de mostrar dados de alguém. Uma rota, função, props, componente ou teste que já existem são recusados sem gravar nada. O próximo passo é o `rors contracts`. Também pela ferramenta MCP `generate` (`kind: "page"`).

`--defer resumo` ([ADR 0284](decisoes/0284-prop-adiada-no-generate-page.md)) gera a página com a prop adiada `resumo` (snake_case): `pub resumo: Option<String>` com `skip_serializing_if`, a action com o `PartialReload` que só a calcula em `reload.requested("orders/Checkout", "resumo")` e devolve a `Page` com `.defer("resumo")`, o componente com `<Deferred data="resumo" fallback={…}>` e o teste que confere a primeira visita (a prop em `deferredProps`, fora das props) e a recarga parcial (a prop nas props). No MCP, `defer` com `kind: "page"`.

`--nav` ([ADR 0317](decisoes/0317-pagina-no-menu.md)) põe a página no menu do `AppLayout`: o link `{ label: "Checkout", href: routes.orders.checkout() }` entra em `web/src/layouts/nav.ts`, acima da marca `// rors:nav` ([ADR 0316](decisoes/0316-menu-de-navegacao-do-scaffold.md)). Sem o arquivo ou sem a marca, o gerador recusa e não grava nada. Sem `--nav`, o menu fica como está, porque muitas páginas são passos de um fluxo. No MCP, `nav: true` com `kind: "page"`.

### `rors generate layout admin`

Disponível desde o [ADR 0447](decisoes/0447-layouts-por-pasta.md), num projeto com `web/` (preset `fullstack`). Cria `web/src/pages/admin/layout.tsx` com o componente `AdminLayout`, que envolve as páginas de `web/src/pages/admin/` e das subpastas dentro do `AppLayout`. Uma pasta aninhada (`admin/reports`) vira `AdminReportsLayout`. A pasta aceita de 1 a 8 partes em minúsculas ASCII, dígitos, `_` e `-`; o gerador nunca sobrescreve e, num projeto de antes do ADR 0447, avisa o que falta no `web/src/main.tsx`. O layout é só visual: o acesso continua na action.

```text
$ rors generate layout admin
  create  web/src/pages/admin/layout.tsx

  ✔ Próximo passo: escreva a moldura; as páginas da pasta já a usam (o acesso continua na action)
```

### `rors generate port orders PaymentGateway`

Disponível desde o [ADR 0215](decisoes/0215-generate-port.md), para uma fatia que já existe. Cria a `trait PaymentGateway: Send + Sync` em `src/features/orders/ports.rs`, reexportada no `mod.rs` da fatia, o `PaymentGatewayAdapter` em `src/infra/payment_gateway/mod.rs` e o `FakePaymentGateway` em `src/infra/payment_gateway/fake.rs`. No `src/lib.rs`, acrescenta `pub mod infra;` e, depois de `.root(..)` no `App::builder()`, o `.provide::<dyn features::orders::PaymentGateway>(..)` com o adaptador e o `.require::<dyn features::orders::PaymentGateway>()`, que impede o boot sem ele. O teste `tests/port_payment_gateway.rs` sobe o app com o adaptador e o troca pelo falso com um segundo `.provide`. A trait começa com `fn adapter(&self) -> &'static str`, e o comentário dela mostra como declarar uma operação assíncrona sem perder o `dyn`. A fatia sobe para o nível 3 no `slice.toml` e no `AGENTS.md` e nunca cita `crate::infra`: as actions pedem a porta com `ctx.get::<dyn PaymentGateway>()`. Uma porta repetida, uma fatia inexistente ou um nome fora de CamelCase são recusados sem gravar nada. Também pela ferramenta MCP `generate` (`kind: "port"`).

### `rors generate decision "Filas no PostgreSQL"`

Disponível desde o [ADR 0214](decisoes/0214-generate-decision.md). Cria `docs/decisions/0001-filas-no-postgresql.md`, com o número seguinte ao maior ADR da pasta e o nome tirado do título (minúsculas, sem acentos, até 60 caracteres). O arquivo traz o título, o status `Proposta`, a data de hoje e as seções `Contexto`, `Decisão`, `Alternativas consideradas` e `Consequências`. O `memory_search` e o recurso `rors://decisions/{id}` do MCP já o encontram. Um título vazio, com mais de 120 caracteres ou com quebra de linha é recusado sem gravar nada. `--dry-run` e `--json` funcionam como nos demais geradores, e a ferramenta MCP `generate` aceita `kind: "decision"` com o título em `name`.

### `rors generate api Product`

```bash
rors g api Product --version v1 --auth token
```
- `app/src/features/products/api/products.rs`: `index`, `show`, `create`, `update`, `destroy` em `/api/v1/products`, com paginação por cursor, filtros (`?filter[price][gt]=10`) e `application/problem+json` nos erros.
- Serializers dedicados (`ProductResource`), para que o modelo de persistência nunca vaze para a API.
- Autenticação por token de API (`--auth token`), JWT (`--auth jwt`) ou sessão.
- Atualiza o `openapi.json` e o `web/src/generated/api-client.ts`.
- Rate limit padrão por token e testes de contrato (snapshot do OpenAPI).

> **Estado (M5.7, [ADR 0044](decisoes/0044-generate-api.md)):** `rors g api <Record> [--version v1] [--dry-run] [--json]` gera, para um Record que já existe (com o changeset `<Record>Form`), `src/features/<fatia>/api/<versão>/<tabela>.rs` com o `<Record>Resource` (`Contract`, `From<Record>`) e as cinco actions em `/api/<versão>/<tabela>` (`api.<versão>.<tabela>.*`). As escritas usam a policy `manage_<record>` da fatia, reaproveitada do `scaffold` ou criada. Para um Record do `scaffold --owner`, a API tem dono ([ADR 0071](decisoes/0071-scaffold-com-dono.md)): login em todas as rotas, lista do usuário, leituras pelo escopo `<Record>Policy` (`404` para o registro de outro usuário, [ADR 0377](decisoes/0377-scaffold-com-dono-le-pelo-escopo.md)) e a policy aplicada ao registro. Também gera o teste `tests/api_<versão>_<tabela>.rs`. A lista é paginada por cursor ([ADR 0072](decisoes/0072-paginacao-por-cursor.md)): `?cursor=` (o `next_cursor` da página anterior) e `?limit=` (padrão 20, no máximo 100), com `{"items", "limit", "next_cursor"}`, e o cabeçalho `Link` com `rel="next"` ([ADR 0178](decisoes/0178-link-da-paginacao.md)). `?sort=` ordena por um dos campos de `SORTABLE` (o `id`, texto, inteiros, `Timestamp` e `Date` do Resource, sem `Option`), com `-` para decrescente; o cursor só vale na ordem que o gerou, e a CLI avisa que cada campo da lista precisa de um índice em tabelas grandes ([ADR 0193](decisoes/0193-ordenacao-e-paginacao-na-query-tipada.md)). O `ListParams` aceita `?fields=id,name`, e o `show` também, pelo extrator `Fields`: a resposta leva só esses campos do recurso ([ADR 0309](decisoes/0309-campos-esparsos-no-generate-api.md)). Os mesmos campos, menos o `id`, viram filtros no `ListParams` ([ADR 0194](decisoes/0194-filtros-na-query-tipada.md)): `filter[campo]=` (igualdade) nos textos e `filter[campo][gte]=`/`[lte]=` nos inteiros e datas; um filtro não declarado é `400`, e `contains` fica de fora porque varre a tabela. O cliente sai do `rors contracts` (`routes.api.v1.products.show({ id })`). Com `rors g api-tokens` antes, as actions com login aceitam `Authorization: Bearer` ([ADR 0073](decisoes/0073-tokens-de-api.md)). O `rors contracts` grava também o `openapi.json`, e o app serve o mesmo documento em `/api/openapi.json` (em `development` e `test`; fora deles, com `web.openapi_public`) ([ADR 0075](decisoes/0075-documento-openapi.md)); o `///` de cada action gerada vira o `summary`. E grava o `api-client.ts`, com uma função tipada por action (`api.v1.products.show({ id })`, [ADR 0196](decisoes/0196-api-client-ts.md)). O `update` aceita `If-Match` com o `ETag` do `show` (sem `?fields=`): uma etiqueta de outra versão é `412` (`RORS-WEB-412`), e a resposta leva o `ETag` da versão nova; sem o cabeçalho, grava como antes, e com dono a policy vem antes da conferência ([ADR 0332](decisoes/0332-if-match-no-generate-api.md)). O `delete` confere o `If-Match` do mesmo jeito: com a etiqueta de outra versão é `412` e o registro fica ([ADR 0333](decisoes/0333-if-match-no-delete-do-generate-api.md)). JWT e o resto do docs/08 §8.4 são planejados.

### `rors generate auth`

> **Estado (M4.9, [ADR 0020](decisoes/0020-gerador-de-autenticacao.md); reset de senha no M5.3, [ADR 0024](decisoes/0024-redefinicao-de-senha.md)):** `rors g auth [--dry-run] [--json]` gera, num projeto com banco:
> - a fatia `src/features/accounts` com o Record `User` (e-mail único e hash Argon2id, que nunca sai nas respostas) e as actions `POST /registration` (cadastro, já com login), `POST /session` (login), `DELETE /session` (logout), `GET /me` e `PUT /password` (confere a senha atual, encerra todas as sessões da conta e abre outra);
> - a redefinição de senha por e-mail em `password_reset.rs`: `POST /password/reset` responde `202` para qualquer e-mail válido e enfileira o job `accounts.SendPasswordReset`, que envia o link `{app.url}/password/reset/edit#token=…` (válido uma vez, por 30 minutos; no máximo 3 links válidos por conta, e um pedido novo não invalida os anteriores); `PUT /password/reset` troca a senha com o token e encerra todas as sessões da conta; o texto do e-mail fica em `accounts/templates/password_reset.txt` e `.html` (templates Askama, [ADR 0048](decisoes/0048-templates-de-email.md));
> - `current_user(&ctx, &session)`, que devolve o `User` ou `401`;
> - as migrations `create_users`, `create_rors_sessions`, `create_password_resets` e, se faltar, `create_rors_jobs`;
> - `.passwords()`, `.jobs()`, `.mailer()` e `.on_boot(features::accounts::require_app_url)` no `src/lib.rs` (sem `app.url`, o boot falha);
> - `security.session.store = "database"` e limites por IP em `config/default.toml`: `10/min` no login, no cadastro, na troca de senha e na redefinição, e `5/min` no pedido de redefinição;
> - Argon2id rápido em `config/test.toml`; `app.url` e `mailer.from` em `config/development.toml` e `config/test.toml`; o worker no `serve` em development (`jobs.worker_in_server`);
> - no preset `fullstack`, o usuário logado nas props compartilhadas: um `src/shared/layouts.rs` ainda igual ao do `rors new` ganha `user: Option<SignedInUser>`, só com o `id` e o `email`, lido por `MaybeCurrent<User>`; um arquivo editado fica como está, com um aviso ([ADR 0264](decisoes/0264-usuario-nas-props-compartilhadas.md));
> - no preset `fullstack`, o flash depois do login ("Você entrou."), do logout ("Você saiu."), da troca ("Senha trocada. As outras sessões foram encerradas.") e da redefinição de senha ("Senha redefinida. Entre com a senha nova."), mostrado pelo `AppLayout` na página seguinte; no preset `api`, as actions ficam sem flash ([ADR 0268](decisoes/0268-flash-nas-actions-de-conta.md)). As mensagens ficam em `config/locales/<idioma>/accounts.ftl`, lidas com `t!` no idioma da requisição; um idioma além do português e do inglês recebe o inglês, com um aviso para traduzir ([ADR 0310](decisoes/0310-mensagens-de-conta-no-ftl.md));
> - nos dois presets, as mensagens de erro do cadastro, do login, da troca e da redefinição de senha (`401` e `422`) também vêm do `accounts.ftl`, pelo `t!` com o `Locale` da requisição; sem páginas, o arquivo só traz as de erro, e sem idiomas elas ficam em português no código ([ADR 0318](decisoes/0318-erros-de-conta-no-ftl.md)); com idiomas, o `Current<User>` sem login também responde no idioma da requisição, pelo `sign_in_required` gerado e a chave `accounts-sign-in-required` ([ADR 0340](decisoes/0340-login-obrigatorio-no-idioma-da-requisicao.md));
> - no preset `fullstack`, com o `layouts.rs` e o `web/src/layouts/AppLayout.tsx` ainda iguais aos do `rors new`, o layout ganha um cabeçalho: o e-mail de quem está logado, "Trocar a senha" e o botão "Sair" (`DELETE /session` pelo `useForm`, depois o login), ou "Entrar" e "Cadastre-se" sem login; um layout editado fica como está, com um aviso ([ADR 0269](decisoes/0269-usuario-e-sair-no-layout.md));
> - `tests/accounts.rs`, que confere também que o `Debug` do `User` (`#[derive(RedactedDebug)]`, [ADR 0191](decisoes/0191-redacted-debug.md)) não mostra o hash;
> - em projetos com o `@rors/react` (M4.11), as páginas `accounts/SignIn` (`GET /session/new`), `accounts/SignUp` (`GET /registration/new`), `accounts/ForgotPassword` (`GET /password/reset/new`), `accounts/ResetPassword` (`GET /password/reset/edit`) e `accounts/ChangePassword` (`GET /password/edit`, só com login; sem ele, `303` para `/session/new`), com formulários pelo `useForm`. Depois, rode `rors contracts`.
>
> Configuração já declarada nunca é trocada: vira aviso. Em produção, defina `RORS__APP__URL` (https), `RORS__MAILER__FROM` e o SMTP, e rode o worker (`<app> worker`). Também pela ferramenta MCP `generate` (`kind: "auth"`), cuja simulação não devolve o conteúdo da configuração. O `User` gerado implementa `Authenticated`: uma action exige login com `Current<User>` na assinatura (`401` sem ele) e o aceita opcional com `MaybeCurrent<User>`, e o `GET /me` gerado é o exemplo ([ADR 0201](decisoes/0201-current-user.md)). A confirmação de e-mail vem com o `rors g email-confirmation`, abaixo. Passkeys, MFA, OAuth e `require_login()` são planejados.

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

### `rors generate api-tokens`

> **Estado ([ADR 0073](decisoes/0073-tokens-de-api.md)):** `rors g api-tokens [--dry-run] [--json]`, num projeto com `rors g auth`, gera na fatia `accounts`:
> - a migration `create_api_tokens` (dono com `ON DELETE CASCADE`, nome, SHA-256 do token, versão da senha, vencimento e último uso) e `accounts/api_tokens.rs`, com os escopos em `accounts/api_scopes.rs`;
> - `POST /api_tokens` (`{"name", "expires_in_days"}`; padrão 90 dias, de 1 a 365; até 25 por conta), que só aceita a sessão e devolve o token `rors_pat_…` uma vez só; `GET /api_tokens` e `DELETE /api_tokens/{id}`, também pela sessão; `GET /api_tokens/current`, pelo token;
> - `current_api_user(&ctx, &session, token.as_ref(), ApiScope::Read)`, que aceita `Authorization: Bearer` (`token: Option<BearerToken>` na action) ou, sem ele, a sessão. Cada token tem o escopo `read` (o padrão) ou `write`, escolhido na criação com `"scope"`; um token `read` numa action que pede `ApiScope::Write` é `403`, e o `rors g api` pede `Read` nas actions `GET` e `Write` nas demais ([ADR 0189](decisoes/0189-escopos-dos-tokens-de-api.md)). Com `"resources": ["products"]` na criação, o token só passa nas actions que declaram um desses recursos, como `ApiScope::Read.on("products")`, e é `403` nas demais, inclusive nas que não declaram recurso ([ADR 0208](decisoes/0208-escopos-por-recurso.md)). Com `"actions"`, o mesmo vale para os nomes de rota declarados com `.action(..)` ([ADR 0386](decisoes/0386-escopos-por-action.md)). Um token desconhecido, vencido, apagado ou criado antes da última troca de senha é `401` com `WWW-Authenticate: Bearer`;
> - `tests/api_tokens.rs`.
>
> Depois disso, o `rors g api` gera as actions com login aceitando o token, com e sem dono, e um teste com um token de verdade; APIs geradas antes continuam só com a sessão. Também pela ferramenta MCP `generate` (`kind: "api_tokens"`). O limite de requisições por token é uma regra com `key = ["token"]` em `[[security.rate_limit.rules]]` ([ADR 0151](decisoes/0151-rate-limit-por-token.md)). Cada token tem o escopo `read` (padrão) ou `write` ([ADR 0189](decisoes/0189-escopos-dos-tokens-de-api.md)); e pode ficar restrito a recursos com `"resources"` ([ADR 0208](decisoes/0208-escopos-por-recurso.md)) e a actions com `"actions": ["api.v1.products.index"]`, que só passam nas actions com `.action("<nome da rota>")`, gerado pelo `rors g api` ([ADR 0386](decisoes/0386-escopos-por-action.md)).

### `rors generate email-confirmation`

> **Estado ([ADR 0209](decisoes/0209-confirmacao-de-email.md)):** `rors g email-confirmation [--dry-run] [--json]`, num projeto com `rors g auth`, gera na fatia `accounts`:
> - a migration `create_email_confirmations`, com os links pendentes (`email_confirmations`: dono com `ON DELETE CASCADE`, o endereço do pedido, SHA-256 do token e vencimento) e a confirmação de cada conta (`confirmed_emails`, uma por conta, com o endereço confirmado);
> - `accounts/email_confirmation.rs` com `POST /email/confirmation` (com login: `202` e o job `accounts.SendEmailConfirmation`, que envia o link `{app.url}/email/confirmation/edit#token=…`, válido por 24 horas, até 3 por conta), `PUT /email/confirmation` (`{"token"}`, sem login: confirma e consome o token), `GET /email/confirmation` (`{"email", "confirmed"}`) e `confirmed_user(&ctx, &session)`, que é `403` enquanto o e-mail atual não estiver confirmado;
> - os templates do e-mail em `accounts/templates/email_confirmation.txt` e `.html`, os limites `5/min` (`POST`) e `10/min` (`PUT`) por IP em `config/default.toml` e `tests/email_confirmation.rs`;
> - com as páginas do `auth`, a página `accounts/ConfirmEmail` (`GET /email/confirmation/edit`).
>
> A confirmação é do endereço: se o e-mail da conta mudar, ela deixa de valer, e um link do endereço antigo não confirma o novo. O gerador avisa como enviar o link no cadastro e como exigir a confirmação numa action. Também pela ferramenta MCP `generate` (`kind: "email_confirmation"`).

### `rors generate magic-link`

> **Estado ([ADR 0367](decisoes/0367-login-por-link.md)):** `rors g magic-link [--dry-run] [--json]`, num projeto com `rors g auth`, gera na fatia `accounts` o login por link enviado ao e-mail:
> - a migration `create_magic_links`, com os links (`magic_links`: dono com `ON DELETE CASCADE`, o endereço do pedido, SHA-256 do token, a versão da senha no pedido e vencimento) e o endereço já provado de cada conta (`magic_link_emails`);
> - `accounts/magic_link.rs` com `POST /magic_link` (`{"email"}`, sem login: `202` para qualquer e-mail válido, sem revelar quais têm conta, e o job `accounts.SendMagicLink`, que envia `{app.url}/magic_link/edit#token=…`, válido por 15 minutos, até 3 por conta) `POST /magic_link/preview` (`{"token"}`: o e-mail mascarado da conta, sem consumir o token) e `PUT /magic_link` (`{"token"}`: consome o token, invalida os outros links da conta e faz login, trocando o token da sessão). O primeiro login por link de um endereço troca a senha por uma que ninguém conhece e encerra as outras sessões da conta, contra quem a criou antes com o e-mail de outra pessoa; trocar a senha invalida os links pendentes;
> - os templates do e-mail em `accounts/templates/magic_link.txt` e `.html`, os limites `5/min` (`POST`) e `10/min` (`PUT` e prévia) por IP em `config/default.toml` e `tests/magic_link.rs`;
> - com as páginas do `auth`, a página `accounts/MagicLink` (`GET /magic_link/edit`), que pede o link e, com o token no fragmento, mostra a conta mascarada e entra com um clique.
>
> O link só vale enquanto o e-mail e a senha da conta forem os do pedido. O gerador avisa que a conta passa a ser tão segura quanto a caixa de e-mail. Também pela ferramenta MCP `generate` (`kind: "magic_link"`).

### `rors generate rbac`

> **Estado ([ADR 0380](decisoes/0380-generate-rbac.md)):** `rors g rbac [--dry-run] [--json]`, num projeto com `rors g auth`, gera na fatia `accounts` os papéis e as permissões:
> - a migration `create_rbac`, com `roles` (nome único), `role_permissions` (a chave da permissão de cada papel, única por papel) e `user_roles` (os papéis de cada conta, sem repetir), com `ON DELETE CASCADE` a partir da conta e do papel;
> - `accounts/rbac.rs` com o enum `Perm` (`#[derive(Permission)]`, [ADR 0379](decisoes/0379-permissoes-do-rbac.md)), começando por `#[perm("roles.manage")] RolesManage`, os Records `Role`, `RolePermission` e `UserRole`, `create_role(nome, &[Perm], &mut tx)`, `set_role_permissions(papel, &[Perm], &mut tx)` (troca o conjunto do papel; [ADR 0382](decisoes/0382-permissoes-de-um-papel.md)), `assign_role(conta, papel, exec)`, `revoke_role(conta, papel, exec)` ([ADR 0381](decisoes/0381-revogacao-de-papel-sem-cache.md), devolve `false` se a conta não tinha o papel) e `permissions_of(conta, &db)`, que lê o conjunto `Permissions<Perm>` numa consulta só e sem cache: um papel tirado deixa de valer na próxima requisição;
> - `GET /permissions`, com login, que lista as chaves das permissões da conta logada, para a interface esconder o que ela não pode fazer;
> - `tests/rbac.rs`.
>
> Na action: `authorize!(permissions_of(user.id, &ctx.db()).await?.require(Perm::OrdersRefund))?;`. Não há tela para os papéis: o gerador avisa para criá-los num seed ou numa action protegida por `Perm::RolesManage`. Também pela ferramenta MCP `generate` (`kind: "rbac"`).

### `rors generate tenant`

> **Estado ([ADR 0404](decisoes/0404-generate-tenant.md)):** `rors g tenant [--dry-run] [--json]`, num projeto com `rors g auth`, gera na fatia `accounts` as organizações como tenant ([multi-tenant por linha](04-camada-de-dados.md)):
> - a migration `create_organizations`, com `organizations` (`name` e `slug` único, até 63 caracteres) e `memberships` (as organizações de cada conta, sem repetir, com `ON DELETE CASCADE` a partir das duas) e, quando a fila não tem, a coluna do tenant em `rors_jobs` (`add_job_tenant`);
> - `accounts/organizations.rs` com os Records `Organization` e `Membership`, `create_organization(nome, slug, dono, &mut tx)` (o dono entra como membro; slug fora do formato de subdomínio, ou repetido, é `422`), `add_member`, `remove_member` e o resolvedor `OrganizationTenant`, ligado com `.tenant::<features::accounts::OrganizationTenant>()` no `App::builder()`;
> - `GET /organization`, com login, que devolve a organização da requisição;
> - `tests/organizations.rs`.
>
> O resolvedor lê o subdomínio com `rors::tenant_subdomain` ([ADR 0403](decisoes/0403-tenant-pelo-subdominio.md)). Sem subdomínio ou sem login, a requisição não tem tenant. Com login, só um membro entra; o subdomínio desconhecido e a organização de outra pessoa recebem o mesmo `404`. Marque os Records de cada organização com `#[record(tenant = "organization_id")]`, ou gere-os com `rors g model .. --tenant` ([ADR 0405](decisoes/0405-model-com-tenant.md)). O módulo exporta também `NewOrganization`. O gerador recusa, sem mudar nada, um app que já liga um `.tenant::<..>()`. Também pela ferramenta MCP `generate` (`kind: "tenant"`).

### `rors generate mailer accounts boas_vindas`

> **Estado (M5.12, [ADR 0049](decisoes/0049-generate-mailer.md)):** `rors g mailer <fatia> <email>… [--dry-run] [--json]` gera, numa fatia que já existe, para cada e-mail (snake_case, até 20 por chamada):
> - em `src/features/<fatia>/mailers.rs` (criado ou acrescentado), o struct `<Email>Mail` com `#[derive(MailTemplate)]`, um campo `name` de exemplo, o assunto em `SUBJECT` e `to_mail(to)`, que devolve o `Mail` pronto para `deliver_later` ou `ctx.mailer().deliver(..)`;
> - os templates `templates/<email>.txt` e `templates/<email>.html` ([ADR 0048](decisoes/0048-templates-de-email.md));
> - um teste no próprio `mailers.rs` que renderiza os dois corpos e confere o escape do HTML;
> - `preview_<email>()` com `#[rors::mailer::mail_preview]`, que monta o e-mail com dados fictícios para o painel `/_rors/mail` ([ADR 0145](decisoes/0145-previews-de-email.md));
> - `pub mod mailers;` no `mod.rs` da fatia.
>
> Um e-mail ou template que já existe faz o gerador recusar tudo, sem gravar nada. Sem `.mailer()` no `src/lib.rs`, o gerador avisa. Também pela ferramenta MCP `generate` (`kind: "mailer"`, com `slice` e `name`). Com I18n no app (`.i18n(` no `src/lib.rs` e idiomas em `config/locales/`), o assunto vem de `t!(locale, "<fatia>-mail-<email>-subject")` em vez de `SUBJECT`. A chave entra em `config/locales/<idioma>/mailers.ftl` de cada idioma; nos que não são o padrão, com o comentário `# Traduza`. `to_mail` recebe o `Locale`, e o teste e o preview usam o idioma padrão ([ADR 0146](decisoes/0146-assunto-de-email-traduzido.md)).

```bash
rors g mailer accounts boas_vindas pedido_enviado
```

```rust
// numa action ou job da aplicação com I18n (sem I18n: `.to_mail(&user.email)`)
let locale = ctx.i18n().locale(&user.locale);
BoasVindasMail { name: user.name.clone() }.to_mail(&locale, &user.email)?.deliver_later(&mut tx).await?;
```

### `rors generate job orders SendInvoice`

> **Estado (M5.13, [ADR 0050](decisoes/0050-generate-job.md)):** `rors g job <fatia> <Nome> [--queue fila] [--cron "expr"] [--dry-run] [--json]` gera, numa fatia que já existe de um projeto com banco:
> - em `src/features/<fatia>/jobs.rs` (criado ou acrescentado), o struct com `#[derive(Job)]`, `Serialize` e `Deserialize` e um `Perform` vazio para escrever o trabalho. O job comum tem um campo `id: i64` de exemplo. Com `--cron`, ele não tem campos, deriva `Default` e é agendado (`#[job(cron = "…")]`, em UTC);
> - `tests/job_<nome>.rs`, que enfileira o job e exige que o `perform_jobs` o execute sem erro;
> - `pub mod jobs;` no `mod.rs` da fatia;
> - se faltarem, a migration `create_rors_jobs` (fila, unicidade e agendador) e `.jobs()` no `src/lib.rs`.
>
> O nome, a fila e o cron são conferidos antes de gravar. Um job ou teste com o mesmo nome faz o gerador recusar tudo. Também pela ferramenta MCP `generate` (`kind: "job"`, com `slice`, `name`, `queue` e `cron`).

```bash
rors g job orders SendInvoice
rors g job reports Nightly --cron "30 3 * * *" --queue reports
rors db migrate
```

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

> **Estado (M6.15, [ADR 0051](decisoes/0051-rors-server-com-reinicio.md)):** `rors server [--port N] [--env E]` compila o projeto, escuta em `server.host`:`server.port` (ou `--port`) e repassa as conexões para a aplicação, que roda numa porta local. Ao salvar algo em `src/`, `config/`, `db/migrations/`, `db/schema.rs`, `build.rs` ou `Cargo.toml`, ele roda o `cargo build`:
> - se compilar, troca a aplicação, com desligamento gracioso, sem fechar a porta. Conexões feitas durante a troca esperam a versão nova;
> - se não compilar, a versão anterior continua no ar;
> - se a aplicação parar sozinha, as conexões recebem `503` até o próximo salvamento.
>
> A aplicação mostra a própria porta interna no log (`▸ app http://127.0.0.1:<porta>`). Use a porta do `rors server`. Ela vê `127.0.0.1` como IP de todo cliente. `--no-watch` só roda `cargo run -- serve`. Hot-patch, Vite e as outras opções acima são planejados.
>
> **Estado ([ADR 0114](decisoes/0114-rors-server-no-worker.md)):** o worker de jobs roda no processo da aplicação quando `jobs.worker_in_server = true`, que o `rors g job` grava no `config/development.toml`. `rors server --no-worker` o desliga nesta execução, também com `--no-watch`: a aplicação recebe `RORS__JOBS__WORKER_IN_SERVER=false`, que vence a configuração. Os jobs ficam na fila para um `<app> worker` à parte.
>
> Saída de uma sessão (salvar, um erro de compilação, a correção):
>
> ```text
>   ▸ compilando loja…
>   ▸ app      http://127.0.0.1:38911  (recompila ao salvar; a porta fica aberta nos reinícios)
>   ✎ src/lib.rs → recompilando
>   ✔ reiniciado em 0.7s
>   ✎ src/lib.rs → recompilando
>   ✗ a compilação falhou; a versão anterior continua no ar
>   ✎ src/lib.rs → recompilando
>   ✔ reiniciado em 0.7s
> ```

### `rors test`

> **Estado (M6.16, [ADR 0052](decisoes/0052-rors-test.md)):** `rors test [filtro] [--slice <fatia>] [--watch] [--no-web] [--json] [--impact[=ref]]`.
> - Sem `--slice`, roda o `cargo test [filtro]` e, se o `web/package.json` tiver o script `test`, o `npm test`.
> - Com `--slice`, roda os testes unitários de `features::<fatia>::` e os arquivos `tests/<fatia>.rs` e `tests/<fatia>_*.rs`.
> - `--watch` roda de novo a cada mudança em `src/`, `tests/` e `config/`.
> - `--json` devolve as etapas com status, tempo e o fim da saída das que falharam. O código de saída é `1` se alguma falhar.
> - Com `RORS__DATABASE__URL` no ambiente, o `rors test` avisa antes de rodar, e a etapa `test` do `rors verify` vira `warning` (ou `failed`, com o aviso). A variável vale em todos os ambientes, então os testes trocam o banco isolado de `config/test.toml` pelo dela ([ADR 0066](decisoes/0066-e-commerce-de-referencia.md), lacuna 5).
> - `--impact[=ref]` roda só os testes afetados pelo que mudou desde `ref` (`HEAD` por padrão), pelas regras do [`rors impact`](#rors-impact) ([ADR 0083](decisoes/0083-rors-impact.md)): os unitários e de integração das fatias afetadas, os testes de integração alterados e o `npm test` se `web/` mudou; um arquivo compartilhado roda tudo.
>
> - Com `src/features`, a etapa `boundaries` confere as fronteiras entre fatias sem compilar, como o [`rors check boundaries`](#rors-check-boundaries), depois dos testes. Violação segue `architecture.enforce_boundaries`: falha com `true`, aviso com `false` e, sem a chave, aviso localmente e falha no CI (`CI` definida). O `rors new` grava `true`. O `test_run` do MCP traz a mesma etapa; a etapa `test` do `rors verify` não, porque o `verify` tem a própria etapa `boundaries`.
>
> Policies e `--mem-profile` são planejados.

```text
$ rors test --slice accounts
  ▸ unit (cargo test --lib features::accounts::)
  ✔ unit em 0.1s
  ▸ integration (cargo test --test accounts)
test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.06s
  ✔ integration em 0.2s
```

### `rors build`

> **Estado (M6.4, [ADR 0031](decisoes/0031-rors-build.md)):** existe `rors build [--skip-verify] [--docker] [--no-sbom] [--target <plataforma>] [--json]`. As etapas param na primeira falha:
> 1. `rors verify`, pulado com `--skip-verify`;
> 2. `npm run build` em `web/`, se o projeto tem frontend (exige `node_modules`), seguido da etapa `budget` quando o `rors.toml` tem `[frontend.budget] page_js` ou `page_css`: uma página cujo JavaScript ou CSS passa do orçamento falha o build com `RORS-VIEW-006`, com o total e os maiores arquivos ([ADRs 0354](decisoes/0354-orcamento-de-javascript-por-pagina.md) e [0355](decisoes/0355-orcamento-de-css-por-pagina.md));
> 3. `cargo build --release --bin <app>`, com `--locked` quando há `Cargo.lock`, com o commit em `RORS_BUILD_COMMIT`, que o `/metrics` publica no `rors_build_info` ([ADR 0247](decisoes/0247-commit-no-binario.md)), e `RORS_BUILD_DIRTY=1` com mudanças não commitadas, que vira `dirty="true"` ([ADR 0299](decisoes/0299-build-com-mudancas-nas-metricas.md)) e `"dirty": true` nos logs `json` ([ADR 0303](decisoes/0303-build-com-mudancas-nos-logs.md)), e, com `--target x86_64-unknown-linux-musl` (ou outra plataforma instalada pelo `rustup target add`), para essa plataforma: o binário vem de `target/<plataforma>/release/`, o SBOM e o CBOM são os dela e o manifest ganha `target` ([ADR 0238](decisoes/0238-rors-build-target.md)). `--target` com `--docker` é recusado, porque o `Dockerfile` compila dentro da imagem;
> 4. o pacote em `<target>/rors/<app>/`: o binário, `rors.toml`, os `config/*.toml`, `public/build`, o SBOM `sbom.cdx.json`, o CBOM `cbom.cdx.json` e o `build-manifest.json` (app, versão, versão do RoRs, commit, `dirty`, data e o SHA-256 e o tamanho de cada arquivo). O pacote anterior é trocado inteiro, sem sobras;
> 5. com `--docker`, `docker build -t <app>:<versão> --build-arg RORS_BUILD_COMMIT=<sha> .` a partir do `Dockerfile` (seção 7.5); o `--build-arg` só vai num repositório git, e o `Dockerfile` gerado o declara como `ARG` do estágio `builder` ([ADR 0248](decisoes/0248-commit-na-imagem-docker.md)). A imagem recebe os rótulos OCI `org.opencontainers.image.title`, `.version` e, num repositório git, `.revision`, passados por `--label`, que valem também para um `Dockerfile` antigo ([ADR 0249](decisoes/0249-rotulos-oci-na-imagem.md)).
>
> Antes das etapas, o build avisa sobre cada proteção desligada em `[security.allow_insecure]` que vale fora de `development` e `test` (no `rors.toml` e nos `config/*.toml`, menos `development.toml` e `test.toml`), com o motivo escrito no arquivo; no `--json`, a lista vem em `insecure` (docs/17 §17.6). O aviso não impede o build: a aplicação já registra o mesmo aviso no boot.
>
> O SBOM é um CycloneDX 1.6 com as crates que o `cargo build` compila, segundo o `cargo tree --edges normal,build`, sem as de desenvolvimento ([ADR 0234](decisoes/0234-sbom-no-rors-build.md)). Cada crate traz licença e, se vem do crates.io, `purl` e o SHA-256 do `Cargo.lock`; o documento traz também o grafo de dependências. URLs de git e caminhos locais não entram. O `cbom.cdx.json` é o CBOM do `rors crypto inventory` restrito a essas mesmas crates ([ADR 0235](decisoes/0235-cbom-no-rors-build.md)): num projeto SQLite, sem o MD5 e o SHA-1 do driver PostgreSQL que o `Cargo.lock` traz. `--no-sbom` desliga os dois.
>
> Chaves (`config/credentials/`) e os locales, que vão embutidos no binário, ficam fora do pacote, e links simbólicos não são seguidos. O `db lint` entra pela etapa `migrations` do `verify` ([ADR 0043](decisoes/0043-lint-de-migrations.md)). Como o build começa pelo `verify`, o pipeline já roda o `rors check authz`, o `boundaries`, o `i18n` e o `security` ([ADR 0192](decisoes/0192-etapa-security-no-verify.md)) sem compilar. Musl e multi-arch na imagem Docker, o `rors check sql` no pipeline (precisa de um banco) e assets embutidos no binário são planejados.
>
> ```text
> $ rors build
>   ▸ fmt       ✔ 0.1s
>   ▸ clippy    ✔ 24.9s
>   ▸ test      ✔ 25.1s
>   ▸ config    ✔ 0.2s
>   ▸ authz     ✔ 0.2s
>   ▸ contracts ✔ 0.2s
>   ▸ web       ✔ 0.3s
>   ▸ memory    ✔
>   ▸ frontend  ✔ 0.7s
>   ▸ cargo     ✔ 89.7s
>   ▸ bundle    ✔ 0.6s 10 arquivo(s) em target/rors/vitrine
>
>   ✔ build pronto: target/rors/vitrine
>     Rodar: cd target/rors/vitrine && RORS_ENV=production RORS__DATABASE__URL=… ./vitrine
> ```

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
rors deploy production --target ssh|docker|fly|k8s   # planejado
rors deploy k8s --eject kustomize [--image ghcr.io/org/app:1.4.2|ghcr.io/org/app@sha256:…] [--host loja.exemplo.com.br [--gateway infra/publico[:https]]] [--keda] [--external-secrets vault-producao] [--worker critico=critical] [--rps 50] [--rollouts [--canary-steps 10:5m,25:10m,50:manual]] [--prometheus http://prometheus.monitoring:9090] [--web-replicas 3-20] [--worker-replicas 2-30] [--worker-replicas critico:1-5] [--web-resources cpu=250m,memory=256Mi,memory-limit=1Gi] [--worker-resources memory-limit=1Gi] [--worker-resources critico:cpu=1,memory=1Gi] [--migrate-resources cpu=1,memory=2Gi,memory-limit=4Gi] [--migrate-timeout 30m]  # ADRs 0224, 0225, 0227 a 0229, 0232, 0236, 0237, 0300 a 0302, 0306, 0311, 0312, 0314, 0315 e 0338
rors deploy coolify --eject compose [--image ghcr.io/org/app:1.4.2] [--with-postgres] [--with-mailpit] [--with-seaweedfs] [--dry-run] [--json]   # ADR 0467, 0470, 0474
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
| `coolify` | `rors deploy coolify --eject compose` grava `deploy/coolify/docker-compose.yml` com `migrate`, `web` (com o `healthcheck` pelo `<app> health`) e, com `.jobs()`, `worker`; com `--with-postgres`, também o PostgreSQL, com as credenciais geradas pelo Coolify. Com `.mailer()`, o SMTP que `production` exige; com `--with-mailpit`, um Mailpit com a interface protegida por senha. Com `--with-seaweedfs` e `.storage()`, um SeaweedFS com os arquivos num bucket privado, criado por um serviço que termina ([ADR 0467](decisoes/0467-deploy-coolify.md), [ADR 0470](decisoes/0470-email-no-compose-do-coolify.md), [ADR 0474](decisoes/0474-seaweedfs-no-compose-do-coolify.md), docs/11 §Coolify) |
| `fly` | Gera o `fly.toml` e faz o deploy com processos por papel |
| `k8s` | `rors deploy k8s --eject kustomize` grava em `deploy/k8s/` os Deployments `web` e `worker`, o Job de migração (em `deploy/k8s/migrate/`), Service, HPA, PDB, NetworkPolicy e, com `--host`, o Ingress com TLS ([ADR 0224](decisoes/0224-deploy-k8s-kustomize.md)) ou, com `--gateway`, um `HTTPRoute` do Gateway API ([ADR 0228](decisoes/0228-gateway-api.md)), preso a um listener com `--gateway infra/publico:https` ([ADR 0323](decisoes/0323-listener-do-gateway.md)); `--external-secrets` cria os Secrets pelo External Secrets Operator ([ADR 0229](decisoes/0229-external-secrets.md)); `--keda` escala o worker pela fila ([ADR 0225](decisoes/0225-keda-no-worker.md)); `--worker <nome>=<filas>` cria um worker por grupo de filas ([ADR 0232](decisoes/0232-grupos-de-worker-no-k8s.md)); `--rps <alvo> --prometheus <url>` troca o HPA do web por um `ScaledObject` do KEDA com CPU e requisições por segundo, lidas do Prometheus ([ADR 0236](decisoes/0236-escala-do-web-por-rps.md)); `--rollouts --prometheus <url>` troca o Deployment do web por um `Rollout` do Argo Rollouts em canary (20%, 50%, 100%), abortado se um SLO de `config/slo.toml` estourar ([ADR 0237](decisoes/0237-canary-com-argo-rollouts.md)); o Helm e aplicar no cluster são planejados |

### Outros comandos úteis

```bash
rors routes -g products                  # filtra rotas
rors contracts [--check] [--allow-breaking]  # contracts.ts, routes.ts e, com `.i18n(..)`, i18n.ts em web/src/generated (ADRs 0016 e 0047); com actions em /api, openapi.json e api-client.ts (ADRs 0075 e 0196); recusa quebra de compatibilidade no openapi.json sem --allow-breaking (ADR 0181)
rors explain action products.create      # rota, acesso e pilha de middleware efetiva (M3.4; o código expandido é planejado)
rors explain model Product               # colunas, associações, schema e SQL das operações (M3.4)
rors check authz [--json]                # actions de comando sem `authorize!(..)?;` nem `skip_authz` (RORS-SEC-020; ADR 0025)
rors check boundaries [--json]           # regras de fronteira entre fatias (M3.5; ADR 0055)
rors check sql [--json] [--env <amb>]    # prepara cada `sql!` no banco, sem executar (RORS-SQL-008; ADR 0068)
rors check tenant [--json]               # Records com tenant e o resolvedor da requisição (aviso RORS-DB-046; ADRs 0391 e 0402)
rors check i18n [--json]                 # traduções que faltam (RORS-I18N-006) e chaves sem uso (aviso); ADR 0078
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

## 7.5 Disponível hoje (M3.3)

Os comandos acima são o plano. Esta seção registra o que a CLI faz hoje em banco, dados, IA e jobs. As decisões estão nas ADRs [0007](decisoes/0007-geradores-de-dados.md) (geradores), [0008](decisoes/0008-schema-e-sql-verificado.md) (`db/schema.rs`), [0009](decisoes/0009-servidor-mcp-do-projeto.md) (`rors mcp`) [0010](decisoes/0010-skills-essenciais.md) (skills) e [0011](decisoes/0011-memoria-versionada.md) (memória) e [0022](decisoes/0022-jobs-no-banco.md) (jobs).

### `rors new` com banco

| Opção | Banco de desenvolvimento | Testes |
|-------|-------------------------|--------|
| (padrão) `--db sqlite` | `sqlite://db/development.sqlite3` (fora do git) | `sqlite::memory:`, um banco isolado por `TestApp` |
| `--db postgres` | `postgres://localhost/<app>_development` (crie com `createdb`; usuário e senha por `PGUSER` e `PGPASSWORD` ou `~/.pgpass`, que não chegam aos testes) | SQLite em memória; a feature `sqlite` entra só em `[dev-dependencies]` |
| `--db none` | sem banco, como antes do M2.5 | sem banco |

Em produção, a URL vem de `RORS__DATABASE__URL`, e sem ela o boot falha (`RORS-DB-001`). Defina também `RORS_ENV=production`: sem ele, o app roda em `development`.

### Geradores de dados

| Comando | Gera |
|---------|------|
| `rors g migration <NomeEmCamel> [campos…]` | uma migration em `db/migrations/`, registrada no `mod.rs` |
| `rors g model <Record> [campos…] [--in <fatia>] [--tenant]` | migration `create_<tabela>`, Record, changeset `<Record>Form` e teste de persistência em `tests/<tabela>.rs`; com `--tenant`, o Record de uma organização (ADR 0405) |
| `rors g resource <Record> [campos…] [--in <fatia>] [--tenant]` | o mesmo do `model`, mais as cinco actions JSON (`index`, `show`, `create`, `update`, `delete`) e o teste HTTP; com `--tenant`, as actions de uma organização, com login e subdomínio (ADR 0411) |
| `rors g api <Record> [--version v1]` | para um Record existente: `api/<versão>/<tabela>.rs` na fatia dele, com o `<Record>Resource` e as cinco actions em `/api/<versão>/<tabela>`, a policy da fatia e o teste HTTP ([ADR 0044](decisoes/0044-generate-api.md)) |
| `rors g scaffold <Record> [campos…] [--in <fatia>] [--owner]` | só no preset `fullstack`: o mesmo do `resource`, mas com as 7 actions REST (as páginas `index`, `new`, `show` e `edit` pelo Bridge; `create`, `update` por `PATCH` e `delete` em JSON), as páginas em `web/src/pages/<tabela>/`, o formulário `web/src/components/<tabela>/<Record>Form.tsx`, a policy `manage_<record>` em `policies.rs` e o teste HTTP ([ADR 0042](decisoes/0042-generate-scaffold.md)); o `create`, o `update` e o `delete` gravam o flash ("Registro criado.", "Registro atualizado.", "Registro apagado.") que o `AppLayout` mostra na página seguinte ([ADR 0263](decisoes/0263-flash-no-scaffold.md)); o link da lista entra no menu de `web/src/layouts/nav.ts`, acima da marca `// rors:nav`, que o `AppLayout` mostra; sem a marca, o scaffold não mexe no menu ([ADR 0316](decisoes/0316-menu-de-navegacao-do-scaffold.md)) |

Todos aceitam `--dry-run` (lista os arquivos sem escrever) e `--json`. Sem `--in`, a fatia é a tabela (`OrderItem` → `order_items`). Um conflito (arquivo, Record, rota, função ou migration que já existe) é recusado antes de escrever o primeiro arquivo.

As actions do `resource` são **públicas**. A CLI avisa a cada `resource`: antes de expô-las, exija login e chame `authorize!` nas que alteram dados (`rors check authz` lista as que faltam).

No `scaffold`, as leituras também são públicas, mas as escritas passam pela policy gerada. Ela libera só num build de depuração rodando em `development` ou `test`, para o CRUD funcionar no `rors server`. Em qualquer outro ambiente e em todo build `--release` ela responde `403` (`RORS-SEC-021`), mesmo sem `RORS_ENV`. Enquanto o motivo `<record>_policy_not_written` estiver no `policies.rs`, o `rors verify` avisa na etapa `authz`. Num projeto com `rors g auth`, o `scaffold` e o `api` geram as escritas com login: a action chama `current_user` (`401` sem login), a policy é `manage_<record>(ctx, user)` e os testes escrevem com um cliente logado. Se a policy já existir, a assinatura dela decide. Depois do scaffold, rode `rors db migrate` e `rors contracts`.

Com `--owner` (exige `rors g auth`), cada registro é do usuário logado ([ADR 0071](decisoes/0071-scaffold-com-dono.md)): o Record ganha `user:references`, o corpo das escritas é o `<Record>Input`, sem o dono (um `user_id` no corpo é `422`), e a action grava o dono a partir da sessão. A lista mostra só os registros do usuário, e a policy `manage_<record>(user, registro)` já vem escrita, comparando o dono. A lista e as leituras por id passam pelo escopo `<Record>Policy` do mesmo `policies.rs`: para outro usuário, detalhe, edição, alteração e remoção respondem `404`, como um id que não existe ([ADR 0377](decisoes/0377-scaffold-com-dono-le-pelo-escopo.md)). Uma referência a outro Record com dono (`note:references` com `Note` também `--owner`) só aceita um registro do próprio usuário: a action lê o alvo pelo escopo dele, e o de outro usuário responde `404` ([ADR 0378](decisoes/0378-referencia-com-dono-pelo-escopo.md)); o alvo precisa estar na mesma fatia (`--in`). O `rors g api` desse Record gera a API com as mesmas regras: tudo exige login, a lista só traz os do usuário, e o corpo é o mesmo `<Record>Input`.

**Campos:** `nome:tipo[:null|uniq|index|default=<valor>]` (e `string:<limite>`), com os tipos `string`, `text`, `integer`, `bigint`, `float`, `boolean`, `date`, `datetime` (ou `timestamp`), `binary`, `json`, `uuid`, `references` e `enum{a,b}`. `uuid` gera um campo `rors::record::Uuid` (`UUID` no PostgreSQL, 16 bytes no SQLite, [ADR 0417](decisoes/0417-uuid-como-campo-de-record.md)): os testes gerados mandam um UUID fixo, a factory usa `Uuid::now_v7()` e o `scaffold` mostra um campo de texto de 36 caracteres ([ADR 0418](decisoes/0418-tipo-uuid-nos-geradores.md)). `json` gera um campo `rors::record::Json<serde_json::Value>` (`JSONB` no PostgreSQL, `TEXT` no SQLite) e não vale no `scaffold`, que não tem formulário para ele ([ADR 0365](decisoes/0365-tipo-json-nos-geradores.md)). `category:references` cria `category_id`, a chave estrangeira e o índice, e liga ao Record `Category`, que já precisa existir em `src/features/*/records.rs`. Nomes que parecem segredo (`password`, `api_token`…) são recusados, porque o Record gerado devolve todos os campos em JSON.

**Valor padrão:** `default=<valor>` vale para `string`, `text`, `integer`, `bigint`, `float` e `boolean` e vira `.default(<literal>)` na migration (`stock:integer:default=0`, `status:string:default=rascunho`). O valor é conferido contra o tipo: inteiro dentro da faixa, `float` finito, `boolean` só `true` ou `false`, texto com até 255 caracteres e sem caracteres de controle. O padrão vale só no banco: o Record e o changeset gerados continuam exigindo o campo nas requisições.

**Limite de texto:** `name:string:120` vira `t.string("name").limit(120)` (`VARCHAR(120)` no PostgreSQL; o SQLite não confere tamanho), `length(max = 120)` no changeset e `maxLength={120}` no formulário do scaffold; sem limite, 255. Vale só para `string`, de 1 a 10.485.760 (acima, use `text`). Os valores de exemplo dos testes e das factories cabem no limite (`uf:string:2` recebe `n.to_string()` na factory).

**Enum:** `'state:enum{open,in_review,closed}'` (entre aspas: sem elas, o shell expande as chaves) gera em `records.rs` o `enum TicketState` (`<Record><Campo>`) com `#[derive(DbEnum)]`, gravado como texto numa coluna `string` ([ADR 0076](decisoes/0076-enums-gravados-como-texto.md)). Os valores são snake_case, de 1 a 64; `default=` precisa ser um deles. A factory usa a primeira variante e o formulário do scaffold, um `<select>`. Numa migration de colunas (`AddStateToTickets`), o enum ainda não é gerado.

**Nomes de migration:**

| Nome | Corpo |
|------|-------|
| `CreateProducts campos…` | `create_table` com os campos e `timestamps` |
| `AddSkuToProducts sku:string:null` | `alter_table`; todo campo precisa de `:null` ou de `default=<valor>` (as linhas que já existem precisam de um valor); `uniq` vira `add_unique_index`. O Record da tabela (`#[record(table = "products")]` em `src/features/*/records.rs`) ganha os campos novos antes de `created_at`; referências, campos que já existem e o changeset ficam para quem gerou, com aviso |
| `RemoveSkuFromProducts sku` | `drop_column` (irreversível) |
| `AddIndexToProducts name slug:uniq` | `add_index`, ou `add_unique_index` com algum `:uniq` |
| outro | migration vazia, com um comentário que indica a DSL |

Depois de gerar, aplique com `rors db migrate`. Exemplo real:

```text
$ rors g model Category name:string:uniq --in catalog
  create  db/migrations/m20261206020723_create_categories.rs
  update  db/migrations/mod.rs
  create  src/features/catalog/records.rs
  create  src/features/catalog/mod.rs
  update  src/features/mod.rs
  create  tests/categories.rs

  ✔ Próximo passo: rors db migrate
$ rors g resource Review body:text rating:integer product:references:null
  create  db/migrations/m20261206020725_create_reviews.rs
  update  db/migrations/mod.rs
  create  src/features/reviews/records.rs
  create  src/features/reviews/mod.rs
  update  src/features/mod.rs
  create  src/features/reviews/actions.rs
  create  tests/reviews.rs

  ⚠ As rotas geradas são públicas, inclusive as que alteram dados: o RoRs ainda não tem autorização. Não as exponha em produção sem proteção na frente.

  ✔ Próximo passo: rors db migrate
$ rors g migration AddSkuToProducts sku:string
✗ a coluna `sku` precisa de `:null` ou de um valor padrão (`sku:…:default=<valor>`): numa tabela com linhas, o banco não tem o que gravar nas linhas existentes de uma coluna NOT NULL sem padrão
$ rors g migration AddStockToProducts stock:integer:default=0
  create  db/migrations/m20261207203134_add_stock_to_products.rs
  update  db/migrations/mod.rs

  ✔ Próximo passo: rors db migrate
```

A migration gerada:

```rust
use rors::prelude::*;

/// Colunas novas em `products`.
#[migration("20261207203134_add_stock_to_products")]
fn add_stock_to_products(m: &mut Migration) {
    m.alter_table("products", |t| {
        t.integer("stock").default(0);
    });
}
```

### Ciclo de vida do banco: `db create`, `drop`, `seed`, `setup`, `reset` e `redo`

Disponível desde o M2.8 ([ADR 0053](decisoes/0053-ciclo-de-vida-do-banco.md)). Os comandos existem no `rors db` e no binário da aplicação (`./app db setup`), com `--env` e `--json`.

| Comando | O que faz |
|---------|-----------|
| `rors db create` | Cria o banco da URL, se não existir. SQLite: a pasta e o arquivo. PostgreSQL: `CREATE DATABASE`, com um usuário com `CREATEDB` |
| `rors db drop` | Apaga o banco, se existir. Só em `development` e `test` |
| `rors db seed` | Roda a função registrada com `.seeds(seeds::run)` (`db/seeds/mod.rs`) |
| `rors db setup` | create + migrate + seed |
| `rors db reset` | drop + setup. Só em `development` e `test` |
| `rors db redo [--steps N]` | Desfaz e aplica de novo as N últimas migrations (padrão: 1) |

- **Idempotentes:** em um banco pronto, `db setup` informa "o banco já existe" e "nenhuma migration aplicada" e roda os seeds de novo. Escreva seeds que conferem se o dado já existe.
- **Proteção:** `db drop` e `db reset` só rodam em `development` ou `test`, num build de depuração e com o banco nesta máquina (SQLite, ou PostgreSQL por socket ou loopback). Nos demais casos, falham com `RORS-DB-022` antes de tocar no banco. Para recriar um banco remoto ou de um ambiente efêmero de propósito, rode uma vez com `RORS__DATABASE__ALLOW_DROP=true`. A chave gravada em arquivo é recusada.
- **Erros:** `RORS-DB-023` para banco em memória, URL PostgreSQL sem nome, falta de `CREATEDB` ou banco com conexões abertas (pare o `rors server` e o worker). `RORS-DB-024` quando a função de seeds falha.
- Sem `.seeds(..)`, o passo `seed` avisa "nenhum seed registrado" e o comando passa.

O `rors new` com banco cria `db/seeds/mod.rs` e registra `.seeds(seeds::run)` em `src/lib.rs`. Exemplo real, num projeto gerado:

```text
$ rors db setup
  banco: sqlite · sqlite://db/development.sqlite3
  ▸ banco criado
  · nenhuma migration aplicada
  ▸ seeds gravados
✔ db setup concluído
$ rors db reset
  banco: sqlite · sqlite://db/development.sqlite3
  ▸ banco apagado
  ▸ banco criado
  ▸ aplicada 20261207172504_create_products
  ▸ seeds gravados
✔ db reset concluído
```

O `--json` traz os passos em ordem:

```json
{
  "command": "setup",
  "database": "sqlite · sqlite://db/development.sqlite3",
  "schema": null,
  "steps": [
    { "created": false, "step": "create" },
    { "migrations": [], "step": "migrate" },
    { "seeded": true, "step": "seed" }
  ]
}
```

### `db/schema.rs` e `rors db schema`

`rors new` cria `db/schema.rs` vazio e o declara como módulo em `src/lib.rs`. Depois disso, `rors db migrate` e `rors db rollback` no ambiente `development` regeneram o arquivo a partir do banco (`▸ db/schema.rs atualizado`), e o `sql!` o lê na compilação ([docs/04](04-camada-de-dados.md#45-nível-3-sql-flexibilidade-do-sqlx)).

| Comando | Faz |
|---------|-----|
| `rors db schema` | regenera `db/schema.rs` a partir do banco de desenvolvimento |
| `rors db schema --check` | só confere: sai com `1` e `RORS-DB-019` se o arquivo divergir do banco (CI, depois de `db migrate`) |
| `--json` | `{"command": "schema", "database": "…", "path": "db/schema.rs", "status": "written\|unchanged\|up_to_date\|error", "error": null}` |

- `db migrate --json` e `db rollback --json` ganham o campo `schema`: `"db/schema.rs"` quando o arquivo foi regravado, `null` quando não.
- A regeneração automática só acontece em `development`, com `db/migrations/` presente, e pode ser desligada com `database.dump_schema = false`. Em outro ambiente o arquivo versionado nunca é tocado. Se a gravação falhar, o comando avisa (`⚠ [RORS-DB-018]`) e termina com sucesso, porque as migrations já foram aplicadas.
- Ordem ao criar uma tabela: gere a migration, rode `rors db migrate` e só então escreva o `sql!` que a consulta. O `rors db migrate` compila o projeto, então um `sql!` que já cite a tabela nova falha antes da migração (`RORS-SQL-004`).

### `rors mcp`, `rors explain` e `rors ai`

| Comando | Faz |
|---------|-----|
| `rors mcp` | servidor MCP do projeto por stdio ([docs/14](14-ia-nativa.md#145-servidor-mcp-do-projeto-rors-mcp)); `rors new` o registra em `.mcp.json` |
| `rors mcp --profile read` | restringe o perfil configurado em `ai.permissions.default` (lida só do `rors.toml`); pedir mais do que o projeto permite falha com `RORS-AI-004` |
| `rors explain <código>` | o que um código `RORS-<ÁREA>-<NNN>` significa e como corrigir; também explica chaves de configuração |
| `rors explain <código> --json` | `{"status": "ok", "kind": "error_code", "code": "…", "summary": "…", "fix": "…", "doc": "docs/…"}`; código desconhecido sai com `1` e `RORS-AI-006` |
| `rors explain action <nome> [--json] [--env]` | rota, acesso (`authorize!`, `skip_authz` ou o aviso `RORS-SEC-020`) e a pilha de middleware montada no boot, de fora para dentro, com o efeito de cada camada nesta rota: CSRF, regras de limite e sessão ([ADR 0054](decisoes/0054-explain-action-e-model.md)). Aceita o nome da rota (`products.create`) ou o caminho do handler (`products::actions::create_product`). Compila o projeto |
| `rors explain model <Record> [--json] [--env]` | colunas e tipos Rust, associações, a tabela em `db/schema.rs` e o SQL de `find`, `all`, `count`, `create`, `update` e `delete` no dialeto do banco configurado, sem abrir conexão. Aceita o struct (`Product`) ou a tabela (`products`); alvo desconhecido sai com `1` e `RORS-AI-006` |
| `rors ai sync [--force] [--json]` | instala as skills efetivas (oficiais e de `.rors/ai/skills/`) em `.claude/skills/` e registra o que instalou em `.rors/ai/skills.lock` (versione os dois). Cópias antigas são atualizadas; arquivo editado à mão fica `skipped` (`status: "partial"` no `--json`) sem `--force` ([ADR 0010](decisoes/0010-skills-essenciais.md)) |
| `rors ai skills [--json]` | lista as skills efetivas, com a origem (`framework` ou `project`) |
| `rors ai adapters list [--json]` | lista os adaptadores de ferramentas de IA, com a origem, o caminho e se `ai.adapters` os liga ([ADR 0211](decisoes/0211-adaptadores-do-projeto.md)) |
| `rors ai adapters add <nome> [--path <arquivo>] [--json]` | liga o adaptador em `ai.adapters`; um nome novo exige `--path` e ganha a definição em `.rors/ai/adapters/<nome>.toml` (`path` e `text`, nunca sobrescrita). No `rors.toml`, troca só a linha `adapters` de `[ai]` e confere que o resto não mudou; o próximo passo é o `rors ai sync` |
| `rors ai context "<tarefa>" [--budget 30k] [--json]` | pacote mínimo de contexto para a tarefa: fatias escolhidas pelos termos, convenções, rotas, recorte do schema e dos contratos, memórias revisadas, código e skills sugeridas, dentro do orçamento ([ADR 0131](decisoes/0131-pacote-de-contexto.md)) |
| `rors ai memory check [--json]` | confere as memórias de `.rors/ai/memory/`: obsoletas (`refs` que sumiram, `RORS-AI-012`) e inválidas (`RORS-AI-013`); sai com `1` se houver alguma ([ADR 0011](decisoes/0011-memoria-versionada.md)). O `rors verify` roda a mesma conferência como etapa `memory`, com status `warning`, que não bloqueia: o status geral do `verify --json` continua `passed` ou `failed` |

Exemplo real, num projeto gerado com `rors g resource Product name:string price_cents:integer`:

```text
$ rors explain action products.create
products.create · POST /products · command
  handler  loja::features::products::actions::create_product
  código   src/features/products/actions.rs:41
  acesso   ⚠ command sem `authorize!(..)?` nem `skip_authz` (RORS-SEC-020; `check authz`)
  pilha (de fora para dentro):
     1. panel        registra a requisição no painel /_rors
     2. queries      conta as consultas da requisição; N+1 = `warn` a partir de 5 repetições
     3. metrics      mede a duração e o status em /metrics
     4. request_id   lê `x-request-id` (ou gera um UUIDv7) e devolve na resposta
     5. trace        span `request` com método, path e request id
     6. security     CSRF conferido (`Sec-Fetch-Site`/`Origin`); cabeçalhos de segurança e CSP com nonce
     7. rate_limit   regras: global (`429 RORS-SEC-005` acima do limite)
     8. timeout      `503` depois de 30s (`web.timeout`)
     9. session      sessão no cookie `__Host-rors_session` (`security.session.store = "memory"`); confere o token contra CSRF
    10. catch_panic  um pânico vira `500 RORS-WEB-PANIC` sem derrubar o processo
    11. bridge       responde a `Page` (Inertia) com o HTML ou o JSON da página
    12. action       loja::features::products::actions::create_product
$ rors explain model Product
Product · tabela `products`
  código   src/features/products/records.rs:5
  timestamps  `created_at` e `updated_at` preenchidos pelo framework
  colunas:
    id           ProductId
    name         String
    price_cents  i32
    created_at   Timestamp
    updated_at   Timestamp
  no banco (db/schema.rs):
    id -> BigInt [primary_key],
    name -> Text,
    price_cents -> BigInt,
    created_at -> Timestamp,
    updated_at -> Timestamp,
  SQL (create e update gravam as colunas do changeset; aqui, todas):
    find    SELECT "id", "name", "price_cents", "created_at", "updated_at" FROM "products" WHERE "id" = ?
    all     SELECT "id", "name", "price_cents", "created_at", "updated_at" FROM "products" ORDER BY "id"
    count   SELECT COUNT(*) AS "count" FROM "products"
    create  INSERT INTO "products" ("name", "price_cents", "created_at", "updated_at") VALUES (?, ?, ?, ?) RETURNING "id", "name", "price_cents", "created_at", "updated_at"
    update  UPDATE "products" SET "name" = ?, "price_cents" = ?, "updated_at" = ? WHERE "id" = ? RETURNING "id", "name", "price_cents", "created_at", "updated_at"
    delete  DELETE FROM "products" WHERE "id" = ?
```

Fora de um projeto, o `rors mcp` atende só a documentação, o `explain` e as skills oficiais. stdout é exclusivo do protocolo: avisos (como `RORS-AI-003`, perfil inválido) saem em stderr.

### Banco em projeto existente

Um projeto criado antes do M2.5 (ou com `--db none`) liga o banco em quatro passos, que são o que o `rors new` faz:

1. No `Cargo.toml`, a feature do banco: `rors = { version = "…", features = ["sqlite"] }` (ou `["postgres"]`, com `rors = { version = "…", features = ["sqlite"] }` em `[dev-dependencies]` para os testes).
2. Crie `db/migrations/mod.rs` com um comentário (`//! Migrations de schema.`). Os geradores exigem esse arquivo.
3. Em `src/lib.rs`, declare o módulo e ligue o banco:

   ```rust
   #[path = "../db/migrations/mod.rs"]
   mod migrations;

   /// Opcional: `SCHEMA` para testes; o `sql!` lê o arquivo mesmo sem o módulo.
   #[path = "../db/schema.rs"]
   pub mod schema;

   use rors::record::DatabaseExt as _;

   pub fn app() -> rors::AppBuilder {
       rors::App::builder()
           .root(rors::project_root!())
           .settings::<Settings>()
           .database()
   }
   ```

4. Rode `rors db schema` uma vez para criar `db/schema.rs` (antes de declarar o módulo `schema`).
5. A URL em `config/development.toml` (`[database]` com `url = "sqlite://db/development.sqlite3"`) e em `config/test.toml` (`url = "sqlite::memory:"`), e `/db/*.sqlite3*` no `.gitignore`. Não a coloque em `rors.toml`, para que produção não herde a URL de desenvolvimento.

### `rors lint`

> **Estado:** `rors lint [--json]` roda o `cargo clippy --all-targets` e a análise de fronteiras entre fatias (`RORS-ARCH-*`) e mostra cada diagnóstico com arquivo, linha e código; sai com erro se houver algum. No JSON, `diagnostics` traz até 200 itens (`source`, `code`, `level`, `message`, `file`, `line`) e `total` a contagem completa; se o projeto não compila, `build_error` traz o fim da saída. O clippy tem prazo de 20 minutos. A ferramenta MCP `lint` devolve o mesmo relatório. As demais regras do RoRs e o `prettier` do `rors fmt` são planejados.

### `rors fix`

> **Estado ([ADR 0134](decisoes/0134-rors-fix.md)):** `rors fix [--only fmt|clippy] [--json]` aplica as correções que a própria ferramenta marca como seguras para máquina: `cargo fmt --all` e as sugestões `MachineApplicable` do clippy (`cargo clippy --fix --allow-dirty --allow-staged --all-targets`). Mostra o resultado de cada correção e os `.rs` alterados, para que o diff seja revisado como qualquer outro. Sem git, o clippy recusa a correção e o comando sai com erro; o `fmt` roda mesmo assim. No JSON, `status` (`ok` ou `failed`), `steps` (`step`, `status`, `ms`, `error`), `changed` e `next`. A ferramenta MCP `fix` (perfil `develop`, argumento `only`) devolve o mesmo relatório e `protected`, os alterados em zona protegida. O `prettier` do frontend é planejado.

```text
$ rors fix
  ▸ fmt     ✔ 0.9s
  ▸ clippy  ✔ 0.8s

  alterados:
    src/extra.rs

  revise o diff dos arquivos alterados e rode `rors verify --impact`
```

### `rors impact`

> **Estado ([ADR 0083](decisoes/0083-rors-impact.md)):** `rors impact [arquivos…] [--diff [ref]] [--json]` lê o projeto sem compilar.
> - Os arquivos vêm da linha de comando ou, sem eles, do Git: o que mudou desde `ref` (`HEAD` por padrão) mais os arquivos não rastreados.
> - Um arquivo em `src/features/<fatia>` afeta a fatia e, pelo grafo do `rors check boundaries`, as fatias que a usam. `tests/<nome>.rs` afeta esse teste; `web/`, os testes do frontend; `docs/` e `*.md`, nada. Qualquer outro arquivo (`src/lib.rs`, `config/`, `db/`, `Cargo.toml`) afeta todas as fatias.
> - Para cada fatia, mostra as rotas (`#[action(..)]`) e os testes `tests/<fatia>.rs` e `tests/<fatia>_*.rs`, e termina com os comandos que rodam os testes afetados. O `--json` traz `changed`, `all`, `global`, `slices`, `tests`, `web`, `ignored` e `commands`.
>
> `rors test --impact[=ref]` roda só esses testes (`HEAD` por padrão). `rors verify --impact[=ref]` faz o mesmo na etapa `test` ([ADR 0110](decisoes/0110-verify-impact.md)), e as demais etapas continuam inteiras. Sem nenhum teste afetado, a etapa fica `skipped`. O `reason` da etapa lista os comandos que rodaram. Uma referência inválida faz a etapa falhar. A ferramenta `verify` do MCP aceita o mesmo filtro no argumento `impact`.

```text
$ rors impact src/features/catalog/mod.rs README.md
2 arquivo(s) alterado(s)
▸ fatia catalog (alterada)
    DELETE /products/{id}
    GET /products
    GET /products/{id}
    PATCH /products/{id}/stock
    POST /products
▸ fatia home (usa catalog)
    GET /
    GET /health/db
    GET /ola/{name}
    GET /painel
testes de integração: catalog
sem impacto no código: README.md
$ rors test --slice catalog
$ rors test --slice home
```

### `rors check boundaries`

Disponível desde o M3.5 ([ADR 0055](decisoes/0055-check-boundaries.md)). `rors check boundaries [--json]` lê `src/features/` com o `syn`, sem compilar, e confere as regras de fronteira do [docs/02 §2.4](02-analise-arquitetural.md#24-regras-de-fronteira-verificadas-por-rors-check-boundaries). Sai com `1` se houver violação.

| Código | Regra |
|--------|-------|
| `RORS-ARCH-001` | Outra fatia só pela API pública: o que o `mod.rs` dela expõe (`crate::features::catalog::Product`), nunca um submódulo (`catalog::records::Product`). Com `slice.toml` na outra fatia, só os nomes de `public` |
| `RORS-ARCH-002` | Com `slice.toml`, só as fatias de `depends_on` |
| `RORS-ARCH-003` | `domain.rs` (ou `domain/`) sem banco, web nem I/O: nada de `rors::record`, `rors::prelude`, `sqlx`, `tokio`, `std::fs`… |
| `RORS-ARCH-004` | `crate::infra` só na composição (`src/lib.rs`), nunca numa fatia |
| `RORS-ARCH-005` | `slice.toml` inválido |
| `RORS-ARCH-006` | Sem ciclos entre fatias |
| `RORS-ARCH-007` | `[architecture]` inválido no `rors.toml` (vale como `enforce_boundaries = true`) |

O `slice.toml` é opcional. Os geradores que criam uma fatia (`rors new`, `generate slice`, `model`, `resource`, `scaffold` e `auth`) o criam com `name` e `level` (de `architecture.default_slice_level`), deixando `depends_on` e `public` comentados ([ADR 0057](decisoes/0057-architecture-e-slice-toml-gerado.md)):

```toml
# src/features/orders/slice.toml
[slice]
name = "orders"
level = 2
depends_on = ["catalog"]
public = ["OrderId", "OrderSummary"]
```

No `rors verify`, a etapa `boundaries` segue `architecture.enforce_boundaries`, lida só do `rors.toml` ([ADR 0057](decisoes/0057-architecture-e-slice-toml-gerado.md)):

- `true` (gravado pelo `rors new`): a violação falha sempre;
- `false`: a violação é só aviso, inclusive no CI;
- sem a chave: aviso localmente e falha no CI (`CI` definida), como a `authz`.

Exemplo real, num projeto gerado com `rors g resource Product name:string` e `rors g slice orders`:

```text
$ rors check boundaries
✗ [RORS-ARCH-001] src/features/orders/mod.rs:4: a fatia `orders` usa `crate::features::products::records::Product`, que não é API pública de `products`
    como corrigir: reexporte o item em src/features/products/mod.rs (`pub use …;`) e use `crate::features::products::<Item>`
```

O `--json` traz `{"tool": "check.boundaries", "status": "passed" | "failed", "slices": [{"name", "slice_toml", "uses"}], "violations": [{"code", "file", "line", "message", "fix"}], "skipped": [...]}`.

### `rors check security`

Disponível desde o [ADR 0137](decisoes/0137-check-security.md). `rors check security [--json]` lê o projeto sem compilar e lista cada exceção de segurança com o motivo: `allow_insecure` (chaves de `[security.allow_insecure]` no `rors.toml` e em `config/*.toml`, menos os `credentials*`), `csrf_skip` (cada `[[security.csrf.skip]]`), `skip_authz` (cada `#[action(.., skip_authz = "motivo")]` em `src/` e no `src/` das crates de `[workspace] members`, com a linha, [ADR 0258](decisoes/0258-check-security-no-workspace.md)) e `allow_private_networks`. Este último é cada `[outgoing_webhooks.<nome>]` com `allow_private_networks = true` no `rors.toml` e em `config/*.toml`, menos `config/development.toml` e `config/test.toml`, onde a opção serve ao receptor local dos testes ([ADR 0430](decisoes/0430-check-security-lista-destino-aberto.md)). Um `[[security.csrf.skip]]` sem `reason` é erro `RORS-SEC-004` e o comando sai com `1`; exceções com motivo saem com `0`, para revisão no PR. O `rors verify` roda o mesmo exame na etapa `security` ([ADR 0192](decisoes/0192-etapa-security-no-verify.md)): erro é falha, também fora do CI. No `examples/hello`:

```text
$ rors check security
  ⚠ skip_authz `POST /conta/login` (src/features/account.rs:31): login
  ⚠ skip_authz `POST /conta/tema` (src/features/account.rs:38): preferência da própria sessão
  …
✔ 6 exceção(ões) de segurança, todas com motivo; revise-as no PR
```

O `--json` traz `status` (`ok` ou `error`), `exceptions` (com `kind`, `file`, `line` quando há, `subject` e `reason`) e `errors`. Pelo MCP, é a ferramenta `check` com `kind: "security"`.

### `rors crypto inventory`

Disponível desde o [ADR 0221](decisoes/0221-crypto-inventory.md). `rors crypto inventory [--json]` lê o `Cargo.lock`, sem compilar e sem rede, e lista os algoritmos e protocolos que as crates de criptografia conhecidas proveem. Cada um vem com o estado: `pós-quântico`, `vulnerável a quântico`, `simétrico`, `depreciado` ou `protocolo`. O `rustls` provê só os protocolos: o X25519MLKEM768 aparece só com o `aws-lc-rs`, o provedor que o tem.

```text
$ rors crypto inventory
  ECDH P-256                     vulnerável a quântico  ring@0.17.14
  ECDH P-384                     vulnerável a quântico  ring@0.17.14
  ECDSA P-256                    vulnerável a quântico  ring@0.17.14
  …
  MD5                            depreciado             md-5@0.11.0

  22 algoritmos e protocolos em 11 crates: 0 pós-quânticos, 7 vulneráveis a quântico, 2 depreciados
```

O inventário lista o que as dependências **podem** fazer, não o que o app usa. O `--json` é um documento CycloneDX 1.6: um componente `library` por crate (com `purl`), um `cryptographic-asset` por algoritmo ou protocolo (com `primitive` e `nistQuantumSecurityLevel` quando há valor consensual) e `dependencies[].provides` ligando um ao outro. O [`rors check crypto`](#rors-check-crypto) confere o uso no código do app; o `rors crypto audit` é planejado.

### `rors check crypto`

Disponível desde o [ADR 0222](decisoes/0222-check-crypto.md). `rors check crypto [--json]` lê sem compilar `src/`, o `build.rs`, `tests/`, `benches/` e `examples/` ([ADR 0243](decisoes/0243-check-crypto-fora-de-src.md); `target/` e `vendor/` ficam de fora, e links simbólicos não são seguidos), na raiz e em cada crate de `[workspace] members` (caminhos relativos e padrões com `*` no lugar de pastas inteiras, como `pasta/*` e `crates/*/*` ([ADR 0319](decisoes/0319-globs-de-varios-niveis-no-workspace.md)), menos as de `exclude`; um membro fora da raiz, com `..`, com `**`, com glob parcial ou atrás de um link simbólico fica de fora, [ADR 0257](decisoes/0257-check-crypto-no-workspace.md)), e acusa três coisas:
- **`RORS-SEC-030`:** algoritmos depreciados, como as crates `md5`, `sha1` e `cbc` e o `SHA1_FOR_LEGACY_USE_ONLY` do `ring` e do `aws-lc-rs`;
- **`RORS-SEC-031`:** a geração de chaves RSA ou ECDSA novas, vulneráveis a quântico;
- **`RORS-SEC-032`:** chaves privadas no código, seja um PEM literal ou um `include_bytes!` de um `.key`.

Uma exceção revisada leva `// rors:allow-crypto: <motivo>` no fim da linha ou numa linha de cima que seja só o comentário. Ela aparece no relatório com o motivo, e sem motivo não vale.

O `--json` traz `status` e `findings` (`code`, `file`, `line`, `subject` e, quando aceito, `allowed`). Com um achado sem motivo, o comando sai com `1`. O `rors verify` roda o mesmo exame na etapa `crypto`, e pelo MCP é a ferramenta `check` com `kind: "crypto"`.

### `rors security scan`

Disponível desde o [ADR 0223](decisoes/0223-security-scan.md). `rors security scan [--json] [--offline] [--no-authz]` roda numa varredura só:
- os exames do RoRs: `security`, `crypto` e `authz` (este último compila o app e pode ser pulado com `--no-authz`);
- `cargo deny check advisories bans sources`, ou o `cargo deny check` inteiro quando o projeto tem `deny.toml`;
- `cargo audit`, opcional;
- `npm audit --audit-level=high` em `web/` ou, quando `web/` tem só o `pnpm-lock.yaml` (sem `package-lock.json`), `pnpm audit --audit-level high`, na etapa `pnpm-audit` ([ADR 0241](decisoes/0241-pnpm-audit-no-security-scan.md)).

Uma ferramenta obrigatória ausente (`cargo-deny`, ou o `npm` ou o `pnpm` com `web/`) é aviso localmente e falha no CI, com o comando de instalação; um achado é falha sempre. `--offline` usa o banco local do RustSec e pula a auditoria de `web/`, com o motivo.

```text
$ rors security scan --offline
  ▸ security  ✔ 0s
  ▸ crypto    ✔ 0s
  ▸ authz     ✔ 8.4s
  ▸ deny      ✔ 10.8s
  ▸ audit     ⚠ `cargo audit` não encontrado (subcomando ausente): cargo install --locked cargo-audit
✔ varredura de segurança limpa
```

O `--json` traz `tool`, `status` (`passed`, `warning` ou `failed`) e `steps`, como o `rors verify`. Pelo MCP, é a ferramenta `security_scan`, com `offline` e `no_authz` ([ADR 0242](decisoes/0242-security-scan-no-mcp.md)). O baseline DAST é planejado.

### `<app> check tenant`

`<app> check tenant [--json]` (pelo binário do app, `cargo run -- check tenant`) lista os Records com `#[record(tenant = "..")]`, com a tabela e a coluna, e o tipo ligado em `.tenant::<T>()` ([ADR 0389](decisoes/0389-tenant-da-requisicao.md)). Records com tenant num app sem `.tenant::<T>()` são aviso `RORS-DB-046` e o comando sai com `0`, porque abrir o escopo à mão com `with_tenant` é legítimo. O `--json` traz `command`, `status` (`ok` ou `warning`), `code` (no aviso), `resolver` e `records`. No `examples/hello`, que não tem Records com tenant:

```text
$ cargo run -p hello -- check tenant
✔ nenhum Record com `#[record(tenant = "..")]`
```

O `rors check tenant [--json]` repassa ao binário do app. No `rors verify`, a etapa `tenant` roda o mesmo exame logo depois da `authz`: o aviso é `warning`, também no CI, e uma falha de compilação ou de boot é `failed` ([ADR 0402](decisoes/0402-etapa-tenant-no-verify.md)).

Detalhes no [ADR 0391](decisoes/0391-check-tenant.md).

### `rors check authz`

`rors check authz [--json]` (ou `<app> check authz`) lista as actions de comando (`POST`, `PUT`, `PATCH`, `DELETE`) sem a instrução `authorize!(..)?;` no corpo nem `#[action(.., skip_authz = "motivo")]`, e sai com código 1 (`RORS-SEC-020`). As actions com `skip_authz` aparecem com o motivo, para revisão. As leituras (`GET`) com um segmento `{id}` no caminho que não usam `Load<R, P>`, `authorize!` nem `skip_authz` aparecem num aviso, sem mudar o código de saída ([ADR 0376](decisoes/0376-check-authz-confere-leituras.md)): são as candidatas a IDOR. Com `security.authz.reads_by_id = "deny"`, elas saem no stderr com `✗ [RORS-SEC-022]` e o código de saída é 1; com comandos sem autorização também, o `code` continua `RORS-SEC-020` ([ADR 0416](decisoes/0416-leituras-por-id-negadas-no-check-authz.md)). As actions `#[action(.., sensitive)]`, cujo `authorize!` registra também o permitido ([ADR 0383](decisoes/0383-acoes-sensiveis.md)), aparecem no bloco "Sensíveis" e no campo `sensitive` do JSON, também sem mudar o código de saída; no `rors routes --json`, elas têm `"sensitive": true` ([ADR 0384](decisoes/0384-acoes-sensiveis-no-check-authz.md)). Uma action de comando com `Load` e sem `authorize!` continua falhando, porque ver não implica poder mudar. No `rors verify`, a etapa `authz` é aviso, e falha no CI (`CI` definida). Detalhes no [ADR 0025](decisoes/0025-policies-e-check-authz.md).

```text
$ rors check authz
✗ [RORS-SEC-020] 4 action(s) de comando sem autorização:
  POST /categories  categories.create  (examples/hello/src/features/categories/actions.rs:128)
  …
  Com `skip_authz` (confira o motivo):
    POST /conta/login  account.login  "login"
    …
  ⚠ 3 leitura(s) por `{id}` sem `Load` nem `authorize!` (aviso; confira se o registro é de terceiros):
    GET /products/{id}  products.show  (examples/hello/src/features/catalog/actions.rs:28)
    …
```

O `--json` traz:

| Campo | Conteúdo |
|-------|----------|
| `tool` | `"check.authz"` |
| `status` | `"ok"` ou `"failed"` |
| `code` | `"RORS-SEC-020"` (comandos) ou `"RORS-SEC-022"` (só leituras, com `reads_by_id = "deny"`), só quando falha |
| `commands`, `authorized` | quantas actions de comando há e quantas aplicam `authorize!` |
| `skipped`, `unchecked` | listas de `{name, method, path, file, line}`; os itens de `skipped` têm também `reason` |
| `queries_not_checked` | quantas actions de leitura há (a falha não depende delas) |
| `reads_scoped` | quantas leituras com `{id}` usam `Load<R, P>` |
| `reads_unchecked` | lista das leituras com `{id}` sem `Load`, `authorize!` nem `skip_authz` (aviso, ou falha com `deny`) |
| `reads_by_id` | `"warn"` ou `"deny"`, o valor de `security.authz.reads_by_id` |
| `sensitive` | lista das actions `#[action(.., sensitive)]`, comandos e leituras (informativo) |
| `scope` | o que o check não confere (as demais leituras e as rotas de `.routes(..)`) |

No `routes --json`, cada rota ganha `authz` (`"authorized"`, `"skipped"`, `"unchecked"` ou `"scoped"`, este para a action com `Load` e sem `authorize!`) e, com `skip_authz`, o motivo; a action `sensitive` ganha `"sensitive": true`. O conjunto de valores de `authz` pode crescer: trate um valor desconhecido como `"unchecked"`.

Uma rota num prefixo de `[[web.deprecations]]` ganha `deprecated` com as datas da regra que vale, a de prefixo mais longo, a mesma dos cabeçalhos ([ADR 0328](decisoes/0328-depreciacao-no-rors-routes.md)). Na tabela, a linha termina com o aviso. Saída real de um projeto do `rors new` com a regra `path = "/"`, `since = "2026-12-01"` e `sunset = "2027-06-30"`:

```text
NOME        MÉTODO   PATH  TIPO     ACTION
home.index  GET      /     query    gen327::features::home::actions::index  ⚠ depreciada desde 2026-12-01, sai em 2027-06-30
```

No `--json`, a mesma rota leva `"deprecated": {"since": "2026-12-01", "sunset": "2027-06-30"}`; sem `sunset` na regra, só `since`. O comando sai com `0`.

### `rors check sql`

Disponível desde o [ADR 0068](decisoes/0068-check-sql.md). `rors check sql [--json] [--env <ambiente>]` (ou `<app> check sql`) pede ao banco da configuração que prepare, sem executar, cada consulta `sql!` do app, também as `unchecked`. Sai com `1` e `RORS-SQL-008` se o banco recusar alguma: o `sql!` confere o SQL contra o `db/schema.rs` na compilação, e o `check sql` pega o que só o banco sabe (funções do dialeto, um schema atrás do banco). Se o banco não responde, a saída é `RORS-DB-003`, sem acusar as consultas. Rode no CI depois do `db migrate`, contra o banco de teste.

```text
$ hello check sql
  ✗ examples/hello/src/features/audit.rs:33
      INSERT INTO audit_entries (message) VALUES (?)
      banco: no such table: audit_entries
✗ [RORS-SQL-008] o banco (sqlite · sqlite://db/development.sqlite3) recusou 1 de 2 consulta(s) `sql!`; confira se as migrations foram aplicadas (`db migrate`) e se o SQL vale neste banco
```

O `--json` traz `command` (`"check sql"`), `status` (`ok` ou `failed`), `code`, `database` (URL mascarada), `total`, `failed` e `queries`, com `file`, `line`, `sql` e `error` (`null` quando o banco aceitou) de cada consulta.

### `rors check i18n`

Disponível desde o [ADR 0078](decisoes/0078-check-i18n.md). `rors check i18n [--json]` lê `config/locales/<idioma>/*.ftl` sem compilar o app. É erro um `.ftl` inválido (`RORS-I18N-002`) ou uma mensagem que existe num idioma e falta em outro (`RORS-I18N-006`); o `t!` já recusa isso na compilação, mas `Locale::text` e o `i18n.ts` do React caem no idioma padrão. É aviso (`RORS-I18N-007`) uma mensagem que não aparece entre aspas em `src/` nem em `web/src/`, nem é citada por outra mensagem: uma chave montada em tempo de execução não é vista. Os arquivos gerados pelo `rors contracts` não contam.

```text
$ rors check i18n
  ✗ [RORS-I18N-006] `cart-empty` falta em en
  ⚠ [RORS-I18N-007] `cart-empty` não aparece em src/ nem em web/src/
  ⚠ [RORS-I18N-007] `old-banner` não aparece em src/ nem em web/src/
  3 chave(s) em en, pt-BR
✗ traduções incompletas: acrescente as chaves que faltam em config/locales/<idioma>/*.ftl
```

Com erro, sai com código 1; só com avisos, com 0. O `--json` traz `status` (`ok`, `warning` ou `error`), `locales`, `keys`, `errors`, `missing` (com `key` e `missing_in`) e `unused`.

O `rors verify` roda a mesma conferência na etapa `i18n`, quando existe `config/locales`. `RORS-I18N-002` e `RORS-I18N-006` são aviso localmente e falha no CI (`CI` definida), como na etapa `authz`; `RORS-I18N-007` é sempre aviso. `[verify] skip = ["i18n"]` desliga a etapa.

### `rors db data`

Disponível desde o [ADR 0103](decisoes/0103-migrations-de-dados.md). `rors db data [--json] [--env <ambiente>]` (ou `<app> db data`) roda até o fim as migrations de dados pendentes, declaradas com `#[data_migration]`, um lote por transação; `rors db data status` só mostra onde cada uma parou. Um lote que falha é desfeito (`RORS-DB-033`), e a próxima execução retoma do mesmo cursor. As migrations de dados são separadas das de schema: o `db migrate` não as roda, e o deploy não espera por elas. Detalhes na [docs/04 §4.11](04-camada-de-dados.md#411-migrations).

### `rors db query`

Disponível desde o [ADR 0144](decisoes/0144-db-query-somente-leitura.md). `rors db query "SQL" [--limit N] [--json] [--env <ambiente>]` (ou `<app> db query`) executa uma única consulta `SELECT` ou `WITH`, sem `;` no meio, e mostra até `--limit` linhas (padrão 100, de 1 a 1000). O próprio banco barra a escrita: no PostgreSQL, a consulta roda numa transação `READ ONLY`, por um cursor e com `statement_timeout`; no SQLite, com `PRAGMA query_only`. O prazo é de 10 s. Colunas com nome de segredo ou dado pessoal (`password`, `token`, `email`, `phone`, `cpf`, `card`, `address`…) saem como `[FILTERED]`. Só roda em `development` e `test` (`RORS-DB-038`; para outro banco, use o `db console`). Consulta recusada, que passou do prazo ou que o banco rejeitou sai com `RORS-DB-037`. É o comando por trás da ferramenta MCP `db_query` (docs/14 §14.5).

```text
$ rors db query "select version, 'x@example.test' as email from rors_schema_migrations order by version" --limit 2 --env test
version | email
20261205120000 | [FILTERED]
20261205130000 | [FILTERED]
(2 linhas); há mais linhas: aumente `--limit` ou restrinja a consulta; mascaradas: email
```

O `--json` traz `command`, `database` (URL mascarada), `columns`, `rows` (um array por linha), `truncated` e `masked`. Datas saem em RFC 3339, binários como `<N bytes>` e tipos sem equivalente no JSON (`NUMERIC`, `UUID`) como `<TIPO>`.

### `rors db console`

Disponível desde o [ADR 0069](decisoes/0069-db-console.md). `rors db console [--write] [--env <ambiente>]` (ou `<app> db console`) abre o `psql` ou o `sqlite3` com a conexão de `database.url`, no terminal do usuário. A senha vai em `PGPASSWORD`, nunca na linha de comando. Fora de `development` e `test`, o console abre somente leitura, salvo `--write`; a trava evita engano, não substitui permissões no banco. Sem o cliente no `PATH`, ou com SQLite em memória, a saída é `RORS-DB-025`.

```text
$ echo "CREATE TABLE x(i int);" | hello --env staging db console
▸ psql · postgres://rors@127.0.0.1:54329/rors · somente leitura (`--write` para gravar)
ERROR:  cannot execute CREATE TABLE in a read-only transaction
```

### Jobs no binário da aplicação

Com `.jobs()` em `App::builder()` e a tabela criada por `rors::jobs::create_jobs_table` numa migration ([ADR 0022](decisoes/0022-jobs-no-banco.md)), o binário da aplicação ganha:

| Comando | Faz |
|---------|-----|
| `<app> worker [--queues a,b]` | processa as filas de `jobs.queues` (ou as de `--queues`, só neste processo, [ADR 0231](decisoes/0231-worker-queues.md)) até Ctrl+C ou SIGTERM; espera os jobs em andamento antes de sair |
| `<app> jobs status [--json]` | jobs por fila: prontos, agendados (inclui os que esperam outra tentativa), rodando e falhos |
| `<app> jobs failed [--json]` | os 50 jobs falhos mais recentes, com o último erro e, nos que têm, o tenant (`tenant N` no texto, campo `tenant` no JSON; [ADR 0392](decisoes/0392-tenant-nos-jobs-falhos.md)) |
| `<app> jobs retry <id>` | devolve um job falho à fila com as tentativas zeradas |
| `<app> jobs discard <id>` | apaga um job falho |
| `<app> jobs discard --tenant <id>` | apaga todos os jobs de um tenant removido: pendentes, agendados, falhos e em execução, que terminam a tentativa e não voltam. Diz quantos apagou; o `--tenant` só vale aqui e em `jobs status`, `jobs failed` e `jobs retry` ([ADR 0397](decisoes/0397-jobs-discard-tenant.md)) |
| `<app> jobs failed --tenant <id> [--json]` | os jobs falhos de um tenant, até 50, do mais recente ao mais antigo; sem a coluna `tenant_id`, nenhum ([ADR 0398](decisoes/0398-jobs-failed-tenant.md)) |
| `<app> jobs retry --tenant <id>` | devolve à fila, com as tentativas zeradas, todos os jobs falhos de um tenant e diz quantos ([ADR 0399](decisoes/0399-jobs-retry-tenant.md)) |
| `<app> jobs status --tenant <id> [--json]` | a contagem por fila só dos jobs de um tenant; uma fila sem jobs dele não aparece ([ADR 0400](decisoes/0400-jobs-status-tenant.md)) |

Com `jobs.worker_in_server = true`, o `serve` também roda um worker no mesmo processo. Sem `.jobs()`, esses comandos saem com `RORS-JOB-003`.

```text
$ ./hello jobs status
FILA    PRONTOS  AGENDADOS   RODANDO  FALHOS
audit         1          0         0       1
$ ./hello jobs failed
#2 RecordAudit (fila audit, 3 tentativas)
  falha simulada
$ ./hello jobs retry 2
✔ job #2 de volta à fila
```

O `rors server` roda o worker embutido com `jobs.worker_in_server` e o desliga com `--no-worker` ([ADR 0114](decisoes/0114-rors-server-no-worker.md)). O painel em `/_rors` existe ([docs/10 §10.10](10-observabilidade.md#1010-painel-de-desenvolvimento-_rors)), com as consultas e o N+1 de cada requisição e os e-mails capturados em `/_rors/mail`, sem os eventos.

### `rors generate dockerfile`

Cria o `Dockerfile` e o `.dockerignore` do projeto ([ADR 0030](decisoes/0030-dockerfile-gerado.md)). O `rors new` já os cria; o comando serve para projetos criados antes do [ADR 0445](decisoes/0445-docker-no-rors-new.md) ou com `--no-docker`. Se um dos dois existe, nada é gravado. O `.dockerignore` deixa de fora, entre outros, `.env`, as chaves, os bancos SQLite e a pasta `storage` dos arquivos enviados. `--dry-run` mostra o que seria criado e `--json` devolve o mesmo formato dos geradores de dados.

```text
$ rors generate dockerfile
  create  Dockerfile
  create  .dockerignore

  ✔ Próximo passo: docker build -t <nome> . (veja os comandos no topo do Dockerfile)
```

| Estágio | Imagem | Faz |
|---------|--------|-----|
| `web` (só com `web/package.json`) | `node:22-bookworm-slim` | `npm ci` e `npm run build` para `public/build` |
| `chef`, `planner`, `builder` | `rust:1.94-slim-bookworm` | `cargo-chef`: as dependências ficam numa camada própria; mudar só o código não as recompila. O `builder` declara `ARG RORS_BUILD_COMMIT` e `ARG RORS_BUILD_DIRTY` depois do `cargo chef cook`: o commit e a marca de mudanças não commitadas vão para o `rors_build_info` sem invalidar a camada das dependências ([ADR 0248](decisoes/0248-commit-na-imagem-docker.md), [ADR 0308](decisoes/0308-build-com-mudancas-na-imagem.md)) |
| final | `gcr.io/distroless/cc-debian12:nonroot` | binário, `rors.toml`, `config/` e `public/build`; usuário `65532`, `RORS_ENV=production`, `CMD ["serve"]` |

A mesma imagem roda todos os papéis:

```bash
docker build -t loja .
docker run --rm -v loja-data:/data -e RORS__DATABASE__URL='sqlite:///data/app.sqlite3?mode=rwc' loja db migrate
docker run -d --read-only -p 3000:3000 -v loja-data:/data -e RORS__DATABASE__URL='sqlite:///data/app.sqlite3?mode=rwc' loja
docker run -d -e RORS__DATABASE__URL=… loja worker   # com .jobs() no App::builder()
```

Sem `HEALTHCHECK` (a imagem não tem shell nem `curl`): a sonda do orquestrador usa `GET /ready`. Uma dependência com `path` fora do projeto e a falta do `Cargo.lock` geram avisos. O `rors build --docker` roda o build e, em seguida, o `docker build` com esse `Dockerfile`, passando o commit em `--build-arg RORS_BUILD_COMMIT` e, com mudanças não commitadas, `--build-arg RORS_BUILD_DIRTY=1`. Um `Dockerfile` gerado antes do ADR 0248 não declara o `ARG`: o Docker avisa que o argumento não foi usado, e a imagem sai sem o rótulo `commit` até que a linha `ARG RORS_BUILD_COMMIT` entre no estágio `builder`, antes do `cargo build`.

### `rors generate compose`

Cria o `deploy/docker-compose.yml` de desenvolvimento ([ADR 0147](decisoes/0147-docker-compose-de-desenvolvimento.md)). Se ele já existe, nada é gravado. `--dry-run` mostra o arquivo e `--json` devolve o mesmo plano dos outros geradores.
- **`mailpit`:** sempre (`axllent/mailpit:v1.34`), com SMTP em `127.0.0.1:1025` e interface em `127.0.0.1:8025`. O topo do arquivo mostra o `[mailer]` de `config/development.toml` que leva os e-mails até ele (`tls = "none"` só vale em development e test).
- **`postgres`:** `postgres:17-alpine`, quando `config/development.toml` aponta para um PostgreSQL em `localhost`. O banco é o da URL, com volume nomeado e `healthcheck`.
- **Credenciais:** usuário e senha vêm de `PGUSER` e `PGPASSWORD` do shell, as mesmas que o app e o `psql` leem. Sem elas, o compose se recusa a subir, e não há senha padrão. Uma URL de desenvolvimento com usuário ou senha faz o gerador recusar.
- **Portas:** todas em `127.0.0.1`.

```text
$ rors generate compose
  create  deploy/docker-compose.yml

  ✔ Próximo passo: docker compose -f deploy/docker-compose.yml up -d (veja o topo do arquivo)
$ docker compose -f deploy/docker-compose.yml config
error while interpolating services.postgres.environment.POSTGRES_USER: required variable PGUSER is missing a value: defina PGUSER no shell
```

### `rors generate monitoring`

Com `--prometheus`, cria as regras do Prometheus e os objetos do Prometheus Operator sobre as métricas do `/metrics` ([ADR 0217](decisoes/0217-generate-monitoring-prometheus.md)). Um arquivo que já existe impede a gravação de todos. `--dry-run` e `--json` funcionam como nos demais geradores.
- **`deploy/monitoring/prometheus/rules.yml`:** regras de gravação (taxa, fração de `5xx` e p50, p95 e p99 por rota modelo) e os alertas `RorsTargetDown`, `RorsHighErrorRate`, `RorsHighLatency`, `RorsJobsFailing`, `RorsWebhooksFailing` (mais de 5 falhas de webhooks enviados a um destino em 30 minutos, por motivo, [ADR 0428](decisoes/0428-painel-e-alerta-dos-webhooks-enviados.md)), `RorsCacheFailing` (mais de 5% das leituras do cache com `error` ou `timeout` por 10 minutos, [ADR 0481](decisoes/0481-painel-e-alerta-do-cache.md)), `RorsJobsQueueStuck`, `RorsDbPoolSaturated` e `RorsMetricsCollectorFailing`, com limites de partida.
- **`deploy/monitoring/kubernetes/service-monitor.yaml`:** coleta o `/metrics` da porta `http` do Service `app.kubernetes.io/name: <app>`, com o token lido do Secret `<app>-metrics`, nunca escrito no arquivo.
- **`deploy/monitoring/kubernetes/prometheus-rule.yaml`:** as mesmas regras, para o Prometheus Operator.

Com `--grafana` ([ADR 0218](decisoes/0218-generate-monitoring-grafana.md)), o comando cria os dashboards do Grafana como código:
- **`deploy/monitoring/grafana/dashboards/`:** `overview.json` (taxa, `5xx` e latência por rota), `database.json` (pool, operações, N+1 e o cache: taxa de acerto e operações por resultado), `jobs.json` (filas, falhas, duração, os eventos de domínio e os webhooks enviados por destino e motivo) e `runtime.json` (processo e Tokio). Cada painel usa a fonte de dados da variável `datasource`, e o `uid` é `<app>-<dashboard>`.
- **`deploy/monitoring/grafana/provisioning/dashboards.yaml`:** o provisionamento por arquivo, com edição pela interface desligada: o JSON do repositório é a fonte da verdade.
- **`deploy/monitoring/grafana/kustomization.yaml`:** no Kubernetes, um `ConfigMap` por dashboard, gerado dos mesmos JSON, com o rótulo `grafana_dashboard: "1"` que o sidecar do Grafana carrega (`kubectl apply -k deploy/monitoring/grafana -n <namespace>`); o `slo.json` entra quando existe, e um `--slo` depois do `--grafana` avisa o que acrescentar ([ADR 0226](decisoes/0226-dashboards-como-configmap.md)).

Com `--slo` ([ADR 0219](decisoes/0219-slos-como-codigo.md)), o comando lê os SLOs de `config/slo.toml` (docs/10 §10.8) e cria:
- **`deploy/monitoring/prometheus/slo-rules.yml`:** a fração de requisições ruins de cada SLO em várias janelas, o error budget restante e os alertas `RorsSloBurnRateFast` e `RorsSloBurnRateSlow`, de burn rate em múltiplas janelas;
- **`deploy/monitoring/kubernetes/slo-prometheus-rule.yaml`:** as mesmas regras, no `PrometheusRule` `<app>-slo`;
- **`deploy/monitoring/grafana/dashboards/slo.json`:** o dashboard do Grafana com o error budget restante e o burn rate em 1h, 6h e 3d de cada SLO ([ADR 0220](decisoes/0220-dashboard-de-slos.md)).

Um SLO inválido é recusado com uma mensagem que diz como corrigir. As regras e o dashboard são derivados do `config/slo.toml`: para mudá-los, apague os três arquivos e gere de novo.

As opções podem vir juntas. Sem nenhuma, o comando pede a escolha.

```text
$ rors generate monitoring --prometheus
  create  deploy/monitoring/prometheus/rules.yml
  create  deploy/monitoring/kubernetes/service-monitor.yaml
  create  deploy/monitoring/kubernetes/prometheus-rule.yaml

  ✔ Próximo passo: promtool check rules deploy/monitoring/prometheus/rules.yml e ajuste os limites dos alertas
```

### `rors generate systemd`

Cria as unidades systemd de `serve`, `worker` e `db migrate` para um servidor Linux ([ADR 0032](decisoes/0032-unidades-systemd.md)). Se uma das três existe, nada é gravado. `--path` muda a pasta de instalação (padrão `/srv/<app>`).

`--worker <nome>=<fila1,fila2>`, repetível, troca a `<app>-worker.service` por uma unidade por grupo de filas ([ADR 0233](decisoes/0233-grupos-de-worker-no-systemd.md)): `<app>-worker-<nome>.service` roda `worker --queues <filas>`. A validação é a do `rors deploy k8s --worker`: até 10 grupos e cada fila num grupo só. O `--bootstrap` e o `rors deploy onprem` leem os grupos dessas unidades.

```text
$ rors generate systemd --worker pagamentos=payments --worker emails=mailers,default
  create  deploy/systemd/genkeda.service
  create  deploy/systemd/genkeda-worker-pagamentos.service
  create  deploy/systemd/genkeda-worker-emails.service
  create  deploy/systemd/genkeda-migrate.service

  ✔ Próximo passo: copie as unidades para /etc/systemd/system/ no servidor (veja o topo de cada arquivo)
```

```text
$ rors generate systemd
  create  deploy/systemd/loja.service
  create  deploy/systemd/loja-worker.service
  create  deploy/systemd/loja-migrate.service

  ✔ Próximo passo: copie as unidades para /etc/systemd/system/ no servidor (veja o topo de cada arquivo)
```

| Item | Valor |
|------|-------|
| Releases | `<path>/releases/<id>` (o pacote do `rors build`); `<path>/current` aponta para a ativa e `<path>/next` para a que o deploy está migrando |
| Migrations | `<app>-migrate.service` (`oneshot`, sem `[Install]`): `db migrate` da release em `next` |
| `sudo` do deploy | só `systemctl start <app>-migrate.service` e `systemctl restart` de `<app>.service` e `<app>-worker.service` (ou de cada `<app>-worker-<nome>.service`), na linha de `sudoers` no topo da unidade, sem curingas |
| Usuário | de sistema, com o nome do app e sem shell |
| Segredos | `/etc/<app>/env` (`0600`, dono root) por `EnvironmentFile`; sem o arquivo, o serviço não sobe |
| Dados graváveis | `/var/lib/<app>` (`StateDirectory`), por exemplo `RORS__DATABASE__URL=sqlite:///var/lib/<app>/app.sqlite3?mode=rwc` |
| Parada | `SIGTERM` com `TimeoutStopSec=30`, para o desligamento gracioso |
| Hardening | `NoNewPrivileges`, sem capabilities (porta a partir de 1024), `ProtectSystem=strict`, `ProtectHome`, `PrivateTmp`, `PrivateDevices`, proteções de kernel, `MemoryDenyWriteExecute`, `RestrictAddressFamilies`, `SystemCallFilter=@system-service` |

### `rors deploy onprem`

Publica em servidores Linux por SSH ([ADR 0033](decisoes/0033-deploy-onprem.md)). Lê `config/deploy.toml`, que fica fora do pacote:

```toml
[onprem]
hosts = ["deploy@app1.exemplo.com", "deploy@app2.exemplo.com"]
# path = "/srv/loja"          # o mesmo do `rors generate systemd --path`
# keep_releases = 5
# migrate = true              # migrations no primeiro host, antes da troca
# worker = false              # reinicia também loja-worker.service (ou cada loja-worker-<nome>.service)
# ready_timeout = "60s"
# ssh_config = "deploy/ssh_config"   # ssh -F, útil no CI
# smoke = ["GET /up", "GET /products 200 Lista de produtos"]   # testes de fumaça depois do /ready: [status] [texto no corpo] (ADRs 0230 e 0298)
# target = "aarch64-unknown-linux-gnu"   # plataforma do binário: rors build --target (ADR 0239)
```

Com `target`, o build do deploy é para essa plataforma, e o `--skip-build` só aceita um pacote dela. O `preflight` de cada host confere o `uname -m` contra a arquitetura do pacote (a de `target` ou a da máquina que fez o build) e para antes do envio se o servidor não roda o binário ([ADR 0239](decisoes/0239-plataforma-no-deploy-onprem.md)). Com um pacote ligado à glibc (`*-linux-gnu*`, ou o build local num Linux com glibc), ele roda também `getconf GNU_LIBC_VERSION` e para num servidor sem glibc (Alpine), sugerindo a plataforma `*-linux-musl` ([ADR 0324](decisoes/0324-glibc-no-preflight.md)).

O comando roda o `rors build` (`--skip-build` usa o último pacote, `--skip-verify` pula o `verify`) e recusa um build com mudanças não commitadas, salvo com `--allow-dirty` ([ADR 0313](decisoes/0313-deploy-recusa-build-com-mudancas.md)). Depois, um host por vez: `preflight`, `upload` (`tar` sobre `ssh`), `verify` (SHA-256 de cada arquivo contra o `build-manifest.json`), `migrate` (só no primeiro), `switch` (troca atômica do link `current`), `restart`, `ready`, `smoke` (só com `smoke`), `mark` e `prune`. Se a release nova não responde no `/ready` ou falha num teste de fumaça, o host volta para a anterior, e o deploy para antes do host seguinte. Os testes de fumaça são só `GET`, na porta da release nova, e não rodam na volta nem no `--rollback` ([ADR 0230](decisoes/0230-testes-de-fumaca-no-deploy.md)).

```text
  release 20261207T131340Z-0.1.0
  ▸ rors-e2e
    preflight ✔ 0.2s
    upload    ✔ 0.2s
    verify    ✔ 0.2s
    migrate   ✔ 0.2s
    switch    ✔ 0.2s
    restart   ✔ 0.2s
    ready     ✔ 0.2s
    mark      ✔ 0.2s
    prune     ✔ 0.2s

  ✔ deploy concluído em 1 host(s)
```

Com uma release que não sobe:

```text
    ready     ✗ 5.2s
o /ready não respondeu 200 em 5s; veja: journalctl -u loja.service
    ↩ voltando para 20261207T130700Z-0.1.0
    switch    ✔ 0.2s
    restart   ✔ 0.2s
    ready     ✔ 0.2s

  ✗ rors-e2e: a release não ficou pronta (/ready); voltou para 20261207T130700Z-0.1.0
```

Antes do primeiro deploy, `rors deploy onprem --bootstrap --admin <usuário> [--dry-run] [--accept-units <sha256>] [--accept-firewall <sha256>] [--json]` prepara cada host ([ADR 0058](decisoes/0058-bootstrap-do-host.md)). Ele conecta como o `--admin` (root ou com `sudo -n`) e roda, como root, um script idempotente que cria o usuário do app, as pastas de releases, `/etc/<app>/env` vazio (`0600`), as unidades de `deploy/systemd/` que faltam e a regra do sudoers do deploy, conferida por `visudo -cf`, e habilita o serviço. Nada é sobrescrito nem tem dono trocado: o que difere do gerado é mantido, com `aviso`, e um link no lugar de uma pasta é recusado. Só vão as unidades com os nomes gerados, e só com as diretivas geradas (comentários podem mudar). Uma unidade alterada exige revisão com `--dry-run` e `--accept-units <sha256>`, com o hash que o `--dry-run` mostra, válido só para o conteúdo revisado. Unidades com caracteres de controle são recusadas. Com `[onprem.firewall]` e `[onprem.node_exporter]` no `config/deploy.toml`, o script também libera o SSH e as portas públicas no `ufw` ou no `firewalld` e instala o node exporter só para as redes do Prometheus; essa política vem do repositório e só é aplicada com `--accept-firewall <sha256>`, o hash que o `--dry-run` mostra ([ADR 0065](decisoes/0065-firewall-e-node-exporter-no-bootstrap.md)). Nomes de conta de sistema (`root`, `postgres`…) como nome do app e `[onprem] path` em pasta de sistema (`/etc`, `/usr`, `/var`…) são recusados. O `--dry-run` mostra as unidades e o script sem conectar. Exemplo real do script num contêiner Debian 13, na segunda execução (sem as linhas dos substitutos de `systemctl` usados no teste):

```text
manter   usuário loja
manter   /srv/loja
manter   /srv/loja/releases
manter   /etc/loja
manter   /etc/loja/env
manter   /etc/systemd/system/loja.service
manter   /etc/systemd/system/loja-worker.service
manter   /etc/systemd/system/loja-migrate.service
manter   /etc/sudoers.d/rors-loja
habilitar loja.service
habilitar loja-worker.service
```

Só as releases que passaram no `/ready` ganham a marca `.rors-ok`. `rors deploy onprem --rollback` volta cada host para a release pronta anterior à ativa, sem migrations, e nunca para uma que falhou. Quem tem o SSH do deploy roda código como o app e, portanto, tem os segredos dele: use uma chave só para isso. `--json` devolve `tool`, `target`, `action`, `status`, `release` e, por host, `steps`, `previous`, `release`, `error` e `removed`. O `ssh` roda com `BatchMode=yes`: chave e `known_hosts` precisam estar prontos. O `rors-proxy` (troca sem indisponibilidade), o `--bootstrap` e os acessórios são planejados.
