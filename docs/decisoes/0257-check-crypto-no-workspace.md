# 0257. `rors check crypto` nas crates do workspace

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0222](0222-check-crypto.md), [ADR 0243](0243-check-crypto-fora-de-src.md), [docs/09 §9.9](../09-seguranca.md)

## Contexto

O `rors check crypto` lia o `build.rs` e as pastas `src/`, `tests/`, `benches/` e `examples/` da raiz do projeto. O `Cargo.toml` gerado pelo `rors new` declara um `[workspace]`, e o comentário dele diz que fatias podem virar crates em `crates/`. O código dessas crates entra no binário, mas ficava fora da conferência. Um MD5 em `crates/legado/src/lib.rs` passava sem achado, e o `rors verify` seguia verde.

## Decisão

1. **O check lê também as crates de `[workspace] members`** do `Cargo.toml` da raiz: o `build.rs` e as mesmas quatro pastas de cada uma, sem as de `[workspace] exclude`.
2. **Formas aceitas em `members`:**
   - um caminho relativo (`tools/gen`);
   - o glob de um nível `pasta/*`, que pega cada subpasta com `Cargo.toml`.
   O `.` é a raiz, que já é lida.
3. **A leitura não sai da raiz do projeto.** Fica de fora, sem erro, um membro:
   - com caminho absoluto, com `..` ou com outro glob (`**`, `?`, `[`);
   - com um link simbólico em qualquer ponto do caminho;
   - numa pasta sem `Cargo.toml`.
   O `cargo build` acusa o membro que não existe.
4. **Uma pasta de código que é link simbólico deixa de ser seguida,** também na raiz, como o `build.rs` desde o ADR 0243.
5. **Limites:** até 256 crates. O limite de arquivos lidos continua o mesmo, somado entre todas.
6. **Fora deste incremento:**
   - os perfis de `rors-crypto` (o `classical`);
   - os demais checks estáticos (`rors check authz`, `rors check boundaries`) nas crates do workspace (o `rors check security` chegou no ADR 0258; o `rors check authz` roda o app e já vê todas as crates);
   - os globs com mais de um nível (chegaram no [ADR 0319](0319-globs-de-varios-niveis-no-workspace.md), com `*` em qualquer parte; o `**` continua de fora).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `cargo metadata --no-deps` para listar os membros | Roda o Cargo e lê manifestos de fora da raiz; o check lê sem compilar e sem processos externos |
| Ler todo `.rs` sob a raiz | Pegaria `target/`, `vendor/` e cópias de dependências, que o ADR 0243 deixou de fora |

## Consequências

- **Positivas:**
  - o código de toda crate do projeto passa pela mesma conferência, inclusive no `rors verify`;
  - um projeto que extrai uma fatia para `crates/` não perde a proteção.
- **Negativas:**
  - um `members` com glob de mais de um nível não é lido. O check não avisa, e a crate fica de fora como antes.

## Verificação

- Testes em `rors-cli/src/crypto_check.rs`:
  - `the_crates_of_a_workspace_are_read_too`: membros literais e por `pasta/*`, o `exclude`, a pasta sem `Cargo.toml` e os caminhos recusados;
  - `a_member_outside_the_project_root_is_not_read`: `../fora` e `./../fora`;
  - `a_workspace_member_behind_a_symlink_is_not_followed` e `a_symlink_in_the_middle_of_a_member_path_is_not_followed`: os links simbólicos.
- Um projeto gerado com `members = [".", "crates/*"]` e um MD5 em `crates/legado`:
  ```text
    ✗ RORS-SEC-030 `md5::compute` (crates/legado/src/lib.rs:1): algoritmo depreciado: use SHA-256 ou mais (hash), HMAC-SHA-256 (MAC) ou um AEAD (AES-GCM)
  ✗ 1 uso(s) de criptografia recusado(s): corrija ou, por decisão revisada, use `// rors:allow-crypto: <motivo>`
  ```
  Antes da mudança, o mesmo projeto passava sem achado.
