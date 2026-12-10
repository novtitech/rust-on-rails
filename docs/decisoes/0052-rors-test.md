# 0052. `rors test` (M6.16)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0051](0051-rors-server-com-reinicio.md), [docs/07](../07-cli.md), [docs/13](../13-roadmap.md)

## Contexto

O MVP (docs/13 §13.3) lista `rors test` entre os comandos da CLI, e o docs/07 mostra `rors test --slice catalog --watch`.

Hoje, quem quer os testes de uma fatia precisa saber onde eles ficam:
- os unitários, em `features::<fatia>::`;
- os de integração, em `tests/<fatia>.rs`.

Os testes do frontend ficam fora do `cargo test`. Agentes precisam de um resultado estruturado sem ler a saída do `cargo`.

## Decisão

1. **`rors test [filtro] [--slice <fatia>] [--watch] [--no-web] [--json]`.**
2. **Sem `--slice`:**
   - `cargo test [filtro]`;
   - o `npm test` em `web/`, se o `web/package.json` tiver o script `test`. O preset `fullstack` ainda não traz um. `--no-web` pula essa etapa.
3. **Com `--slice <fatia>`**, numa fatia que existe:
   - `cargo test --lib features::<fatia>::[filtro]`, que roda os testes unitários dos módulos da fatia, como o teste gerado em `mailers.rs`;
   - `cargo test --test <fatia> --test <fatia>_…`, que roda os testes de integração com o nome da fatia: `tests/<fatia>.rs`, criado pelo `rors g slice`, e `tests/<fatia>_*.rs`.
   - Testes de outros nomes, como `tests/job_*.rs` e `tests/api_v1_*.rs`, só rodam sem `--slice` ou com um filtro.
4. **`--watch`** roda de novo a cada mudança em `src/`, `tests/`, `config/`, `db/migrations/` e nos arquivos do `rors server`. A varredura é a mesma do ADR 0051, e só o Ctrl-C para.
5. **`--json`:**
   - devolve `{ tool, status, steps: [{ name, command, status, seconds, output? }] }`;
   - `output` traz as últimas 80 linhas da saída de uma etapa que falhou;
   - cada etapa tem prazo de 30 min, como no `rors verify`;
   - o código de saída é diferente de zero se alguma etapa falhar.
6. **O `AGENTS.md` gerado** e a skill `rors-debug` passam a indicar o `rors test`.
7. **Fora deste incremento:**
   - testes impactados por uma mudança (`rors impact`, que chegou depois no [ADR 0083](0083-rors-impact.md));
   - `--mem-profile`;
   - Testcontainers;
   - um script `test` no preset `fullstack`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Só documentar os comandos do `cargo` | Funciona, mas cada pessoa e cada agente monta o filtro da fatia de um jeito, e os testes do frontend ficam esquecidos |
| Achar os testes da fatia pelo conteúdo (`features::<fatia>` dentro de `tests/`) | Frágil: um teste que só cita a fatia entraria, e um que usa a rota pelo caminho ficaria de fora. O nome do arquivo é a convenção dos geradores |
| `cargo nextest` | Ferramenta a instalar à parte. O `rors test` funciona com o `cargo` puro |

## Consequências

- **Positivas:**
  - um comando para os testes do projeto ou de uma fatia, com resultado em JSON para agentes;
  - modo watch sem ferramenta externa.
- **Negativas e riscos:**
  - com `--slice`, a seleção dos testes de integração depende do nome do arquivo;
  - o filtro único do `cargo test` vale para os testes de integração inteiros.
- **Migração e compatibilidade:**
  - comando novo;
  - nenhuma chave de configuração e nenhum código de erro novo.
