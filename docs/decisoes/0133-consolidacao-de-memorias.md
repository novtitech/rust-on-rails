# ADR 0133: `rors ai memory compact`, sugestões de consolidação da memória

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/14 §14.8 prevê que `rors ai memory compact` sugira a fusão de duplicatas e a remoção de memórias antigas, também via PR. A memória versionada ([ADR 0011](0011-memoria-versionada.md)) cresce com o `memory_propose` dos agentes, e duas propostas parecidas passam fácil na revisão. Memórias com `refs` que sumiram já são marcadas como obsoletas (`RORS-AI-012`), mas ficavam no repositório.

## Decisão

`rors ai memory compact [--json]` **só sugere**, sem alterar arquivos. A mudança segue por PR, como a criação, para passar pela revisão humana.

- **Fusão:** duas memórias do mesmo tipo e do mesmo escopo com semelhança de Jaccard de pelo menos 0,6 entre os termos do título e do corpo (termos com quatro letras ou mais, sem acento e em minúsculas, os mesmos da busca). Fica a de menor `id`, normalmente a mais antiga. Os pares saem do mais ao menos parecido, e cada memória entra em no máximo uma fusão por vez, para as sugestões não se contradizerem.
- **Remoção:** as memórias obsoletas, com as `refs` que sumiram. A sugestão é remover ou atualizar as `refs`.
- Arquivos inválidos (`RORS-AI-013`) ficam de fora e são só contados.

A saída sai com código 0 mesmo com sugestões: consolidação é manutenção, e a etapa `memory` do `rors verify` já avisa sobre as obsoletas. No JSON, `status` é `ok` ou `suggestions`, com `merges` (`keep`, `fold`, `keep_path`, `fold_path`, `similarity`), `removals` (`id`, `path`, `missing`) e `invalid`.

## Alternativas consideradas

- **Aplicar as fusões:** juntar dois textos pede julgamento, e uma edição automática da memória passaria sem revisão. Fica para o agente, guiado pela sugestão, num PR.
- **Idade (`verified_at` antigo) como critério de remoção:** uma convenção antiga e ainda válida não deve sair. O sinal confiável de "antiga demais" é a `ref` que sumiu.
- **Embeddings para a semelhança:** planejados para a busca; os termos bastam para as duplicatas quase literais, que são as comuns.

## Consequências

- Paráfrases com outras palavras não são detectadas; a revisão do PR continua sendo a defesa principal.
- A comparação é quadrática no número de memórias, limitado a 500 pela leitura.
- O formato JSON é contrato.
