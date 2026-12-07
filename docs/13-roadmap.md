# 13. Roadmap

## 13.1 Princípios do roadmap

1. **Fatia vertical do framework primeiro:** o MVP permite construir uma aplicação real de ponta a ponta (do `rors new` ao deploy), ainda que com menos opções. Isso é melhor que ter um ORM completo sem web, ou uma web completa sem deploy.
2. **IA nativa desde o MVP.** MCP, `rors verify` e skills **não são** um add-on posterior: definem como o próprio framework é testado (RoRs-Bench).
3. **Segurança e PQC por padrão desde o início.** É mais barato nascer com agilidade criptográfica que migrar depois.
4. **Estabilidade antes de amplitude:** a 1.0 congela as APIs centrais, e as versões seguintes ampliam bancos, frontends e alvos.

As durações são **estimativas** para um time central de 6–10 engenheiros, com contribuições da comunidade.

## 13.2 Visão em linha do tempo

```mermaid
gantt
    title Rust on Rails: evolução
    dateFormat YYYY-MM
    axisFormat %Y-%m
    section MVP
    Núcleo web + record + CLI + Bridge      :mvp1, 2027-01, 5M
    Jobs, auth, verify, MCP, deploy básico   :mvp2, after mvp1, 3M
    section 1.0
    Bancos, módulos de produto, SSR          :v1a, after mvp2, 6M
    Observabilidade, deploy multi-cloud, PQC :v1b, after mvp2, 6M
    Estabilização, docs, LTS                 :v1c, after v1a, 3M
    section 2.0
    GraphQL, Leptos, identity, Cedar, nível 5 :v2, after v1c, 12M
    section 3.0
    NoSQL, multiplataforma, autonomia de agentes :v3, after v2, 12M
```

## 13.3 MVP (versão 0.x, ~8 meses)

**Objetivo:** provar a tese "produtividade de Rails com o compilador do Rust", construindo e colocando em produção um e-commerce de referência.

| Área | Escopo |
|------|--------|
| Núcleo | `rors-core`, `rors-web` (actions, extractors, middleware padrão, erros), sistema de fatias, config tipada |
| Dados | `rors-record` níveis 1–3 (PostgreSQL e SQLite), associações, preload/lazy explícito, changesets, migrations com lint básico |
| Frontend | Bridge + React + TS + Vite + Tailwind, contratos e rotas TS gerados, CSR |
| Produto | `rors-jobs` (fila no banco), `rors g auth` (senha + sessões + reset), policies simples, I18n Fluent |
| CLI | `new`, `generate (model, scaffold, action, migration, api)`, `db *`, `server` (reinício rápido com socket preservado), `routes`, `test`, `check`, `explain`, `build` |
| IA | `AGENTS.md` gerado, **`rors mcp`** (conhecimento, geração em dry-run, verify, routes/schema), `rors verify --json`, 6 skills essenciais (`feature`, `crud`, `migration`, `page`, `debug`, `security-review`) |
| Segurança | CSRF, CSP com nonce, Argon2id, rate limit local, `rors check authz`, **TLS híbrido X25519MLKEM768** no servidor embutido |
| Observabilidade | Logs estruturados, spans automáticos, `/metrics`, painel `/_rors` (requisições, queries, N+1) |
| Deploy | Binário único, Docker, VPS via SSH |

**Critérios de saída:**
- e-commerce de referência em produção, escrito majoritariamente por agentes usando apenas as ferramentas do framework;
- CRUD completo (`new` → `scaffold` → `server`) em **menos de 10 minutos**;
- reinício após mudança estrutural em **menos de 5 s** em projeto médio;
- baseline do **RoRs-Bench** publicado;
- benchmark público reproduzível comparando o overhead do framework ao Axum puro.

### Estado da implementação

