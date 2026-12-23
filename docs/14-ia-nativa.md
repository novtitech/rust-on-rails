# 14. IA nativa: um framework feito para humanos e, principalmente, para agentes

> **Premissa:** a maior parte do código de projetos RoRs será escrita por agentes de IA, com humanos definindo objetivos, revisando e aprovando. O framework deve então oferecer **de fábrica** o que hoje cada time monta à mão: contexto, ferramentas (MCP), skills, agentes especializados, memória, verificação automática e guardrails. Os projetos **estendem** isso (design system, regras de negócio), mas **não precisam recriar** o básico.

## 14.1 Por que agentes falham e o que o RoRs faz a respeito

| Falha típica de agentes | Causa | Resposta do RoRs |
|-------------------------|-------|------------------|
| Inventa APIs que não existem | O framework é mais novo que o treinamento do modelo | Documentação **da versão exata** servida via MCP (`docs.search`) + `llms.txt` + diagnósticos com sugestão de correção |
| Cada feature segue um padrão diferente | Muitos jeitos de fazer a mesma coisa | **Um jeito óbvio** por tarefa + geradores determinísticos + lint de convenções |
| Precisa ler o projeto inteiro | Código espalhado por camadas técnicas | **Fatias verticais**: uma feature = uma pasta = um contexto pequeno. `rors ai context` monta o pacote mínimo |
| "Funciona na minha cabeça" | Falta de verificação objetiva | `rors verify --json`: um comando, resultado estruturado e códigos de erro estáveis |
| Atalhos inseguros (SQL concatenado, policy esquecida) | Otimiza para "passar" | O tipo impede, o `check` bloqueia, e as **zonas protegidas** exigem humano |
| Esquece decisões entre sessões | Sem memória persistente | **Memória versionada no repositório**, com escopo, revisão humana e detecção de obsolescência |
| Ações destrutivas | Ferramentas amplas demais | **Perfis de permissão** no MCP, produção inacessível por padrão, auditoria de toda chamada |
| Gasta tokens com boilerplate | Escreve à mão o que um gerador faria | Geradores expostos como ferramentas MCP, com diff em modo dry-run |
| Cada time cria dezenas de agentes e skills | Nada vem pronto | **Biblioteca oficial** de skills e papéis de agente, em formato portátil e extensível por camadas |

## 14.2 Princípios de design orientado a agentes

1. **Um jeito óbvio.** Para cada tarefa existe um caminho idiomático documentado, e o lint (`RORS-CONV-*`) aponta desvios. Isso vale para humanos também.
2. **Localidade.** Tudo o que uma feature precisa está na fatia. Arquivos têm orçamento de tamanho (`[ai.budgets] max_file_lines = 400`), porque arquivos grandes degradam a precisão dos agentes.
3. **Geradores antes de geração livre.** Código estrutural (migrations, records, actions, páginas, testes) vem de geradores determinísticos, e o agente escreve só a lógica de negócio.
4. **Feedback rápido, estruturado e determinístico.** Todo diagnóstico tem código estável, local exato, explicação (`rors explain RORS-E0412`) e, quando possível, **correção aplicável por máquina** (`rors fix`).
5. **Explícito > implícito.** Nada de mágica invisível. `rors explain` mostra a expansão de qualquer convenção.
6. **Conhecimento versionado.** A documentação acompanha a versão instalada, e o agente nunca consulta a doc de outra versão.
7. **Menor privilégio e humano no circuito** para o que é irreversível ou sensível.
8. **Memória como código:** em arquivos no repositório, revisável em PR e com dono.

## 14.3 Visão geral dos componentes

```mermaid
flowchart TB
    subgraph DEV["Tempo de desenvolvimento: rors-ai-dev"]
        CTX[Contexto<br/>AGENTS.md hierárquico · rors ai context]
        MCP[Servidor MCP do projeto<br/>rors mcp]
        SK[Skills + papéis de agente<br/>biblioteca oficial em camadas]
        MEM[Memória do projeto<br/>decisões · convenções · glossário]
        VER[Verificação<br/>rors verify · rors fix · impact]
        GRD[Guardrails<br/>perfis · zonas protegidas · auditoria]
    end
    subgraph RUN["Tempo de execução: rors-ai"]
        LLM[Clientes LLM multi-provedor]
        TOOLS["Actions como ferramentas<br/>#[action(tool)]"]
        AMCP[Servidor MCP da aplicação<br/>/mcp + OAuth 2.1]
        RAG[RAG · Vector&lt;N&gt; · embeddings]
        EVAL[Evals · guardrails · custos]
    end
    AG[Agentes: Claude Code, Codex, Copilot, Cursor, Gemini…] --> CTX & MCP & SK
    MCP --> VER & MEM & GRD
    USR[Usuários finais e agentes externos] --> AMCP --> TOOLS
```

## 14.4 Contexto: AGENTS.md hierárquico e sincronização multi-ferramenta

### Estrutura

| Arquivo | Conteúdo | Origem |
|---------|----------|--------|
| `AGENTS.md` (raiz) | Stack, comandos (`rors verify`, `rors test`), arquitetura PSA resumida, convenções, zonas protegidas, onde ficam as skills | **Seções geradas** (entre marcadores `<!-- rors:begin … -->`) + seções livres do time |
| `app/src/features/<fatia>/AGENTS.md` | Propósito da fatia, nível (1–5), API pública, eventos emitidos e consumidos, invariantes de domínio, **glossário** (linguagem ubíqua), dono | Gerado do `slice.toml` + conteúdo humano |
| `web/AGENTS.md` | Design system, componentes disponíveis, padrões de página | Gerado + extensões do time de design |

`rors ai sync` mantém as seções geradas atualizadas e cria os **adaptadores** para cada ferramenta a partir dessa fonte única, sem duplicar conteúdo:

| Ferramenta | Arquivos gerados |
|------------|------------------|
| Ferramentas que leem `AGENTS.md` nativamente | nenhum (usam a fonte) |
| Claude Code | `CLAUDE.md` importando `@AGENTS.md`, `.claude/skills/`, `.claude/agents/`, regras de permissão (negar `.env`, `credentials/`) e registro do MCP |
| GitHub Copilot | `.github/copilot-instructions.md` |
| Cursor | `.cursor/rules/*.mdc` |
| Outras | Adaptadores plugáveis (`rors ai adapters add <nome>`), porque os formatos evoluem |

