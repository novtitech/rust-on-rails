# 0123. Skills desligadas por projeto

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0010](0010-skills-essenciais.md), [ADR 0122](0122-ferramentas-mcp-desligadas.md), [docs/14 §14.6](../14-ia-nativa.md#146-skills-e-papéis-de-agente-prontos), [docs/17 §17.8](../17-configuracao-e-modularidade.md#178-configuração-e-agentes-de-ia)

## Contexto

O `rors new` e o `rors ai sync` instalam todas as skills oficiais em `.claude/skills/`, e o `rors mcp` as oferece como prompts. Um projeto só de API não usa `rors-page`, e uma skill que não se aplica gasta contexto do agente e pode levá-lo a sugerir o que o projeto não tem. Apagar a pasta não resolvia: o próximo `rors ai sync` a recriava. A docs/17 §17.8 prevê `[ai.skills] disable = [..]`.

## Decisão

1. **`ai.skills.disable`, lista de nomes de skill**, oficiais ou do projeto. A skill desligada sai de `rors ai skills`, dos prompts do `rors mcp` e do conjunto instalado.
2. **O `rors ai sync` apaga a cópia instalada** da skill desligada (ação `remove`), pela mesma regra da atualização: só se ainda for a cópia registrada em `.rors/ai/skills.lock`, ou com `--force`. Editada à mão, fica (`skipped`).
3. **Lida só do `rors.toml`,** como as demais chaves de `[ai]`.
4. **Nome desconhecido gera aviso `RORS-AI-003`,** e nada é desligado por ele. Valor que não é lista também gera aviso.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Deixar a cópia instalada e só parar de atualizá-la | O agente continuaria lendo a skill desligada |
| Apagar a cópia mesmo editada | Perderia o trabalho da pessoa sem `--force`, contra a regra do `sync` |
| `extend` junto (complementar uma oficial) | Muda o formato do `SKILL.md` e merece decisão própria; fica planejado |

## Consequências

- **Positivas:**
  - o conjunto de skills acompanha o que o projeto usa, e o `sync` não ressuscita o que foi tirado.
- **Negativas e riscos:**
  - um nome escrito errado não desliga nada; o aviso aparece em cada comando que lê as skills.
- **Migração e compatibilidade:**
  - chave nova, vazia por padrão; a ação `remove` é nova no `rors ai sync --json`, e quem lê o campo `action` precisa aceitá-la.
