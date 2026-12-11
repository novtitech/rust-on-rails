# 0126. `AGENTS.md` da fatia gerado do `slice.toml`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0010](0010-skills-essenciais.md), [ADR 0055](0055-check-boundaries.md), [ADR 0057](0057-architecture-e-slice-toml-gerado.md), [docs/14 §14.4](../14-ia-nativa.md#144-contexto-agentsmd-hierárquico-e-sincronização-multi-ferramenta)

## Contexto

A docs/14 §14.4 prevê um `AGENTS.md` em cada fatia, com uma parte gerada do `slice.toml` e outra escrita pelo time, mantido pelo `rors ai sync`. Prevê também que o `rors verify` avise com `RORS-AI-010` quando o `slice.toml` mudou e o `AGENTS.md` ficou para trás. O agente que abre uma fatia lê o `AGENTS.md` dela antes do código, e hoje não havia nenhum.

## Decisão

1. **Bloco gerado entre `<!-- rors:begin slice -->` e `<!-- rors:end slice -->`,** com o nome da fatia, o nível (e o nome dele, de 1 CRUD a 5 Distribuição), `depends_on` e `public` em texto. Fora do bloco, a seção "Notas do time" é livre e nunca é tocada.
2. **Quem cria:** `rors new` (fatia `home`), `rors generate slice` e os geradores que criam fatia (`model`, `resource`, `scaffold`, `auth`) gravam o `AGENTS.md` junto com o `slice.toml`, sem sobrescrever um que já exista.
3. **`rors ai sync` mantém o bloco** de cada fatia com `slice.toml` válido: cria o arquivo ausente (`create`), troca só o bloco desatualizado (`update`) e deixa como está um `AGENTS.md` sem os marcadores (`skipped`, com aviso `RORS-AI-010` que diz onde pôr os marcadores). Os resultados entram na lista `skills` do `--json`, com `origin: "project"`.
4. **Etapa `context` no `rors verify`:** `AGENTS.md` ausente, com bloco diferente do esperado ou sem marcadores gera aviso `RORS-AI-010`. Nunca falha, como a docs/14 §14.7 prevê para deriva de contexto.
5. **Limites:** links simbólicos não são seguidos (`src/features` e as fatias), no máximo 500 fatias, e `AGENTS.md` ou `slice.toml` acima de 256 KiB não são lidos. `slice.toml` inválido fica para o `rors check boundaries` (`RORS-ARCH-005`).

Os `AGENTS.md` de `web/` e os adaptadores para outras ferramentas (Copilot, Cursor) seguem planejados.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gerar o arquivo inteiro a cada `sync` | Apagaria as notas do time, que são a parte mais valiosa |
| Guardar um hash do `slice.toml` no `AGENTS.md` para detectar deriva | Comparar o bloco esperado com o presente é mais simples e também pega edição à mão dentro do bloco |
| Falhar o `verify` na deriva | É contexto para agentes, não correção do código; a docs/14 o classifica como aviso |

## Consequências

- **Positivas:**
  - o agente encontra as fronteiras da fatia sem abrir o `slice.toml`, e o time tem onde escrever invariantes e glossário.
- **Negativas e riscos:**
  - um arquivo a mais por fatia; mudar o `slice.toml` pede um `rors ai sync`, lembrado pelo `verify`.
- **Migração e compatibilidade:**
  - projetos existentes recebem o aviso `RORS-AI-010` no `verify` até rodar `rors ai sync`, que cria os arquivos. O `rors ai sync --json` passa a listar os `AGENTS.md` das fatias, e a etapa `context` entra no relatório do `verify`.