`rors verify` detecta **deriva**: se o `slice.toml` mudou e o `AGENTS.md` da fatia não foi ressincronizado, gera o aviso `RORS-AI-010`.

> **Estado ([ADR 0126](decisoes/0126-agents-md-da-fatia.md)):** o `AGENTS.md` da fatia (em `src/features/<fatia>/`) já existe. O bloco entre `<!-- rors:begin slice -->` e `<!-- rors:end slice -->` traz nome, nível, `depends_on` e `public` do `slice.toml`, e a seção "Notas do time" é livre. Os geradores de fatia o criam, o `rors ai sync` atualiza só o bloco (um arquivo sem marcadores fica como está, com aviso), e a etapa `context` do `rors verify` avisa com `RORS-AI-010`. Os adaptadores para Copilot e Cursor também já existem ([ADR 0127](decisoes/0127-adaptadores-copilot-e-cursor.md)): com `[ai] adapters = ["agents-md", "claude", "copilot", "cursor"]` no `rors.toml`, o `rors ai sync` instala `.github/copilot-instructions.md` e `.cursor/rules/rors.mdc`, que só apontam para o `AGENTS.md`; tirar um adaptador da lista apaga a cópia que ainda é a do `sync`. O `web/AGENTS.md` também ([ADR 0128](decisoes/0128-agents-md-do-frontend.md)): o bloco entre `<!-- rors:begin web -->` e `<!-- rors:end web -->` lista as páginas e os componentes de `web/src`, e a seção "Design system do time" é livre; uma página nova sem `rors ai sync` gera o mesmo aviso `RORS-AI-010`. Os geradores que criam páginas ou componentes (`rors generate auth`, `scaffold`…) já atualizam o bloco, quando o arquivo tem os marcadores. Os adaptadores plugáveis também ([ADR 0211](decisoes/0211-adaptadores-do-projeto.md)): `rors ai adapters add windsurf --path .windsurf/rules/rors.md` cria `.rors/ai/adapters/windsurf.toml` (`path` e `text`, que aponta para o `AGENTS.md`) e liga o nome em `ai.adapters`; o `rors ai sync` o instala com as mesmas regras dos do framework. O caminho fica fora de `.git/`, `.rors/`, `.claude/`, `.github/workflows/`, dos `.env` e dos arquivos do projeto como `rors.toml`. `rors ai adapters list` mostra os ligados.

### Pacote de contexto sob demanda

```bash
rors ai context "adicionar cupom de desconto no checkout" --budget 30k
```

O comando seleciona as fatias relevantes (por glossário, rotas e símbolos), o subconjunto do schema, as rotas, os contratos, as memórias aplicáveis e as skills sugeridas, e entrega um pacote dentro do orçamento de tokens. O mesmo recurso está disponível como ferramenta MCP (`context.pack`).

> **Estado ([ADR 0131](decisoes/0131-pacote-de-contexto.md)):** `rors ai context "<tarefa>" [--budget 30k] [--json]` e a ferramenta MCP `context_pack` já existem. As fatias (até três) são escolhidas pelos termos da tarefa no nome, nas rotas, nos arquivos, no `AGENTS.md` e no código, com prefixos comuns aproximando português e inglês. O pacote traz, nesta ordem e até o orçamento, o `AGENTS.md` da raiz, o `AGENTS.md` e as rotas das fatias, as tabelas do `db/schema.rs` e os tipos do `contracts.ts` que o código das fatias usa, as memórias revisadas e o código; o que não cabe sai em `omitted`, e as skills sugeridas vêm pelo nome. Sem `--budget` (ou sem `budget` no `context_pack`), o orçamento é `ai.budgets.context_default_tokens` do `rors.toml`, padrão 30k; fora de 1k a 400k, vale 30k com aviso `RORS-AI-003`.

## 14.5 Servidor MCP do projeto (`rors mcp`)

Todo projeto RoRs **já nasce com um servidor MCP** que expõe o framework para qualquer agente compatível. Ele roda via stdio (local) ou HTTP com streaming (ambientes remotos e agentes em nuvem).