| Marco | Entregue | Situação |
|-------|----------|----------|
| **M1: núcleo** (0.1.0) | `rors-core` (config em camadas com origem, `[settings]` tipado, `Ctx`/serviços), `rors-web` (actions com registro automático, problem+json, middleware padrão, `TestApp`), `#[action]`, CLI (`new`, `generate slice/action`, `server`, `routes`, `config`, `verify --json`, `doctor`) e `examples/hello` | ✅ concluído |
| **Governança** (0.2.0) | Rules, agentes revisores, skills e hooks em `.claude/`; lints estritos de robustez; auditoria contínua no CI (cargo-deny, CodeQL, dependency review, zizmor, Scorecard, regras de PR); ADRs em `docs/decisoes/` | ✅ concluído |
| **M2: dados** (0.3.0: M2.1 a M2.3; 0.4.0: M2.4 e M2.5; não lançado: M2.6 a M2.8) | **M2.1 fundação** ([ADR 0003](decisoes/0003-fundacao-da-camada-de-dados.md)): seção `[database]` com URL mascarada, `rors-record` (`Db`, `Tx`, SQLite e PostgreSQL por feature), migrations em DSL Rust com `#[migration]`, `db migrate/rollback/status`, `ctx.db()`. **M2.2 Records e changesets** ([ADR 0004](decisoes/0004-records-e-changesets.md)): `#[derive(Record)]` com `find`, `all`, `page`, `count`, `create`, `update`, `delete` e `Id<T>`; `#[derive(Changeset)]` com validações e `prepare`; `404`/`422` automáticos; `Timestamp` e `Date`. **M2.3 query builder** ([ADR 0005](decisoes/0005-query-builder-e-colunas-tipadas.md)): colunas tipadas geradas pelo derive, `query()` com filtros, ordem, `count`/`exists`/`delete_all`, `paginate` → `Paginated<T>` e `find_by`. **M2.4 associações** ([ADR 0006](decisoes/0006-associacoes.md)): `belongs_to`, `has_one` e `has_many` declarados no `#[record(...)]`, navegação com `await` visível (`post.author(&db)`, `author.posts()`), carregamento antecipado com `with` → `With<R, T>` e filtro pela associação (`posts::author.has(..)`). **M2.5 geradores** ([ADR 0007](decisoes/0007-geradores-de-dados.md)): `rors new` com banco (SQLite por padrão, `--db postgres|none`), `generate migration` (o nome escolhe o corpo), `generate model` e `generate resource` (Record, changeset, 5 actions JSON e testes) com campos tipados, `--dry-run` e escrita conferida antes. **M2.6 schema e SQL verificado** ([ADR 0008](decisoes/0008-schema-e-sql-verificado.md)): `db/schema.rs` gerado por introspecção depois de `db migrate`/`rollback` (`rors::schema!`, `SCHEMA.check::<R>()`), `rors db schema [--check]`, `sql!` validado na compilação contra o schema (tabelas, colunas e tipo dos parâmetros), com `{expressão}` sempre como parâmetro, `fetch_*`/`execute` no mesmo executor dos Records e `#[derive(Row)]`. **M2.7 lint de migrations** ([ADR 0043](decisoes/0043-lint-de-migrations.md)): `rors db lint [--json]` sem banco, com erro (`RORS-DB-021`) para definição que o `db migrate` recusaria e avisos para renomear, apagar ou indexar tabela existente; `m.allow(Lint::X, "motivo")` aceita o risco; etapa `migrations` no `rors verify` e no `rors build`. **M2.8 ciclo de vida do banco** ([ADR 0053](decisoes/0053-ciclo-de-vida-do-banco.md)): `db create`, `db drop`, `db seed`, `db setup` (create + migrate + seed), `db reset` (drop + setup) e `db redo [--steps N]`, com `--json`, no SQLite (o arquivo) e no PostgreSQL (`CREATE`/`DROP DATABASE` pelo banco de manutenção); `drop` e `reset` só em `development` ou `test`, num build de depuração e com banco local (`RORS-DB-022`, salvo `RORS__DATABASE__ALLOW_DROP=true`); seeds idempotentes registrados com `.seeds(seeds::run)` a partir de `db/seeds/mod.rs`, criado pelo `rors new`, que passa a sugerir `rors db setup`. O `scaffold` com páginas e policy chegou no M5.6. Ficam para depois a validação online do `sql!` (`rors check sql`), as factories e o `db console` | ✅ concluído (M2.1 a M2.8) |
| **M3: IA** (não lançado: M3.1 a M3.4) | **M3.1 servidor MCP** ([ADR 0009](decisoes/0009-servidor-mcp-do-projeto.md)): `rors mcp` por stdio com documentação embutida (`docs_search`, `docs_get`), `conventions_get`, `routes_list`, `schema_get`, `explain`, `verify`, `generate` em simulação por padrão, `db_status` e `db_migrate`; perfis `read`/`develop` (`ai.permissions.default`), auditoria em `.rors/ai/audit.jsonl` (`ai.mcp.audit`); catálogo de códigos de erro e `rors explain`; `.mcp.json` no projeto gerado. **M3.2 skills essenciais** ([ADR 0010](decisoes/0010-skills-essenciais.md)): `rors-feature`, `rors-crud`, `rors-migration`, `rors-debug` e `rors-security-review` embutidas, instaladas por `rors new` em `.claude/skills/` e oferecidas como prompts do `rors mcp`; personalização em `.rors/ai/skills/`, `rors ai sync` e `rors ai skills` (`rors-page` chegou no M4.6). **M3.3 memória versionada** ([ADR 0011](decisoes/0011-memoria-versionada.md)): convenções e armadilhas em `.rors/ai/memory/`, `memory_search` (BM25) e `memory_propose` (revisada no PR) no MCP, `rors ai memory check` e etapa `memory` no `verify`. **M3.4 `explain action` e `explain model`** ([ADR 0054](decisoes/0054-explain-action-e-model.md)): `rors explain action <nome>` com a rota, o acesso e a pilha de middleware registrada no boot (CSRF, regras de limite e sessão avaliados para a rota), `rors explain model <Record>` com colunas e tipos, associações, a tabela em `db/schema.rs` e o SQL das operações no dialeto do banco (`#[derive(Record)]` registra o Record em `RECORDS`), e as ferramentas MCP `explain_action` e `explain_model` | ✅ concluído |
| M4: segurança e frontend (não lançado: M4.1 a M4.12) | **M4.1 proteções HTTP padrão** ([ADR 0012](decisoes/0012-protecoes-http-padrao.md)): seção `[security]`, CSRF sem estado por `Sec-Fetch-Site` e `Origin` (`RORS-SEC-002`), cabeçalhos de segurança em toda resposta com CSP estrita por nonce (`CspNonce`), HSTS em produção e motivo obrigatório para desligar proteções em produção (`RORS-SEC-003`). **M4.2 limite de requisições** ([ADR 0013](decisoes/0013-limite-de-requisicoes.md)): GCRA em memória local, ligado por padrão (`300/min` por IP), regras por path, método e chave (`ip`, `path`, `header:`), `X-Forwarded-For` só de `trusted_proxies`, `429 RORS-SEC-005` com `Retry-After` e `RateLimit`. **M4.3 senhas** ([ADR 0014](decisoes/0014-senhas-argon2id.md)): crate `rors-auth` (`rors::auth`) com Argon2id nos parâmetros da OWASP (`[security.password]`, `RORS-SEC-006` abaixo do mínimo em produção), serviço `.passwords()`/`ctx.passwords()`, rehash transparente, `verify_unknown_user`, versões `*_async` com limite de concorrência e recusa de hashes guardados com custo excessivo. **M4.4 Bridge, servidor** ([ADR 0015](decisoes/0015-bridge-servidor.md)): `rors::Page`, camada `bridge` compatível com o protocolo do Inertia (shell HTML com nonce, JSON com `X-Inertia`, versão dos assets com `409`, recargas parciais, `303`), assets do servidor de desenvolvimento do Vite ou do manifest (só `/build/assets/` é pública), seção `[frontend]`. **M4.5 contratos TypeScript** ([ADR 0016](decisoes/0016-contratos-typescript.md)): crate `rors-contract`, `#[derive(Contract)]` seguindo o JSON do serde, `contracts.ts` e `routes.ts` (rotas tipadas por nome de action) gravados por `rors contracts [--check]`. **M4.6 frontend no `rors new`** ([ADR 0017](decisoes/0017-frontend-no-rors-new.md)): o preset `fullstack` cria `web/` (React, Vite, Tailwind, TypeScript estrito e `@inertiajs/react`) com a página inicial tipada pelo Bridge, `rors verify` ganha as etapas `contracts` e `web` (`typecheck`) e a skill `rors-page` entra no conjunto embutido. **M4.7 sessões e token contra CSRF** ([ADR 0018](decisoes/0018-sessoes-e-token-csrf.md)): `rors::Session` (token opaco de 256 bits em cookie `__Host-`, só o hash no armazenamento, `login` com rotação, `logout`, `revoke_subject`, expiração por inatividade e idade), `SessionStore` com armazenamento em memória por padrão, e as camadas 3 e 4 do CSRF (segredo em cookie `__Host-`, token mascarado em `XSRF-TOKEN` devolvido pelo axios do Inertia, `RORS-SEC-007`). **M4.8 sessões no banco** ([ADR 0019](decisoes/0019-sessoes-no-banco.md)): `security.session.store = "database"` com `rors::auth::DbSessionStore` (tabela `rors_sessions`, criada por `create_sessions_table` na migration da aplicação) e limpeza das expiradas. **M4.9 `rors g auth`** ([ADR 0020](decisoes/0020-gerador-de-autenticacao.md)): fatia `accounts` gerada no projeto (Record `User`, cadastro, login, logout, troca de senha que encerra as outras sessões, `current_user`), migrations, `.passwords()`, sessões no banco e limites de tentativas; também pela ferramenta MCP `generate`. **M4.10 `@rors/react`** ([ADR 0021](decisoes/0021-rors-react-no-projeto.md)): código em `web/src/rors/` com alias `@rors/react`, `createBridgeApp` e `useForm` com os erros do `422` e o token contra CSRF. **M4.11 páginas de autenticação**: em projetos com `web/`, o `rors g auth` gera `accounts/SignIn` e `accounts/SignUp` com `useForm`; o `routes.ts` passa a declarar só os métodos que o Inertia aceita (o reset de senha veio no M5.3). **M4.12 HTTPS híbrido** ([ADR 0027](decisoes/0027-https-hibrido.md)): feature `tls` (`rustls` com `aws-lc-rs`), `[server.tls]` com X25519MLKEM768 preferido (`hybrid`) ou exigido (`hybrid_only`), handshake com prazo e fora do `accept`, com limites global e por IP, `RORS-TLS-001` a `003` | 🚧 em andamento |
| M5: produto (não lançado: M5.1 a M5.13) | **M5.1 jobs** ([ADR 0022](decisoes/0022-jobs-no-banco.md)): crate `rors-jobs` (`rors::jobs`) com `#[derive(Job)]` e `Perform`, fila na tabela `rors_jobs` do próprio banco (criada por `create_jobs_table`), `enqueue(&mut tx)` que só vale com commit, reserva por `FOR UPDATE SKIP LOCKED` no PostgreSQL, tentativas com espera exponencial, prazo por execução e retomada de jobs travados, seção `[jobs]`, `.jobs()`, `worker` e `jobs status/failed/retry/discard` no binário da aplicação, worker no `serve` com `jobs.worker_in_server` e `TestApp::perform_jobs()`. **M5.2 e-mail** ([ADR 0023](decisoes/0023-mailer.md)): crate `rors-mailer` (`rors::mailer`), `Mail` validado (endereços, cabeçalhos sem quebra de linha, corpo em texto obrigatório e limites), `.mailer()`/`ctx.mailer()`, `deliver_later` pelo job `rors.DeliverMail` (fila `mailers`), transportes `file` (`.eml` em `tmp/mails`) e `memory` só em desenvolvimento e testes, SMTP com `starttls` ou `tls` verificados. **M5.3 redefinição de senha** ([ADR 0024](decisoes/0024-redefinicao-de-senha.md)): chave `app.url` validada, `rors::auth::OneTimeToken`, e o `rors g auth` passa a gerar o reset por e-mail (pedido sem enumeração por job, token de uso único no fragmento do link, sessões encerradas na troca) com as páginas `ForgotPassword` e `ResetPassword`. **M5.4 policies simples** ([ADR 0025](decisoes/0025-policies-e-check-authz.md)): policies como funções que devolvem `Decision`, `authorize!(..)?;` (`403` genérico com `RORS-SEC-021` e motivo no log), `#[action(.., skip_authz = "motivo")]` e `rors check authz` (`RORS-SEC-020`), aviso no `rors verify` e falha no CI. **M5.5 I18n** ([ADR 0026](decisoes/0026-i18n-fluent.md)): crate `rors-i18n` (`rors::i18n`) com Fluent, `.ftl` de `config/locales/<idioma>/` embutidos por `rors::locales!()` e registrados com `.i18n(..)`, `t!(locale, "chave", arg = valor)` com chave e argumentos conferidos na compilação, extrator `Locale` pelo `Accept-Language`, `ctx.i18n().locale(..)` para jobs e e-mails e a chave `i18n.default_locale`; o `rors new` cria `config/locales/` (`pt-BR` e `en`). **M5.6 `rors generate scaffold`** ([ADR 0042](decisoes/0042-generate-scaffold.md)): as 7 actions REST com as páginas `Index`, `Show`, `New` e `Edit` pelo Bridge, o formulário com `useForm`, `Contract` no Record e no changeset, a policy `manage_<record>` que só libera escrita num build de depuração em `development` e `test` (aviso no `rors verify` enquanto pendente), o teste HTTP, a negação testada no próprio `policies.rs`, `TestApp::in_env` e `kind: "scaffold"` no MCP. **M5.7 `rors generate api`** ([ADR 0044](decisoes/0044-generate-api.md)): API versionada `/api/<versão>/<tabela>` sobre um Record existente, com `<Record>Resource` (`Contract`, `From<Record>`), as cinco actions com as escritas pela policy da fatia (reaproveitada do scaffold), o teste HTTP e `kind: "api"` no MCP; token, OpenAPI e cursor são planejados. **M5.8 unicidade de jobs** ([ADR 0045](decisoes/0045-unicidade-de-jobs.md)): `#[job(unique_for = "10m")]` sem cópia de um job igual (mesmo nome e payload) pendente ou rodando dentro do prazo, decidido por índice único em `rors_jobs` (`INSERT … ON CONFLICT`), com a chave liberada quando o job termina, falha ou o prazo vence, e `rors::jobs::add_job_uniqueness` para as colunas (já na migration do `rors g auth`). **M5.9 jobs agendados** ([ADR 0046](decisoes/0046-jobs-agendados-cron.md)): `#[job(cron = "30 3 * * *")]` num job com `Default`, conferido na compilação pelo crate `rors-cron` (UTC, cinco campos e `@daily`/`@hourly`…), o agendador no `worker` (`jobs.scheduler_in_worker`) ou no comando `scheduler`, que avança `rors_job_schedules.last_run_at` e enfileira na mesma transação (cada horário uma vez só, com vários processos), `jobs schedules [--json]` e `TestApp::enqueue_scheduled_jobs_at`. **M5.10 `i18n.ts`** ([ADR 0047](decisoes/0047-i18n-ts.md)): o `rors contracts` (e o `rors new`) grava `web/src/generated/i18n.ts` com as mensagens dos `.ftl` compiladas para funções TypeScript e `t("chave", { arg })` com chave e argumentos tipados, idioma por `navigator.languages` ou `setLocale`, a mesma formatação do servidor conferida por teste de paridade no Node e a página `Home` do `fullstack` traduzida. **M5.11 templates de e-mail** ([ADR 0048](decisoes/0048-templates-de-email.md)): `#[derive(MailTemplate)]` com `#[mail(text = "….txt", html = "….html")]` relativos ao arquivo `.rs` da fatia, templates Askama conferidos na compilação (variáveis são os campos do struct), HTML com escape garantido pela extensão, `Mail::with_template`, `RORS-MAIL-005` e o e-mail de redefinição de senha do `rors g auth` em `accounts/templates/`; o projeto não depende do `askama`. **M5.12 `rors generate mailer`** ([ADR 0049](decisoes/0049-generate-mailer.md)): `rors g mailer <fatia> <email>…` numa fatia existente gera, em `mailers.rs`, o struct `<Email>Mail` com `SUBJECT` e `to_mail(to)`, os templates de texto e HTML e um teste que renderiza os dois e confere o escape, sem sobrescrever nada; `kind: "mailer"` no MCP. **M5.13 `rors generate job`** ([ADR 0050](decisoes/0050-generate-job.md)): `rors g job <fatia> <Nome> [--queue] [--cron]` gera em `jobs.rs` o job com `Perform` (agendado e sem campos com `--cron`), o teste `tests/job_<nome>.rs` que o executa pelo `perform_jobs` e, se faltarem, `.jobs()` no `src/lib.rs` e a migration da fila; nome, fila e cron conferidos antes de gravar; `kind: "job"` no MCP | 🚧 em andamento |
| M6: observabilidade e deploy (não lançado: M6.1 a M6.16) | **M6.1 métricas** ([ADR 0028](decisoes/0028-metricas-prometheus.md)): `GET /metrics` no formato do Prometheus com `http_server_request_duration_seconds` (rota modelo, método e status), `http_server_active_requests` e `rors_build_info`; acesso por `metrics.token` ou por `metrics.allow_networks` (vazia por padrão) em conexão direta, `404` aos demais. **M6.2 readiness** ([ADR 0029](decisoes/0029-readiness.md)): `GET /ready` com o banco, as migrations pendentes e o desligamento, sem detalhes de erro na resposta. **M6.3 imagem Docker** ([ADR 0030](decisoes/0030-dockerfile-gerado.md)): `rors generate dockerfile` cria um `Dockerfile` multi-stage (`cargo-chef`, Node só com `web/`, imagem final distroless sem root, `serve` por padrão) e um `.dockerignore` sem segredos. **M6.4 `rors build`** ([ADR 0031](decisoes/0031-rors-build.md)): `rors verify`, `npm run build`, `cargo build --release` e o pacote em `target/rors/<app>/` com o `build-manifest.json` (SHA-256 de cada arquivo, commit, versões); `--docker` gera a imagem. **M6.5 systemd** ([ADR 0032](decisoes/0032-unidades-systemd.md)): `rors generate systemd` cria as unidades de `serve`, `worker` e `db migrate` com usuário dedicado, segredos em `EnvironmentFile` e hardening. **M6.6 deploy por SSH** ([ADR 0033](decisoes/0033-deploy-onprem.md)): `rors deploy onprem` envia o pacote, confere o SHA-256, migra, troca a release de forma atômica e espera o `/ready`, com volta automática e `--rollback`. **M6.7 métricas de jobs e banco** ([ADR 0034](decisoes/0034-metricas-de-jobs-e-banco.md)): profundidade e espera das filas lidas do banco no scrape e o pool de conexões no `/metrics`. **M6.8 painel de desenvolvimento** ([ADR 0035](decisoes/0035-painel-de-desenvolvimento.md)): `/_rors`, só em `development` e `test` e só do loopback, com as requisições recentes, as rotas, as filas de jobs e as migrations em HTML e em JSON (`/_rors/api/*`). **M6.9 consultas e N+1** ([ADR 0036](decisoes/0036-consultas-por-requisicao-e-n-mais-1.md)): as consultas de cada requisição, agrupadas pelo SQL e sem os valores, no painel, e o detector de N+1 (`database.n_plus_one`: aviso em `development`, `500 RORS-DB-020` em `test`). **M6.10 preview de e-mails** ([ADR 0037](decisoes/0037-preview-de-emails-no-painel.md)): `/_rors/mail` com os e-mails capturados pela entrega `file` ou `memory`, inclusive os do worker em outro processo, e o HTML isolado por CSP `sandbox`. **M6.11 `rors-proxy`** ([ADR 0038](decisoes/0038-rors-proxy.md)): crate e binário com proxy reverso HTTP/1.1 por host, `switch` blue/green só depois do `/ready` do upstream novo (estado gravado antes, sobrevive a reinícios), socket de controle Unix `0660`, `status --json` e drain no desligamento. **M6.12 deploy sem janela** ([ADR 0039](decisoes/0039-deploy-sem-janela-pelo-proxy.md)): `rors generate systemd --proxy-ports` gera `<app>@.service` (uma instância por porta, presa à release de `slots/<porta>`) e, com `[onprem.proxy]`, o `rors deploy onprem` e o `--rollback` sobem a release na porta livre, trocam no `rors-proxy` depois do `/ready` e desligam a porta antiga. **M6.13 unidade do proxy** ([ADR 0040](decisoes/0040-unidade-systemd-do-proxy.md)): `rors-proxy unit` imprime a unidade systemd com hardening, socket em `/run/rors-proxy` (`0750`) e `check` antes de subir. **M6.14 HTTPS no proxy** ([ADR 0041](decisoes/0041-https-no-proxy.md)): `server.https` com um certificado por app escolhido pelo SNI e conferido no início, X25519MLKEM768 preferido ou exigido, `421` contra domain fronting e `308` do HTTP para o HTTPS. **M6.15 `rors server` com reinício** ([ADR 0051](decisoes/0051-rors-server-com-reinicio.md)): recompila ao salvar, troca a aplicação só se compilar e mantém a porta aberta (a CLI repassa as conexões TCP, sem `unsafe`), com `503` quando a aplicação para e `--no-watch` para o comportamento antigo. **M6.16 `rors test`** ([ADR 0052](decisoes/0052-rors-test.md)): `cargo test` e o `npm test` de `web/` (se houver o script), `--slice <fatia>` com os testes unitários da fatia e `tests/<fatia>*.rs`, filtro de nome, `--watch` e `--json` com as etapas. Próximos: ACME no proxy e o `--bootstrap` | 🚧 em andamento |

