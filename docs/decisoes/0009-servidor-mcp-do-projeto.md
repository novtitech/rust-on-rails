# 0009. Servidor MCP do projeto (`rors mcp`, M3.1)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0002](0002-governanca-com-agentes-de-ia.md), [ADR 0007](0007-geradores-de-dados.md), [ADR 0008](0008-schema-e-sql-verificado.md), [docs/14](../14-ia-nativa.md), [docs/07](../07-cli.md)

## Contexto

O documento 14 promete que todo projeto RoRs nasce com um servidor MCP: o agente consulta a documentação **da versão instalada**, as rotas e o schema do projeto, roda os geradores em simulação e fecha a tarefa com `verify`, tudo com perfis de permissão e auditoria. Até aqui o agente só tinha a CLI, cuja saída em texto ele precisava interpretar, e a documentação que o modelo lembrava, quase sempre de outra versão ou de outro framework.

O MCP (Model Context Protocol) é JSON-RPC 2.0. No transporte stdio, cada mensagem ocupa uma linha. Os clientes atuais (Claude Code, Codex, Copilot, Cursor, Gemini) aceitam o protocolo de 2024-11-05 a 2025-11-25.

## Decisão

1. **`rors mcp` é um subcomando da CLI**, servido por stdio. O servidor não tem dependência nova: usa JSON-RPC escrito à mão sobre `serde_json`. Ele aceita uma mensagem por linha, com limite de 1 MiB: uma linha maior é descartada sem alocação e recebe `-32600`. A CLI implementa `initialize` (negocia a versão do protocolo), `ping`, `tools/list`, `tools/call`, `resources/list`, `resources/templates/list`, `resources/read` e `prompts/list` (vazio por enquanto). Não aceita lotes, que saíram do protocolo em 2025-06-18. stdout é só do protocolo e avisos vão para stderr. O transporte HTTP fica para quando houver servidor remoto.
2. **Ferramentas.** O ponto do documento 14 vira `_` (`docs_search` em vez de `docs.search`): alguns clientes só aceitam `[a-zA-Z0-9_-]` em nomes de ferramenta.

   | Ferramenta | Efeito | Perfil |
   |------------|--------|--------|
   | `conventions_get` | `AGENTS.md` e a configuração efetiva: valor só das chaves documentadas do framework (segredos mascarados). `[settings]` e seções reservadas aparecem como `[oculto: valor da aplicação]` | `read` |
   | `routes_list`, `db_status` | `rors routes --json`, `rors db status --json` (compila o projeto) | `read` |
   | `schema_get` | `db/schema.rs` | `read` |
   | `explain` | Código `RORS-*` (catálogo `rors_core::errors`) ou chave de configuração | `read` |
   | `docs_search`, `docs_get` | Documentação embutida no binário, busca por seção | `read` |
   | `verify` | O mesmo relatório do `rors verify --json` | `read` |
   | `generate` | `migration`, `model`, `resource`. **Simulação por padrão**: devolve os arquivos e o conteúdo final | `read`; `apply: true` exige `develop` |
   | `db_migrate` | `db migrate --env development`. Recusa (`RORS-AI-005`) com `RORS_ENV` diferente de `development`, com `RORS__DATABASE`, `RORS__DATABASE__*` ou `RORS_ROOT` no ambiente, e roda o app sem nenhuma variável `RORS_*` | `develop` |
   | `db_setup`, `db_seed` | `db setup` e `db seed` com `--env development --json` ([ADR 0053](0053-ciclo-de-vida-do-banco.md)): criar o banco se faltar, migrar e rodar os seeds. As mesmas travas do `db_migrate`. `db drop` e `db reset` não são expostos | `develop` |

   `routes_list`, `db_status`, `verify`, `db_migrate`, `db_setup` e `db_seed` compilam e executam código do projeto (`build.rs`, macros, testes, o próprio app). Por isso essas ferramentas não se anunciam como somente leitura (`readOnlyHint: false`, `openWorldHint: true`), mesmo no perfil `read`. O perfil `read` limita o que o servidor grava, não o que o código do projeto faz. Cada `cargo run` tem prazo de 10 min e cada etapa do `verify`, de 30 min. Da saída, fica só a cauda (4 MiB por fluxo). Argumentos fora do `inputSchema` são recusados (`RORS-AI-008`).

   Um erro de ferramenta volta como resultado com `isError: true`, `code` estável e `explain: rors://errors/<código>`. Esse formato permite que o agente se corrija sozinho. Já uma ferramenta inexistente é erro de protocolo (`-32602`).
