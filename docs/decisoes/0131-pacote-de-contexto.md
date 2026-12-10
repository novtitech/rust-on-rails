# 0131. Pacote de contexto: `rors ai context` e `context_pack`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0009](0009-servidor-mcp-do-projeto.md), [ADR 0011](0011-memoria-versionada.md), [ADR 0126](0126-agents-md-da-fatia.md), [docs/14 §14.4](../14-ia-nativa.md#pacote-de-contexto-sob-demanda)

## Contexto

A docs/14 §14.4 prevê `rors ai context "<tarefa>" --budget 30k` e a ferramenta MCP equivalente: o pacote mínimo de contexto para uma tarefa, para o agente não ler o projeto inteiro. As fatias verticais tornam isso possível, porque uma feature vive numa pasta. Sem o pacote, o agente abre arquivo por arquivo e gasta o contexto antes de começar.

## Decisão

1. **Escolha das fatias pelos termos da tarefa,** sem embeddings: os termos (sem acento, com três letras ou mais, fora de uma lista curta de palavras comuns) são comparados com o nome da fatia (3 pontos), as rotas e os nomes de arquivo (2) e o texto do `AGENTS.md` e do código (1). Um termo casa quando um começa pelo outro ou quando dividem seis letras iniciais, o que aproxima português e inglês (`categorias` e `categories`). Entram até três fatias, e só as que têm pelo menos metade da pontuação da melhor.
2. **Ordem do pacote, que é a ordem de corte do orçamento:** o `AGENTS.md` da raiz, o `AGENTS.md` e as rotas de cada fatia, o recorte do `db/schema.rs` (as tabelas citadas no código das fatias ou casadas pelos termos), o recorte do `web/src/generated/contracts.ts` (os tipos cujos nomes aparecem no código das fatias), as memórias revisadas pela busca da [ADR 0011](0011-memoria-versionada.md), e por último o código das fatias (`mod.rs` primeiro). O que não cabe vai para `omitted`, com o caminho, para o agente ler depois. Tokens são estimados em quatro caracteres.
3. **Skills sugeridas** pelos mesmos termos, só os nomes (o conteúdo está nos prompts do `rors mcp`).
4. **Saídas:** Markdown para colar numa conversa, `--json` estável (`tool: "ai.context"`, `slices` com os termos que casaram, `sections`, `omitted`, `used_tokens`, `untrusted_data: true`) e a ferramenta MCP `context_pack` (`task`, `budget`), somente leitura. O nome segue o `_` das demais ferramentas.
5. **Limites:** orçamento de 1k a 400k tokens (sem `--budget`, vale `ai.budgets.context_default_tokens` do `rors.toml`, padrão 30k; valor fora da faixa usa 30k com aviso `RORS-AI-003`), arquivos acima de 512 KiB e links simbólicos ficam de fora, no máximo 200 arquivos por fatia.

A escolha por embeddings e o grafo de impacto como complemento seguem planejados.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Embeddings para escolher as fatias | Exigem modelo e índice; os termos do domínio, presentes nos nomes de fatia e rotas, bastam para começar |
| Grafo de impacto do `rors impact` | Parte de arquivos alterados, não de uma descrição de tarefa; fica como complemento futuro |
| Código antes das memórias | O código pode ser lido depois pelo caminho; as memórias são o que o agente não encontraria sozinho |

## Consequências

- **Positivas:**
  - o agente começa uma tarefa com as fatias certas e as decisões do time, dentro do orçamento.
- **Negativas e riscos:**
  - a escolha por termos erra quando a tarefa usa palavras que não aparecem no projeto; `slices` mostra os termos que casaram, para o agente perceber.
- **Migração e compatibilidade:**
  - comando e ferramenta novos; nada muda para quem não os usa.
