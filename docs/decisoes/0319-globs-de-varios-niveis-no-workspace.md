# 0319. Globs de vários níveis nos membros do workspace

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/09](../09-seguranca.md), [ADR 0257](0257-check-crypto-no-workspace.md), [ADR 0258](0258-check-security-no-workspace.md)

## Contexto

O `rors check crypto` e o `rors check security` leem as crates de `[workspace] members` sem rodar o Cargo (ADRs 0257 e 0258). Eles aceitavam caminhos relativos e o glob de um nível `pasta/*`. Um workspace organizado por camada (`crates/dominio/pedidos`, `crates/infra/banco`) declara `crates/*/*`, que o Cargo aceita. Esse padrão ficava de fora em silêncio: um MD5 em `crates/dominio/pedidos/src/lib.rs` passava, e o `rors verify` seguia verde. Os dois ADRs deixaram de fora os globs de mais de um nível.

## Decisão

1. **Um `*` pode ocupar qualquer parte do caminho:** `crates/*/*`, `plugins/*/impl/*` e `./libs/*`. Cada `*` casa com uma pasta de verdade do nível, em ordem alfabética, e as outras partes são nomes literais.
2. **As regras de confinamento não mudam.** Fica de fora, sem erro:
   - um padrão com `..`, caminho absoluto, `**`, `?`, `[` ou glob parcial (`x-*`);
   - uma pasta que é link simbólico, em qualquer nível, também a que um `*` encontra.
3. **Limites:**
   - até 4 `*` num padrão;
   - até 4096 pastas por nível, para que um `*` sobre `target/` não varra o disco. Passou disso, o padrão inteiro fica de fora;
   - o limite de 256 crates continua.
4. **Uma função só** (`workspace::members`) serve os dois checks, que ganham o mesmo comportamento.
5. **Fora deste incremento:** o `**` e o glob parcial (`crates/app-*`). O `**` pede um percurso recursivo sem limite natural de profundidade, e os dois são raros em `members`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `cargo metadata --no-deps` | O mesmo motivo do ADR 0257: roda o Cargo e lê manifestos de fora da raiz |
| A crate `glob` | Uma dependência nova para um subconjunto que cabe em poucas linhas; o `**` e as classes de caracteres continuariam pedindo os mesmos limites |

## Consequências

- **Positivas:**
  - um workspace em camadas tem as suas crates conferidas pelos dois checks.
- **Negativas:**
  - um padrão que passa de 4096 pastas num nível fica de fora inteiro, sem aviso, como os padrões recusados.

## Verificação

- **Testes unitários** (`rors-cli/src/crypto_check.rs`):
  - `workspace_globs_may_have_a_star_at_any_level` confere `crates/*/*`, `plugins/*/impl/*` e `./libs/*`, e que ficam de fora uma crate rasa em `crates/*/*`, cinco `*`, `**`, `x-*` e `..`;
  - `a_symlink_matched_by_a_star_in_the_middle_is_not_followed` confere que um link que o `*` do meio encontra não é seguido.
- **Num projeto gerado** com `members = [".", "crates/*/*"]` e a crate `crates/dominio/pedidos`:
  - o `rors check crypto` recusou o `md5::compute` (`RORS-SEC-030`, `crates/dominio/pedidos/src/lib.rs:1`) e, com `// rors:allow-crypto: compatibilidade com o legado`, mostrou o uso como aceito;
  - o `rors check security` listou o `skip_authz` da action da crate: `⚠ skip_authz \`GET /saude\` (crates/dominio/pedidos/src/lib.rs:1): verificação pública`.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - só o glob de um nível, como antes;
  - sem o limite de `*`;
  - o `*` seguindo links simbólicos;
  - o `..` aceito numa parte literal.
