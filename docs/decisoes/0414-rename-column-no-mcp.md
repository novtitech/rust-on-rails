# 0414. `rename_column` no MCP e no `AGENTS.md` gerado

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0413](0413-generate-rename-column.md), [ADR 0104](0104-generate-data-migration.md), [docs/07](../07-cli.md)

## Contexto

O [ADR 0413](0413-generate-rename-column.md) criou o `rors g rename_column`, mas deixou de fora a ferramenta `generate` do MCP e a tabela de receitas do `AGENTS.md` gerado. Um agente que renomeia uma coluna recorria à migration `rename_column` do DSL, que trava o deploy blue/green: a versão antiga ainda lê a coluna de antes. O `db lint` recusa essa migration, mas o agente só sabia disso depois de escrevê-la.

## Decisão

1. **A ferramenta `generate` aceita `kind: "rename_column"`**, com três argumentos:
   - `name`: o Record;
   - `field`: o campo de hoje;
   - `column`: a coluna nova.

   `field` e `column` têm no máximo 63 caracteres, o limite de identificador do PostgreSQL. O gerador confere o formato deles com as mesmas recusas da CLI. Sem `field` ou `column`, a resposta é `RORS-AI-008`. `fields` e `slice` não se aplicam e também dão `RORS-AI-008`.
2. **Simulação por padrão, como os outros geradores.** A resposta traz os três arquivos e os avisos. `apply: true` grava e exige o perfil `develop`.
3. **O `AGENTS.md` gerado ganha a linha "Renomear uma coluna sem janela"** na tabela de receitas, logo depois do `generate resource`. Ela diz o comando e o próximo passo: publicar, rodar `rors db data` e só depois trocar o campo.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Reaproveitar `fields` para o campo e a coluna (`["stock", "quantity"]`) | `fields` usa o formato `nome:tipo` em todos os geradores. Dar outro sentido a ele num só `kind` confunde. Argumentos com nome se descrevem no schema. |
| Deixar só a CLI | O agente que usa o MCP não veria o gerador e escreveria a migration que o lint recusa. |

## Consequências

- O schema da ferramenta `generate` ganhou as propriedades opcionais `field` e `column`. Clientes que não as mandam continuam funcionando.
- O e2e de um projeto novo mostrou a linha no `AGENTS.md`, e o `rors verify` passou.

## Fora deste incremento

- As fases "switch" e "contract" da renomeação. A "switch" chegou no ADR 0415.
