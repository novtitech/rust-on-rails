# 0055. `rors check boundaries`: fronteiras entre fatias verificadas (M3.5)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/01](../01-visao-geral.md), [docs/02 §2.4](../02-analise-arquitetural.md#24-regras-de-fronteira-verificadas-por-rors-check-boundaries), [docs/06](../06-estrutura-de-pastas.md), [docs/07](../07-cli.md), [ADR 0025](0025-policies-e-check-authz.md)

## Contexto

A Progressive Slices Architecture (docs/02) promete fronteiras entre fatias verificadas por `rors check boundaries`. As regras são:

- uma fatia só usa a API pública de outra;
- `domain.rs` não depende de banco, web nem I/O;
- adaptadores (`infra/`) só entram na composição;
- não há ciclos.

O `slice.toml` declararia `depends_on` e `public`. Nada disso existia: as regras dependiam de revisão manual. Agentes de IA, em especial, tendem a importar o caminho mais curto até um tipo (`crate::features::catalog::records::Product`), e é esse acoplamento que impede extrair a fatia depois (docs/03, `rors extract crate`).

## Decisão

1. **Análise estática sem compilar.**
   - O `rors check boundaries [--json]` lê `src/features/**/*.rs` com o `syn`, que já é dependência do workspace pelas macros, e resolve cada caminho de `use` e de expressão: `crate::`, o nome do crate, `self::`, `super::` e os apelidos criados por `use`.
   - Fatia é `src/features/<nome>.rs` ou `src/features/<nome>/mod.rs`.
   - Links simbólicos não são seguidos; os limites são 5 000 arquivos e 1 MiB por arquivo.
   - Um arquivo com erro de sintaxe é pulado com aviso: o `cargo build` mostra o erro.
2. **Regras e códigos** (área nova `ARCH`):
   - `RORS-ARCH-001`: usar um submódulo de outra fatia (`catalog::records::Product`, ou o módulo `catalog::records`, pelos `mod` do `mod.rs` dela), ou um nome fora de `public` no `slice.toml` da outra;
   - `RORS-ARCH-002`: a fatia tem `slice.toml` e usa outra fora de `depends_on`;
   - `RORS-ARCH-003`: `domain.rs` ou `domain/` usa `rors::record`, `rors::prelude`, `rors::axum`, `rors::tokio`, `rors::jobs`, `rors::mailer`, `rors::sql`, `rors::Ctx`, `sqlx`, `axum`, `tokio`, `hyper`, `reqwest`, `std::fs`, `std::net`, `std::process` ou `std::env`. `rors::Result` e `rors::Validation` continuam permitidos;
   - `RORS-ARCH-004`: uma fatia usa `crate::infra`;
   - `RORS-ARCH-005`: `slice.toml` inválido (sintaxe, chave desconhecida, `name` diferente da pasta, `level` fora de 1 a 5, `depends_on` com fatia inexistente);
   - `RORS-ARCH-006`: ciclo no grafo de uso entre fatias, relatado uma vez.
3. **`slice.toml` é opcional.**
   - Sem ele, a API pública é o que o `mod.rs` expõe diretamente (`crate::features::<fatia>::<Item>`).
   - Com ele, `depends_on` e `public` restringem mais.
   - A regra 2 do docs/02 (escrita em Records de outra fatia) fica coberta na prática: os Records só passam a outra fatia se ela os reexportar.
4. **No `rors verify`, a etapa `boundaries`** segue o mesmo critério da `authz`: violação é aviso localmente e falha no CI (`CI` definida). Não compila e leva milissegundos.
5. **Saída:**
   - texto com `arquivo:linha`, a mensagem e "como corrigir";
   - `--json` com `{tool: "check.boundaries", status, slices: [{name, slice_toml, uses}], violations: [{code, file, line, message, fix}], skipped}`;
   - sai com `1` se houver violação.
6. **Fora deste incremento:**
   - `[architecture] enforce_boundaries` (seção ainda reservada);
   - o `slice.toml` gerado pelo `rors generate slice`;
   - o `AGENTS.md` por fatia;
   - caminhos montados por macros de terceiros;
   - módulos com `#[path]` dentro de `src/features`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Visibilidade do Rust (`pub(crate)`, `pub(super)`) | Dentro de um crate, `pub(crate)` vale para todas as fatias, e as regras de `domain` e `infra` não são de visibilidade |
| Uma crate por fatia desde o início | Compilação e ergonomia piores no nível 1. É o destino do `rors extract crate`, não o ponto de partida |
| Análise com o compilador (`rustc` ou `rust-analyzer`) | Exige compilar e dependências pesadas. A análise sintática cobre os caminhos que importam e roda no `verify` sem custo |
| Falhar sempre no `verify` | Projetos existentes quebrariam de uma vez. Falha no CI e aviso local seguem o precedente da `authz` |

## Consequências

- **Positivas:**
  - a arquitetura promete o que verifica;
  - o agente recebe o código, o arquivo e a linha e a correção, no `check` e no `verify`;
  - a extração de fatias para crates passa a ter base.
- **Negativas e riscos:**
  - a análise é sintática: um tipo usado só por inferência, ou por um caminho montado em macro, passa despercebido;
  - um módulo local com o mesmo nome de um crate proibido (`mod tokio` no domínio) gera falso positivo.
- **Migração e compatibilidade:**
  - comando e códigos `RORS-ARCH-*` novos; o `verify` ganha a etapa `boundaries`;
  - o `rors-cli` passa a depender diretamente de `syn` (com `visit`) e de `proc-macro2` (com `span-locations`, para as linhas). Os dois já estavam no `Cargo.lock`.
