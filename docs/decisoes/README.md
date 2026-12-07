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
| [0017](0017-frontend-no-rors-new.md) | Frontend no `rors new` (M4.6): `web/` com React, Vite, Tailwind e `@inertiajs/react` no preset `fullstack`, etapas `contracts` e `web` no `rors verify` e a skill `rors-page` | Proposta |