3. **Recursos.** `rors://conventions` (AGENTS.md) e `rors://schema` (`db/schema.rs`). Os modelos `rors://errors/{code}` e `rors://docs/{id}`, cujo id é o caminho em `docs/` sem `.md`, completam a lista. Nenhum recurso lê um caminho vindo do cliente: documentos e códigos são procurados em listas fixas. `AGENTS.md`, `db/schema.rs` e o log de auditoria não seguem links simbólicos, para que um repositório não confiável não desvie leituras nem escritas para fora do projeto.
4. **Perfis.** `ai.permissions.default` vale `read` (padrão) ou `develop`, e `maintain` equivale a `develop` por enquanto. Essa chave e `ai.mcp.audit` são lidas **só do `rors.toml`**. O agente alcança `config/*.toml` e as variáveis de ambiente (editor, `env` do `.mcp.json`), e ampliar o perfil ou desligar a auditoria é decisão humana no arquivo revisado. Se outra camada tentar mudar essas chaves, ela é ignorada com aviso `RORS-AI-003`. A proteção do próprio `rors.toml` contra edição pelo agente cabe ao cliente e à revisão do PR. Um valor inválido, ou uma configuração que não carrega, cai para `read` com aviso `RORS-AI-003`: o servidor falha fechado. `--profile` só restringe e, se pedir mais do que o projeto permite, falha com `RORS-AI-004`. Ampliar é decisão humana, no `rors.toml`.
5. **Auditoria.** Com `ai.mcp.audit = true` (padrão), cada `tools/call` vira uma linha em `.rors/ai/audit.jsonl`. A linha registra horário RFC 3339, cliente (`clientInfo.name`), perfil, ferramenta, argumentos, `ok`/`error`/`denied` e duração. O arquivo é criado com permissão `0600` no Unix e fica fora do Git. Argumentos cujo nome contém `password`, `secret`, `token`, `key`, `credential`, `authorization`, `cookie` ou `url` viram `[redacted]`, strings longas são truncadas e estruturas profundas cortadas. As ferramentas que gravam ou executam código registram `started` antes de rodar. Se esse registro falhar, elas não rodam (`RORS-AI-009`). Uma falha ao registrar o resultado vira aviso em stderr. O arquivo cresce sem rotação nesta versão.
6. **Catálogo de erros.** `rors_core::errors::CATALOG` documenta todos os códigos emitidos (resumo, correção e documento). Um teste varre os crates e falha se algum código não estiver lá. O catálogo alimenta `explain`, `rors://errors/{code}` e o novo `rors explain <código> [--json]`.
7. **Projeto gerado.** `rors new` cria `.mcp.json`, que registra o servidor nos clientes compatíveis. Também ignora `/.rors/ai/audit.jsonl` no `.gitignore` e acrescenta ao `AGENTS.md` a orientação para usar as ferramentas.
8. **Fora deste incremento:** transporte HTTP, `context.pack`, `slice.describe`, `contracts.get`, `migration.plan`, `check`/`lint`/`test.run`, `impact`, `fix`, ferramentas de runtime (logs, traces), `db.query`, `db.reset`, prompts, memória (M3.3), zonas protegidas (`RORS-AI-001`) e `untrusted_data`. Também ficam para depois `generate slice/action` pelo MCP, porque esses geradores ainda não simulam.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| SDK `rmcp` | Traz `tokio` e macros para a CLI, que hoje é síncrona e enxuta; o subconjunto stdio usado cabe em poucas centenas de linhas testadas |
| Servidor dentro do binário da aplicação (`cargo run -- mcp`) | Exigiria compilar o app para consultar documentação e explicar erros; quebrado o build, o agente ficaria sem ajuda justo quando mais precisa |
| Nomes com ponto (`docs.search`) | Recusados por alguns clientes |
| Perfil padrão `develop` | Viola padrões seguros: gravar e migrar passa a ser decisão explícita do projeto |
| Documentação buscada na web | Teria a versão errada, exigiria rede e abriria espaço a injeção de conteúdo; a documentação embutida acompanha o binário |

## Consequências

- **Positivas:**
  - o agente consulta documentação e erros da versão exata, com saída estruturada e códigos que se explicam;
  - os geradores mostram o resultado antes de gravar;
  - toda chamada fica auditada.
- **Negativas e riscos:**
  - a documentação entra no binário via `include_str!` a partir de `docs/`, fora do diretório do crate. Publicar o `rors-cli` no crates.io exigirá copiar `docs/` para o pacote no processo de release (um teste garante que todo `.md` de `docs/` está embutido);
  - `routes_list`, `db_status` e `db_migrate` compilam o projeto, então a primeira chamada pode levar minutos;
  - o servidor atende uma chamada por vez: `verify` e `cargo run` o bloqueiam até terminar ou estourar o prazo, e `notifications/cancelled` ainda não interrompe nada. No prazo, só o `cargo` é encerrado, e o app que ele iniciou pode continuar até sair;
  - `.mcp.json` usa `"command": "rors"`. No Windows, alguns clientes precisam do caminho de `rors.exe`;
  - a redação de argumentos é por nome, então um segredo passado num campo de nome inocente seria registrado. Por isso nenhuma ferramenta atual recebe segredos.
- **Migração e compatibilidade:**
  - nada muda para projetos existentes, que podem criar o `.mcp.json` à mão (formato em docs/14);
  - as chaves `ai.permissions.default` e `ai.mcp.audit` passam a ser lidas da seção reservada `[ai]`.