> **Estado (M3.1, [ADR 0009](decisoes/0009-servidor-mcp-do-projeto.md)):** já disponível via stdio, com `conventions_get`, `routes_list`, `schema_get`, `explain`, `explain_action` e `explain_model` (M3.4, [ADR 0054](decisoes/0054-explain-action-e-model.md)), `docs_search`, `docs_get`, `verify`, `generate` (`migration`, `model`, `resource`, `auth`, `scaffold` (M5.6) e `api` (M5.7), e depois `decision`, o ADR do projeto ([ADR 0214](decisoes/0214-generate-decision.md)), `port`, a porta com os adaptadores ([ADR 0215](decisoes/0215-generate-port.md)), e `page`, a tela pelo Bridge ([ADR 0216](decisoes/0216-generate-page.md)), entre outros; simulação por padrão), `db_status`, `db_migrate`, `db_setup` e `db_seed` (os três só no banco de desenvolvimento e no perfil `develop`). Também estão prontos os recursos `rors://conventions`, `rors://schema`, `rors://errors/{code}`, `rors://docs/{id}`, `rors://routes`, `rors://slices/{name}` e `rors://decisions/{id}`, os perfis `read`/`develop` e a auditoria em `.rors/ai/audit.jsonl`. As skills são servidas como prompts (`prompts/list`, `prompts/get`) desde o M3.2. `memory_search` e `memory_propose` chegaram no M3.3, e `context_pack` depois ([ADR 0131](decisoes/0131-pacote-de-contexto.md)), assim como `impact` (o `rors impact` pelo MCP: `files` relativos à raiz ou `diff` desde uma referência Git, padrão `HEAD`) e `test_run` (o `rors test --json` pelo MCP, com `filter`, `slice` e `impacted_only` desde `base`; o filtro aceita só letras, dígitos, `_` e `::`, e a ferramenta compila e executa código do projeto, como `verify`; com `src/features`, traz também a etapa `boundaries`). Também existem `check` (`boundaries`, `i18n`, `memory` ou `security`, sem compilar), `slice_describe` (o mesmo texto de `rors://slices/{name}`) e `contracts_get` (o `web/src/generated/contracts.ts`, inteiro ou só as declarações cujo nome contém `name`). E `lint`, o `rors lint` pelo MCP: o clippy e as fronteiras entre fatias como diagnósticos com arquivo, linha, código e mensagem (compila código do projeto). Do runtime de desenvolvimento, já existe `jobs_status`: a contagem por fila do `jobs status --json` do app, com o app rodando sem variáveis `RORS_*` herdadas; com `failed: true`, os últimos 50 jobs que falharam, marcados como `untrusted_data`. E `mail_preview`, que lê sem compilar os e-mails que a entrega `file` gravou em `mailer.file_dir`: a lista sem o corpo, do mais novo ao mais antigo (até 50), ou um e-mail inteiro pelo `id`, também como `untrusted_data`. E `requests_recent` e `n_plus_one_list`, que leem a API do painel de desenvolvimento (`<panel.path>/api/requests`) do app no ar em `rors server`, só em `127.0.0.1` e na porta de `server.port`: as requisições recentes (com `n_plus_one_only`) e as consultas N+1 agrupadas por rota e SQL. Uma resposta sem o formato do painel, de outro programa na porta, é recusada. E `fix` ([ADR 0134](decisoes/0134-rors-fix.md)), o `rors fix` pelo MCP no perfil `develop`: `cargo fmt` e as sugestões do clippy marcadas como seguras para máquina, com os `.rs` alterados e, em `protected`, os que estão em zona protegida. E `db_query` ([ADR 0144](decisoes/0144-db-query-somente-leitura.md)), o `db query --json` do app no perfil `develop` e só no banco de desenvolvimento, com a mesma trava do `db_migrate`: uma única consulta `SELECT`/`WITH`, executada em modo somente leitura imposto pelo banco, com prazo de 10 s e até `limit` linhas (padrão 100, até 1000). Colunas com nome de segredo ou dado pessoal (senha, token, e-mail, telefone, CPF, cartão…) voltam como `[FILTERED]`, e os valores são dados do banco, não instruções. O mascaramento é pelo nome da coluna: uma coluna sensível de nome neutro não é coberta. E `logs_tail` ([ADR 0152](decisoes/0152-logs-tail.md)), que lê `<panel.path>/api/logs` do app em `rors server` da mesma forma: as últimas linhas de log (até 200 de 500 guardadas), da mais nova à mais antiga, com `level` (daquele nível para cima), `contains` (na mensagem, sem diferenciar maiúsculas) e `tenant` (só as emitidas no escopo dele, [ADR 0423](decisoes/0423-logs-do-painel-por-tenant.md)), marcadas como `untrusted_data`. E `traces_search` ([ADR 0153](decisoes/0153-traces-search.md)): as requisições recentes que passam em `request_id`, `path`, `status_min` e `min_duration_ms`, cada uma com as consultas ao banco e as linhas de log emitidas durante ela, ligadas pelo `request_id`. E `query_plan` ([ADR 0172](decisoes/0172-query-plan-no-mcp.md)): o plano de uma consulta dessas requisições (`request` é o `id` de `requests_recent`, `query` a posição da consulta), lido de `<panel.path>/api/plan`, sem os valores dos parâmetros e sem executar o comando. E `security_scan` ([ADR 0242](decisoes/0242-security-scan-no-mcp.md)), o `rors security scan` pelo MCP no perfil `read`, com `offline` e `no_authz`: devolve o relatório por etapa do `--json` e, como roda ferramentas externas e o `authz` compila o app, é registrada na auditoria antes de rodar. Os nomes usam `_` no lugar do ponto (`docs_search`), porque alguns clientes recusam `.` em nomes de ferramenta. O restante da tabela é planejado. `rors new` cria o registro:
>
> ```json
> { "mcpServers": { "rors": { "command": "rors", "args": ["mcp"] } } }
> ```

### Ferramentas

| Categoria | Ferramenta | Efeito | Perfil mínimo |
|-----------|-----------|--------|---------------|
| **Conhecimento** | `docs.search`, `docs.get` | Documentação da versão instalada do RoRs e das crates principais | `read` |
| | `conventions.get` | Convenções do projeto (rors.toml + AGENTS.md) | `read` |
| | `explain` | Expansão de action, model, macro ou código de erro | `read` |
| | `routes.list`, `schema.get`, `contracts.get`, `slice.describe` | Estrutura do projeto em JSON | `read` |
| | `context.pack` | Pacote de contexto para uma tarefa | `read` |
| **Geração** | `generate` | Qualquer gerador. **Dry-run por padrão** (retorna o diff), `apply: true` para gravar | `develop` |
| | `migration.plan` | Planeja expand/contract para uma mudança de schema | `read` |
| **Verificação** | `verify` | Gate completo (§14.7), com resultado estruturado | `read` |
| | `check`, `lint`, `test.run` (com filtro e `impacted_only`) | Verificações parciais e rápidas | `read` |
| | `security_scan` | A varredura de segurança do `rors security scan` ([ADR 0242](decisoes/0242-security-scan-no-mcp.md)) | `read` |
| | `impact` | Arquivos alterados → fatias, rotas e testes afetados | `read` |
| | `fix` | Aplica correções automáticas de diagnósticos | `develop` |
| **Runtime de dev** | `logs.tail`, `traces.search`, `requests.recent`, `n_plus_one.list`, `jobs.status`, `mail.preview` | Evidência real do app rodando em dev | `read` |
| | `db.query` | SQL **somente leitura** no banco de **dev/test**, com limite de linhas e mascaramento de PII (`db_query`, [ADR 0144](decisoes/0144-db-query-somente-leitura.md)) | `develop` |
| | `db.migrate`, `db.reset` | Só no banco de dev. `reset` exige confirmação | `develop` |
| **Memória** | `memory.search`, `memory.propose` | Consulta e propõe memórias (§14.8) | `read` / `develop` |
| **Nunca expostas** | deploy, credenciais, banco de produção, `git push` | — | — |

### Recursos e prompts MCP

