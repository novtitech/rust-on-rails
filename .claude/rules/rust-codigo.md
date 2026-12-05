---
paths:
  - "crates/**/*.rs"
  - "examples/**/*.rs"
---
# Código Rust

Baseado nas [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/checklist.html), nas [Microsoft Pragmatic Rust Guidelines](https://microsoft.github.io/rust-guidelines/guidelines/checklist/) e no [guia de Rust seguro da ANSSI](https://anssi-fr.github.io/rust-guide/checklist.html). Os códigos entre colchetes remetem a essas fontes.

## Correção e robustez

- **Sem `unsafe`** (`unsafe_code = "forbid"` no workspace). Exceção só por ADR aprovada, com comentário `// SAFETY:` e teste sob Miri [M-UNSAFE, LANG-UNSAFE].
- Em código de biblioteca e em caminhos de requisição: sem `unwrap()`, `expect()`, `panic!`, `todo!`, `unimplemented!` ou indexação que pode estourar (`v[i]`, `&s[a..b]`). Use `?`, `get()`, `ok_or_else(..)` e erros tipados [LANG-LIMIT-PANIC, LANG-ARRINDEXING]. Pânico é reservado a bug do próprio programa (invariante violada), com mensagem que explica a invariante [M-PANIC-ON-BUG].
- Aritmética com dados externos usa `checked_*`, `saturating_*` ou `try_from`; nada de `as` que trunca silenciosamente [LANG-ARITH].
- Nunca ignore `Result` (`let _ = ...`, `.ok()` sem tratamento) sem comentário explicando por quê.
- `Drop` não entra em pânico [LANG-DROP-NO-PANIC]. Implementações de `Eq`/`Ord`/`Hash` respeitam as invariantes [LANG-CMP-INV].

## Async e concorrência

- Nada bloqueante dentro de `async` (I/O síncrono, `std::thread::sleep`, CPU pesada): use `tokio::task::spawn_blocking` ou APIs async.
- Não segure `MutexGuard` de `std::sync` através de `.await`.
- Considere cancelamento: um future pode ser descartado em qualquer `.await` (timeout do middleware faz isso).
- Laços longos têm pontos de `yield` [M-YIELD-POINTS].

## Erros

- Erros de biblioteca: tipos próprios com `thiserror`, implementando `Error + Send + Sync + 'static` [C-GOOD-ERR]. `anyhow` só em binários (CLI).
- Erros voltados ao usuário: `AppError`/`ConfigError` com código estável `RORS-<ÁREA>-<NNN>` e mensagem que diz como corrigir.
- Detalhes internos (mensagens de dependências, paths, SQL) nunca chegam ao corpo de resposta em produção.

## Estilo

- `rustfmt.toml` do repositório; clippy com `-D warnings`. Silenciar lint exige `#[expect(clippy::x, reason = "...")]`, não `#[allow]` sem motivo [M-LINT-OVERRIDE-EXPECT].
- Logs com `tracing` e campos estruturados (`info!(user_id, "...")`), nunca `println!` em biblioteca [M-LOG-NOT-PRINT, M-LOG-STRUCTURED].
- Prefira tipos a booleanos e strings soltas: `enum` em vez de `bool` em parâmetros, newtypes para ids e unidades [C-CUSTOM-TYPE, C-NEWTYPE].
- Funções curtas e com um propósito; módulos seguem a fatia (`actions`, `domain`, `ports`, `records`).
- Comentários explicam o **porquê**; o código explica o quê.