## 13.4 Versão 1.0 (~+15 meses após o MVP)

**Objetivo:** ficar pronto para produção empresarial com API estável.

| Área | Escopo |
|------|--------|
| Estabilidade | API pública congelada (SemVer), política de depreciação, **LTS de 24 meses**, `rors upgrade` com codemods |
| Dados | MySQL, MariaDB e **SQL Server**, réplicas de leitura, multi-tenant (linha e schema), expand/contract assistido, `.with()` tipado, `lazy_batch` |
| Web | Cable (WebSocket com presença e retomada), SSE tipado, REST completo (OpenAPI 3.1, idempotência, ETag), webhooks |
| Frontend | SSR com streaming (V8 embutido ou sidecar), islands, orçamento de bundle, 103 Early Hints |
| Mensageria e NoSQL | `rors-messaging` com **RabbitMQ, Kafka, NATS JetStream, Redis Streams e SQS/SNS**, inbox idempotente, DLQ, AsyncAPI. **`rors-kv` (Redis/Valkey)**. **`rors-es` com PostgreSQL** como event store |
| Produto | Mailer, storage, cache, eventos de domínio + **outbox**, RBAC + ABAC em Rust, passkeys, MFA, OAuth2/OIDC cliente, auditoria |
| Segurança | **`rors-crypto`** com perfis `hybrid`/`pq`/`cnsa2`/`fips`, colunas criptografadas, inventário CBOM, `rors security scan`, mapeamento OWASP ASVS |
| Observabilidade | OpenTelemetry completo, dashboards Grafana e alertas gerados, SLOs como código |
| Deploy | Kubernetes (Helm/Kustomize + KEDA), AWS, Azure, GCP, Fly.io, Railway, IaC (OpenTofu), previews por PR, rollback guiado por SLO |
| IA | Biblioteca completa de skills e papéis de agente, **memória do projeto** com detecção de obsolescência, zonas protegidas, perfis de permissão, auditoria, `rors ai context`, **`rors-ai`** runtime (provedores, saída estruturada, `#[action(tool)]`, MCP da aplicação, RAG com pgvector, evals) |
| DX | Hot-patching de funções (estável em Linux e macOS, beta em Windows), extensão para VS Code e JetBrains (diagnósticos `RORS-*`, navegação action ↔ página) |