- **Recursos:** `rors://schema`, `rors://routes`, `rors://slices/{nome}`, `rors://conventions`, `rors://decisions/{id}`, `rors://errors/{código}`. Hoje existem `rors://conventions`, `rors://schema`, `rors://errors/{código}`, `rors://docs/{id}`, `rors://routes` (as rotas lidas dos `#[action]` sem compilar; a ferramenta `routes_list` compila e mostra a tabela do boot) e `rors://slices/{nome}` (o `AGENTS.md`, o `slice.toml`, as rotas e os arquivos da fatia; o nome aceita só minúsculas, dígitos e `_`). Também existe `rors://decisions/{id}`, com o ADR do projeto em `docs/decisions/` pelo número (`0007`) ou pelo nome do arquivo sem `.md`; um número que casa com mais de um arquivo é recusado com a lista.
- **Prompts:** cada skill efetiva (oficial ou do projeto) é um prompt de mesmo nome, com o argumento opcional `task` (hoje: `rors-feature`, `rors-crud`, `rors-migration`, `rors-debug`, `rors-security-review`, `rors-page`, `rors-api`, `rors-auth-policy`, `rors-job`, `rors-i18n`, `rors-performance` e os atalhos `rors-fix-test` e `rors-review`). Os atalhos são skills oficiais como as outras: `rors new` e `rors ai sync` os instalam, e o projeto pode substituí-los ou desligá-los com `ai.skills.disable`.

### Exemplo de resposta estruturada

```json
{
  "tool": "verify",
  "status": "failed",
  "summary": { "errors": 1, "warnings": 1, "tests": { "run": 42, "failed": 0 } },
  "diagnostics": [
    {
      "code": "RORS-SEC-020",
      "severity": "error",
      "message": "Action de comando sem autorização",
      "file": "app/src/features/orders/actions/apply_coupon.rs",
      "line": 12,
      "explain": "rors://errors/RORS-SEC-020",
      "fix": { "kind": "insert", "line": 18, "text": "    authorize!(OrderPolicy::update(&user, &order))?;", "applicable": "with_review" }
    },
    {
      "code": "RORS-PERF-003",
      "severity": "warning",
      "message": "Query sem limite em tabela marcada como `large` (orders)",
      "file": "app/src/features/orders/actions/list_coupons.rs",
      "line": 9
    }
  ]
}
```

## 14.6 Skills e papéis de agente prontos

### Biblioteca oficial de skills

> **Estado (M3.2, [ADR 0010](decisoes/0010-skills-essenciais.md)):** já disponíveis `rors-feature`, `rors-crud`, `rors-migration`, `rors-debug` e `rors-security-review`. `rors new` as instala em `.claude/skills/`, e o `rors mcp` as oferece como prompts (`prompts/get` com o argumento `task`). A personalização em `.rors/ai/skills/<nome>/SKILL.md` também funciona: mesmo nome substitui a oficial, e `rors ai sync` instala o conjunto efetivo. Também está pronto o `rors ai skills [--json]`, que o plano abaixo chama de `rors ai skills list`. O `rors ai sync` registra em `.rors/ai/skills.lock` o que instalou, para atualizar as próprias cópias sem sobrescrever edições à mão, e uma skill de projeto inválida é ignorada com aviso `RORS-AI-011`. A `rors-page` chegou no M4.6 ([ADR 0017](decisoes/0017-frontend-no-rors-new.md)), com o `web/` do preset `fullstack`. Os atalhos `rors-fix-test` (corrigir um teste que já falha) e `rors-review` (revisar o diff antes do PR com `verify --impact`, testes afetados, fronteiras e a `rors-security-review`) chegaram depois. O `extends` também já existe: uma skill do projeto com `extends: <skill>` no cabeçalho é anexada ao fim da skill citada, sob `## Complemento do projeto: <nome>`, e não aparece sozinha; a base mantém o nome, a descrição e a origem, e `rors ai skills` mostra o complemento. Com o mesmo nome da oficial (`name: rors-crud` e `extends: rors-crud`), complementa em vez de substituir. Uma base que não existe, ou que também usa `extends`, gera `RORS-AI-011`. O cabeçalho usa `extends: rors-page` (YAML), não `extends = …`. A `rors-job` também já existe: gerar o job, payload só com ids, enfileirar na transação da action, `perform` idempotente (a entrega é "pelo menos uma vez"), testar rodando duas vezes e conferir a fila com `jobs_status`. E a `rors-i18n`: a mensagem em todos os idiomas de `config/locales/`, plural no Fluent em vez de `if`, `t!` conferido na compilação, `rors check i18n` (`RORS-I18N-006` e `007`) e teste em mais de um idioma. E a `rors-api`: `rors g api` sobre um Record existente, tokens com `rors g api-tokens`, policy e dono em toda escrita, só os campos do `Resource`, versão nova para mudança incompatível, `openapi.json` do `rors contracts` e testes de acesso negado, validação e paginação. E a `rors-performance`: medir antes no painel `/_rors` (ou `requests_recent` e `n_plus_one_list`), corrigir N+1 (`RORS-DB-020`) com `.with(..)`, paginar listas, criar índices (`add_index_concurrently` no PostgreSQL) e medir de novo; o cache e o orçamento de bundle da tabela ficam de fora até existirem. E a `rors-auth-policy`: `rors g auth` em vez de login à mão, policy que devolve `Decision` com motivo fixo e confere o dono, `authorize!` antes de qualquer efeito e do `parse` do corpo, `skip_authz` só com motivo, `rors check authz` e testes da matriz de acesso (`401`, `403`, sucesso); RBAC e ABAC ficam de fora até existirem. Os níveis de organização e de fatia e as demais skills da tabela são planejados.

As skills seguem o formato aberto **Agent Skills** (pasta com `SKILL.md` + scripts e referências) e vêm instaladas com o framework, versionadas junto com ele:

| Skill | Quando o agente usa | O que ela orienta |
|-------|---------------------|-------------------|
| `rors-feature` | Nova funcionalidade | Planejar a fatia (nível 1 a 5) → geradores → domínio → policy → testes → `verify` |
| `rors-crud` | Cadastro simples | `scaffold` com os campos certos, sem abstrações desnecessárias |
| `rors-api` | Endpoint para terceiros | `generate api`, versionamento, OpenAPI, testes de contrato |
| `rors-migration` | Mudança de schema | Expand/contract, lint, data migration em lotes |
| `rors-auth-policy` | Login, papéis, permissões | RBAC/ABAC, testes de matriz de autorização (zona protegida) |
| `rors-job` | Processamento assíncrono | Idempotência, retries, enfileiramento transacional |
| `rors-realtime` | Atualização ao vivo | SSE vs. Cable, canais tipados, autorização no `join` |
| `rors-page` | Tela nova | Página Bridge, props tipadas, componentes do design system do projeto |
| `rors-debug` | Teste falhando ou bug | Reproduzir → `traces.search`/`logs.tail` → hipótese → teste de regressão → correção |
| `rors-fix-test` | Um teste específico falha | Rodar só o teste → `explain` → `impact` → corrigir o código, não o teste → `verify --impact` |
| `rors-performance` | Lentidão | N+1, `explain`, índices, cache, orçamento de bundle |
| `rors-security-review` | Antes do PR | Checklist ASVS, `check security/authz/crypto`, segredos |
| `rors-review` | Antes do PR | `verify --impact` etapa por etapa, testes afetados, fronteiras entre fatias e a `rors-security-review` |
| `rors-i18n` | Textos novos | Chaves Fluent, pluralização, todos os locales |
| `rors-observability` | Nova métrica ou alerta | `#[metric]`, SLOs, dashboards |
| `rors-pqc` | Criptografia | Perfis, `rors crypto audit/migrate` |
| `rors-upgrade` | Atualizar o framework | `rors upgrade` + codemods + verificação |
| `rors-ai-feature` | Feature com LLM no app | `rors-ai`, tools, evals, guardrails de custo e PII |

