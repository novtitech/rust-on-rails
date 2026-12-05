# Formato comum de achados (referência dos agentes revisores)

Este arquivo não é um agente: é o contrato de saída que todos os revisores seguem, para que a skill `revisando-pr` consiga consolidar os resultados.

## Escala

| Severidade | Significado | Ação |
|------------|-------------|------|
| **Crítica** | Vulnerabilidade explorável, perda de dados, quebra de build/CI, violação de contrato público sem migração | Bloqueia o merge |
| **Alta** | Bug provável em uso real, pânico alcançável por entrada externa, teste ausente para comportamento novo | Corrigir antes do merge |
| **Média** | Fragilidade, desvio de convenção do projeto (rules), documentação desatualizada | Corrigir neste PR ou abrir issue |
| **Baixa** | Melhoria opcional | Só mencionar se o autor pedir |

**Confiança** (0–100): quão certo você está de que o problema é real e não falso positivo. Só reporte achados com confiança **≥ 80**. Antes de reportar, tente refutar o achado (leia o código ao redor, os testes e os chamadores).

## Não reporte

- O que `rustfmt`, `clippy` ou o compilador já pegam.
- Problemas pré-existentes em linhas que o diff não tocou (a não ser que o diff os torne alcançáveis).
- Preferências de estilo sem regra escrita em `.claude/rules/` ou `CONTRIBUTING.md`.
- Especulação sem caminho concreto de falha.

## Saída

```markdown
## <nome do agente>: <escopo revisado>

| # | Severidade | Confiança | Local | Achado | Sugestão |
|---|------------|-----------|-------|--------|----------|
| 1 | Alta | 90 | crates/rors-web/src/app.rs:120 | … | … |

**Evidência do #1:** cenário concreto de falha (entrada → comportamento errado), regra violada (arquivo da rule ou fonte) ou teste que demonstraria.

**Sem achados em:** <áreas verificadas e limpas>
**Não verificado:** <o que ficou fora e por quê>
```
