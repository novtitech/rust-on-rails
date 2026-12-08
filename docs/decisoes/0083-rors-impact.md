# 0083. `rors impact`: fatias, rotas e testes afetados por uma mudança

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0052](0052-rors-test.md), [ADR 0055](0055-check-boundaries.md), [docs/07](../07-cli.md#rors-impact)

## Contexto

O `rors test --slice <fatia>` roda os testes de uma fatia ([ADR 0052](0052-rors-test.md)), mas quem muda um arquivo (pessoa ou agente) ainda precisa descobrir quais fatias a mudança alcança. Uma fatia pode ser usada por outras pela sua API pública, e um arquivo compartilhado (`src/lib.rs`, `config/`, `db/`) alcança todas. O ADR 0052 deixou os "testes impactados por uma mudança (`rors impact`)" para depois, e a docs/07 já listava o comando como planejado.

## Decisão

1. **`rors impact [arquivos…] [--diff [ref]] [--json]`** lê o projeto sem compilar, como o `rors check boundaries`:
   - com arquivos, usa os dados, relativos à pasta atual ou absolutos. Um caminho fora do projeto é recusado;
   - sem arquivos (ou com `--diff`), usa o Git: `git diff --name-only <ref>` (`HEAD` por padrão) mais os arquivos não rastreados (`git ls-files --others --exclude-standard`). Uma referência que começa por `-` é recusada, para não virar opção do `git`.
2. **Cada arquivo cai em uma classe:**
   - `src/features/<fatia>/…` ou `src/features/<fatia>.rs`: a fatia muda;
   - `tests/<nome>.rs`: esse teste de integração;
   - `web/…`: os testes de `web/`;
   - `docs/`, `.github/`, `*.md` e `LICENSE*`: sem impacto no código;
   - qualquer outro (`src/lib.rs`, `src/features/mod.rs`, `config/`, `db/`, `Cargo.toml`, `build.rs`, uma pasta de `src/features` que não é fatia): afeta todas as fatias (`all`).
3. **Fatias dependentes.** Uma fatia que usa uma fatia afetada, pelo grafo do `rors check boundaries` ([ADR 0055](0055-check-boundaries.md)), também é afetada, de forma transitiva, com `reason = "dependent"` e `via` (as fatias afetadas que ela usa).
4. **Rotas e testes.** Para cada fatia afetada:
   - as rotas são lidas de `#[action(MÉTODO "/caminho", …)]` com `syn`;
   - os testes de integração seguem a convenção do `rors test --slice`: `tests/<fatia>.rs` e `tests/<fatia>_*.rs`.
5. **Saída.** O texto lista as fatias, as rotas, os testes e os comandos que rodam os testes afetados: `rors test --slice <fatia>` por fatia, `cargo test --test <nome>` para testes alterados fora delas, `npm test` em `web/`, ou `rors test` quando tudo é afetado. O `--json` traz `{ tool, changed, all, global, slices: [{ name, reason, via?, routes, tests }], tests, web, ignored, commands }`. O comando é informativo e sai com 0.
6. **A análise é conservadora.** Na dúvida, o arquivo afeta tudo. Um teste unitário fora de `src/features` e o uso de uma fatia por macro ou por texto não aparecem no grafo.
7. **`rors test --impact[=ref]`** roda só os testes afetados pelo que mudou desde `ref` (`HEAD` por padrão): os unitários de cada fatia afetada (`features::<fatia>::`), num `cargo test --test …` os testes de integração afetados, e o `npm test` se `web/` mudou. Quando um arquivo compartilhado muda, roda tudo, como o `rors test`. Sem nada afetado, não roda nada e sai com 0. A referência vai com `=` (`--impact=develop`), para não se confundir com o filtro de nome. Não combina com `--slice` nem com `--watch`.
8. **Fora deste incremento:**
   - a etapa de testes impactados no `rors verify`;
   - impacto por rota nos testes (que teste chama que rota).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Comando dentro do binário do app, com as rotas do `ACTIONS` | Exige compilar o app; o impacto serve justamente antes de compilar, e as rotas estão no código |
| Grafo de dependências do `cargo` | O app é um crate só; o grafo útil é entre fatias, que o `rors check boundaries` já calcula |
| Considerar só as fatias alteradas, sem as dependentes | Uma mudança na API pública de uma fatia quebra quem a usa; rodar só os testes dela esconderia a falha |

## Consequências

- **Positivas:**
  - agentes e pessoas sabem, sem compilar, que fatias, rotas e testes uma mudança alcança, e recebem os comandos prontos;
  - mudanças só de documentação aparecem como sem impacto.
- **Negativas e riscos:**
  - qualquer arquivo fora das fatias marca o app inteiro, o que pode sugerir mais testes que o necessário;
  - dependências que o `syn` não vê (macros, `include!`) não entram no grafo.
- **Migração e compatibilidade:**
  - comando novo, sem mudança no que existe.