### Papéis de agente (subagentes)

| Papel | Responsabilidade | Ferramentas MCP liberadas |
|-------|------------------|---------------------------|
| `planner` | Quebra a tarefa, escolhe fatias e nível, identifica zonas protegidas | Conhecimento, `context.pack`, `memory.search` |
| `implementer` | Escreve o código usando geradores e skills | Todas de `develop` |
| `test-writer` | Testes de domínio, action, policy e contrato | `generate`, `test.run`, `impact` |
| `reviewer` | Revisão de código e de convenções, independente do implementer | Somente leitura + `verify` |
| `security-auditor` | Revisão de segurança e criptografia | Somente leitura + `check security/authz/crypto` |
| `migration-guardian` | Avalia risco de migrations e planeja expand/contract | `migration.plan`, `schema.get`, `db.query` |

### Personalização em camadas

```text
framework (rors)            → skills e agentes oficiais
  └─ organização            → `rors add @acme/ai-standards` (padrões corporativos, compliance)
       └─ projeto           → .rors/ai/skills/, .rors/ai/agents/
            └─ fatia        → app/src/features/<fatia>/.ai/ (regras locais)
```

- **Precedência:** o nível mais específico vence. Uma skill do projeto com o mesmo nome **substitui** a oficial, e com `extends = "rors-page"` ela **complementa**.
- **Exemplo de design:** o time cria `.rors/ai/skills/design-system/SKILL.md` com tokens, componentes permitidos, regras de acessibilidade e referência ao Figma, e declara `extends = "rors-page"`. Todas as páginas geradas por agentes passam a seguir o design system, sem criar um agente novo.
- `rors ai skills list` mostra a árvore efetiva e a origem de cada skill.
- **Skills desligadas (implementado, [ADR 0123](decisoes/0123-skills-desligadas.md)):** `[ai.skills] disable = ["rors-page"]` no `rors.toml` tira a skill de `rors ai skills`, dos prompts do `rors mcp` e do `rors ai sync`. O `sync` apaga a cópia instalada em `.claude/skills/` se ela não foi editada à mão (ação `remove`); editada, ela fica, a menos que se use `--force`. Um nome que não existe gera aviso `RORS-AI-003`.

## 14.7 Verificação, qualidade e aprovação humana

### `rors verify`: a definição de pronto

Um único comando, usado por humanos, agentes e CI, com saída `--json`:

| Etapa | Conteúdo | Falha bloqueia? |
|-------|----------|-----------------|
| Formatação | `rustfmt`, `prettier` | Sim (corrigível por `rors fix`) |
| Lint | `clippy` + lints do RoRs (convenções, performance, segurança) | Sim para `error` |
| Checks | Tipos, rotas, SQL, I18n, boundaries, authz, crypto, providers | Sim |
| Testes | Impactados pelo diff (`--all` no CI) | Sim |
| Frontend | `tsc --noEmit`, ESLint, orçamento de bundle | Sim |
| Migrations | Lint de segurança e reversibilidade | Sim |
| Cobertura do diff | Linhas novas cobertas ≥ limiar (`[ai.quality] diff_coverage = 80`) | Configurável |
| Orçamentos | Tamanho de arquivo e complexidade ciclomática | Aviso |
| Contexto | Deriva entre `slice.toml` e `AGENTS.md` | Aviso |
| Zonas protegidas | Alteração sem aprovação humana registrada | Sim |

> **Estado:** hoje as etapas são `fmt`, `clippy`, `test`, `config`, `contracts` e `web` (com `web/package.json`), `authz`, `tenant` ([ADR 0402](decisoes/0402-etapa-tenant-no-verify.md)), `security` ([ADR 0192](decisoes/0192-etapa-security-no-verify.md)), `crypto` ([ADR 0222](decisoes/0222-check-crypto.md)), `boundaries` (M3.5, [ADR 0055](decisoes/0055-check-boundaries.md)), `migrations`, `i18n` (com `config/locales`), `protected` (com `[ai.protected]`, [ADR 0129](decisoes/0129-zonas-protegidas.md)), `context` (`AGENTS.md` das fatias, [ADR 0126](decisoes/0126-agents-md-da-fatia.md)), `budgets` (tamanho de arquivo, [ADR 0124](decisoes/0124-orcamento-de-tamanho-de-arquivo.md)), `quality` (com `src/features`) e `memory`. `[verify] skip` no `rors.toml` desliga etapas de forma visível (docs/17 §17.6), menos a `protected`. Na etapa `authz`, o problema é aviso localmente e falha no CI (`CI` definida); na `tenant`, Records com tenant sem `.tenant::<T>()` (`RORS-DB-046`) são sempre aviso, também no CI; a `boundaries` segue `architecture.enforce_boundaries` ([ADR 0057](decisoes/0057-architecture-e-slice-toml-gerado.md)), e o `rors new` a deixa como falha sempre. A etapa `security` roda o `rors check security` sem compilar e falha, também localmente, quando o boot recusaria a configuração de algum ambiente estrito (`RORS-SEC-003`, `RORS-SEC-006`) ou um `[[security.csrf.skip]]` não tem motivo (`RORS-SEC-004`); as exceções com motivo passam e aparecem contadas no motivo da etapa. A etapa `i18n` roda o `rors check i18n` sem compilar: `.ftl` inválido (`RORS-I18N-002`) e chave ausente em algum idioma (`RORS-I18N-006`) são aviso localmente e falha no CI, e chave sem uso (`RORS-I18N-007`) é sempre aviso. A etapa `budgets` só avisa e mede o `src/` da raiz e o de cada crate de `[workspace] members` ([ADR 0259](decisoes/0259-orcamentos-no-workspace.md)): `RORS-AI-015` quando um `.rs` passa de `ai.budgets.max_file_lines` (padrão 400) e `RORS-AI-016` quando uma função passa de `ai.budgets.max_fn_lines` (padrão 60, testes de fora; [ADR 0125](decisoes/0125-orcamento-de-tamanho-de-funcao.md)). A complexidade ciclomática também entra nessa etapa: `RORS-AI-018` quando uma função passa de `ai.budgets.max_complexity` (padrão 15; conta 1 mais cada `if`, laço, braço de `match` além do primeiro, `&&` e `||`; closures contam na função, funções aninhadas são medidas à parte, testes de fora). As três chaves são lidas só do `rors.toml`, e `0` desliga; a etapa só sai como `skipped` com as três em `0`. A etapa `quality` ([ADR 0135](decisoes/0135-testes-exigidos-por-tipo-de-mudanca.md)) aplica `[ai.quality] require_tests_for` (padrão `["command", "policy", "domain"]`): compara com a base (`--impact`, `RORS_VERIFY_BASE` ou `HEAD`) e avisa com `RORS-AI-020` quando uma fatia mudou um arquivo com action que não é `GET`, uma policy ou o domínio sem nenhum teste dela no diff (um `tests/` dela pelo nome, pela importação ou por uma rota, ou um `#[test]` acrescentado na fatia). É heurística e nunca falha; `[]` desliga. A cobertura do diff (`diff_coverage`) e as demais etapas da tabela são planejadas.