**Critérios de saída:**
- 3 aplicações de referência externas em produção (incluindo uma com SQL Server);
- RoRs-Bench: taxa de sucesso igual ou maior que a de projetos Rails/Laravel equivalentes, com os mesmos agentes;
- auditoria de segurança independente do núcleo e do `rors-crypto`;
- documentação completa em inglês e português, com guia de migração "vindo do Rails/Laravel".

## 13.5 Versão 2.0 (~+12 meses)

**Objetivo:** cobrir arquiteturas de grande escala e ampliar o alcance.

| Área | Escopo |
|------|--------|
| Arquitetura nível 5 | Sagas, contratos Avro/Protobuf com schema registry, brokers **Azure Service Bus, Google Pub/Sub, Pulsar e MQTT**, extração de fatia para serviço (`rors extract service`), contratos de eventos versionados, read models (CQRS completo) |
| Dados | **`rors-document` (MongoDB)**, **`rors-wide` (Cassandra/ScyllaDB)**, `rors-analytics` (**ClickHouse**), **`rors-es` com KurrentDB (EventStoreDB)**, `rors-search` (OpenSearch/Meilisearch), sharding por tenant |
| Web | **GraphQL** (`rors-graphql`, DataLoader automático, persisted queries, federation), **HTTP/3**, gRPC (`tonic`) integrado |
| Frontend | **Leptos** como opção de primeira classe, **RSC experimental**, HTMX + Askama |
| Identidade | **`rors-identity`** (servidor OAuth 2.1 / OIDC, DPoP, registro dinâmico para MCP), **Cedar** para políticas externalizadas |
| Ecossistema | `rors-admin`, `rors-billing`, marketplace de engines com verificação de assinatura |
| IA | Orquestração multiagente de referência (planner → implementer → reviewer) via skills, **agentes de manutenção** (atualização de dependências, correção de lint em massa) com PRs revisáveis, evals de features de IA no CI com relatórios de regressão |
| PQC | JWT/COSE com ML-DSA conforme a padronização IETF, assinatura PQ de passkeys quando houver suporte |

