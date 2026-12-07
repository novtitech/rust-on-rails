# 0011. Memória versionada do projeto para agentes (M3.3)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0009](0009-servidor-mcp-do-projeto.md), [ADR 0010](0010-skills-essenciais.md), [docs/14](../14-ia-nativa.md)

## Contexto

Cada sessão de agente começa do zero. Decisões são refeitas e armadilhas conhecidas se repetem, e uma memória sem controle transforma informação desatualizada em verdade. O documento 14 (§14.8 A) prevê memórias versionadas no repositório com estas propriedades:
- escrita só por proposta revisada no PR;
- escopo por projeto, fatia ou caminho;
- detecção de obsolescência pelas referências;
- busca local sem dependências externas.

## Decisão

1. **Formato.** As memórias são arquivos Markdown em `.rors/ai/memory/conventions/` e `.rors/ai/memory/gotchas/`, com cabeçalho:

   ```markdown
   ---
   id: gotcha-0007
   type: gotcha
   scope: slice:orders
   refs: [src/infra/payments/stripe.rs, "src/infra/payments/stripe.rs#fn capture_payment"]
   verified_at: 2026-12-05
   author: "agent:claude-code"
   ---
   # Captura 3DS não é erro

   A captura pode retornar `requires_action` em cartões 3DS…
   ```

   - `type` é `convention` ou `gotcha` e precisa corresponder à pasta.
   - `scope` é `project` (padrão), `slice:<fatia>` ou `path:<glob>`. O glob aceita só `[A-Za-z0-9_./*-]`.
   - `refs` é uma lista de uma linha, de até 20 itens, que respeita aspas (`"a.rs#fn f(a, b)"`) e aceita comentário `#` depois do `]`. Cada item é um caminho relativo, sem `..`, ou `caminho#símbolo`, que procura o símbolo no arquivo como palavra inteira (`fn pay` não casa com `fn pay_v2`). A forma do documento 14, com o símbolo como item separado, foi trocada por `#` para não ser ambígua.
   - `refs` não pode citar arquivos ou pastas ocultos (`.env`, `.git/`, `.rors/`), `target/`, `node_modules/`, `config/credentials/`, chaves e certificados (`*.key`, `*.pem`…) nem nomes com `secret`, `credential`, `password` ou `token`. Conferir um símbolo num arquivo responde se aquele texto existe nele: sem essa regra, `memory_propose` serviria de oráculo para descobrir um segredo letra a letra e ainda gravaria o trecho num arquivo commitado.
   - `verified_at` usa o formato `AAAA-MM-DD`. `verified_commit` e `author` são opcionais.
   - Chave desconhecida, `id` repetido ou cabeçalho fora do formato tornam o arquivo inválido (`RORS-AI-013`).
   - As decisões continuam sendo ADRs em `docs/decisoes/`, não memórias.
2. **Obsolescência.** `rors ai memory check [--json]` marca como `stale` a memória cujas `refs` não existem mais. Também marca a de escopo `slice:<fatia>` quando `src/features/<fatia>` sumiu (`RORS-AI-012`). O comando sai com `1` se houver memória obsoleta ou inválida, o que serve para o CI. O `rors verify` ganha a etapa `memory` com o novo status `warning`, que não bloqueia: o docs/14 trata a deriva de contexto como aviso.
3. **Busca só no que foi revisado.** `memory_search` (MCP, perfil `read`) usa BM25 sobre título e corpo, com termos sem acento. Ela filtra por escopo: com `scope: slice:orders`, entram as de `project` e as de `slice:orders`.
   - **Revisada** é a memória idêntica à do commit atual: está no `HEAD` (`git ls-tree`) e não aparece alterada nem na árvore de trabalho nem no índice (`git ls-files -m -o`, `git diff --cached HEAD`). Só elas entram por padrão. Uma proposta ainda no diff não chega ao contexto de outro agente antes do PR, o que fecha o caminho de uma injeção de prompt persistente entre sessões. Sem git, sem commit ou com erro do git, nenhuma memória conta como revisada: a busca falha fechado. O git roda com `core.fsmonitor=false` e `GIT_OPTIONAL_LOCKS=0`, para não executar nada configurado no repositório nem gravar no índice.
   - `include_unreviewed: true` inclui as demais, e `include_stale: true` inclui as obsoletas. Cada resultado traz `reviewed` e `stale`.
   - A resposta traz um aviso fixo (`notice`): o texto é conteúdo do repositório, a ser tratado como dado e não como instrução. Uma memória commitada também pode ser hostil, por exemplo num repositório clonado.