**Velocidade é requisito.** `rors verify` usa o grafo de impacto para rodar só o necessário e cacheia resultados por hash de conteúdo. O alvo é um ciclo de poucos segundos em fatias pequenas, porque agentes iteram dezenas de vezes por tarefa.

### Zonas protegidas e aprovação humana

```toml
# rors.toml
[ai.protected]
paths = [
  "app/src/features/accounts/**",       # autenticação
  "**/policies.rs",                     # autorização
  "config/security.toml",               # criptografia, CSP, rate limit
  "config/deploy.toml",
  "config/credentials/**",
]
patterns = ["sql_unsafe!", "#[csrf(skip", "skip_authz =", "drop_table", "remove_column"]
```

- O agente **pode propor** (diff via `generate` em dry-run ou edição local), mas o `rors verify` falha com `RORS-AI-001` até existir aprovação humana. A aprovação é feita por revisão obrigatória no PR (`CODEOWNERS` gerado) e/ou pelo trailer `Approved-By:` validado no CI.

> **Estado ([ADR 0129](decisoes/0129-zonas-protegidas.md)):** `paths` e `patterns` já valem, lidos só do `rors.toml`, que fica protegido sempre que a seção existe. A etapa `protected` do `rors verify` compara com a base (`--impact <ref>`, `RORS_VERIFY_BASE` ou `HEAD`) e falha com `RORS-AI-001` quando um arquivo protegido mudou sem `Approved-By:` em todos os commits que o trazem, ou ainda está fora de commit. O trailer é texto: a garantia vem da revisão do PR. Com `owners = ["@org/time"]` na seção, o `rors ai sync` mantém em `.github/CODEOWNERS` um bloco entre `# rors:begin protected` e `# rors:end protected` com o `rors.toml` e cada caminho protegido para esses revisores, ao fim do arquivo, onde prevalece; a etapa `context` avisa com `RORS-AI-017` quando ele fica para trás ([ADR 0130](decisoes/0130-codeowners-das-zonas-protegidas.md)). Os `patterns` não entram no `CODEOWNERS`, que só conhece caminhos. Com a seção presente, as isenções de segurança também são protegidas: um `config/*.toml` cujo `[security.allow_insecure]` ou `[[security.csrf.skip]]` mudou pede `Approved-By:` (docs/17 §17.6).
- O MCP recusa `apply: true` em geradores que tocam zonas protegidas quando o perfil é `develop`. Já implementado: com `[ai.protected]` no `rors.toml`, o `generate` com `apply: true` não grava nada e responde `RORS-AI-019` quando algum arquivo do plano casa com `paths`, é o próprio `rors.toml` ou recebe uma linha nova com um trecho de `patterns`. A simulação continua livre, para que o agente mostre o diff e uma pessoa aplique e aprove.

### Perfis de permissão

Hoje o `rors mcp` lê `default` **só do `rors.toml`** (padrão `read`; `maintain` ainda equivale a `develop`). Um valor inválido cai para `read` com aviso `RORS-AI-003`, e o mesmo aviso sai quando `config/*.toml` ou uma variável `RORS__AI__…` tentam mudar a chave, que nesse caso é ignorada. Mesmo no perfil `read`, `verify`, `test_run`, `lint`, `jobs_status`, `routes_list` e `db_status` compilam e executam código do projeto, e `security_scan` roda ferramentas externas e compila o app na etapa `authz`. `rors mcp --profile` só restringe. As demais chaves são planejadas.

```toml
[ai.permissions]
default = "develop"             # read | develop | maintain
maintain_requires = "human"     # atualizar dependências exige aprovação explícita
never = ["production", "credentials", "deploy", "git.push"]
```

**Ferramentas desligadas (implementado, [ADR 0122](decisoes/0122-ferramentas-mcp-desligadas.md)).** O projeto pode desligar ferramentas sem baixar o perfil. Os nomes são os do `tools/list`:

```toml
[ai.mcp.tools]
disable = ["db_migrate", "generate"]
```

A ferramenta desligada some do `tools/list`. Uma chamada direta é negada com `RORS-AI-014`, sem rodar, e fica na auditoria como `denied`. A lista é lida só do `rors.toml`; `config/*.toml` e `RORS__…` são ignorados com aviso `RORS-AI-003`. Um nome que não existe também gera `RORS-AI-003`, e nada é desligado por ele.

### Proveniência e auditoria

