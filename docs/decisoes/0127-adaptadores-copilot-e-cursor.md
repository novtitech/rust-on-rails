# 0127. Adaptadores para Copilot e Cursor no `rors ai sync`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0010](0010-skills-essenciais.md), [ADR 0126](0126-agents-md-da-fatia.md), [docs/14 §14.4](../14-ia-nativa.md#144-contexto-agentsmd-hierárquico-e-sincronização-multi-ferramenta)

## Contexto

O `AGENTS.md` é a fonte única de contexto para agentes, e o `rors new` já cria o `CLAUDE.md` que o importa. A docs/14 §14.4 prevê adaptadores para outras ferramentas, gerados pelo `rors ai sync` a partir dessa fonte sem duplicar conteúdo: `.github/copilot-instructions.md` para o GitHub Copilot e `.cursor/rules/*.mdc` para o Cursor, escolhidos em `[ai] adapters`.

## Decisão

1. **`ai.adapters` no `rors.toml`** lista as ferramentas: `agents-md` e `claude` estão sempre ativos e são aceitos na lista; `copilot` e `cursor` são opcionais. Sem a chave, nenhum adaptador extra. Nome desconhecido gera aviso `RORS-AI-003`.
2. **Os arquivos só apontam para o `AGENTS.md`** (da raiz e da fatia) e lembram `rors verify` e `rors explain`: `.github/copilot-instructions.md` e `.cursor/rules/rors.mdc` (com `alwaysApply: true` e `@AGENTS.md`).
3. **Mesma regra das skills:** o arquivo entra no `.rors/ai/skills.lock`; o `sync` atualiza a cópia nossa, mantém a editada à mão (`skipped`, ou trocada com `--force`) e, quando o adaptador sai da lista, apaga só a cópia que ainda é a registrada. Um arquivo que o `sync` nunca gravou não é tocado.
4. **Lida só do `rors.toml`,** como as demais chaves de `[ai]`.

O comando `rors ai adapters add <nome>`, com adaptadores de terceiros, segue planejado.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Copiar o conteúdo do `AGENTS.md` para cada arquivo | Duas fontes que se separam; as duas ferramentas seguem referências ao `AGENTS.md` |
| Ligar os adaptadores por padrão | Encheria projetos de arquivos de ferramentas que o time não usa |
| Arquivo próprio de lock para adaptadores | O `skills.lock` já registra o que o `sync` instalou; um segundo arquivo não acrescenta nada |

## Consequências

- **Positivas:**
  - times com Copilot ou Cursor recebem as mesmas instruções sem mantê-las à mão.
- **Negativas e riscos:**
  - o formato desses arquivos muda com as ferramentas; o texto é curto de propósito.
- **Migração e compatibilidade:**
  - chave nova, sem efeito sem ela; o `rors ai sync --json` passa a listar os arquivos dos adaptadores ligados, com `origin: "framework"`.
