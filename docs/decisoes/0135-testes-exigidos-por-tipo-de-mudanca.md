# ADR 0135: `ai.quality.require_tests_for`, testes exigidos por tipo de mudança

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/14 §14.12 traz `[ai.quality] require_tests_for = ["command", "policy", "domain"]` no exemplo de configuração, sem definir o comportamento. A regra do projeto é que toda mudança de comportamento chega com teste, e agentes tendem a mudar uma policy ou uma action de escrita sem acrescentar o teste que a prova. A cobertura do diff (`diff_coverage`) pediria uma ferramenta de cobertura que o projeto ainda não usa.

## Decisão

A etapa `quality` do `rors verify` compara com a mesma base da etapa `protected` (`--impact <ref>`, `RORS_VERIFY_BASE` ou `HEAD`) e avisa com `RORS-AI-020` quando uma fatia mudou um tipo de código pedido sem nenhum teste dela no diff.

- **Tipos**, por fatia de `src/features/<fatia>`:
  - `command`: um arquivo com uma action que não é `GET` (lida dos `#[action(..)]`, como no `rors impact`);
  - `policy`: `policies.rs`, `policy.rs` ou `policies/`;
  - `domain`: `domain.rs` ou `domain/`.
- **Conta como teste da fatia:** um arquivo de `tests/` alterado ou novo que é dela pelo nome (`<fatia>.rs`, `<fatia>_*.rs`), que cita `features::<fatia>` ou um caminho de rota dela entre aspas; ou um teste acrescentado (`#[test]`, `#[tokio::test]`…) em qualquer arquivo da fatia.
- **Só aviso, nunca falha:** a regra é uma heurística (um teste pode cobrir a fatia por outro caminho). O aviso diz qual fatia, os tipos e os arquivos.
- **Configuração:** lida só do `rors.toml`. Ausente, valem os três tipos; `[]` desliga (a etapa sai `skipped`); um item desconhecido é ignorado com `RORS-AI-003`.
- Sem git, ou num repositório ainda sem commits (o `rors new` faz `git init` sem commit), a etapa sai `skipped` com o motivo.

## Alternativas consideradas

- **Cobertura do diff com `cargo llvm-cov`:** mede de verdade, mas exige uma ferramenta a mais instalada e roda os testes de novo com instrumentação. Fica para `diff_coverage`, planejado.
- **Falhar no CI, como a `authz`:** com uma heurística, um falso positivo bloquearia o PR sem saída além de desligar a regra. O aviso aparece no relatório do verify, que o agente lê.
- **Exigir teste por arquivo alterado:** testes de integração cobrem a fatia pelas rotas, não por arquivo; a fatia é a unidade que o `rors impact` já usa.

## Consequências

- O agente recebe, no próprio `rors verify`, o lembrete de que a mudança numa policy ou num comando ainda não tem teste.
- Mudanças fora de `src/features/` (como `src/lib.rs`) não entram na regra.
- Um teste que só cita a fatia num comentário conta; a revisão do PR continua decidindo se o teste prova a mudança.