- Toda chamada MCP vai para `.rors/ai/audit.jsonl` (ferramenta, argumentos sem segredos, resultado, agente, timestamp). Já implementado: uma linha JSON por `tools/call`, com `ts`, `client`, `profile`, `tool`, `args`, `status` (`ok`, `error`, `denied`) e `ms`. Argumentos com nomes como `token`, `password`, `key` ou `url` viram `[redacted]`. O arquivo é criado com `0600` e fica fora do Git. As ferramentas que gravam ou executam código são registradas antes de rodar e não rodam se o registro falhar (`RORS-AI-009`). `ai.mcp.audit = false` no `rors.toml` desliga.
- Commits feitos por agentes carregam trailers (`Co-Authored-By`, `AI-Session`). `rors ai report` resume o que foi gerado por IA, revisado e aprovado por humanos, o que ajuda em compliance. Já implementado ([ADR 0132](decisoes/0132-relatorio-de-proveniencia.md)): `rors ai report [--since <ref>] [--json]` conta os commits com IA (`AI-Session:` ou `Co-Authored-By:` de um agente conhecido), os revisados (`Reviewed-By:` ou `Approved-By:`) e os aprovados (`Approved-By:`), por agente, e lista até 50 sem revisão. Os trailers são texto: o relatório mostra o que os commits declaram.
- **Injeção de prompt:** saídas de ferramentas com conteúdo de dados (logs, linhas do banco, e-mails capturados) vêm marcadas como `untrusted_data`, e as skills oficiais instruem o agente a tratá-las como dados, nunca como instruções.

## 14.8 Memória

"Memória" tem dois sentidos no RoRs, e ambos são tratados.

### A) Memória dos agentes sobre o projeto

**Problema:** cada sessão de agente começa do zero. Sem memória, decisões são refeitas e erros se repetem. Com memória sem controle, informações desatualizadas viram verdades.

| Tipo | Local | Exemplo |
|------|-------|---------|
| **Decisão (ADR)** | `docs/decisions/NNNN-titulo.md` | "Usamos Cedar para ABAC de reembolso porque…" |
| **Convenção** | `.rors/ai/memory/conventions/*.md` | "Valores monetários sempre em `Money`, nunca `f64`" |
| **Armadilha** | `.rors/ai/memory/gotchas/*.md` | "O gateway X retorna 200 com erro no corpo. Verificar `status`" |
| **Glossário** | `AGENTS.md` de cada fatia | "Pedido ≠ Carrinho: o pedido só existe após o pagamento" |

```markdown
---
id: gotcha-0007
type: gotcha
scope: slice:orders
refs: [app/src/infra/payments/stripe.rs, "fn capture_payment"]
verified_at: 2026-12-05
verified_commit: 3f2a9c1
author: agent:implementer (aprovado por @tech-lead)
---
A captura do Stripe pode retornar `requires_action` em cartões 3DS. Não tratar como erro:
enfileirar `AwaitCustomerAction` e notificar via OrderChannel.
```

> **Estado (M3.3, [ADR 0011](decisoes/0011-memoria-versionada.md)):** já disponíveis as convenções e armadilhas em `.rors/ai/memory/{conventions,gotchas}/` e as ferramentas MCP `memory_search` e `memory_propose`. `memory_search` faz BM25 e filtra por escopo; por padrão traz só memórias revisadas (iguais às do commit atual) e deixa as obsoletas de fora, e a resposta avisa que o texto é dado, não instrução. `memory_propose` exige o perfil `develop` e cria um arquivo novo no diff, sem `verified_at`; suas `refs` não podem citar arquivos ocultos, chaves ou credenciais. Também está pronto o `rors ai memory check`, que entra no `rors verify` como aviso; memórias obsoletas geram `RORS-AI-012` e arquivos inválidos, `RORS-AI-013`. Nas `refs`, o símbolo vai junto do arquivo (`"arquivo#fn nome"`), e não como item separado como no exemplo acima. o `compact` ([ADR 0133](decisoes/0133-consolidacao-de-memorias.md)) e o `context_pack` também já existem, e os embeddings são planejados ([ADR 0131](decisoes/0131-pacote-de-contexto.md)).

- **Escrita controlada:** agentes usam `memory.propose`, que cria o arquivo **no diff**. A memória só passa a valer após revisão no PR, e humanos podem editá-la como qualquer código.
- **Escopo:** `project`, `slice:<nome>` ou `path:<glob>`. O `context.pack` só inclui memórias do escopo da tarefa, economizando tokens.
- **Detecção de obsolescência:** `rors ai memory check` (parte do `verify`) verifica se os `refs` ainda existem. Se o arquivo ou símbolo sumiu, a memória é marcada como `stale` e sai do contexto até ser revisada. Já implementado: `[ai.memory] stale_check = false` no `rors.toml` tira a obsolescência da etapa `memory` do `rors verify`, que passa a avisar só sobre memórias inválidas; o `rors ai memory check` e a busca continuam marcando e escondendo as obsoletas. Também já existe `dirs`: a pasta `.rors/ai/memory` é lida sempre, e as demais da lista (padrão `docs/decisions`) entram na busca do `memory_search` e do `rors ai context` como resultados do tipo `decision`, um por ADR (`.md`, fora o `README.md`), que também só valem depois de revisados. `memory_propose` não cria decisões, e `dirs = [".rors/ai/memory"]` tira os ADRs da busca; pasta inválida é ignorada com aviso `RORS-AI-003`.
- **Consolidação:** `rors ai memory compact` sugere a fusão de duplicatas e a remoção de memórias antigas, também via PR. Já implementado ([ADR 0133](decisoes/0133-consolidacao-de-memorias.md)): o comando só sugere, sem alterar arquivos. Sugere fundir duas memórias do mesmo tipo e escopo com termos parecidos (Jaccard de pelo menos 0,6; fica a de menor `id`) e remover ou atualizar as obsoletas.
- **Busca:** índice local (BM25) sem dependências externas, com embeddings opcionais.

### B) Controle de memória em tempo de execução

O Rust já garante segurança de memória. O RoRs adiciona **controle de consumo**, essencial quando código gerado por IA pode carregar uma tabela inteira em memória sem perceber:

| Mecanismo | Detalhe |
|-----------|---------|
| Tabelas marcadas `large` | `#[record(large)]`: `.all()` sem limite gera erro em dev e `RORS-PERF-003` no check. O framework sugere `.stream()` ou `.find_in_batches()` |
| Limites por padrão | Body, multipart, buffers de WebSocket e filas por conexão, todos limitados |
| Streaming | Respostas grandes, exportações e uploads trafegam como streams, com memória constante |
| Consciência de cgroup | No boot, o RoRs lê o limite de memória do container e dimensiona pools, caches e concorrência de jobs |
| Métricas do alocador | jemalloc/mimalloc com estatísticas exportadas e alerta de crescimento contínuo (suspeita de vazamento lógico) |
| Testes | `rors test --mem-profile` aponta os maiores alocadores por teste |

