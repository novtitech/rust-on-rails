# 0125. Orçamento de tamanho de função no `rors verify`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0124](0124-orcamento-de-tamanho-de-arquivo.md), [docs/14 §14.7](../14-ia-nativa.md#147-verificação-qualidade-e-aprovação-humana)

## Contexto

O [ADR 0124](0124-orcamento-de-tamanho-de-arquivo.md) trouxe a etapa `budgets` com o orçamento por arquivo e deixou planejado o orçamento por função (`[ai.budgets] max_fn_lines = 60` na docs/14 §14.12). Uma função longa é tão difícil para o agente quanto um arquivo longo: ele precisa ler tudo para mudar uma parte.

## Decisão

1. **`ai.budgets.max_fn_lines`, padrão 60,** conferido na mesma etapa `budgets`, com aviso `RORS-AI-016` que cita a maior função (nome, arquivo e linha). A saída lista as demais junto com os arquivos grandes.
2. **A função é medida da assinatura ao fim do corpo** (atributos e doc comments não contam), com o `syn` que o `rors-cli` já usa no `check boundaries`. Entram funções livres, métodos de `impl` e métodos de trait com corpo padrão.
3. **Testes não contam:** funções com `#[test]` (ou `#[tokio::test]`) e módulos `#[cfg(test)]` ficam de fora, porque o arranjo de um teste costuma ser longo de propósito.
4. **Mesmas regras da chave irmã:** lida só do `rors.toml`, `0` desliga, valor inválido usa o padrão com aviso `RORS-AI-003`. A etapa só sai como `skipped` com os dois orçamentos desligados. Arquivo acima de 1 MiB ou que não compila é pulado (o `clippy` aponta o erro).

A complexidade ciclomática segue planejada.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `clippy::too_many_lines` | Conta só linhas de código e exige configurar o clippy no projeto; aqui a chave fica em `[ai.budgets]` com as outras |
| Contar também os testes | Geraria avisos em todo projeto com testes de integração completos |

## Consequências

- **Positivas:**
  - o `verify` aponta a função a dividir, não só o arquivo.
- **Negativas e riscos:**
  - a etapa passa a analisar a sintaxe de cada `.rs` de `src/`, o que custa alguns milissegundos por arquivo.
- **Migração e compatibilidade:**
  - chave nova com padrão 60: projetos com funções longas passam a ver aviso, sem falha.
