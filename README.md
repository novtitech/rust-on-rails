# Rust on Rails (RoRs)

[![CI](https://github.com/novtitech/rust-on-rails/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/novtitech/rust-on-rails/actions/workflows/ci.yml)
[![Licença: MIT OR Apache-2.0](https://img.shields.io/badge/licen%C3%A7a-MIT%20OR%20Apache--2.0-blue.svg)](#licença)
![Rust 2024](https://img.shields.io/badge/rust-edition%202024-orange.svg)
![Estado: MVP em construção](https://img.shields.io/badge/estado-MVP%20em%20constru%C3%A7%C3%A3o-yellow.svg)

> **Produtividade de Rails com o compilador do Rust.** Framework full stack projetado para ser usado por humanos e, principalmente, por agentes de IA: convenções fortes, erros que explicam como corrigir e uma definição de pronto executável (`rors verify`).

---

## Sumário

- [Por que o RoRs](#por-que-o-rors)
- [Estado do projeto](#estado-do-projeto)
- [Começando](#começando)
- [Conceitos em 5 minutos](#conceitos-em-5-minutos)
- [Configuração](#configuração)
- [CLI](#cli)
- [Estrutura do repositório](#estrutura-do-repositório)
- [Documentação de arquitetura](#documentação-de-arquitetura)
- [Contribuindo](#contribuindo)
- [Segurança](#segurança)
- [Licença](#licença)

## Por que o RoRs

| Princípio | O que significa na prática |
|-----------|----------------------------|
| **Convenção que compila** | Geradores criam a estrutura; o compilador e o boot validam rotas, serviços e configuração antes da primeira requisição. |
| **Fatias verticais, não MVC** | Cada funcionalidade vive em `src/features/<fatia>/` (actions, domínio, portas, testes). Não existem controllers: cada caso de uso é uma função. |
| **Padrões fortes, controle total** | Tudo tem um padrão seguro e tudo pode ser configurado, trocado ou desligado. Cada valor mostra de onde veio. |
| **Feito para agentes de IA** | `AGENTS.md` gerado, códigos de erro estáveis (`RORS-*`), saídas `--json` e `rors verify` como critério objetivo de pronto. |
| **Seguro por padrão** | `unsafe` proibido, corpo com campo desconhecido rejeitado (sem *mass assignment*), erros internos sem vazamento em produção. Criptografia pós-quântica NIST planejada desde o núcleo. |

O desenho completo, com a comparação com Rails, Laravel, Phoenix, NestJS, Spring Boot, ASP.NET Core, Axum e Actix, está em [`docs/`](docs/README.md).

## Estado do projeto

**Versão 0.6.0: os marcos M2.6 a M6 (o `rors mcp` e as skills para agentes de IA, segurança e frontend, jobs, e-mail e I18n, observabilidade e deploy) sobre o MVP da 0.4; a 0.6.0 traz o `If-Match` no `rors g api`, a depreciação de rotas e campos até o OpenAPI e o TypeScript e a espera limitada por lock nas migrations.** Ainda não publicado no crates.io; use a partir do código-fonte.

| Marco | Escopo | Situação |
|-------|--------|----------|
| **M1: núcleo** | Configuração em camadas, actions com registro automático, erros problem+json, middleware padrão, testes em memória, CLI | ✅ concluído |
| M2: dados | `rors-record` (PostgreSQL e SQLite), migrations, Records, query builder, `sql!`, geradores | ✅ concluído: M2.1 (conexão, transações, migrations), M2.2 (Records e changesets), M2.3 (query builder), M2.4 (associações), M2.5 (geradores `migration`, `model` e `resource`), M2.6 (`db/schema.rs` e `sql!` verificado) e M2.7 (lint de migrations), os dois últimos ainda não lançados |
| M3: IA | `rors mcp`, skills essenciais e memória versionada do projeto (prontos, não lançados) | concluído |
| M4: segurança e frontend | CSRF por origem, CSP com nonce (M4.1), limite de requisições (M4.2) e senhas com Argon2id (M4.3) o Bridge no servidor (M4.4) os contratos TypeScript gerados (M4.5) o `web/` com React/Vite/Tailwind no `rors new` (M4.6) as sessões com token contra CSRF (M4.7) as sessões no banco (M4.8) o `rors g auth` (M4.9) o `@rors/react` no projeto (M4.10) as páginas de login e cadastro (M4.11) e o HTTPS embutido com X25519MLKEM768 (M4.12), prontos e não lançados | em andamento |
| M5: produto | Jobs em segundo plano com a fila no banco (M5.1), e-mail com envio por job e SMTP com TLS (M5.2) redefinição de senha no `rors g auth` (M5.3) policies simples com `rors check authz` (M5.4) I18n com Fluent conferido na compilação (M5.5) o `rors generate scaffold` com páginas, formulário e policy (M5.6) o `rors generate api` versionado com Resource próprio (M5.7) a unicidade de jobs com `unique_for` (M5.8) os jobs agendados com `cron` (M5.9) o `i18n.ts` com as mensagens dos `.ftl` tipadas no React (M5.10) os templates de e-mail em Askama conferidos na compilação (M5.11) o `rors generate mailer` (M5.12) e o `rors generate job` (M5.13), prontos e não lançados | em andamento |
| M6: observabilidade e deploy | Métricas HTTP em `/metrics` no formato do Prometheus, protegidas por token ou rede liberada (M6.1), o readiness em `/ready` (M6.2), o `rors generate dockerfile` com imagem distroless sem root (M6.3), o `rors build` com pacote e manifest de hashes (M6.4), as unidades systemd com hardening (M6.5), o `rors deploy onprem` por SSH com rollback (M6.6), as métricas de filas de jobs e do pool do banco (M6.7), o painel de desenvolvimento `/_rors` com requisições, rotas, jobs e migrations (M6.8), as consultas por requisição com o detector de N+1, que falha os testes (M6.9), o preview dos e-mails capturados em `/_rors/mail` (M6.10), o `rors-proxy` com troca blue/green depois do `/ready` (M6.11) o deploy sem janela de indisponibilidade por ele (M6.12) a unidade systemd do proxy (M6.13) o HTTPS no proxy com certificado por app e troca de chaves híbrida (M6.14) o `rors server` que recompila ao salvar sem fechar a porta (M6.15) o `rors test` por fatia, com watch e JSON (M6.16) e o `--bootstrap` que prepara o host do deploy (M6.17), prontos e não lançados | em andamento |

Detalhes e versões 1.0 a 3.0 no [roadmap](docs/13-roadmap.md).

## Começando

### Pré-requisitos

- Rust estável (edition 2024), com `rustfmt` e `clippy`
- Git

### Instalação a partir do código-fonte

```bash
git clone https://github.com/novtitech/rust-on-rails.git
cd rust-on-rails
cargo install --path crates/rors-cli      # instala o binário `rors`
rors doctor                               # confere o ambiente
```

### Primeiro projeto

```bash
rors new minha-loja --preset api   # usa o framework do clone (ou --rors-path <caminho>/crates/rors)
cd minha-loja
rors g slice orders
rors g action orders cancel_order --method POST --path "/orders/{id}/cancel"
rors routes          # tabela de rotas
rors server          # http://localhost:3000 (health check em /up)
rors verify          # fmt + clippy + testes + config (--json para agentes e CI)
```

> **Windows / Git Bash:** paths que começam com `/` são convertidos em caminhos do Windows. Use `MSYS_NO_PATHCONV=1` ou rode no PowerShell.

O projeto gerado já vem com `AGENTS.md` (e `CLAUDE.md` apontando para ele), testes de fumaça, configuração por ambiente e `.gitignore` que protege credenciais.

## Conceitos em 5 minutos

### Actions

```rust
use rors::prelude::*;

#[action(GET "/products/{id}", name = "products.show")]
pub async fn show(ctx: Ctx, Path(id): Path<u64>) -> Result<Json<Product>> {
    ctx.get::<dyn ProductRepo>()
        .get(id)
        .map(Json)
        .ok_or_else(|| AppError::not_found(format!("Produto {id} não encontrado.")))
}
```

- A macro registra a action automaticamente; **não existe tabela de rotas para editar**.
- O boot falha com mensagem clara em rota duplicada, nome duplicado, sintaxe `:param` antiga ou rota reservada.
- `GET`/`HEAD` são *queries*; os demais métodos são *commands* (CQRS leve, visível em `rors routes`).

### Erros

Toda falha vira `application/problem+json` ([RFC 9457](https://www.rfc-editor.org/rfc/rfc9457)) com código estável:

```json
{ "type": "about:blank", "title": "Unprocessable Entity", "status": 422,
  "detail": "Os dados enviados são inválidos.", "code": "RORS-VAL-001",
  "errors": { "name": ["é obrigatório"] } }
```

```rust
Validation::new()
    .check("name", !input.name.trim().is_empty(), "é obrigatório")
    .check("price_cents", input.price_cents >= 0, "não pode ser negativo")
    .finish()?;
```

JSON malformado, `content-type` ausente, campo desconhecido, id inválido, timeout e pânico também viram respostas tipadas (400, 415, 422, 404, 503 e 500), nunca uma página genérica.

### Portas e adaptadores

```rust
pub trait ProductRepo: Send + Sync { fn get(&self, id: u64) -> Option<Product>; /* ... */ }

pub fn app() -> rors::AppBuilder {
    rors::App::builder()
        .root(rors::project_root!())
        .settings::<Settings>()                                    // [settings] validado no boot
        .provide::<dyn ProductRepo>(Arc::new(InMemoryProducts::seeded()))
        .require::<dyn ProductRepo>()                              // boot falha se faltar
}
```

### Testes sem abrir portas

```rust
#[tokio::test]
async fn creates_a_product() {
    let app = TestApp::new(hello::app());
    let res = app.post_json("/products", &json!({"name": "Café", "price_cents": 3500}))
        .await
        .assert_status(StatusCode::CREATED);
}
```

O app de referência [`examples/hello`](examples/hello) mostra tudo isso com um CRUD completo, banco SQLite com migrations, Records, changesets, query builder e associações, e 35 testes de integração.

## Configuração

Camadas, da menor para a maior prioridade:

```
padrões do framework → rors.toml → config/default.toml → config/<env>.toml → RORS__SECAO__CHAVE → linha de comando
```

```bash
rors config show server.port --origin
# server.port = 4000
#   ├─ padrão do framework (defaults 0.1) → 3000
#   ├─ rors.toml → 3000
#   └─ variável de ambiente RORS__SERVER__PORT → 4000   ← efetivo

rors config explain web.timeout
rors config check          # valida config, serviços e rotas sem subir o servidor
```

O banco fica em `[database]` (`url` e `[database.pool]`). A URL é sensível: `config show` e `config explain` a mostram mascarada (`postgres://app:****@db/loja`); em produção, defina-a por `RORS__DATABASE__URL`.

Chaves desconhecidas são erro, com sugestão (`web.timout` → "você quis dizer `web.timeout`?"). A configuração da própria aplicação fica em `[settings]` e é desserializada numa struct tipada no boot.

## CLI

| Comando | Descrição |
|---------|-----------|
| `rors new <nome> [--preset fullstack\|api\|minimal]` | Cria um projeto |
| `rors generate slice <nome>` | Nova fatia vertical (actions + teste) |
| `rors generate action <fatia> <fn> --method POST --path /x` | Nova action (stub 501 até ser implementada) |
| `rors generate scaffold <Record> campos…` | CRUD com páginas React, formulário, policy e testes (preset `fullstack`) |
| `rors generate api <Record> [--version v1]` | API JSON `/api/v1/...` com Resource próprio, policy e teste, para um Record existente |
| `rors server [--port] [--env]` | Servidor de desenvolvimento |
| `rors routes [--json]` | Tabela de rotas |
| `rors explain action <nome>\|model <Record> [--json]` | Rota, acesso e pilha de middleware efetiva de uma action; colunas, associações, schema e SQL de um Record |
| `rors config show\|explain\|check` | Configuração efetiva, origem e documentação |
| `rors db migrate\|rollback [--steps N]\|status [--json]` | Migrations (feature `sqlite` ou `postgres` do `rors`); `migrate` e `rollback` regeneram `db/schema.rs` |
| `rors db create\|drop\|seed\|setup\|reset\|redo [--json]` | Ciclo de vida do banco: `setup` = create + migrate + seed, `reset` = drop + setup; `drop` e `reset` só em `development` e `test` |
| `rors db schema [--check] [--json]` | Regenera (ou confere) `db/schema.rs`, lido pelo `sql!` na compilação |
| `rors db lint [--json]` | Riscos das migrations para o deploy (rename, drop, índice em tabela existente), sem banco |
| `rors check boundaries [--json]` | Fronteiras entre fatias: só a API pública de outra fatia, domínio puro, `infra` só na composição, sem ciclos (`RORS-ARCH-*`) |
| `rors verify [--json]` | Definição de pronto: fmt, clippy, testes, config, autorização, migrations e frontend |
| `rors doctor` | Diagnóstico do ambiente |

O binário de cada aplicação também aceita `serve`, `routes`, `config ...` e `db ...` diretamente (útil em containers e no deploy).

## Estrutura do repositório

```
rust-on-rails/
├── crates/
│   ├── rors/          # fachada pública: prelude, run, project_root!
│   ├── rors-core/     # configuração em camadas, Ctx, registro de serviços
│   ├── rors-web/      # actions, rotas, erros, extratores, middleware, servidor, TestApp
│   ├── rors-macros/   # #[action], #[migration], #[derive(Record)], #[derive(Changeset)]
│   ├── rors-record/   # camada de dados: Db, Tx, migrations, Records e changesets (SQLite e PostgreSQL)
│   ├── rors-bench/    # overhead contra o Axum puro, tempos do CRUD e do reinício (`dx`) e RoRs-Bench (`ai`)
│   └── rors-cli/      # binário `rors` e templates de projeto
├── examples/hello/    # app de referência (contrato de comportamento)
├── docs/              # arquitetura e decisões (17 documentos)
└── .github/           # CI, templates de issue e PR
```

## Documentação de arquitetura

| Tema | Documento |
|------|-----------|
| Visão, objetivos e filosofia | [01-visao-geral](docs/01-visao-geral.md) |
| Por que não MVC; arquitetura escolhida | [02-analise-arquitetural](docs/02-analise-arquitetural.md) |
| Camadas, crates e fluxo de requisição | [03-arquitetura-interna](docs/03-arquitetura-interna.md) |
| ORM e bancos de dados | [04-camada-de-dados](docs/04-camada-de-dados.md) |
| Frontend (React, SSR, islands, Leptos) | [05-frontend](docs/05-frontend.md) |
| Segurança e criptografia pós-quântica | [09-seguranca](docs/09-seguranca.md) |
| IA nativa (MCP, skills, memória) | [14-ia-nativa](docs/14-ia-nativa.md) |
| Configuração e modularidade | [17-configuracao-e-modularidade](docs/17-configuracao-e-modularidade.md) |

Índice completo em [`docs/README.md`](docs/README.md).

## Contribuindo

Contribuições são bem-vindas! Leia o [guia de contribuição](CONTRIBUTING.md) antes de abrir um PR. Em resumo:

- trabalhe a partir de `develop` e abra o PR para `develop`; `main` só recebe PRs de release e hotfix;
- commits no padrão [Conventional Commits](https://www.conventionalcommits.org/pt-br/);
- `cargo fmt`, `cargo clippy -- -D warnings` e `cargo test` verdes;
- documentação e mensagens em português (pt-BR).

Este projeto segue um [Código de Conduta](CODE_OF_CONDUCT.md). Agentes de IA que colaboram no repositório devem seguir o [`AGENTS.md`](AGENTS.md).

## Segurança

Não abra issue pública para vulnerabilidades. Veja a [política de segurança](SECURITY.md).

## Licença

Licenciado, à sua escolha, sob:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) ou <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) ou <https://opensource.org/licenses/MIT>)

Salvo declaração explícita em contrário, qualquer contribuição submetida intencionalmente para inclusão neste projeto, conforme definido na licença Apache-2.0, será licenciada duplamente como acima, sem termos ou condições adicionais.