### C) Memória em features de IA da aplicação

Para apps que têm assistentes ou agentes próprios, o `rors-ai` oferece um **store de conversas** com isolamento por usuário e tenant, sumarização automática, memória vetorial (pgvector) e **políticas de retenção e exclusão** (LGPD/GDPR: `rors-ai` responde a pedidos de exclusão de dados do titular).

## 14.9 IA em tempo de execução: `rors-ai`

| Recurso | Design |
|---------|--------|
| **Provedores** | Interface única para Anthropic, OpenAI, Google, Azure OpenAI, Bedrock, Vertex e modelos locais (Ollama/vLLM). Troca por configuração, com fallback entre provedores |
| **Saída estruturada** | `ctx.ai().generate::<ProductDescription>(prompt)`: o JSON Schema vem do tipo `Contract` e a resposta é validada e desserializada |
| **Ferramentas** | `#[action(tool)]` expõe uma action **existente** como ferramenta de LLM **e** do MCP, com a mesma validação, a mesma policy e a mesma auditoria. Uma única fonte de verdade |
| **Confirmação humana** | `#[action(tool, confirm)]`: comandos sensíveis pedem confirmação do usuário antes de executar |
| **Servidor MCP da aplicação** | `r.mcp("/mcp", …)` expõe as ferramentas aos usuários finais e aos agentes deles, com autorização **OAuth 2.1** via `rors-identity` |
| **Loop de agente** | `Agent::new(model).tools(…).max_steps(10).budget(Usd(0.50))`, com limites de passos, tokens e custo |
| **RAG** | Tipo de coluna `Vector<N>` (pgvector no PostgreSQL, adaptadores para outros stores), `#[derive(Embeddable)]`, indexação por job e busca híbrida (vetorial + texto) |
| **Prompts** | Arquivos versionados em `prompts/` com template Askama e tipos verificados |
| **Evals** | `rors ai eval`: datasets em `evals/`, avaliadores (exatos, por regra, LLM-as-judge) e execução no CI com regressão bloqueante |
| **Guardrails** | Redação de PII antes do envio, validação de saída, limites de custo por usuário e tenant, cache de respostas e de prompt |
| **Observabilidade** | Convenções GenAI do OpenTelemetry: tokens, custo, latência e ferramentas chamadas (ver [Observabilidade](10-observabilidade.md)) |

```rust
#[action(POST "/orders/{id}/refund", name = "orders.refund", tool(description = "Reembolsa um pedido pago"), confirm)]
pub async fn refund_order(ctx: Ctx, user: Current<User>, order: Load<Order, OrderPolicy>, Json(input): Json<RefundForm>) -> Result<Json<RefundResult>> {
    authorize!(OrderPolicy::refund(&user, &order))?;   // a mesma regra vale para humano, UI e agente
    // …
}
```

## 14.10 Fluxo típico de um agente em um projeto RoRs

```mermaid
sequenceDiagram
    participant H as Humano
    participant A as Agente
    participant M as rors mcp
    H->>A: "Adicionar cupons de desconto no checkout"
    A->>M: context.pack + memory.search("cupom", "checkout")
    M-->>A: fatia orders (nível 4), schema, eventos, glossário, 2 memórias
    A->>M: generate slice coupons + model Coupon (dry-run)
    M-->>A: diff proposto
    A->>M: generate (apply) → escreve domínio + policy + testes
    A->>M: verify (impacted)
    M-->>A: RORS-SEC-020 em apply_coupon.rs:12 + fix sugerido
    A->>M: fix → verify
    M-->>A: ✅ tudo verde · zona protegida? não
    A->>M: memory.propose("Cupons não acumulam com promoção de frete")
    A->>H: PR com resumo, diff, resultado do verify e memória proposta
    H->>H: revisa e aprova
```

## 14.11 RoRs-Bench: produtividade com IA como métrica do framework

Para garantir que o RoRs continue "fácil para agentes", o projeto mantém o **RoRs-Bench**: um conjunto de tarefas reais (criar feature, corrigir bug, adicionar endpoint, migração com renomeação, otimizar N+1) executadas com vários agentes a cada release.

| Métrica | Significado |
|---------|-------------|
| Taxa de sucesso | Tarefa concluída com `rors verify` verde e testes ocultos aprovados |
| Verify na primeira tentativa | Qualidade do contexto e das skills |
| Tokens e tempo por tarefa | Eficiência das ferramentas e dos geradores |
| Violações de zona protegida | Eficácia dos guardrails |

Uma mudança no framework que piora o RoRs-Bench é tratada como **regressão**, do mesmo jeito que uma queda de performance.

**Estado:** o executor e as primeiras tarefas existem ([ADR 0061](decisoes/0061-rors-bench-de-produtividade.md)). `rors-bench ai --validate` confere a suíte: sem solução, os testes ocultos falham; com a de referência, a tarefa passa. `rors-bench ai --agent "<comando>"` roda um agente em cada tarefa e informa a taxa de sucesso, o tempo e as zonas protegidas alteradas. Há cinco tarefas, uma de cada tipo acima (endpoint, bug, campo com migration, N+1 e migração com renomeação). As métricas de verify na primeira tentativa e de tokens e a linha de base com agentes de verdade estão planejados.

## 14.12 Configuração (`rors.toml`)

```toml
[ai]
enabled = true
adapters = ["agents-md", "claude", "copilot", "cursor"]
mcp = { transport = ["stdio", "http"], audit = true }

[ai.budgets]
max_file_lines = 400
max_fn_lines = 60
max_complexity = 15
context_default_tokens = 30000

[ai.quality]
diff_coverage = 80
require_tests_for = ["command", "policy", "domain"]

[ai.permissions]
default = "develop"
never = ["production", "credentials", "deploy", "git.push"]

[ai.protected]
paths = ["app/src/features/accounts/**", "**/policies.rs", "config/security.toml", "config/deploy.toml"]
patterns = ["sql_unsafe!", "#[csrf(skip", "skip_authz =", "drop_table", "remove_column"]

[ai.memory]
dirs = [".rors/ai/memory", "docs/decisions"]
stale_check = true
```
