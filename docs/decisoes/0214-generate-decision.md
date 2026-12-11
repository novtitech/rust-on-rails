# 0214. `rors generate decision`: ADRs do projeto

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0011](0011-memoria-versionada.md), [ADR 0133](0133-consolidacao-de-memorias.md), [docs/07](../07-cli.md), [docs/14 §14.8](../14-ia-nativa.md)

## Contexto

A memória dos agentes já lê os ADRs do projeto em `docs/decisions/`: o `memory_search` busca neles e o recurso `rors://decisions/{id}` os entrega pelo número. Faltava o gerador que a docs/07 planeja, `rors g decision "<título>"`. Sem ele, cada ADR nasce copiado de outro, com número repetido ou fora de ordem e seções diferentes, e o `memory_search` acha menos do que deveria. O `memory_propose` não cria decisões de propósito (ADR 0011): uma decisão é um documento revisado no PR, não uma memória.

## Decisão

1. **`rors generate decision "<título>" [--dry-run] [--json]`** cria `docs/decisions/NNNN-<título>.md`:
   - o número é o seguinte ao maior `NNNN-*.md` da pasta (`0001` na primeira vez). O `README.md` e os arquivos fora desse formato não contam;
   - o nome vem do título em minúsculas, com os acentos do português trocados pela letra base e o resto virando `-`, até 60 caracteres.
2. **Modelo em pt-BR:** o título como `# NNNN. <título>`, o status `Proposta`, a data de hoje em UTC, o autor em branco e as seções `Contexto`, `Decisão`, `Alternativas consideradas` (em tabela) e `Consequências`, com uma dica em comentário HTML em cada uma.
3. **Recusas, sem gravar nada:**
   - um título vazio, com mais de 120 caracteres, com quebra de linha ou caractere de controle (ele vira a primeira linha do Markdown);
   - um título sem letras nem dígitos para o nome do arquivo;
   - a pasta já no ADR 9999.

   Como nos demais geradores, um arquivo existente nunca é sobrescrito e um link simbólico no caminho é recusado.
4. **No MCP:** o `generate` ganha `kind: "decision"`, com o título em `name`. Ele simula por padrão e grava com `apply: true` no perfil `develop`, e as zonas protegidas valem como nos demais.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| ADR como mais um tipo do `memory_propose` | Uma decisão tem seções e revisão próprias; o ADR 0011 a manteve fora das memórias |
| Número pela data (`20261209-…`) | O `rors://decisions/{id}` e os links entre ADRs usam o número curto, como no próprio framework |
| Atualizar um índice em `docs/decisions/README.md` | O formato do índice é do projeto; o `memory_search` e o `rors://decisions/{id}` já leem a pasta inteira |
| Transliteração completa de Unicode no nome | Exigiria uma dependência; os acentos do português cobrem o caso comum, e o título completo fica no arquivo |

## Consequências

- Um ADR do projeto nasce com um comando, numerado e no formato que a busca dos agentes espera.
- Dois ramos que geram um ADR ao mesmo tempo podem usar o mesmo número; o conflito aparece no merge, como no próprio framework, e a correção é renomear um deles.
