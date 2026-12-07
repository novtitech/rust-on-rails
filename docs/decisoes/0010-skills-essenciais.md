# 0010. Skills essenciais nos projetos gerados (M3.2)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0009](0009-servidor-mcp-do-projeto.md), [docs/14](../14-ia-nativa.md), [docs/07](../07-cli.md)

## Contexto

O documento 14 (§14.6) prevê uma biblioteca de skills oficiais no formato aberto Agent Skills: uma pasta com `SKILL.md`, cabeçalho YAML com `name` e `description`, e roteiro em Markdown. A biblioteca é versionada com o framework e personalizável por projeto. O MVP (docs/13) pede seis skills essenciais: `feature`, `crud`, `migration`, `page`, `debug` e `security-review`. Sem elas, cada agente reinventa o fluxo (geradores, testes, `verify`) e tende a escrever à mão o que um gerador faria.

## Decisão

1. **Cinco skills oficiais neste incremento:** `rors-feature`, `rors-crud`, `rors-migration`, `rors-debug` e `rors-security-review`. Elas ficam em `crates/rors-cli/src/skills/*.md` e são embutidas no binário com `include_str!`, dentro do crate. Os comandos, APIs e códigos de erro citados são os que existem hoje: um teste confere que todo código `RORS-*` citado está no catálogo, e que toda skill cita `rors verify`. `rors-page` chega com o Bridge/React (M4), porque ainda não há páginas para orientar.
2. **Personalização:** `.rors/ai/skills/<nome>/SKILL.md`. Uma skill com o mesmo nome de uma oficial a substitui, e um nome novo acrescenta. O `name` do cabeçalho precisa ser igual à pasta, usando minúsculas, dígitos e hífens (até 64 caracteres), e a `description` é obrigatória. O arquivo tem até 64 KiB e o projeto, até 100 skills. Uma skill inválida é ignorada com aviso `RORS-AI-011`. Links simbólicos não são seguidos. A composição (`extends`) fica para depois.
3. **Instalação:**
   - `rors new` grava as oficiais em `.claude/skills/<nome>/SKILL.md`, o adaptador do Claude Code;
   - `rors ai sync` instala o conjunto efetivo (oficiais e do projeto) e registra em `.rors/ai/skills.lock` o hash (FNV-1a, só para detectar mudança) de cada arquivo instalado. Esse registro é versionado com o projeto. Um arquivo que ainda é a cópia registrada é atualizado: é assim que chegam a personalização em `.rors/ai/skills/` e as skills novas de uma versão do framework. Um arquivo editado à mão ou ilegível fica como está (`skipped`, `status: "partial"` no `--json`), a menos que se use `--force`. Fins de linha CRLF (checkout no Windows) não contam como edição. Uma skill removida do projeto continua instalada até ser apagada à mão;
   - `rors ai skills [--json]` lista o conjunto efetivo com a origem (`framework` ou `project`).
4. **Prompts MCP:** o `rors mcp` oferece cada skill efetiva em `prompts/list` e `prompts/get`, com o argumento opcional `task` (até 4000 caracteres), sem o cabeçalho YAML. Assim, clientes que não leem `.claude/skills/` (Codex, Copilot, Cursor, Gemini) também as recebem.
5. **`AGENTS.md` gerado:** ganha a seção "Skills", que liga cada tarefa à sua skill e ensina a personalizar.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Skills só no repositório do framework, baixadas na instalação | Exigiria rede e permitiria divergência de versão; embutidas, acompanham o binário |
| Gravar em `.agents/skills/` ou em pastas de cada ferramenta | Os caminhos ainda variam entre clientes; o `.claude/skills/` é o adaptador documentado no docs/14 e os prompts MCP cobrem os demais |
| `rors ai sync` sempre sobrescrever | Apagaria edições locais sem aviso; o fluxo previsto para personalizar é `.rors/ai/skills/` |
| Nunca sobrescrever sem `--force` | Nem a personalização documentada nem uma atualização do framework chegariam sem `--force`, que também apagaria edições à mão |
| Entregar `rors-page` já | Descreveria um Bridge que ainda não existe |

## Consequências

- **Positivas:**
  - todo projeto novo traz os roteiros das tarefas comuns, coerentes com a versão do framework, para qualquer cliente MCP ou que leia `.claude/skills/`;
  - o time personaliza sem fork.
- **Negativas e riscos:**
  - as skills precisam acompanhar a API: mudar comando ou código de erro exige revisar `crates/rors-cli/src/skills/` (os testes cobrem códigos e o fecho com `verify`, não o resto do texto);
  - um `rors ai sync` sem `--force` não atualiza skills editadas à mão, e o comando avisa quais ficaram para trás;
  - o cabeçalho é lido por um leitor mínimo (valores de uma linha, aspas opcionais), não por um parser YAML completo: blocos multilinha (`>`, `|`) são recusados com aviso.
- **Migração e compatibilidade:** projetos existentes rodam `rors ai sync` para receber as skills, e o `AGENTS.md` deles não muda sozinho.
