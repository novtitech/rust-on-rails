# Rust on Rails (RoRs)

> Produtividade de Rails com o compilador do Rust. Framework full stack projetado para ser usado por humanos e, principalmente, por agentes de IA.

**Estado:** marco 1 do MVP (`0.1.0`): núcleo web, configuração em camadas, actions descobertas automaticamente, testes em memória e CLI. Ainda não publicado no crates.io.

A arquitetura completa (17 documentos) está em [`docs/`](docs/README.md).

## Experimente em 1 minuto

```bash
cargo build -p rors-cli                     # gera target/debug/rors(.exe)
rors new minha-loja --preset api            # usa o framework deste repositório (path)
cd minha-loja
rors g slice orders                         # nova fatia vertical
rors g action orders cancel_order --method POST --path "/orders/{id}/cancel"
rors routes                                 # tabela de rotas (query/command)
rors server                                 # http://localhost:3000
rors verify                                 # fmt + clippy + testes + config (--json para agentes)
```

> No Git Bash do Windows, paths que começam com `/` são convertidos em caminhos do Windows. Use `MSYS_NO_PATHCONV=1` ou rode no PowerShell.

## Como é uma action

```rust
use rors::prelude::*;

#[action(GET "/products/{id}", name = "products.show")]
pub async fn show(ctx: Ctx, Path(id): Path<u64>) -> Result<Json<Product>> {
    let repo = ctx.get::<dyn ProductRepo>();
    repo.get(id).map(Json).ok_or_else(|| AppError::not_found("produto não encontrado"))
}
```

Não existe tabela de rotas para editar: a macro registra a action no link (via `linkme`), e o boot valida duplicatas, sintaxe e rotas reservadas. O exemplo completo (CRUD, ports & adapters, validação, 17 testes de integração) está em [`examples/hello`](examples/hello).

## O que já existe

| Crate | Conteúdo |
|-------|----------|
| [`rors-core`](crates/rors-core) | Configuração em camadas (padrões → `rors.toml` → `config/default.toml` → `config/<env>.toml` → `RORS__SECAO__CHAVE` → linha de comando) com **origem de cada valor**, chaves desconhecidas como erro (com sugestão), `[settings]` tipado da aplicação, `Ctx` e registro de serviços (ports → adapters) |
| [`rors-web`](crates/rors-web) | Actions, `RouteTable` validada, erros `application/problem+json` (RFC 9457) com códigos estáveis `RORS-*`, extratores que nunca vazam 500, middleware padrão (request id UUIDv7, tracing, timeout → 503, pânico → 500), servidor com shutdown gracioso, `TestApp` em memória |
| [`rors-macros`](crates/rors-macros) | `#[action(MÉTODO "/path", name = "...")]` com validação em tempo de compilação |
| [`rors`](crates/rors) | Fachada: `rors::prelude::*`, `rors::run`, `project_root!()` |
| [`rors-cli`](crates/rors-cli) | `new`, `generate slice/action`, `server`, `routes`, `config show/explain/check`, `verify [--json]`, `doctor` |

Todo binário de aplicação também responde a `serve`, `routes [--json]`, `config show [chave] [--origin] [--json]`, `config explain <chave>` e `config check`.

## Desenvolvimento do framework

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
```

Próximos marcos (ver [roadmap](docs/13-roadmap.md#133-mvp-versão-0x-8-meses)): `rors-record` (PostgreSQL/SQLite, migrations, scaffold), `rors mcp`, segurança padrão (CSRF, CSP, Argon2id, rate limit), Bridge + React/Vite e `/metrics`.

## Licença

MIT OR Apache-2.0.
