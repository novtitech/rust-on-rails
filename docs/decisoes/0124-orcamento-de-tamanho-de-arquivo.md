# 0124. Orçamento de tamanho de arquivo no `rors verify`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0010](0010-skills-essenciais.md), [docs/14 §14.2 e §14.7](../14-ia-nativa.md#147-verificação-qualidade-e-aprovação-humana)

## Contexto

O princípio de localidade da docs/14 §14.2 diz que arquivos têm orçamento de tamanho (`[ai.budgets] max_file_lines = 400`), porque arquivos grandes degradam a precisão dos agentes. A tabela do `rors verify` (§14.7) prevê a etapa "Orçamentos" como aviso. Nada conferia o orçamento.

## Decisão

1. **Etapa `budgets` no `rors verify`** (e na ferramenta MCP `verify`): conta as linhas de cada `.rs` em `src/` e avisa com `RORS-AI-015` quando algum passa de `ai.budgets.max_file_lines`. O motivo cita o maior arquivo, e a saída lista os demais.
2. **Nunca falha, nem no CI.** O orçamento orienta a divisão por responsabilidade; um arquivo grande não é defeito.
3. **`ai.budgets.max_file_lines`, padrão 400,** lido só do `rors.toml`, como as demais chaves de `[ai]`. `0` desliga, e a etapa sai como `skipped`. Valor inválido usa o padrão com aviso `RORS-AI-003`.
4. **Limites da varredura:** links simbólicos não são seguidos, no máximo 20 000 arquivos e 32 níveis de pasta, e a contagem para em um milhão de linhas por arquivo.

Ficam planejados o orçamento por função (`max_fn_lines`) e a complexidade ciclomática, que pedem análise da sintaxe.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Falhar no CI, como `authz` e `boundaries` | A docs/14 classifica orçamentos como aviso; dividir um arquivo é refatoração, não correção |
| Lint do `clippy` (`too_many_lines`) | Mede funções, não arquivos, e depende de configuração do clippy no projeto |
| Contar também `web/` e `tests/` | O princípio é sobre as fatias do app; o frontend tem as próprias ferramentas |

## Consequências

- **Positivas:**
  - o agente vê no `verify` quando um arquivo cresceu além do que ele lê bem.
- **Negativas e riscos:**
  - linhas de comentário e de teste contam; o número é aproximado de propósito.
- **Migração e compatibilidade:**
  - etapa nova no relatório do `verify --json`; quem lista as etapas passa a ver `budgets`.
