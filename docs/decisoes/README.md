# Registro de decisões (ADR)

Decisões de arquitetura e de design do Rust on Rails, uma por arquivo, numeradas e imutáveis (uma decisão revista gera uma nova ADR que substitui a anterior). Use o [modelo](modelo.md) ou a skill `registrando-decisao`.

| # | Decisão | Status |
|---|---------|--------|
| [0001](0001-arquitetura-de-fatias-progressivas.md) | Arquitetura de Fatias Progressivas em vez de MVC | Aceita |
| [0002](0002-governanca-com-agentes-de-ia.md) | Governança de qualidade com rules, agentes e skills versionados | Proposta |
| [0003](0003-fundacao-da-camada-de-dados.md) | Fundação da camada de dados: sqlx, seção `[database]` e migrations em DSL Rust | Aceita |
| [0004](0004-records-e-changesets.md) | Records e changesets (M2.2): `Id<T>` sobre `i64`, `Timestamp`/`Date` sobre `time`, validação própria e classificação de erros | Aceita |
| [0005](0005-query-builder-e-colunas-tipadas.md) | Query builder e colunas tipadas (M2.3): colunas geradas pelo derive, `Expr<R>` com corpo apagado, `paginate` com total e `find_by` com `404` | Proposta |
| [0006](0006-associacoes.md) | Associações (M2.4): `belongs_to`, `has_one` e `has_many` como métodos, `with` para carregamento antecipado, filtro por subconsulta e o resto do M2 em três incrementos | Proposta |
| [0007](0007-geradores-de-dados.md) | Geradores da camada de dados (M2.5): banco no `rors new`, `generate migration`, `model` e `resource` com campos tipados, escrita conferida antes e `--dry-run` | Proposta |
| [0008](0008-schema-e-sql-verificado.md) | `db/schema.rs` por introspecção e SQL verificado com `sql!` (M2.6): `schema!`, validação offline com `sqlparser`, parâmetros tipados e `#[derive(Row)]` | Proposta |
| [0009](0009-servidor-mcp-do-projeto.md) | Servidor MCP do projeto (M3.1): `rors mcp` por stdio, documentação embutida, geradores em simulação, perfis `read`/`develop`, auditoria e catálogo de erros | Proposta |
| [0010](0010-skills-essenciais.md) | Skills essenciais nos projetos gerados (M3.2): cinco skills oficiais embutidas, personalização em `.rors/ai/skills/`, `rors ai sync` e prompts MCP | Proposta |
| [0011](0011-memoria-versionada.md) | Memória versionada do projeto (M3.3): convenções e armadilhas em `.rors/ai/memory/`, `memory_search` (BM25), `memory_propose` revisado no PR e `rors ai memory check` | Proposta |
| [0012](0012-protecoes-http-padrao.md) | Proteções HTTP padrão (M4.1): CSRF sem estado por `Sec-Fetch-Site` e `Origin`, cabeçalhos de segurança com CSP por nonce e motivo obrigatório para desligar em produção | Proposta |
| [0013](0013-limite-de-requisicoes.md) | Limite de requisições (M4.2): GCRA próprio em memória local, ligado por padrão por IP, regras por path, método e chave, proxies confiáveis e memória limitada | Proposta |
| [0014](0014-senhas-argon2id.md) | Senhas com Argon2id no crate `rors-auth` (M4.3): parâmetros da OWASP em `[security.password]`, rehash transparente, verificação para usuário inexistente e hash fora das threads assíncronas | Proposta |
| [0015](0015-bridge-servidor.md) | Bridge, lado do servidor (M4.4): `Page`, protocolo compatível com o Inertia (versão dos assets, recarga parcial, `303`), shell HTML com nonce e assets do Vite em `[frontend]` | Proposta |
| [0016](0016-contratos-typescript.md) | Contratos TypeScript (M4.5): `#[derive(Contract)]` no crate `rors-contract` seguindo o JSON do serde, `contracts.ts`, `routes.ts` com rotas tipadas e `rors contracts [--check]` | Proposta |
| [0018](0018-sessoes-e-token-csrf.md) | Sessões de navegador e token contra CSRF (M4.7): `rors::Session` com token opaco guardado como hash, `SessionStore` (memória por padrão), rotação no login, segredo do CSRF em cookie `__Host-` e token mascarado em `XSRF-TOKEN` | Proposta |
| [0019](0019-sessoes-no-banco.md) | Sessões no banco (M4.8): `DbSessionStore` na tabela `rors_sessions` (só o hash do token), `create_sessions_table` para a migration da aplicação e `security.session.store = "database"` registrado por `.database()` | Proposta |
| [0020](0020-gerador-de-autenticacao.md) | `rors generate auth` (M4.9): fatia `accounts` com o código no projeto (cadastro, login, logout, troca de senha que encerra as outras sessões, `current_user`), migrations, `.passwords()`, sessões no banco e limites de tentativas | Proposta |
| [0021](0021-rors-react-no-projeto.md) | `@rors/react` como código no projeto (M4.10): `web/src/rors/` com alias no TypeScript e no Vite, `createBridgeApp` com o nonce da CSP e `useForm` com os erros do `422` e o token contra CSRF | Proposta |
| [0022](0022-jobs-no-banco.md) | Jobs em segundo plano com a fila no banco (M5.1): crate `rors-jobs`, `#[derive(Job)]` e `Perform`, tabela `rors_jobs` com reserva por `SKIP LOCKED`, tentativas com espera exponencial, seção `[jobs]`, `worker` e `jobs …` no binário da aplicação | Proposta |
| [0023](0023-mailer.md) | E-mail (M5.2): crate `rors-mailer`, `Mail` validado contra injeção de cabeçalho, `deliver_later` pelo job `rors.DeliverMail`, transportes `file`/`memory` só em desenvolvimento e testes, SMTP com TLS obrigatório e verificado | Proposta |
| [0024](0024-redefinicao-de-senha.md) | Redefinição de senha por e-mail no `rors g auth` (M5.3): `app.url` validada, `rors::auth::OneTimeToken` (256 bits, só o hash no banco), pedido sem enumeração por job, token no fragmento do link, uso único e sessões encerradas | Proposta |
| [0025](0025-policies-e-check-authz.md) | Policies simples (M5.4): funções que devolvem `Decision`, `authorize!(..)?;` com `403` genérico (`RORS-SEC-021`) e log, `#[action(.., skip_authz = "motivo")]`, e `rors check authz` (`RORS-SEC-020`) listando actions de comando sem autorização (aviso no `verify`, falha no CI) | Proposta |
| [0026](0026-i18n-fluent.md) | I18n com Fluent (M5.5): crate `rors-i18n`, `.ftl` embutidos por `rors::locales!()`, `t!` com chave e argumentos conferidos na compilação (`RORS-I18N-004`), extrator `Locale` pelo `Accept-Language` e `i18n.default_locale` | Proposta |
| [0027](0027-https-hibrido.md) | HTTPS embutido (M4.12): feature `tls` com `rustls` e `aws-lc-rs`, `[server.tls]`, troca de chaves X25519MLKEM768 preferida (`hybrid`) ou exigida (`hybrid_only`), handshake com prazo fora do `accept` e `RORS-TLS-001`/`002` | Proposta |
| [0028](0028-metricas-prometheus.md) | Métricas HTTP (M6.1): `GET /metrics` no formato do Prometheus com nomes do OpenTelemetry, rota modelo como rótulo, acesso por token ou rede local em conexão direta (`404` aos demais) e `[metrics]` | Proposta |
| [0029](0029-readiness.md) | Readiness (M6.2): `GET /ready` com `database`, `migrations` (só `pending` tira do ar) e `shutting_down`, prazo por verificação, resultado guardado por 1 s e sem detalhes de erro na resposta | Proposta |
| [0030](0030-dockerfile-gerado.md) | `rors generate dockerfile` (M6.3): `Dockerfile` multi-stage com `cargo-chef` e imagem final distroless sem root, estágio do Node só com `web/`, `.dockerignore` sem segredos e nada sobrescrito | Proposta |
| [0031](0031-rors-build.md) | `rors build` (M6.4): `verify`, `npm run build` e `cargo build --release`, com o pacote em `target/rors/<app>/` e um `build-manifest.json` com o SHA-256 de cada arquivo; `--docker` gera a imagem | Proposta |
| [0032](0032-unidades-systemd.md) | `rors generate systemd` (M6.5): unidades de `serve` e `worker` com usuário dedicado, segredos em `EnvironmentFile` `0600`, `StateDirectory` e hardening (`ProtectSystem=strict`, sem capabilities, `SystemCallFilter=@system-service`) | Proposta |
| [0033](0033-deploy-onprem.md) | `rors deploy onprem` (M6.6): `tar` sobre `ssh`, SHA-256 conferido no servidor, migrations pela `<app>-migrate.service`, troca atômica de `current`, `/ready` e volta automática; `--rollback` e `sudo` restrito | Proposta |
| [0034](0034-metricas-de-jobs-e-banco.md) | Métricas de jobs e do pool (M6.7): `rors_jobs_queue_depth` e `rors_jobs_queue_latency_seconds` lidas do banco no scrape (todos os workers), `db_client_connection_count`/`_max` e `rors_metrics_collector_success` | Proposta |
| [0035](0035-painel-de-desenvolvimento.md) | Painel de desenvolvimento (M6.8): `/_rors` com requisições recentes, rotas, jobs e migrations em HTML e JSON, só em `development` e `test` e só do loopback | Proposta |
| [0036](0036-consultas-por-requisicao-e-n-mais-1.md) | Consultas por requisição e N+1 (M6.9): coletor `task_local` no `rors-core` alimentado pelo `Conn`, `database.n_plus_one` (`auto`: aviso em `development`, `500 RORS-DB-020` em `test`) e as consultas no painel, sem os valores | Proposta |
| [0037](0037-preview-de-emails-no-painel.md) | Preview de e-mails (M6.10): porta `MailOutbox` no `rors-core`, cópia `<id>.json` ao lado do `.eml` (vale para o worker em outro processo), `/_rors/mail` e o HTML isolado por CSP `sandbox` num `<iframe>` | Proposta |
| [0038](0038-rors-proxy.md) | `rors-proxy` (M6.11): proxy reverso por host, `switch` blue/green só depois do `/ready` do upstream novo, estado gravado antes da troca, socket de controle Unix `0660`, drain no desligamento | Proposta |
| [0039](0039-deploy-sem-janela-pelo-proxy.md) | `rors deploy onprem` sem janela pelo `rors-proxy` (M6.12): `<app>@.service` por porta em `slots/<porta>`, `[onprem.proxy]`, troca só depois do `/ready` e porta antiga desligada depois | Proposta |
| [0040](0040-unidade-systemd-do-proxy.md) | Unidade systemd do `rors-proxy` (M6.13): `rors-proxy unit` imprime a unidade com `RuntimeDirectory` `0750` para o socket, só `CAP_NET_BIND_SERVICE`, `check` antes de subir e prazo de parada acima do drain | Proposta |
| [0041](0041-https-no-proxy.md) | HTTPS no `rors-proxy` (M6.14): certificado por app pelo SNI, X25519MLKEM768 preferido ou exigido, `421` quando o `Host` não é o do SNI, HTTP com `308` para o HTTPS | Proposta |
| [0042](0042-generate-scaffold.md) | `rors generate scaffold` (M5.6): as 7 actions REST com quatro páginas pelo Bridge, formulário com `useForm`, `Contract` no Record e no changeset, policy que só libera escrita em build de depuração em `development`/`test`, aviso no `rors verify` e `TestApp::in_env` | Proposta |
| [0043](0043-lint-de-migrations.md) | Lint de migrations (M2.7): `db lint` sem banco, erro para definição que o `db migrate` recusaria, avisos para renomear, apagar ou indexar tabela existente, `m.allow(Lint::X, "motivo")` e a etapa `migrations` no `rors verify` | Proposta |
| [0044](0044-generate-api.md) | `rors generate api` (M5.7): API `/api/<versão>/<tabela>` sobre um Record existente, `<Record>Resource` com `Contract` e `From<Record>`, escritas pela policy da fatia e teste HTTP; token, OpenAPI e cursor planejados | Proposta |
| [0045](0045-unicidade-de-jobs.md) | Unicidade de jobs (M5.8): `#[job(unique_for = "…")]`, chave SHA-256 de nome e payload com índice único em `rors_jobs`, liberada ao terminar, falhar ou vencer o prazo, e `rors::jobs::add_job_uniqueness` | Proposta |
| [0046](0046-jobs-agendados-cron.md) | Jobs agendados (M5.9): `#[job(cron = "…")]` em UTC conferido na compilação (crate `rors-cron`), agendador no `worker` ou no `scheduler` que avança `rors_job_schedules` e enfileira na mesma transação, cada horário uma vez com vários processos | Proposta |
| [0047](0047-i18n-ts.md) | `i18n.ts` (M5.10): `rors contracts` compila os `.ftl` em funções TypeScript com `t("chave", { arg })` tipado, sem runtime Fluent no navegador, e um teste de paridade com o servidor no Node | Proposta |
| [0048](0048-templates-de-email.md) | Templates de e-mail (M5.11): `#[derive(MailTemplate)]` com texto (`.txt`) e HTML (`.html`, escapado) em Askama ao lado do `.rs`, conferidos na compilação, `Mail::with_template` e o reset do `rors g auth` em templates | Proposta |
| [0049](0049-generate-mailer.md) | `rors generate mailer` (M5.12): `<Email>Mail` com `SUBJECT` e `to_mail` em `<fatia>/mailers.rs`, templates de texto e HTML e teste de renderização numa fatia existente, sem sobrescrever nada; `kind: "mailer"` no MCP | Proposta |
| [0050](0050-generate-job.md) | `rors generate job` (M5.13): job com `Perform` em `<fatia>/jobs.rs` (agendado com `--cron`), teste pelo `perform_jobs` e `.jobs()` e a migration da fila quando faltam; `kind: "job"` no MCP | Proposta |
| [0051](0051-rors-server-com-reinicio.md) | `rors server` com reinício (M6.15): recompila ao salvar, troca a aplicação só se compilar e mantém a porta aberta repassando as conexões TCP, sem `unsafe` nem dependências novas | Proposta |
| [0052](0052-rors-test.md) | `rors test` (M6.16): `cargo test` e o `npm test` de `web/`, `--slice` com os testes unitários da fatia e `tests/<fatia>*.rs`, filtro, `--watch` e `--json` | Proposta |
| [0053](0053-ciclo-de-vida-do-banco.md) | Ciclo de vida do banco (M2.8): `db create`, `drop`, `seed`, `setup`, `reset` e `redo`; `drop` e `reset` só em `development`/`test`, build de depuração e banco local (salvo `RORS__DATABASE__ALLOW_DROP=true`); seeds registrados com `.seeds(..)` em `db/seeds/mod.rs` | Proposta |
| [0054](0054-explain-action-e-model.md) | `rors explain action` e `rors explain model` (M3.4): a pilha de middleware registrada no boot, com CSRF, limite e sessão por rota, e o Record registrado pelo derive com colunas, associações, `db/schema.rs` e SQL no dialeto do banco; ferramentas MCP `explain_action` e `explain_model` | Proposta |
| [0055](0055-check-boundaries.md) | `rors check boundaries` (M3.5): análise estática das fronteiras entre fatias (API pública, `slice.toml` com `depends_on` e `public`, domínio puro, `infra` só na composição, ciclos), códigos `RORS-ARCH-001` a `006` e etapa `boundaries` no `verify` | Proposta |
| [0056](0056-benchmark-de-overhead.md) | `rors-bench`: overhead do framework contra o Axum puro, em processo, com a pilha padrão e a pilha sem limite e cabeçalhos; linha de base publicada e clientes simulados para o limite padrão | Proposta |
| [0057](0057-architecture-e-slice-toml-gerado.md) | `[architecture]` no `rors.toml` (M3.6): `enforce_boundaries` decide se a violação de fronteira falha o `verify` e `default_slice_level` dá o nível do `slice.toml` criado por `rors generate slice`; lidas só do `rors.toml`, inválidas falham fechado (`RORS-ARCH-007`) | Proposta |
| [0058](0058-bootstrap-do-host.md) | `rors deploy onprem --bootstrap` (M6.17): prepara cada host como `--admin` com um script idempotente (usuário do app, pastas, `/etc/<app>/env`, unidades, sudoers conferido por `visudo`, `enable`) que nunca sobrescreve; `--dry-run` mostra o script | Proposta |
| [0059](0059-medicao-do-fluxo-de-desenvolvimento.md) | `rors-bench dx`: tempo do CRUD (`new` → `scaffold` → `db setup` → `contracts` → `server`) e do reinício após uma rota nova, com o `rors` de verdade num projeto temporário de N Records; compilação do zero ou reaproveitada e o tamanho do projeto em cada número | Proposta |
| [0060](0060-actions-com-tipo-apagado.md) | Rotas das actions com o tipo apagado: o `#[action]` gera uma função local `fn(Request, Ctx) -> ActionFuture` e `erased_route` instancia o maquinário do Axum uma vez só, para o reinício não crescer com o número de actions | Proposta |
| [0061](0061-rors-bench-de-produtividade.md) | `rors-bench ai`: tarefas do RoRs-Bench com pedido, preparação, testes ocultos e solução de referência; `--validate` confere a suíte e `--agent` mede a taxa de sucesso de um agente qualquer | Proposta |
| [0062](0062-alocacoes-por-requisicao.md) | `rors-bench-allocs`: alocações por requisição de cada pilha contadas com o `dhat` como alocador global (sem `unsafe` próprio), perfil por ponto de alocação e teto no teste de fumaça | Proposta |
| [0063](0063-recarga-de-certificados-no-proxy.md) | `SIGHUP` (`systemctl reload rors-proxy`) recarrega os certificados do proxy sem reiniciar, com as conferências do início; erro mantém os certificados em uso | Proposta |
| [0064](0064-acme-no-proxy.md) | `acme = true` e `[acme]`: o `rors-proxy` emite e renova os certificados por HTTP-01, respondendo o desafio na porta 80; falha mantém o certificado em uso (`RORS-PROXY-006`) | Proposta |
| [0065](0065-firewall-e-node-exporter-no-bootstrap.md) | `[onprem.firewall]` (`ufw` ou `firewalld`) e `[onprem.node_exporter]` no `--bootstrap`: só acrescenta regras, SSH conferido antes de ativar, métricas do host só para `allow_from` | Proposta |
| [0066](0066-e-commerce-de-referencia.md) | E-commerce de referência em `examples/ecommerce`, membro do workspace, feito com `rors new` e os geradores; as lacunas das ferramentas ficam registradas | Proposta |
| [0067](0067-factories-geradas.md) | Factories geradas em `db/seeds/factories.rs` pelo `model`, `resource` e `scaffold`: `<record>_form(n)` e `create_<record>(n, exec)` com dados fictícios válidos, sem macro nem dependência | Proposta |
| [0068](0068-check-sql.md) | `rors check sql`: cada `sql!` registrada na compilação e preparada no banco, sem executar; recusa sai com `RORS-SQL-008` e `arquivo:linha`, falha de conexão com `RORS-DB-003`; sem cache em `.rors/queries/` | Proposta |
| [0069](0069-db-console.md) | `rors db console`: `psql` ou `sqlite3` com a conexão do app, senha em `PGPASSWORD` (nunca na linha de comando), somente leitura fora de `development` e `test` salvo `--write`; `RORS-DB-025` | Proposta |
| [0070](0070-body-depois-da-autorizacao.md) | `rors::Body<T>`: corpo JSON lido e só interpretado em `body.parse()?`, depois do `authorize!` (`403` antes de `422`); usado pelo `scaffold`, pela `api` e pelo e-commerce | Proposta |
| [0071](0071-scaffold-com-dono.md) | `rors g scaffold --owner`: `user:references`, corpo `<Record>Input` sem o dono (vindo da sessão), lista filtrada e policy pelo dono já escrita; o `rors g api` desse Record gera a API com as mesmas regras | Proposta |
| [0072](0072-paginacao-por-cursor.md) | Paginação por cursor: `QueryOf::cursor_page` → `CursorPage<T>` (`items`, `limit`, `next_cursor`) na ordem do `id`, `RORS-DB-026`/`027`; a lista do `rors g api` passa a usá-la | Proposta |
| [0073](0073-tokens-de-api.md) | Tokens de API pessoais: extrator `rors::BearerToken` (RFC 6750) e `rors g api-tokens` (`rors_pat_…`, só o SHA-256 no banco, vencimento, gerenciados só pela sessão, invalidados na troca de senha); as APIs geradas aceitam o token | Proposta |
| [0074](0074-json-schema-dos-contratos.md) | JSON Schema dos contratos (etapa 1 do OpenAPI 3.1): `TsType::json_schema`, `Contract::schema` e `ContractDef.schema` gerados pelo `#[derive(Contract)]`, `rors_contract::schema::components` | Proposta |
| [0075](0075-documento-openapi.md) | Documento OpenAPI 3.1: o `#[action]` lê corpo, query, caminho, token e resposta da assinatura; `GET /api/openapi.json` (`web.openapi_path`) e `openapi.json` no `rors contracts` | Proposta |
| [0076](0076-enums-gravados-como-texto.md) | Enums gravados como texto: `#[derive(DbEnum)]` (snake_case, coluna `string`, valor fora da lista é `RORS-DB-003`) e o campo `enum{a,b}` dos geradores (`<Record><Campo>`, `<select>` no scaffold) | Proposta |
| [0077](0077-idioma-por-query-e-sessao.md) | Idioma da requisição por `?locale` e pela preferência na sessão (`Locale::remember`), antes do `Accept-Language`; chaves `i18n.query_param` e `i18n.session_key`; `Vary: Accept-Language` automático | Proposta |
| [0078](0078-check-i18n.md) | `rors check i18n`: sem compilar, `.ftl` inválido, chave que falta em algum idioma (`RORS-I18N-006`) e chave sem uso em `src/` ou `web/src/` (aviso `RORS-I18N-007`) | Proposta |
| [0079](0079-escopos-encadeaveis.md) | `#[scopes]`: as funções `QueryOf<Self> -> QueryOf<Self>` do `impl` do Record viram métodos encadeáveis pela trait `<Record>Scopes` | Proposta |
| [0080](0080-prioridade-de-jobs.md) | `#[job(priority = N)]` (-100 a 100): maior prioridade primeiro na mesma fila, coluna por `add_job_priority`, `RORS-JOB-008` sem ela | Proposta |
| [0081](0081-has-many-through.md) | `has_many(T, through = J)`: navegação, `has`/`exists` e `.with` por um Record de junção, chaves `fk` e `target_fk` conferidas na compilação | Proposta |
| [0082](0082-escopo-e-ordem-de-associacoes.md) | `scope = "fn"` e `order = "coluna desc"` em `has_many`/`has_one`: valem na navegação, no `.with` e (o escopo) em `has`/`exists` | Proposta |
| [0083](0083-rors-impact.md) | `rors impact [arquivos…] [--diff [ref]] [--json]`: fatias alteradas e dependentes, rotas, testes e comandos, sem compilar; `rors test --impact` roda esses testes | Proposta |
| [0084](0084-contador-de-n-mais-1.md) | `rors_db_n_plus_one_total{http_request_method,http_route}` no `/metrics`: os N+1 detectados, com o detector em `warn` ou `raise` | Proposta |
| [0085](0085-update-all.md) | `update_all([col.set(v), col.increment(n)], &db)`: alteração em massa num só `UPDATE`, sem filtro `RORS-DB-028`, `update_all_rows` explícito | Proposta |
| [0086](0086-agregacoes-simples.md) | `sum`, `avg`, `min` e `max` na consulta: `None` sem linhas, tipos pelas traits seladas `Numeric` e `Ordered` | Proposta |
| [0087](0087-lotes.md) | `query.batches(n)` e `lotes.next(&db)`: percorre a consulta em lotes pelo `id`, sem `OFFSET` e com memória limitada | Proposta |
| [0088](0088-upsert.md) | `Record::upsert(form).on_conflict(col).update(col).save(&db)`: `INSERT … ON CONFLICT … DO UPDATE` com changeset validado, `RORS-DB-030` | Proposta |
| [0089](0089-insert-all.md) | `Record::insert_all(forms, &db)`: valida todos antes (erros por posição), um `INSERT` por lote e tudo ou nada | Proposta |
| [0090](0090-projecoes-tipadas.md) | `query.select(col)` ou `select((a, b))` (até 4): só as colunas pedidas, no tipo delas, com `all` e `first` | Proposta |
| [0091](0091-group-by.md) | `select((col, count_star(), sum(c))).group_by(col)`: uma linha por grupo, coluna solta fora do grupo é `RORS-DB-031` | Proposta |
| [0092](0092-having.md) | `.having(count_star().ge(2))`: filtra os grupos pelas agregações, condições somadas com `AND` | Proposta |
| [0093](0093-count-distinct.md) | `count(col)` e `count_distinct(col)` na projeção e `query.count_distinct(col, &db)`, sem `NULL` | Proposta |
| [0094](0094-in-query.md) | `col.in_query(Outra::query().filter(..), outras::col)`: `IN (SELECT …)` tipado, `NULL` nunca no conjunto | Proposta |
| [0095](0095-sql-por-dialeto.md) | `m.sql_for(Dialect::Postgres, up, down)`: SQL de migration que só roda num dialeto | Proposta |
| [0096](0096-explain.md) | `query.explain(&db)`: o plano do banco para a consulta, sem executá-la | Proposta |
| [0097](0097-for-update.md) | `for_update` e `skip_locked`: travar as linhas lidas, só dentro de transação (`RORS-DB-032`) | Proposta |
| [0098](0098-exists-por-has-e-in-query.md) | `EXISTS` correlacionado pelo `has` e pelo `in_query`, sem `exists(..)` à parte | Proposta |
| [0099](0099-preload-aninhado.md) | `.with(a.then(b))`: carregamento antecipado aninhado, uma consulta por nível | Proposta |
| [0100](0100-limit-per.md) | `.with(assoc.limit_per(n))`: no máximo N linhas por Record, com `ROW_NUMBER()`; `has_one` traz só uma | Proposta |
| [0101](0101-indice-concorrente.md) | `m.add_index_concurrently`: `CREATE INDEX CONCURRENTLY` fora de transação, sozinho na migration, com limpeza na falha | Proposta |
| [0102](0102-lint-de-records.md) | Lint de migrations contra os Records: coluna ou tabela apagada ainda lida é erro | Proposta |
| [0103](0103-migrations-de-dados.md) | Migrations de dados com `#[data_migration]`: um lote por transação com o cursor, retomáveis, em `db data` | Proposta |
| [0104](0104-generate-data-migration.md) | `rors g data_migration`: arquivo, `mod` e `lib.rs`, com corpo que falha (`RORS-DB-035`) até ser escrito | Proposta |
| [0105](0105-cursor-por-outra-coluna.md) | `cursor_page_by`: paginação por cursor na ordem de outra coluna, com o `id` no empate (`RORS-DB-036`) | Proposta |
| [0106](0106-preload-filtrado.md) | Preload filtrado: `.with(authors::posts.filter(..).order(..).limit_per(n))`, com o escopo da associação mantido | Proposta |
| [0107](0107-join-load.md) | `join_load`: `belongs_to` no mesmo `SELECT` com `LEFT JOIN` sobre a consulta como subconsulta | Proposta |
| [0108](0108-funcoes-de-janela.md) | Funções de janela na projeção: `row_number`, `rank`, `dense_rank` e agregações com `.over(partition_by(..).order(..))` | Proposta |
| [0109](0109-token-csrf-em-formularios.md) | Token contra CSRF em formulários HTML: extrator `CsrfField` e o campo `_csrf_token`, lido e retirado do corpo pelo middleware | Proposta |
| [0110](0110-verify-impact.md) | `rors verify --impact[=ref]`: a etapa `test` só com os testes afetados, pelas regras do `rors impact` | Proposta |
| [0111](0111-duracao-das-operacoes-no-banco.md) | `db_client_operation_duration_seconds` no `/metrics`: histograma por operação, com contadores atômicos de processo | Proposta |
| [0112](0112-contadores-de-jobs.md) | `rors_jobs_enqueued_total`, `rors_jobs_failed_total` e `rors_jobs_duration_seconds` no `/metrics`, por fila e job, contados no processo | Proposta |
| [0113](0113-isencao-de-csrf-com-sessao.md) | `RORS-SEC-001`: o boot recusa uma isenção de CSRF que cobre action que muda estado e recebe a sessão | Proposta |
| [0114](0114-rors-server-no-worker.md) | `rors server --no-worker` desliga o worker embutido pela variável `RORS__JOBS__WORKER_IN_SERVER` | Proposta |
| [0115](0115-join-load-has-one.md) | `join_load` para `has_one`, por subconsulta correlacionada no `ON`, e `JoinQuery<R, A>` com a trait `JoinLoad` | Proposta |
| [0116](0116-join-load-com-with.md) | `JoinQuery::with`: o join e depois as associações do `with` para os mesmos Records, em `With<R, (alvo, carregado)>` | Proposta |
| [0117](0117-permissions-policy.md) | `Permissions-Policy` em toda resposta, negando hardware e pagamento por padrão; `security.headers.permissions_policy` | Proposta |
| [0118](0118-trusted-types.md) | `security.headers.trusted_types` acrescenta `require-trusted-types-for 'script'` à CSP; desligado por padrão | Proposta |
| [0119](0119-relatorio-de-violacoes-da-csp.md) | `report-uri /_rors/csp-report` na CSP, endpoint que guarda só diretiva, origem e path, log limitado e `rors_csp_violations_total` | Proposta |
| [0120](0120-penalidade-exponencial.md) | `penalty = "exponential"` nas regras de limite: bloqueio de uma janela que dobra a cada estouro, até 24 h | Proposta |
| [0121](0121-limite-por-action.md) | `action = ".."` nas regras de limite: vale para o método e a rota da action, com a precedência do roteador | Proposta |
| [0122](0122-ferramentas-mcp-desligadas.md) | `[ai.mcp.tools] disable`: ferramentas do `rors mcp` somem da lista e são negadas (`RORS-AI-014`), lidas só do `rors.toml` | Proposta |
| [0123](0123-skills-desligadas.md) | `[ai.skills] disable`: skills saem do conjunto efetivo e o `rors ai sync` apaga a cópia instalada não editada | Proposta |
| [0124](0124-orcamento-de-tamanho-de-arquivo.md) | Etapa `budgets` no `rors verify`: aviso `RORS-AI-015` para `.rs` de `src/` acima de `ai.budgets.max_file_lines` (400) | Proposta |
| [0125](0125-orcamento-de-tamanho-de-funcao.md) | `ai.budgets.max_fn_lines` (60) na etapa `budgets`: aviso `RORS-AI-016` por função longa, testes de fora | Proposta |
| [0126](0126-agents-md-da-fatia.md) | `AGENTS.md` de cada fatia com bloco gerado do `slice.toml`, mantido pelo `rors ai sync`; deriva é aviso `RORS-AI-010` na etapa `context` | Proposta |
| [0127](0127-adaptadores-copilot-e-cursor.md) | `[ai] adapters`: o `rors ai sync` instala `.github/copilot-instructions.md` e `.cursor/rules/rors.mdc`, que apontam para o `AGENTS.md` | Proposta |
| [0128](0128-agents-md-do-frontend.md) | `web/AGENTS.md` com bloco gerado das páginas e componentes de `web/src`, no mesmo ciclo do `AGENTS.md` da fatia | Proposta |
| [0129](0129-zonas-protegidas.md) | `[ai.protected]`: a etapa `protected` do `rors verify` falha com `RORS-AI-001` sem `Approved-By:` nos commits | Proposta |
| [0130](0130-codeowners-das-zonas-protegidas.md) | `ai.protected.owners`: o `rors ai sync` mantém um bloco das zonas no `.github/CODEOWNERS` (aviso `RORS-AI-017`) | Proposta |
| [0131](0131-pacote-de-contexto.md) | `rors ai context` e `context_pack`: fatias escolhidas pelos termos da tarefa, com convenções, rotas, memórias e código dentro do orçamento | Proposta |
| [0132](0132-relatorio-de-proveniencia.md) | `rors ai report`: commits com IA, revisados e aprovados, pelos trailers `Co-Authored-By`, `AI-Session`, `Reviewed-By` e `Approved-By` | Proposta |
| [0133](0133-consolidacao-de-memorias.md) | `rors ai memory compact`: sugere fundir memórias parecidas do mesmo tipo e escopo e remover as obsoletas, sem alterar arquivos | Proposta |
| [0134](0134-rors-fix.md) | `rors fix` e a ferramenta MCP `fix`: `cargo fmt` e as sugestões `MachineApplicable` do clippy, com os arquivos alterados; o clippy exige git | Proposta |
| [0135](0135-testes-exigidos-por-tipo-de-mudanca.md) | `ai.quality.require_tests_for`: a etapa `quality` do `rors verify` avisa (`RORS-AI-020`) quando uma action de comando, policy ou domínio muda sem teste da fatia no diff | Proposta |
| [0136](0136-log-de-auditoria.md) | O log de auditoria é o alvo `rors.audit`: no boot, cada proteção desligada em `[security.allow_insecure]` vira um aviso com `event = "security.insecure"`, `env`, `protection` e `reason` | Proposta |
| [0137](0137-check-security.md) | `rors check security`: lista sem compilar as exceções de segurança com o motivo (`allow_insecure`, `csrf_skip`, `skip_authz`); isenção de CSRF sem motivo é `RORS-SEC-004` | Proposta |
| [0138](0138-coep.md) | `security.headers.coep`: `Cross-Origin-Embedder-Policy` opcional (`require-corp` ou `credentialless`), desligado por padrão; outro valor é `RORS-SEC-004` | Proposta |
| [0139](0139-body-limit-por-action.md) | `#[action(.., body_limit = "10MB")]`: limite do corpo por action, conferido na compilação (até 1 GiB); acima dele, `413` com o novo `RORS-WEB-413` | Proposta |
| [0140](0140-timeout-por-action.md) | `#[action(.., timeout = "60s")]`: prazo da action, maior ou menor que o `web.timeout`, conferido na compilação (1 ms a 10 min) | Proposta |
| [0141](0141-rate-limit-por-action.md) | `#[action(.., rate_limit = "5/min")]`: limite por IP só na rota da action, como a regra `action = ".."` da configuração, conferido na compilação | Proposta |
| [0142](0142-limite-de-requisicoes-simultaneas.md) | `web.max_concurrent_requests` (padrão 1024): acima do limite, `503` com `Retry-After: 1` na hora; o health check não conta | Proposta |
| [0143](0143-cors.md) | CORS em `[security.cors]`, desligado sem `origins`; `*` com credenciais e credenciais com origem fora de `csrf.trusted_origins` impedem o boot | Proposta |
| [0144](0144-db-query-somente-leitura.md) | `db query` e a ferramenta MCP `db_query`: SQL somente leitura (texto conferido, transação `READ ONLY` ou `query_only`, cursor), só em development/test, até 1000 linhas e colunas sensíveis mascaradas | Proposta |
| [0145](0145-previews-de-email.md) | Previews de e-mail com `#[mail_preview]`: função com dados fictícios, nome pelo caminho da função, renderizada no painel `/_rors/mail` sem enviar; o `rors g mailer` gera um por e-mail | Proposta |
| [0146](0146-assunto-de-email-traduzido.md) | `rors g mailer` com I18n: o assunto vem de `t!(locale, "<fatia>-mail-<email>-subject")`, a chave em `config/locales/<idioma>/mailers.ftl` de cada idioma, e `to_mail` recebe o `Locale` | Proposta |
| [0147](0147-docker-compose-de-desenvolvimento.md) | `rors generate compose`: `deploy/docker-compose.yml` de desenvolvimento com Mailpit e o PostgreSQL local, credenciais de `PGUSER`/`PGPASSWORD` (sem padrão) e portas só em `127.0.0.1` | Proposta |
| [0148](0148-soft-delete.md) | Soft delete com `#[record(soft_delete)]`: `deleted_at` esconde a linha das consultas e associações, `with_deleted`/`only_deleted`, `restore` e `hard_delete` | Proposta |
| [0149](0149-cors-expose-headers.md) | `security.cors.expose_headers`: `Access-Control-Expose-Headers` para origens aceitas, padrão vazio, sem `*` nem `set-cookie` | Proposta |
| [0150](0150-many-to-many.md) | `many_to_many(Alvo, join_table = "..")`: muitos-para-muitos por tabela de junção sem Record, com navegação, `has`/`exists`, `with` e `link`/`unlink` idempotentes no descritor | Proposta |
| [0151](0151-rate-limit-por-token.md) | Chave `token` no rate limit (o Bearer, ao lado da regra por IP) e credenciais (`authorization`, `cookie`, `x-api-key`) só como hash na chave | Proposta |
| [0152](0152-logs-tail.md) | Últimas 500 linhas de log em memória no painel (`<panel.path>/api/logs`, só com o painel ligado) e a ferramenta MCP `logs_tail`, com `level` e `contains` | Proposta |
| [0153](0153-traces-search.md) | `traces_search` no MCP: requisições recentes do painel com as consultas e os logs de cada uma, ligados pelo `request_id` do span `request` | Proposta |
| [0154](0154-belongs-to-poly.md) | `belongs_to_poly(nome: [A, B])`: colunas `<nome>_type` e `<nome>_id`, enum gerado dos alvos com `match` exaustivo, navegação e filtros `is`/`of_type` | Proposta |
| [0155](0155-join-tipado.md) | Join tipado no query builder: `query.join(belongs_to)` com `INNER JOIN` entre subconsultas, `filter`/`order`/`select` nas duas tabelas pela marca `OnBase`/`OnJoined` | Proposta |
| [0156](0156-indice-na-coluna.md) | `Column::index()` na migration: `idx_<tabela>_<coluna>` criado logo depois da coluna e apagado antes dela no rollback | Proposta |
| [0157](0157-replica-de-leitura.md) | Réplica de leitura: `database.reader_url` e `db.reader()`, escolhida por consulta, com o primário como padrão | Proposta |
| [0158](0158-changeset-aninhado.md) | `#[changeset(nested)]`: changesets compostos, preparados e validados com o de fora, erros em `itens.0.campo`, gravação explícita na transação | Proposta |
| [0159](0159-lint-de-sql-com-coluna-apagada.md) | `db lint`: aviso `sql_reads_removed_column` para `sql!` que cita tabela ou coluna apagada pelas migrations | Proposta |
| [0160](0160-rate-limit-por-parametro.md) | Chave `query:<nome>` no limite de requisições: valores do parâmetro decodificados e só como hash | Proposta |
| [0161](0161-explain-analyze.md) | `explain_analyze`: o plano com a execução real (`EXPLAIN ANALYZE`; no SQLite, plano mais linhas e tempo) | Proposta |
| [0162](0162-gravacao-aninhada.md) | `create_nested`: o changeset de fora e os de dentro (`nested(foreign_key = ..)`) numa transação | Proposta |
| [0163](0163-etag.md) | `ETag` automático nas respostas `200` de `GET` e `304` com `If-None-Match` (`web.etag`) | Proposta |
| [0164](0164-deprecation-e-sunset.md) | `Deprecation`, `Sunset` e `Link` nos prefixos de `[[web.deprecations]]` | Proposta |
| [0165](0165-metricas-de-runtime.md) | Métricas do runtime Tokio e do processo (memória e CPU no Linux) no `/metrics` | Proposta |
| [0166](0166-if-match.md) | `If-Match` com `412` e `428`: `IfMatch` e `ETag::of_json` para a concorrência otimista | Proposta |
| [0167](0167-idempotency-key.md) | `Idempotency-Key` em `POST` e `PATCH`: a repetição recebe a resposta guardada (`web.idempotency`) | Proposta |
| [0168](0168-campos-esparsos.md) | Campos esparsos com `?fields=`: o extrator `Fields` e a resposta `Sparse<T>` | Proposta |
| [0169](0169-client-ip.md) | Extrator `ClientIp`: o IP da conexão, e o `X-Forwarded-For` só atrás de proxy declarado | Proposta |
| [0170](0170-respostas-rest.md) | Respostas `NoContent`, `Created<T>` (com `Location`) e `Accepted<T>`, com o status exato no OpenAPI | Proposta |
| [0171](0171-plano-no-painel.md) | Plano das consultas no painel `/_rors`, sem os valores e sem executar (`DatabaseAdmin::plan`) | Proposta |
| [0172](0172-query-plan-no-mcp.md) | Plano das consultas em JSON (`/_rors/api/plan`) e pela ferramenta MCP `query_plan` | Proposta |
| [0173](0173-cookies.md) | `Cookies` e `Cookie` com padrões seguros | Proposta |
| [0174](0174-extrator-idempotency-key.md) | Extrator `IdempotencyKey` | Proposta |
| [0175](0175-idempotency-key-no-openapi.md) | `Idempotency-Key` no documento OpenAPI | Proposta |
| [0176](0176-cabecalho-forwarded.md) | Cabeçalho `Forwarded` (RFC 7239) atrás de proxies confiáveis | Proposta |
| [0177](0177-resposta-download.md) | Resposta `Download` | Proposta |
| [0178](0178-link-da-paginacao.md) | Cabeçalho `Link` na paginação por cursor | Proposta |
| [0179](0179-ordenacao-pedida-pelo-cliente.md) | Ordenação pedida pelo cliente (`?sort=`) | Proposta |
| [0180](0180-filtros-pedidos-pelo-cliente.md) | Filtros pedidos pelo cliente (`?filter[campo][op]=`) | Proposta |
| [0181](0181-quebra-de-compatibilidade-do-openapi.md) | Quebra de compatibilidade do `openapi.json` | Proposta |
| [0182](0182-negociacao-de-conteudo.md) | Negociação de conteúdo (`Accept` e `Negotiate`) | Proposta |
| [0183](0183-traceparent.md) | Propagação do `traceparent` (W3C Trace Context) | Proposta |
| [0184](0184-extrator-headers.md) | O extrator `Headers` | Proposta |
| [0185](0185-link-da-paginacao-por-pagina.md) | O `Link` da paginação por número de página | Proposta |
| [0186](0186-listas-nos-filtros.md) | Listas nos filtros (`filter[campo][in]`) | Proposta |
| [0187](0187-link-e-status-das-tuplas-no-openapi.md) | O `Link` e o status das respostas em tupla no OpenAPI | Proposta |
| [0188](0188-check-security-confere-as-regras-do-boot.md) | O `rors check security` confere as regras que o boot recusaria | Proposta |
| [0189](0189-escopos-dos-tokens-de-api.md) | Escopos dos tokens de API (`read` e `write`) | Proposta |
| [0190](0190-papel-all.md) | O papel `all`: tudo num processo | Proposta |
| [0191](0191-redacted-debug.md) | `#[derive(RedactedDebug)]` e `#[sensitive]` | Proposta |
| [0192](0192-etapa-security-no-verify.md) | Etapa `security` no `rors verify` | Proposta |
| [0193](0193-ordenacao-e-paginacao-na-query-tipada.md) | Ordenação na query tipada e cursor preso à ordem | Proposta |
| [0194](0194-filtros-na-query-tipada.md) | Filtros declarados na query tipada | Proposta |
| [0195](0195-pagina-do-openapi.md) | Página HTML do OpenAPI em `/api/docs` | Proposta |
| [0196](0196-api-client-ts.md) | Cliente tipado `api-client.ts` | Proposta |
| [0197](0197-redacao-dos-campos-dos-logs.md) | Redação dos campos sensíveis dos logs | Proposta |
| [0198](0198-limite-de-logs-por-callsite.md) | Limite de eventos de log por callsite | Proposta |
| [0199](0199-campos-esparsos-aninhados.md) | Campos esparsos aninhados | Proposta |
| [0200](0200-amostragem-do-debug.md) | Amostragem dos eventos `debug` e `trace` | Proposta |
| [0201](0201-current-user.md) | Identidade da requisição com `Current<T>` e `MaybeCurrent<T>` | Proposta |
| [0202](0202-idempotencia-compartilhada.md) | `Idempotency-Key` compartilhada entre instâncias | Proposta |
| [0203](0203-tracestate.md) | `tracestate` (W3C) no `TraceContext` | Proposta |
| [0204](0204-trace-no-painel.md) | Trace de cada requisição no painel `/_rors` | Proposta |
| [0205](0205-baggage.md) | Baggage (W3C) no `TraceContext` | Proposta |
| [0206](0206-download-de-arquivo.md) | `Download::file`: arquivo do disco em streaming | Proposta |
| [0207](0207-sticky-reads.md) | *Sticky reads*: leituras no primário depois de uma escrita | Proposta |
| [0208](0208-escopos-por-recurso.md) | Tokens de API restritos a recursos | Proposta |
| [0209](0209-confirmacao-de-email.md) | Confirmação de e-mail com `rors generate email-confirmation` | Proposta |
| [0210](0210-update-nested.md) | `update_nested`: alterar o de fora e trocar os changesets de dentro | Proposta |
| [0211](0211-adaptadores-do-projeto.md) | Adaptadores do projeto com `rors ai adapters add` | Proposta |
| [0212](0212-metricas-da-aplicacao.md) | Métricas da aplicação com `rors::metrics::Counter` | Proposta |
| [0213](0213-gauges-e-histogramas-da-aplicacao.md) | Gauges e histogramas da aplicação | Proposta |
| [0214](0214-generate-decision.md) | `rors generate decision`: ADRs do projeto | Proposta |
| [0215](0215-generate-port.md) | `rors generate port`: portas, adaptadores e falsos | Proposta |
| [0216](0216-generate-page.md) | `rors generate page`: páginas React pelo Bridge | Proposta |
| [0217](0217-generate-monitoring-prometheus.md) | `rors generate monitoring --prometheus` | Proposta |
| [0218](0218-generate-monitoring-grafana.md) | `rors generate monitoring --grafana` | Proposta |
| [0219](0219-slos-como-codigo.md) | SLOs como código: `rors generate monitoring --slo` | Proposta |
| [0220](0220-dashboard-de-slos.md) | Dashboard de SLOs e error budget no `--slo` | Proposta |
| [0221](0221-crypto-inventory.md) | `rors crypto inventory`: CBOM das dependências | Proposta |
| [0222](0222-check-crypto.md) | `rors check crypto` e a etapa `crypto` do `rors verify` | Proposta |
| [0223](0223-security-scan.md) | `rors security scan` | Proposta |
| [0224](0224-deploy-k8s-kustomize.md) | `rors deploy k8s --eject kustomize` | Proposta |
| [0225](0225-keda-no-worker.md) | Worker escalado pela fila com o KEDA | Proposta |
| [0226](0226-dashboards-como-configmap.md) | Dashboards do Grafana como `ConfigMap` | Proposta |
| [0227](0227-imagem-por-digest.md) | Imagem por digest no `rors deploy k8s` | Proposta |
| [0228](0228-gateway-api.md) | `HTTPRoute` do Gateway API no `rors deploy k8s` | Proposta |
| [0229](0229-external-secrets.md) | `ExternalSecret` no `rors deploy k8s` | Proposta |
| [0230](0230-testes-de-fumaca-no-deploy.md) | Testes de fumaça no `rors deploy onprem` | Proposta |
| [0231](0231-worker-queues.md) | `--queues` na CLI do app | Proposta |
| [0232](0232-grupos-de-worker-no-k8s.md) | Grupos de worker no `rors deploy k8s` | Proposta |
| [0233](0233-grupos-de-worker-no-systemd.md) | Grupos de worker no `rors generate systemd` | Proposta |
| [0234](0234-sbom-no-rors-build.md) | SBOM CycloneDX no pacote do `rors build` | Proposta |
| [0235](0235-cbom-no-rors-build.md) | CBOM no pacote do `rors build` | Proposta |
| [0236](0236-escala-do-web-por-rps.md) | Escala do web por requisições por segundo no `rors deploy k8s` | Proposta |
| [0237](0237-canary-com-argo-rollouts.md) | Canary do web com o Argo Rollouts e a análise pelos SLOs | Proposta |
| [0238](0238-rors-build-target.md) | `rors build --target` | Proposta |
| [0239](0239-plataforma-no-deploy-onprem.md) | Plataforma do binário no `rors deploy onprem` | Proposta |
| [0240](0240-espera-por-conexao-do-pool.md) | Espera por conexão do pool no `/metrics` | Proposta |
| [0241](0241-pnpm-audit-no-security-scan.md) | `pnpm audit` no `rors security scan` | Proposta |
| [0242](0242-security-scan-no-mcp.md) | `security_scan` no MCP | Proposta |
| [0243](0243-check-crypto-fora-de-src.md) | `rors check crypto` fora de `src/` | Proposta |
| [0244](0244-recarga-do-certificado-no-https-embutido.md) | Recarga do certificado no HTTPS embutido | Proposta |
| [0245](0245-reinicios-anotados-nos-dashboards.md) | Reinícios anotados nos dashboards e espera por conexão no Grafana | Proposta |
| [0246](0246-versao-do-app-nas-metricas.md) | Versão do app no `/metrics` e deploys anotados | Proposta |
| [0247](0247-commit-no-binario.md) | Commit do build no `/metrics` | Proposta |
| [0248](0248-commit-na-imagem-docker.md) | Commit do build na imagem do `rors build --docker` | Proposta |
| [0249](0249-rotulos-oci-na-imagem.md) | Rótulos OCI na imagem do `rors build --docker` | Proposta |
| [0250](0250-versao-e-commit-no-log-de-inicio.md) | Versão e commit no log de início do servidor | Proposta |
| [0251](0251-versao-e-commit-no-inicio-do-worker.md) | Versão e commit no início do `worker` e do `scheduler` | Proposta |
| [0252](0252-action-e-fatia-nas-metricas-http.md) | Action e fatia nas métricas HTTP | Proposta |
| [0253](0253-slo-por-fatia-tipo-e-action.md) | SLO por fatia, tipo e action | Proposta |
| [0254](0254-paineis-por-fatia.md) | Painéis por fatia no dashboard Visão geral | Proposta |
| [0255](0255-n-mais-1-por-fatia.md) | N+1 por fatia no dashboard Banco | Proposta |
| [0256](0256-variavel-de-fatia-no-dashboard.md) | Variável de fatia na Visão geral | Proposta |
| [0257](0257-check-crypto-no-workspace.md) | `rors check crypto` nas crates do workspace | Proposta |
| [0258](0258-check-security-no-workspace.md) | `rors check security` nas crates do workspace | Proposta |
| [0259](0259-orcamentos-no-workspace.md) | Orçamentos de tamanho nas crates do workspace | Proposta |
| [0260](0260-props-compartilhadas.md) | Props compartilhadas do Bridge | Proposta |
| [0261](0261-flash.md) | Flash na sessão | Proposta |
| [0262](0262-layout-com-flash-no-projeto.md) | Props compartilhadas e layout com flash no projeto gerado | Proposta |
| [0263](0263-flash-no-scaffold.md) | Flash nas escritas do scaffold | Proposta |
| [0264](0264-usuario-nas-props-compartilhadas.md) | Usuário logado nas props compartilhadas pelo `rors g auth` | Proposta |
| [0265](0265-partial-reload.md) | Recarga parcial calculada pela action (`PartialReload`) | Proposta |
| [0266](0266-props-adiadas.md) | Props adiadas (`Page::defer` e `<Deferred>`) | Proposta |
| [0267](0267-contexto-de-agentes-do-bridge.md) | Contexto dos agentes para props compartilhadas, flash e props adiadas | Proposta |
| [0268](0268-flash-nas-actions-de-conta.md) | Flash nas actions de conta do `rors g auth` | Proposta |
| [0269](0269-usuario-e-sair-no-layout.md) | Usuário logado e "Sair" no layout do `rors g auth` | Proposta |
| [0270](0270-enums-com-dados-nos-contratos.md) | Enums com dados nos contratos TypeScript | Proposta |
| [0271](0271-flatten-nos-contratos.md) | `#[serde(flatten)]` nos contratos TypeScript | Proposta |
| [0272](0272-genericos-nos-contratos.md) | Tipos genéricos nos contratos TypeScript | Proposta |
| [0273](0273-gravacao-aninhada-em-niveis.md) | Gravação aninhada em mais de um nível | Proposta |
| [0274](0274-agregacoes-no-join.md) | Agregações sobre o join tipado | Proposta |
| [0275](0275-paginate-no-join.md) | `paginate` no join tipado | Proposta |
| [0276](0276-group-by-no-join.md) | `group_by` no join tipado | Proposta |
| [0277](0277-having-no-join.md) | `having` no join tipado | Proposta |
| [0278](0278-ordem-por-agregacao.md) | Ordem por agregação nas projeções | Proposta |
| [0279](0279-or-e-not-no-having.md) | `or` e `not` entre condições de `having` | Proposta |
| [0280](0280-reload.md) | `reload` nos Records | Proposta |
| [0281](0281-exists-e-preload.md) | `exists` e `preload` nos Records | Proposta |
| [0282](0282-join-por-has-many.md) | Join por `has_many` | Proposta |
| [0283](0283-versao-e-commit-em-todo-evento.md) | Versão e commit em todo evento do formato `json` | Proposta |
| [0284](0284-prop-adiada-no-generate-page.md) | Prop adiada no `rors generate page` | Proposta |
| [0285](0285-servico-ambiente-e-papel-em-todo-evento.md) | Serviço, ambiente e papel em todo evento do formato `json` | Proposta |
| [0286](0286-trace-e-request-id-na-raiz-do-log.md) | `trace_id` e `request_id` na raiz da linha `json` | Proposta |
| [0287](0287-join-por-has-one.md) | Join por `has_one` | Proposta |
| [0288](0288-join-por-many-to-many.md) | Join por `many_to_many` | Proposta |
| [0289](0289-join-por-has-many-through.md) | Join por `has_many(.., through = ..)` | Proposta |
| [0290](0290-ordem-por-tupla.md) | Ordem por tupla de critérios | Proposta |
| [0291](0291-tupla-na-ordem-depois-do-select.md) | Tupla na ordem depois do `select` | Proposta |
| [0292](0292-tupla-na-ordem-da-janela.md) | Tupla na ordem da janela | Proposta |
| [0293](0293-last-event-id-e-sse-sem-buffer.md) | `LastEventId` e SSE sem buffer no proxy | Proposta |
| [0294](0294-jsdoc-das-variantes-nos-contratos.md) | JSDoc das variantes e dos campos de variante nos contratos | Proposta |
| [0295](0295-quebras-nas-variantes-dos-enums.md) | Quebras de compatibilidade nas variantes dos enums | Proposta |
| [0296](0296-flatten-num-option-nos-contratos.md) | `flatten` num `Option` nos contratos | Proposta |
| [0297](0297-lifetimes-nos-contratos.md) | Lifetimes nos contratos | Proposta |
| [0298](0298-status-e-texto-nos-testes-de-fumaca.md) | Status e texto nos testes de fumaça | Proposta |
| [0299](0299-build-com-mudancas-nas-metricas.md) | Build com mudanças não commitadas nas métricas | Proposta |
| [0300](0300-limites-de-replicas-do-web-no-k8s.md) | Limites de réplicas do web no Kubernetes | Proposta |
| [0301](0301-limites-de-replicas-do-worker-no-keda.md) | Limites de réplicas do worker no KEDA | Proposta |
| [0302](0302-recursos-dos-conteineres-no-k8s.md) | Recursos dos contêineres no Kubernetes | Proposta |
| [0303](0303-build-com-mudancas-nos-logs.md) | Build com mudanças nos logs `json` | Proposta |
| [0304](0304-recursos-do-job-da-migracao.md) | Recursos do Job da migração no Kubernetes | Proposta |
| [0305](0305-link-first-na-paginacao-por-cursor.md) | `rel="first"` na paginação por cursor | Proposta |
| [0306](0306-passos-do-canary.md) | Passos do canary configuráveis | Proposta |
| [0307](0307-versao-no-exemplo-ecommerce.md) | Versão do app no exemplo `ecommerce` | Proposta |
| [0308](0308-build-com-mudancas-na-imagem.md) | Build com mudanças na imagem do `rors build --docker` | Proposta |
| [0309](0309-campos-esparsos-no-generate-api.md) | Campos esparsos no `rors g api` | Proposta |
| [0310](0310-mensagens-de-conta-no-ftl.md) | Mensagens das actions de conta no `.ftl` | Proposta |
| [0311](0311-recursos-proprios-da-migracao.md) | Recursos próprios do Job da migração | Proposta |
| [0312](0312-pausa-manual-no-canary.md) | Pausa manual no canary | Proposta |
| [0313](0313-deploy-recusa-build-com-mudancas.md) | O deploy recusa um build com mudanças não commitadas | Proposta |
| [0314](0314-recursos-por-grupo-de-worker.md) | Recursos por grupo de worker no Kubernetes | Proposta |
| [0315](0315-replicas-por-grupo-de-worker.md) | Limites de réplicas por grupo de worker no KEDA | Proposta |
| [0316](0316-menu-de-navegacao-do-scaffold.md) | Menu de navegação com as páginas do scaffold | Proposta |
| [0317](0317-pagina-no-menu.md) | Página no menu com `rors g page --nav` | Proposta |
| [0318](0318-erros-de-conta-no-ftl.md) | Mensagens de erro das actions de conta no `.ftl` | Proposta |
| [0319](0319-globs-de-varios-niveis-no-workspace.md) | Globs de vários níveis nos membros do workspace | Proposta |
| [0320](0320-build-com-mudancas-no-inicio.md) | Build com mudanças nos eventos de início | Proposta |
| [0321](0321-unidades-de-memoria-no-k8s.md) | Unidades de memória do Kubernetes nos recursos | Proposta |
| [0322](0322-variavel-de-fatia-no-banco.md) | Variável de fatia no dashboard Banco | Proposta |
| [0323](0323-listener-do-gateway.md) | Listener do Gateway no `HTTPRoute` | Proposta |
| [0324](0324-glibc-no-preflight.md) | A glibc do servidor no `preflight` do deploy | Proposta |
| [0325](0325-websocket-no-rors-proxy.md) | WebSocket no `rors-proxy` | Proposta |
| [0326](0326-regras-impostas-e-evidencia-executavel.md) | Regras impostas por checagem antes de texto, achados de revisão com nível de evidência e avaliação de impacto fora do diff | Proposta |
| [0327](0327-tuneis-no-status-do-proxy.md) | Túneis WebSocket no `status` do `rors-proxy` | Proposta |
| [0328](0328-depreciacao-no-rors-routes.md) | Depreciação no `rors routes` | Proposta |
| [0329](0329-depreciacao-no-painel.md) | Depreciação no painel `/_rors` | Proposta |
| [0330](0330-last-modified.md) | `Last-Modified` e `If-Modified-Since` | Proposta |
| [0331](0331-if-unmodified-since.md) | `If-Unmodified-Since` | Proposta |
| [0332](0332-if-match-no-generate-api.md) | `If-Match` no `update` do `rors g api` | Proposta |
| [0333](0333-if-match-no-delete-do-generate-api.md) | `If-Match` no `delete` do `rors g api` | Proposta |
| [0334](0334-depreciacao-por-action.md) | Depreciação por action no `#[action]` | Proposta |
| [0335](0335-deprecated-no-api-client.md) | `@deprecated` no `api-client.ts` | Proposta |
| [0336](0336-campos-depreciados-nos-contratos.md) | Campos depreciados nos contratos | Proposta |
| [0337](0337-parametros-depreciados-no-openapi.md) | Parâmetros depreciados no OpenAPI | Proposta |
| [0338](0338-prazo-do-job-da-migracao.md) | Prazo do Job da migração no Kubernetes | Proposta |
| [0339](0339-lock-timeout-nas-migrations.md) | Espera máxima por lock nas migrations | Proposta |
| [0340](0340-login-obrigatorio-no-idioma-da-requisicao.md) | Falta de login no idioma da requisição | Proposta |
| [0341](0341-lock-timeout-nas-migrations-de-dados.md) | Espera máxima por lock nas migrations de dados | Proposta |
| [0342](0342-last-modified-no-download.md) | `Last-Modified` no `Download` de arquivos e `Download::revalidate` | Proposta |
| [0343](0343-segundo-join.md) | Segundo join na mesma consulta (`Joined2`) | Proposta |
| [0344](0344-paginate-no-segundo-join.md) | `paginate` no segundo join | Proposta |
| [0345](0345-select-no-segundo-join.md) | `select` no segundo join | Proposta |
| [0346](0346-eventos-de-dominio-pela-fila-de-jobs.md) | Eventos de domínio pela fila de jobs (outbox) | Proposta |
| [0347](0347-fila-por-assinante.md) | Fila por assinante de eventos | Proposta |
| [0348](0348-auditoria-de-records.md) | Auditoria de Records | Proposta |
| [0349](0349-auditoria-das-operacoes-em-massa.md) | Auditoria das operações em massa e da escrita aninhada | Proposta |
| [0350](0350-dual-write-no-expand-contract.md) | `dual_write`: a fase "expand" do expand/contract | Proposta |
| [0351](0351-lint-do-dual-write.md) | `rors db lint` confere a coluna nova do `dual_write` | Proposta |
| [0352](0352-ator-da-auditoria-pela-sessao.md) | O ator da auditoria vem da sessão | Proposta |
| [0353](0353-auditoria-do-upsert.md) | Auditoria do `upsert` | Proposta |
| [0354](0354-orcamento-de-javascript-por-pagina.md) | Orçamento de JavaScript por página no `rors build` | Proposta |
| [0355](0355-orcamento-de-css-por-pagina.md) | Orçamento de CSS por página | Proposta |
| [0356](0356-metricas-dos-eventos-de-dominio.md) | Métricas dos eventos de domínio | Proposta |
| [0357](0357-eventos-no-dashboard-de-jobs.md) | Eventos de domínio no dashboard de jobs | Proposta |
| [0358](0358-orcamento-medido-em-gzip.md) | Orçamento de bundle medido em gzip | Proposta |
| [0359](0359-coluna-json-no-record.md) | Coluna JSON como campo de Record | Proposta |
| [0360](0360-eventos-sse-tipados.md) | Eventos SSE tipados | Proposta |
| [0361](0361-webhooks-recebidos-assinados.md) | Webhooks recebidos com assinatura HMAC conferida | Proposta |
| [0362](0362-entregas-de-webhook-repetidas.md) | Entregas de webhook repetidas pelo id do evento | Proposta |
| [0363](0363-corpo-em-fluxo.md) | Resposta com o corpo gerado aos poucos | Proposta |
| [0364](0364-anexo-no-corpo-em-fluxo.md) | Nome de arquivo no corpo em fluxo | Proposta |
| [0365](0365-tipo-json-nos-geradores.md) | Tipo `json` nos geradores | Proposta |
| [0366](0366-entrega-de-webhook-na-transacao.md) | Id da entrega de webhook na transação do efeito | Proposta |
| [0367](0367-login-por-link.md) | Login por link enviado ao e-mail com `rors generate magic-link` | Proposta |
| [0368](0368-tipo-da-coluna-do-dual-write.md) | `rors db lint` confere o tipo da coluna nova do `dual_write` | Proposta |
| [0369](0369-deprecated-column.md) | `#[record(deprecated_column = "…")]` na fase "switch" do expand/contract | Proposta |
| [0370](0370-sql-com-coluna-marcada.md) | `rors db lint` avisa sobre `sql!` que cita uma `deprecated_column` | Proposta |
| [0371](0371-chave-do-limitador-na-pilha.md) | Chave do limitador na pilha, e camadas encadeadas sem caixa descartadas | Proposta |
| [0372](0372-nonce-da-csp-sem-alocacao.md) | Nonce da CSP no próprio valor, sem alocação | Proposta |
| [0373](0373-escopo-de-policy.md) | Trait `Policy<R>` com `scope`: o que cada um pode ler, filtrado no SQL | Proposta |
| [0374](0374-extrator-load.md) | Extrator `Load<R, P>`: o registro do `{id}` da rota lido pelo escopo da policy | Proposta |
| [0375](0375-load-exige-id-na-compilacao.md) | O `#[action]` recusa um `Load` numa rota sem `{id}` | Proposta |
| [0376](0376-check-authz-confere-leituras.md) | O `check authz` avisa das leituras por `{id}` sem `Load` | Proposta |
| [0377](0377-scaffold-com-dono-le-pelo-escopo.md) | O `scaffold --owner` e a `api` com dono leem pelo escopo da policy | Proposta |
| [0378](0378-referencia-com-dono-pelo-escopo.md) | A referência a um Record com dono é lida pelo escopo do alvo | Proposta |
| [0379](0379-permissoes-do-rbac.md) | `#[derive(Permission)]` e `Permissions<P>`: as permissões do RBAC como tipo | Proposta |
| [0380](0380-generate-rbac.md) | `rors generate rbac`: papéis e permissões no banco | Proposta |
| [0381](0381-revogacao-de-papel-sem-cache.md) | `revoke_role` e permissões lidas sem cache: revogar vale na próxima requisição | Proposta |
| [0382](0382-permissoes-de-um-papel.md) | `set_role_permissions`: trocar as permissões de um papel sem recriá-lo | Proposta |
| [0383](0383-acoes-sensiveis.md) | `#[action(.., sensitive)]`: a decisão que permite também vai para a auditoria | Proposta |
| [0384](0384-acoes-sensiveis-no-check-authz.md) | As ações `sensitive` no `rors routes --json` e no `check authz` | Proposta |
| [0385](0385-ator-nos-eventos-de-autorizacao.md) | O ator (o `subject` da sessão) nos eventos de autorização | Proposta |
| [0386](0386-escopos-por-action.md) | Tokens de API restritos a actions (`"actions"` e `ApiAccess::action`) | Proposta |
| [0387](0387-multi-tenant-por-linha.md) | Multi-tenant por linha (`#[record(tenant = "..")]`, `tenant::with_tenant`) | Proposta |
| [0388](0388-compressao-gzip-das-respostas.md) | Compressão gzip das respostas (`web.compression`) | Proposta |
| [0389](0389-tenant-da-requisicao.md) | O tenant da requisição (`ResolveTenant` e `.tenant::<T>()`) | Proposta |
| [0390](0390-tenant-nos-jobs.md) | O tenant nos jobs (`add_job_tenant`) | Proposta |
| [0391](0391-check-tenant.md) | `check tenant`: Records com tenant e o resolvedor da requisição | Proposta |
| [0392](0392-tenant-nos-jobs-falhos.md) | O tenant nos jobs falhos (`jobs failed` e painel) | Proposta |
| [0393](0393-indice-do-tenant-no-db-lint.md) | A coluna do tenant e o índice dela no `db lint` | Proposta |
| [0394](0394-coluna-do-tenant-obrigatoria.md) | A coluna do tenant que aceita `NULL` no `db lint` | Proposta |
| [0395](0395-indice-unico-por-tenant.md) | O índice único que não inclui o tenant no `db lint` | Proposta |
| [0396](0396-jobs-do-tenant-removido.md) | Os jobs de um tenant removido (`discard_tenant_jobs`) | Proposta |
| [0397](0397-jobs-discard-tenant.md) | `jobs discard --tenant N` na CLI do app | Proposta |
| [0398](0398-jobs-failed-tenant.md) | `jobs failed --tenant N` na CLI do app | Proposta |
| [0399](0399-jobs-retry-tenant.md) | `jobs retry --tenant N` na CLI do app | Proposta |
| [0400](0400-jobs-status-tenant.md) | `jobs status --tenant N` na CLI do app | Proposta |
| [0401](0401-painel-de-jobs-por-tenant.md) | Seção de jobs do painel `/_rors` filtrada por tenant | Proposta |
| [0402](0402-etapa-tenant-no-verify.md) | `rors check tenant` e a etapa `tenant` no `rors verify` | Proposta |
| [0403](0403-tenant-pelo-subdominio.md) | `rors::tenant_subdomain`: o tenant pelo subdomínio de `app.url` | Proposta |
| [0404](0404-generate-tenant.md) | `rors generate tenant`: organizações, membros e o tenant pelo subdomínio | Proposta |
| [0405](0405-model-com-tenant.md) | `rors generate model --tenant`: o Record de uma organização | Proposta |
| [0406](0406-compressao-por-action.md) | `#[action(.., compress = false)]`: a action que não quer gzip | Proposta |
| [0407](0407-vinculos-many-to-many-no-tenant.md) | `link` e `unlink` da `many_to_many` no escopo do tenant | Proposta |
| [0408](0408-descompressao-do-corpo-da-requisicao.md) | Descompressão do corpo da requisição (`web.request_decompression`) | Proposta |
| [0409](0409-descompressao-por-action.md) | `#[action(.., decompress = true\|false)]`: a descompressão de uma action só | Proposta |
| [0410](0410-requisicoes-do-painel-por-tenant.md) | Requisições recentes do painel por tenant | Proposta |
| [0411](0411-resource-com-tenant.md) | `rors generate resource --tenant`: as actions JSON de uma organização | Proposta |
| [0412](0412-contract-aceito-pela-marca.md) | O `drop_column` de uma `deprecated_column` é o contract aceito | Proposta |
| [0413](0413-generate-rename-column.md) | `rors generate rename_column`: as fases "expand" e "migrate" de uma renomeação | Proposta |
| [0414](0414-rename-column-no-mcp.md) | `rename_column` no MCP e no `AGENTS.md` gerado | Proposta |
| [0415](0415-fase-switch-do-rename-column.md) | A fase "switch" do `rename_column`: o campo novo e o `dual_write` invertido | Proposta |
| [0416](0416-leituras-por-id-negadas-no-check-authz.md) | `security.authz.reads_by_id`: as leituras por `{id}` sem decisão podem falhar o `check authz` | Proposta |
| [0417](0417-uuid-como-campo-de-record.md) | `Uuid` como tipo de campo dos Records | Proposta |
| [0418](0418-tipo-uuid-nos-geradores.md) | O tipo `uuid` nos geradores de dados | Proposta |
| [0419](0419-rate-limit-por-tenant.md) | Chave `tenant` no limite de requisições, conferida na camada `Tenant` | Proposta |
| [0420](0420-lint-de-set-not-null.md) | Lint do `SET NOT NULL` escrito à mão (`Lint::SetNotNull`) | Proposta |
| [0421](0421-lint-de-alter-column-type.md) | Lint da troca de tipo de coluna escrita à mão (`Lint::AlterColumnType`) | Proposta |
| [0422](0422-rate-limit-por-usuario.md) | Chave `user` no limite de requisições, conferida na camada `Session` | Proposta |
| [0423](0423-logs-do-painel-por-tenant.md) | Logs do painel por tenant: o campo `tenant` nas linhas, `?tenant=` e o `tenant` do `logs_tail` | Proposta |
| [0424](0424-tenant-no-log-json.md) | O `tenant` na raiz de cada linha do log JSON | Proposta |
| [0425](0425-lint-de-add-column-que-reescreve.md) | Lint do `ADD COLUMN` escrito à mão que reescreve a tabela (`Lint::AddColumnRewrite`) | Proposta |
| [0426](0426-webhooks-enviados.md) | Webhooks enviados: `POST` assinado por job, com proteção contra SSRF (`rors-webhooks`) | Proposta |
| [0427](0427-metricas-dos-webhooks-enviados.md) | Métricas dos webhooks enviados: entregas e falhas por destino e motivo no `/metrics` | Proposta |
| [0428](0428-painel-e-alerta-dos-webhooks-enviados.md) | Painel e alerta dos webhooks enviados no `rors generate monitoring` | Proposta |
| [0429](0429-auditoria-de-destino-aberto-a-redes-privadas.md) | Auditoria no boot do destino de webhook aberto a redes privadas (`RORS-HOOK-005`) | Proposta |
| [0430](0430-check-security-lista-destino-aberto.md) | `rors check security` lista o destino de webhook aberto a redes privadas | Proposta |
| [0431](0431-armazenamento-de-arquivos.md) | `rors-storage`: arquivos por chave validada, serviços `disk` e `memory` | Proposta |
| [0432](0432-limpeza-das-sobras-do-storage.md) | O boot do `disk` limpa as sobras antigas de `.rors-tmp/` | Proposta |
| [0433](0433-gravacao-em-streaming-no-storage.md) | `Storage::put_stream`: gravação em *streaming* com limite por pedaço | Proposta |
| [0434](0434-leitura-em-streaming-e-download-do-storage.md) | Leitura em *streaming* e download de arquivos do storage | Proposta |
| [0435](0435-last-modified-no-download-do-storage.md) | `Last-Modified` no download do storage | Proposta |
| [0436](0436-pedidos-parciais-no-download-do-storage.md) | Pedidos parciais (`Range`, `206`, `416`) no download do storage | Proposta |
| [0437](0437-tipo-attachment-nos-geradores.md) | Tipo de campo `attachment` nos geradores | Proposta |
| [0438](0438-upload-multipart.md) | Upload multipart (`Multipart`, `Part`, `Storage::put_upload`) | Proposta |
| [0439](0439-chave-do-attachment-presa-ao-campo.md) | Chave do `attachment` presa ao prefixo `<tabela>/<campo>/` (`StorageKey::check_in`) | Proposta |
| [0440](0440-upload-no-scaffold.md) | Upload e download de `attachment` no `scaffold` (`uploadFile`, extensão na chave do upload) | Proposta |
| [0441](0441-arquivo-unico-e-descartado.md) | Coluna do `attachment` única e arquivo descartado ao sair do registro (`Storage::discard`) | Proposta |
| [0442](0442-assinatura-sigv4-propria.md) | Assinatura SigV4 própria (`hmac` e `sha2`) como base do serviço `s3` | Proposta |
| [0443](0443-servico-s3.md) | Serviço `s3` no `rors-storage` (`[storage.s3]`, AWS S3, R2, MinIO, Tigris) | Proposta |
| [0444](0444-leitura-do-s3-em-streaming.md) | Leitura do `s3` em *streaming*, com o `Range` pedido ao bucket e `If-Match` | Proposta |
| [0445](0445-docker-no-rors-new.md) | `rors new` cria o `Dockerfile`, o `.dockerignore` e, com PostgreSQL, o compose (`--no-docker` desliga) | Proposta |
| [0446](0446-atalhos-api-e-microservice.md) | Atalhos `--api` e `--microservice` e o preset `microservice` (API com a fila de jobs) | Proposta |
| [0447](0447-layouts-por-pasta.md) | Layouts por pasta de páginas (`pages/<pasta>/layout.tsx`, `rors generate layout`), só visuais | Proposta |
| [0448](0448-envio-em-partes-do-s3.md) | Envio em partes no serviço `s3` (`storage.s3.part_size`), cancelado na falha e no abandono | Proposta |
| [0449](0449-urls-pre-assinadas-do-s3.md) | URLs pré-assinadas para download do `s3` (`presigned_download`, prazo de 1 s a 7 dias, `RORS-STOR-007`) | Proposta |
| [0450](0450-download-pre-assinado-no-scaffold.md) | O download do `scaffold` redireciona para uma URL pré-assinada de 5 minutos no `s3`; `Response` no `prelude` | Proposta |
| [0451](0451-transacao-com-rollback-esperado.md) | `Db::transaction(async \|tx\| …)` e o rollback esperado no erro das transações do framework | Proposta |
| [0452](0452-isolamento-e-savepoints.md) | `Isolation`, `begin_with`/`transaction_with` e `Tx::savepoint` em bloco, com `ROLLBACK TO` esperado | Proposta |
| [0453](0453-envio-direto-ao-bucket.md) | Envio direto ao bucket do `s3` (`presigned_upload` com tamanho, tipo e escrita única assinados, `confirm_upload`) | Proposta |
| [0454](0454-envio-direto-no-scaffold.md) | Envio direto ao bucket no `scaffold` e no `uploadFile` (`start_direct_upload`, `finish_direct_upload`, `upload.ts` trocado enquanto intacto) | Proposta |
| [0455](0455-repeticao-da-transacao-em-conflito.md) | Repetição da transação desfeita por conflito (`RORS-DB-047` com `409`, `transaction_with_retry`, `ErrorCode`) | Proposta |
| [0456](0456-tipo-do-arquivo-pelo-conteudo.md) | Tipo do arquivo pelo conteúdo no upload (`FileKind`, `put_upload_as` com `415`, `Upload::kind`) | Proposta |
| [0457](0457-tipo-do-arquivo-no-envio-direto.md) | Tipo do arquivo no envio direto ao bucket (`start_direct_upload_as` pela extensão, `finish_direct_upload_as` pelos primeiros bytes antes da cópia) | Proposta |
| [0458](0458-tipos-aceitos-no-attachment.md) | Tipos aceitos no campo `attachment` dos geradores (`foto:attachment{png,jpeg}`, constante nas três actions de upload do `scaffold`, `accept` no formulário) | Proposta |
| [0459](0459-upload-no-scaffold-com-dono.md) | Upload no `scaffold` com dono (pasta do usuário no caminho da chave, `<tabela>_files_of` no cadastro e na alteração, download só do dono) | Proposta |
| [0460](0460-listagem-por-prefixo-no-storage.md) | Listagem por prefixo no storage (`Storage::list` paginada por cursor, `ListObjectsV2` no `s3`, sem seguir links no `disk`) | Proposta |
| [0461](0461-limpeza-dos-uploads-orfaos.md) | Limpeza dos uploads órfãos no `scaffold` (job diário `DiscardOrphan<Record>Files`, arquivos com mais de um dia que nenhum registro aponta) | Proposta |
| [0462](0462-cache-em-memoria.md) | Cache de valores em memória (`rors-cache`: `.cache()`, `ctx.cache()`, `fetch` com prazo, serviços `memory` e `null`) | Proposta |
| [0463](0463-cache-no-banco.md) | Cache no banco (`cache.store = "database"`, tabela `rors_cache` compartilhada entre as instâncias, `fetch` que não falha com o banco fora do ar) | Proposta |
| [0464](0464-fetch-com-calculo-unico.md) | `fetch` com cálculo único (as chamadas simultâneas da mesma chave esperam a primeira; `cache.single_flight`) | Proposta |
| [0465](0465-teste-do-s3-num-bucket-real.md) | Teste do `s3` num bucket real (`RORS_TEST_S3_*`, o mesmo roteiro no bucket falso e no real, como o SeaweedFS no Coolify) | Proposta |
| [0466](0466-comando-health.md) | `<app> health`: o healthcheck de um contêiner sem `curl` (`GET web.ready_path` na instância local, sem subir o app) | Proposta |
| [0467](0467-deploy-coolify.md) | `rors deploy coolify --eject compose` (Docker Compose padrão para o Coolify: migrate, web com `health`, worker e PostgreSQL opcional) | Proposta |
| [0468](0468-s3-http-na-rede-interna.md) | O serviço `s3` por HTTP na rede interna (`storage.s3.allow_insecure_http`, só para nome sem ponto, `localhost` ou IP privado) | Proposta |
| [0469](0469-smtp-sem-tls-na-rede-interna.md) | SMTP sem TLS na rede interna (`mailer.smtp.allow_insecure_plaintext`, sem senha) e a regra comum `rors_core::net::is_internal_host` | Proposta |
| [0470](0470-email-no-compose-do-coolify.md) | E-mail no compose do Coolify (SMTP obrigatório com `.mailer()`, `--with-mailpit` com a interface protegida por senha) | Proposta |
| [0471](0471-proxies-confiaveis-no-compose-do-coolify.md) | Proxies confiáveis no compose do Coolify (o `web` confia no `X-Forwarded-For` das redes privadas) | Proposta |
| [0472](0472-endpoint-publico-das-urls-assinadas.md) | Endpoint público das URLs assinadas do S3 (`storage.s3.public_endpoint`, assinadas para o host que o navegador usa) | Proposta |
| [0473](0473-sqlite-em-wal.md) | SQLite em arquivo no modo WAL por padrão (`database.sqlite_journal_mode`) | Proposta |
| [0474](0474-seaweedfs-no-compose-do-coolify.md) | SeaweedFS no compose do Coolify (`rors deploy coolify --with-seaweedfs`, bucket privado criado por um serviço que termina) | Proposta |
| [0475](0475-ca-propria-do-s3.md) | CA própria no S3 (`storage.s3.ca_file`, que substitui as raízes públicas) | Proposta |
| [0476](0476-ca-propria-do-smtp.md) | CA própria no SMTP (`mailer.smtp.ca_file`, que substitui as raízes públicas) | Proposta |
| [0477](0477-cache-separado-por-tenant.md) | Cache separado por tenant (a chave ganha `tenant:<id>:` dentro do escopo; prefixo reservado; `cache.scope_by_tenant`) | Proposta |
| [0478](0478-health-live.md) | `health --live` (a sonda de liveness pelo binário, no `web.health_path`; `--live` só no `health`) | Proposta |
| [0479](0479-prazo-do-cache.md) | Prazo das operações do cache (`cache.timeout`, padrão `1s`; o `fetch` calcula sem esperar o banco travado) | Proposta |
| [0480](0480-metricas-do-cache.md) | Métricas do cache no `/metrics` (`rors_cache_reads_total` e `rors_cache_writes_total` por resultado; a chave nunca vira rótulo) | Proposta |
| [0481](0481-painel-e-alerta-do-cache.md) | Painel e alerta do cache no `rors g monitoring` (taxa de acerto e operações no `database.json`; `RorsCacheFailing` por fração de falhas) | Proposta |
| [0482](0482-porta-e-credenciais-do-smtp-no-compose.md) | Porta e credenciais do SMTP no compose do Coolify (variáveis opcionais quando a configuração não as tem; vazias, sem autenticação) | Proposta |
| [0017](0017-frontend-no-rors-new.md) | Frontend no `rors new` (M4.6): `web/` com React, Vite, Tailwind e `@inertiajs/react` no preset `fullstack`, etapas `contracts` e `web` no `rors verify` e a skill `rors-page` | Proposta |