## 13.6 Versão 3.0 (~+12 meses)

**Objetivo:** tornar o RoRs uma plataforma, não só um framework.

| Área | Escopo |
|------|--------|
| Dados | DynamoDB e Cosmos DB (API NoSQL), AMQP 1.0 genérico (ActiveMQ Artemis), EventBridge / Event Grid |
| Multiplataforma | Dioxus para desktop e mobile compartilhando Records, contratos e actions (offline-first com sincronização) |
| Distribuição | Multirregião ativo-ativo assistido, deploy em edge com componentes WASM (WASI) para actions de leitura |
| Frontend | "Server Components em Rust" (renderização Leptos no servidor dentro de árvores React) |
| IA | **Ciclo autônomo supervisionado:** erros de produção (traces + logs) geram issues com reprodução, e um agente propõe a correção como PR com teste de regressão, aprovada por humanos. Otimização guiada por telemetria (índices, cache) |
| PQC | FN-DSA (FIPS 206) e HQC quando padronizados, perfis atualizados conforme o cronograma NIST IR 8547 (depreciação 2030, proibição 2035) |
| Governança | Fundação independente, programa de certificação de engines, LTS corporativo |

## 13.7 Governança do projeto

| Aspecto | Proposta |
|---------|----------|
| Licença | **MIT OR Apache-2.0** (padrão do ecossistema Rust) |
| Decisões | Processo de **RFC** público para mudanças de API, arquitetura ou convenções |
| Releases | Minor a cada 6 semanas, patch quando necessário, LTS a partir da 1.0 |
| Segurança | Política de divulgação responsável, avisos no RustSec, CVE para vulnerabilidades |
| Qualidade | Toda PR do framework passa pelo RoRs-Bench (regressão de produtividade com IA) e pelo benchmark de performance |
| Comunidade | Guia de contribuição, "good first issues", documentação bilíngue (en, pt-BR) |

## 13.8 KPIs por fase

| KPI | MVP | 1.0 | 2.0 | 3.0 |
|-----|-----|-----|-----|-----|
| Tempo até o primeiro CRUD | < 10 min | < 5 min | < 5 min | < 5 min |
| Reinício após mudança estrutural (projeto médio) | < 5 s | < 3 s | < 2 s | < 2 s |
| Mudança de corpo de função aplicada (hot-patch) | — | ~1 s | < 1 s | < 1 s |
| RoRs-Bench: verify verde na 1ª tentativa | baseline | ≥ 70% | ≥ 80% | ≥ 85% |
| Aplicações em produção conhecidas | 1 (referência) | 3+ | 50+ | 500+ |
| Bancos SQL suportados | 2 | 5 | 5 | 5 |
| Alvos de deploy nativos | 2 | 8 | 8+ | 8+ e edge |
