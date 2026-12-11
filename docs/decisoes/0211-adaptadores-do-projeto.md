# 0211. Adaptadores do projeto com `rors ai adapters add`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0127](0127-adaptadores-copilot-e-cursor.md), [ADR 0129](0129-zonas-protegidas.md), [docs/14 §14.4](../14-ia-nativa.md), [docs/07](../07-cli.md)

## Contexto

O `rors ai sync` instala adaptadores que apontam ferramentas de IA para o `AGENTS.md`: `copilot` e `cursor`, ligados em `ai.adapters` (ADR 0127). Cada ferramenta nova (Windsurf, Gemini CLI, Zed, Cline…) lê as instruções de um arquivo diferente, e os formatos mudam mais rápido que as versões do framework. A docs/14 deixou planejados os adaptadores plugáveis, com `rors ai adapters add <nome>`. Também faltava um jeito de ligar um adaptador sem editar o `rors.toml` à mão.

## Decisão

1. **Adaptador do projeto:** um arquivo `.rors/ai/adapters/<nome>.toml` com `path` (onde o `sync` grava) e `text` (o conteúdo), e só isso (`deny_unknown_fields`). Ele vale quando `<nome>` está em `ai.adapters`, como os do framework, e segue as mesmas regras do `skills.lock`: o `sync` cria e atualiza a cópia dele, mantém a editada à mão e, quando o nome sai da lista, apaga só a cópia que ainda é a registrada.
2. **Limites, conferidos no `sync`:**
   - o nome tem minúsculas, dígitos e `-`, até 32, e não pode ser o de um adaptador do framework;
   - o caminho é relativo, sem `..` nem links simbólicos, fora de `.git/`, `.rors/`, `.claude/` e `.github/workflows/` (que executa código no CI), não é um arquivo `.env` nem um arquivo do projeto como `AGENTS.md`, `CLAUDE.md`, `rors.toml`, `Cargo.toml` ou `CODEOWNERS`, e não repete o caminho de outro adaptador;
   - o texto tem até 16 KiB, e valem até 32 adaptadores do projeto.

   Uma definição fora disso é ignorada com aviso `RORS-AI-003`, como as demais chaves de `[ai]`.
3. **`rors ai adapters add <nome> [--path <arquivo>] [--json]`:**
   - com o nome de um adaptador do framework, só o liga (o caminho dele é fixo);
   - com um nome novo, exige `--path` e cria a definição com um texto que aponta para o `AGENTS.md`, para o time ajustar ao formato da ferramenta. Uma definição existente nunca é sobrescrita: sem `--path`, o comando só a liga;
   - no `rors.toml`, troca só a linha `adapters = [..]` da tabela `[ai]`, ou a acrescenta, e confere, relendo o arquivo, que o resto diz o mesmo de antes. Uma lista em várias linhas ou um `[ai]` escrito de outro jeito são recusados com o pedido de editar à mão. Em qualquer recusa, nada é gravado;
   - o próximo passo é o `rors ai sync`.
4. **`rors ai adapters list [--json]`** mostra os adaptadores, a origem (`framework` ou `project`), o caminho e se estão ligados.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ligar um adaptador do projeto só pela presença do arquivo | Duas regras para a mesma coisa; com a lista, `ai.adapters` continua sendo o único interruptor |
| Editar o `rors.toml` com o `toml_edit` | Dependência nova; a troca de uma linha, conferida relendo o arquivo, cobre o caso comum, e o resto vai para a pessoa |
| Caminho livre para o adaptador | Com `sync --force`, um adaptador poderia substituir o `rors.toml`, um workflow do CI ou um `.env` |
| Novos adaptadores no framework a cada ferramenta | Cada formato novo esperaria uma versão do RoRs; os do framework continuam para os mais usados |

## Consequências

- Uma ferramenta nova ganha as instruções do projeto com um comando, sem esperar o framework.
- Apagar a definição sem tirar o nome da lista deixa a cópia instalada no lugar, e o `sync` avisa que o nome é desconhecido; tirar o nome da lista antes faz o `sync` apagá-la.
- A chave `ai.adapters` passa a aceitar os nomes de `.rors/ai/adapters/`; sem eles, nada muda.
