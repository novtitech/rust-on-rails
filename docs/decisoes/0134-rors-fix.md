# ADR 0134: `rors fix` e a ferramenta MCP `fix`, correções automáticas

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/14 promete que diagnósticos tenham, quando possível, "correção aplicável por máquina (`rors fix`)", e a tabela de ferramentas MCP (§14.5) prevê `fix` no perfil `develop`. Até aqui, o agente via a falha da etapa `fmt` ou um aviso do clippy no `rors verify` e corrigia à mão, gastando iterações em mudanças mecânicas.

## Decisão

`rors fix [--only fmt|clippy] [--json]` aplica, em ordem:

1. **`fmt`:** `cargo fmt --all`.
2. **`clippy`:** `cargo clippy --fix --allow-dirty --allow-staged --all-targets`, que aplica só as sugestões que o próprio clippy marca como `MachineApplicable`.

O relatório traz o resultado de cada correção (`ok` ou `failed`, com o fim da saída de erro), o tempo e a lista `changed` dos `.rs` alterados, calculada comparando o conteúdo antes e depois (fora de `target/`, pastas ocultas, `node_modules`, `web` e `vendor`; até 20 000 arquivos de até 2 MiB). Uma correção que falha não esconde as outras, e o comando sai com erro.

- **Git obrigatório para o clippy:** sem controle de versão, o `cargo fix` recusa, e o `rors fix` repassa a recusa em vez de usar `--allow-no-vcs`. Sem git não há diff para revisar o que mudou.
- **`--allow-dirty`:** quem chama está no meio de uma mudança; exigir árvore limpa tornaria o comando inútil para agentes. O `changed` diz o que foi tocado.
- **MCP:** a ferramenta `fix` exige o perfil `develop` (grava arquivos e compila código do projeto) e aceita `only`. A resposta ganha `protected`: os alterados que casam com `[ai.protected] paths`. Não há recusa prévia, porque não se sabe antes o que o clippy vai tocar; a etapa `protected` do `rors verify` continua exigindo a aprovação humana.

## Alternativas consideradas

- **`prettier` e o frontend:** o projeto gerado não traz um script de formatação do `web/`. Fica para quando existir.
- **Regenerar arquivos derivados (`rors contracts`, `rors ai sync`):** já têm comandos próprios, com semântica de "não sobrescrever o que foi editado à mão"; misturá-los aqui esconderia essa decisão.
- **Simulação (`--dry-run`):** o `cargo clippy --fix` não tem modo de simulação, e reproduzir as sugestões fora dele duplicaria o clippy. O diff do git cumpre esse papel.

## Consequências

- Uma iteração do agente resolve formatação e lints mecânicos de uma vez, e o diff mostra o efeito.
- O `clippy --fix` compila o projeto e pode levar minutos (prazo de 20 min; o `fmt`, 2 min).
- O formato JSON é contrato.
