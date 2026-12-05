---
paths:
  - "**/Cargo.toml"
  - "Cargo.lock"
  - "deny.toml"
---
# Dependências e supply chain

Referências: [ANSSI LIBS-*](https://anssi-fr.github.io/rust-guide/checklist.html), [cargo-deny](https://embarkstudios.github.io/cargo-deny/), [RustSec](https://rustsec.org), OWASP A03:2025 (falhas de supply chain).

- `Cargo.lock` é versionado e o CI roda com `--locked` [DENV-CARGO-LOCK].
- Dependência nova exige justificativa no PR: por que não dá para resolver com o que já existe, manutenção ativa, downloads, licença na lista permitida do `deny.toml` (incluir uma nova exige aprovação de mantenedor), `unsafe` interno e número de dependências transitivas que traz (`cargo tree -e normal -p <crate>`).
- Declare dependências compartilhadas em `[workspace.dependencies]` e use `workspace = true` nos crates.
- Versões com requisito explícito (`"1"`, `"0.8"`); nunca `*`. Fontes git ou registros alternativos são proibidos (`deny.toml`).
- Ative só as *features* necessárias (`default-features = false` quando fizer sentido). Features do RoRs são aditivas [M-FEATURES-ADDITIVE, C-FEATURE].
- `cargo deny check` precisa passar. Ignorar um advisory exige `{ id = "RUSTSEC-…", reason = "…" }` no `deny.toml` com prazo de revisão e aprovação de mantenedor.
- Não altere perfis de compilação que desativam verificações (`overflow-checks`, `debug-assertions`) sem ADR [DENV-CARGO-OPTS].
- Atualizações do Dependabot passam pelo mesmo CI; revise o changelog de atualizações *major*.
