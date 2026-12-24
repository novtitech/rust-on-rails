# Rust on Rails (repositório do framework): guia para agentes e humanos

Documentação, mensagens de erro, comentários e textos de CLI são escritos em **português (pt-BR)**.

## Mapa

- `docs/`: arquitetura e decisões (fonte da verdade do design). Mudou o comportamento? Atualize o documento correspondente.
- `crates/rors-core`: configuração em camadas, `Ctx`, `Services`, `HumanDuration`.
- `crates/rors-web`: actions/rotas, erros problem+json, extratores, middleware, servidor, `run` (CLI embutida do app), `testing::TestApp`.
- `crates/rors-macros`: `#[action]` e `#[migration]` (geram itens nos slices `ACTIONS` e `MIGRATIONS` via `linkme`), `#[derive(Record)]`, `#[derive(Changeset)]` e `#[derive(Job)]` (slice `JOBS`).
- `crates/rors-record`: camada de dados (`Db`, `Tx`, DSL e execução de migrations, Records, changesets, query builder e associações); SQLite e PostgreSQL por feature. O `sqlx` 0.9 exige Rust 1.94 (MSRV do workspace).
- `crates/rors-jobs`: jobs em segundo plano (`Job`, `Perform`, fila na tabela `rors_jobs`, worker), ligado ao app por `.jobs()` e à CLI do app pela porta `JobsAdmin` do `rors-core` (ADR 0022).
- `crates/rors-cron`: expressões cron sem dependências (leitura, conferência e horários em UTC), usadas por `#[job(cron = "…")]` na compilação e pelo agendador do `rors-jobs` (ADR 0046).
- `crates/rors-mailer`: e-mail (`Mail`, `Mailer` com transportes `file`/`memory`/`smtp`, `deliver_later` pelo job `rors.DeliverMail`), ligado ao app por `.mailer()` (ADR 0023).
- `crates/rors-webhooks`: webhooks enviados (`OutgoingWebhook`, `deliver_later` pelo job `rors.DeliverWebhook`, `POST` assinado com HMAC-SHA256 e recusa de endereços que não são públicos), com destinos em `[outgoing_webhooks.<nome>]` (ADR 0426).
- `crates/rors-storage`: arquivos da aplicação (`.storage()`, `ctx.storage()`, `StorageKey` validada, serviços `disk` e `memory`, gravação e leitura em *streaming*, download com `Last-Modified` e `Range`), com `[storage]` na configuração (ADR 0431 a 0436).
- `crates/rors-cache`: cache de valores da aplicação (`.cache()`, `ctx.cache()`, `fetch`/`get`/`put`/`delete` com valores em JSON e prazo, serviços `memory` e `null`), com `[cache]` na configuração (ADR 0462).
- `crates/rors-i18n`: I18n com Fluent (`I18n`, extrator `Locale`), ligado ao app por `.i18n(rors::locales!())`; `locales!` e `t!` (chave e argumentos conferidos na compilação) ficam no `rors-macros` (ADR 0026).
- `crates/rors`: fachada pública; `__private` é detalhe de implementação das macros.
- `crates/rors-proxy`: binário `rors-proxy`, proxy reverso por host com troca blue/green depois do `/ready` e socket de controle Unix (ADR 0038); só Linux.
- `crates/rors-cli`: binário `rors`; templates do projeto gerado em `src/templates.rs`; geradores de dados (`generate migration/model/resource`) em `src/data/`.
- `examples/hello`: app de referência; seus testes de integração são o contrato de comportamento.

## Governança para agentes

Regras, agentes revisores, skills e hooks ficam em [`.claude/`](.claude/README.md) e valem para qualquer ferramenta de IA:

- **Regras:** [`.claude/rules/`](.claude/rules): leia as que se aplicam aos arquivos que vai editar (cada uma declara seus caminhos em `paths:`); `seguranca.md` e `colaboracao-git.md` valem sempre.
- **Antes de concluir:** siga [`.claude/skills/verificando-pronto/SKILL.md`](.claude/skills/verificando-pronto/SKILL.md): sem evidência não há "pronto".
- **Para implementar:** [`implementando-funcionalidade`](.claude/skills/implementando-funcionalidade/SKILL.md); **para revisar:** [`revisando-pr`](.claude/skills/revisando-pr/SKILL.md); **para o que a mudança quebra fora do diff:** [`avaliando-impacto`](.claude/skills/avaliando-impacto/SKILL.md).
- **Erro corrigido pela segunda vez?** Não acrescente texto: use [`corrigindo-recorrencia`](.claude/skills/corrigindo-recorrencia/SKILL.md) para virar tipo, lint ou teste. O que cada regra tem de checagem está em [`.claude/README.md`](.claude/README.md#regras-e-o-que-as-impõe).
- Decisões de arquitetura viram ADR em [`docs/decisoes/`](docs/decisoes/README.md).

## Comandos

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo run -p hello -- routes
cargo deny check          # supply chain (cargo install --locked cargo-deny)
```

## Regras

1. Antes de concluir: testes, clippy com `-D warnings` e fmt, tudo verde.
2. `unsafe` é proibido (lint do workspace).
3. Todo erro voltado ao usuário tem código estável (`RORS-<ÁREA>-<NNN>`) e mensagem que diz como corrigir. Não reutilize nem renumere códigos existentes.
4. Toda chave de configuração nova entra em `KEY_DOCS` (`rors-core/src/config.rs`) com descrição, tipo e versão.
5. Padrões fortes, controle total: todo recurso novo tem padrão seguro e pode ser configurado ou desligado (docs/17).
6. Mudou um template em `rors-cli`? Gere um projeto (`rors new`) e rode `rors verify` nele.
7. Fluxo Git: nunca faça push em `main` (protegida, só via PR). Crie `feat/…`, `fix/…`, `docs/…` a partir de `develop` e abra o PR para `develop`. Commits em Conventional Commits, em pt-BR. Detalhes em [CONTRIBUTING.md](CONTRIBUTING.md).
