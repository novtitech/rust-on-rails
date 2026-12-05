# Changelog

Todas as mudanças relevantes do Rust on Rails são registradas aqui.

O formato segue o [Keep a Changelog](https://keepachangelog.com/pt-BR/1.1.0/) e o projeto adota o [Versionamento Semântico](https://semver.org/lang/pt-BR/). Enquanto a versão for `0.x`, versões *minor* podem conter mudanças incompatíveis, sempre listadas em **Incompatível**.

## [Não lançado]

## [0.2.0] - 2026-12-05

### Incompatível

- Lints do workspace passam a proibir `unwrap`, `expect`, `panic!`, indexação que pode estourar, `todo!`, `unimplemented!` e `dbg!` fora de testes, e exigem motivo em `#[allow]`. Código que contribui para o framework precisa usar `?`, `get()` e erros tipados, ou `#[expect(lint, reason = "...")]` para pânicos intencionais. ([#1](https://github.com/novtitech/rust-on-rails/pull/1))
- `DEFAULTS_VERSION` passa a `0.2`; projetos gerados pela CLI declaram `rors = "0.2"` e `defaults_version = "0.2"`. Os valores padrão de configuração não mudaram.

### Adicionado

- Governança para agentes de IA em `.claude/` ([ADR 0002](docs/decisoes/0002-governanca-com-agentes-de-ia.md)): ([#1](https://github.com/novtitech/rust-on-rails/pull/1))
  - 9 rules carregadas por caminho (Rust, API pública, segurança, testes, dependências, CLI e templates, documentação, CI, colaboração Git), baseadas nas Rust API Guidelines, Microsoft Pragmatic Rust Guidelines, ANSSI e OWASP ASVS 5.0;
  - 7 agentes revisores somente leitura (`revisor-rust`, `auditor-seguranca`, `guardiao-arquitetura`, `engenheiro-testes`, `auditor-dependencias`, `revisor-documentacao`, `validador-achados`) com formato comum de achados;
  - 8 skills (`verificando-pronto`, `implementando-funcionalidade`, `revisando-pr`, `auditando-seguranca`, `auditando-colaboracao`, `preparando-release`, `registrando-decisao`, `triando-issue`);
  - hooks que bloqueiam commit e push em `main`/`develop`, force push e pulo de verificações, e formatam arquivos Rust editados.
- Workflows de auditoria contínua: `cargo-deny`, CodeQL (Rust e Actions), revisão de dependências, `zizmor`, OpenSSF Scorecard, regras de PR (título em Conventional Commits; `main` só recebe `release/*` e `hotfix/*`) e revisão por IA opcional. Actions fixadas por SHA. ([#1](https://github.com/novtitech/rust-on-rails/pull/1))
- Política de supply chain em `deny.toml`, `clippy.toml`, `.gitattributes` e CODEOWNERS para arquivos de governança.
- Registro de decisões de arquitetura em `docs/decisoes/` (ADRs 0001 e 0002).
- Licença dupla MIT OR Apache-2.0, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, templates de issue e PR, CI e Dependabot.

### Corrigido

- `rors verify` passa a verificar a formatação só do projeto gerado, e não das dependências locais (`cargo fmt` sem `--all`).
- Mensagem de `rors generate action` mostra o path recebido quando ele não começa com `/`.

## [0.1.0] - 2026-12-05

### Adicionado

- `rors-core`: configuração em camadas (padrões, `rors.toml`, `config/default.toml`, `config/<env>.toml`, `RORS__SECAO__CHAVE`, linha de comando) com origem de cada valor, chaves desconhecidas como erro com sugestão, `[settings]` tipado da aplicação, `Ctx` e registro de serviços.
- `rors-web`: actions com registro automático e tabela de rotas validada no boot, erros `application/problem+json` (RFC 9457) com códigos estáveis `RORS-*`, extratores que nunca vazam 500, middleware padrão (request id, tracing, timeout, captura de pânico), servidor com shutdown gracioso e `TestApp` em memória.
- `rors-macros`: `#[action(MÉTODO "/path", name = "...")]` validado em tempo de compilação.
- `rors-cli`: `new`, `generate slice/action`, `server`, `routes`, `config show/explain/check`, `verify [--json]` e `doctor`.
- `examples/hello`: aplicação de referência com CRUD e 17 testes de integração.
- Documentação de arquitetura em `docs/` (17 documentos).

[Não lançado]: https://github.com/novtitech/rust-on-rails/compare/v0.2.0...develop
[0.2.0]: https://github.com/novtitech/rust-on-rails/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/novtitech/rust-on-rails/releases/tag/v0.1.0