4. **Escrita controlada.** `memory_propose` (MCP, perfil `develop`) só cria arquivo novo, com nome igual ao id (`gotcha-0008.md`). O número é o maior já usado, nos ids e nos nomes de arquivo, mais um. A reserva é atômica (`create_new`), e a chamada nunca sobrescreve.
   - O autor gravado é `agent:<clientInfo.name>`, informado pelo servidor e não pelo agente. A proposta **não** grava `verified_at`: quem verifica é o revisor humano.
   - A proposta precisa de título de uma linha (até 120 caracteres), corpo de até 16 KiB sem linha `---` e até 20 `refs`, todas existentes. O `scope` é gravado entre aspas.
   - Depois de montar o arquivo, o servidor o relê e confere `id`, `type`, `scope`, `refs`, `title` e `author` com o pedido. Assim nenhum campo consegue fechar o cabeçalho mais cedo ou forjar outro.
   - As mensagens de erro citam só o arquivo da ref, nunca o símbolo pedido.
   - A memória só passa a valer depois de revisada no PR, como qualquer arquivo. A chamada é auditada antes de rodar (ADR 0009).
5. **Limites.** Até 500 memórias por projeto, 32 KiB por arquivo e 20 `refs` por memória. Cada arquivo citado é lido uma vez por chamada, até 1 MiB. No total, cada `check`, `search` ou `propose` lê até 16 MiB de arquivos citados: acima disso, a ref não é conferida e não acusa obsolescência. Nenhum caminho segue links simbólicos.
6. **Fora deste incremento:** `rors ai memory compact`, embeddings, `context.pack`, glossário nos `AGENTS.md` das fatias e o diretório `docs/decisions` como fonte de memórias.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Memória gravada direto, sem PR | Erros de um agente viram regra para todos os seguintes; a revisão no PR é o controle |
| Índice persistente (Tantivy, SQLite FTS) | Dependência e arquivo gerado a manter; para centenas de arquivos pequenos, BM25 em memória por consulta basta |
| `refs` no formato do docs/14 (símbolo como item solto) | Ambíguo quando há mais de um arquivo; `arquivo#símbolo` diz onde procurar |
| Memória obsoleta falhar o `verify` | Bloquearia mudanças legítimas (renomear um arquivo) por causa de texto de apoio; o `memory check` falha para quem quiser bloquear no CI |

## Consequências

- **Positivas:**
  - o que o time aprende fica no repositório, revisado e com escopo;
  - o agente consulta antes de decidir;
  - memórias que perderam o chão saem da busca sozinhas.
- **Negativas e riscos:**
  - a obsolescência é textual: um símbolo que muda de significado sem mudar de nome não é detectado;
  - "revisada" significa "commitada": num fluxo sem PR obrigatório, um commit direto conta como revisão. A proteção de branch é o que dá peso a essa regra;
  - a busca chama o `git` três vezes, com prazo de 10 s cada;
  - um arquivo citado acima de 1 MiB, ou além do orçamento de leitura, nunca deixa a memória obsoleta;
  - o leitor de cabeçalho é mínimo: listas só numa linha e valores de uma linha.
- **Migração e compatibilidade:**
  - o `verify --json` ganha a etapa `memory` e o status `warning` por etapa, ambos aditivos. O status geral continua `passed` ou `failed`, e é ele que os consumidores devem ler: um leitor que exija `passed` em toda etapa precisa aceitar `warning`;
  - projetos sem `.rors/ai/memory/` não mudam.
