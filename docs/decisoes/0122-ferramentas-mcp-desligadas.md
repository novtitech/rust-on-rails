# 0122. Ferramentas do `rors mcp` desligadas por projeto

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0009](0009-servidor-mcp-do-projeto.md), [docs/14 §14.7](../14-ia-nativa.md#147-verificação-qualidade-e-aprovação-humana), [docs/17 §17.8](../17-configuracao-e-modularidade.md#178-configuração-e-agentes-de-ia)

## Contexto

O perfil do `rors mcp` (`read` ou `develop`) decide o que o agente pode fazer, mas vale para todas as ferramentas de uma vez. Um projeto que aceita o perfil `develop` e não quer que o agente migre o banco nem grave com geradores precisava escolher entre tudo e nada. A docs/17 §17.8 prevê `[ai.mcp.tools] disable = [..]`.

## Decisão

1. **`ai.mcp.tools.disable`, lista de nomes de ferramenta** (os de `tools/list`, como `db_migrate`). A ferramenta desligada some do `tools/list`, e uma chamada direta é negada com `RORS-AI-014`, sem rodar.
2. **A negação fica na auditoria** com `status: "denied"`, como as negações por perfil.
3. **Lida só do `rors.toml`,** como `ai.permissions.default` e `ai.mcp.audit`: `config/*.toml` e `RORS__…` estão ao alcance do agente, e uma tentativa de mudar a lista por lá é ignorada com aviso `RORS-AI-003`.
4. **Nome desconhecido gera aviso `RORS-AI-003`** dizendo que nada foi desligado por ele, com a lista das ferramentas. Valor que não é lista também gera aviso, e nenhuma ferramenta é desligada.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Recusar iniciar o `rors mcp` com nome desconhecido | Um nome antigo, depois de uma ferramenta mudar de nome, derrubaria o servidor inteiro; o aviso no stderr basta e é visto na hora |
| Lista de ferramentas permitidas (`enable`) | Ferramentas novas ficariam de fora sem ninguém perceber; o perfil já é a lista de permissões ampla |
| Ler a lista da configuração em camadas | Deixaria o agente religar uma ferramenta editando `config/development.toml` |

## Consequências

- **Positivas:**
  - o projeto ajusta o que o agente alcança sem baixar o perfil inteiro.
- **Negativas e riscos:**
  - um nome escrito errado não desliga nada; o aviso aparece a cada início do `rors mcp`.
- **Migração e compatibilidade:**
  - chave nova, vazia por padrão; nada muda sem ela.
