# 17. Configuração e modularidade: padrões fortes, controle total

## 17.1 O princípio

> **Tudo tem um padrão, e tudo pode ser configurado, ativado, desativado ou substituído.**

O RoRs é opinativo para que um projeto funcione **sem nenhuma configuração**, mas nenhuma opinião é uma prisão. O desenvolvedor (humano ou agente) decide o que o projeto usa, e o framework garante três coisas:

1. **Padrão seguro e produtivo:** sem configurar nada, o projeto já é seguro, observável e pronto para produção.
2. **Mudança explícita e rastreável:** toda divergência do padrão fica escrita em um arquivo versionado, com origem consultável (`rors config show --origin`).
3. **Combinações inválidas são detectadas antes de rodar:** `rors check config` falha no build, e não em produção.

### Os quatro níveis de controle

| Nível | O que muda | Como | Exemplo |
|-------|-----------|------|---------|
| **1. Padrão** | Nada | Zero configuração | `rors new loja` já tem auth, jobs, CSP, OTel e TLS híbrido PQ |
| **2. Configurar** | Valores e comportamento | TOML, variáveis de ambiente, atributos | `rate_limit.login = "10/min"`, `#[action(timeout = "5s")]` |
| **3. Ativar / desativar** | Presença de um módulo inteiro | `[features]` → Cargo features | `cable = false` remove WebSocket do binário |
| **4. Substituir** | Implementação de um componente | Trait + `app.replace::<…>()` ou `rors eject` | Store de sessão próprio, gerador personalizado, middleware próprio |

## 17.2 Módulos ativáveis

Cada módulo do framework é uma **Cargo feature**. Um módulo desativado **não é compilado**: não ocupa espaço no binário, não abre portas nem rotas e não tem superfície de ataque. Isso é diferente de um módulo apenas "não usado".

```toml
# rors.toml
[features]
web = true
record = true
migrate = true
jobs = true
mailer = true
cable = false          # sem WebSocket neste projeto
sse = true
graphql = false
auth = true
policy = true
i18n = true
storage = true
cache = true
telemetry = true
crypto = true
messaging = false      # ativar quando houver integração com outros sistemas
kv = false             # Redis
es = false             # event sourcing
ai_dev = true          # MCP, skills, verify para agentes
ai_runtime = false     # LLMs dentro da aplicação
ssr = false
islands = true
admin = false
```

### Padrões por preset

`rors new <nome> --preset <preset>` escolhe um conjunto inicial. Depois, qualquer item pode ser ligado ou desligado.

> **Estado:** existem os presets `fullstack`, `api`, `minimal` e `microservice`, com os atalhos `--api` e `--microservice` ([ADR 0446](decisoes/0446-atalhos-api-e-microservice.md)). O `microservice` traz hoje a API sem `web/`, a fila de jobs, o `Dockerfile` e o compose com PostgreSQL ([ADR 0445](decisoes/0445-docker-no-rors-new.md)); o JWT de *resource server*, a mensageria e o i18n desligado da tabela abaixo são planejados. `enterprise` e `worker` também são planejados.

| Módulo | `fullstack` (padrão) | `api` | `minimal` | `enterprise` | `microservice` | `worker` |
|--------|:-:|:-:|:-:|:-:|:-:|:-:|
| web / record / migrate | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ web |
| Frontend (Bridge + React) | ✅ | ❌ | ❌ | ✅ | ❌ | ❌ |
| jobs | ✅ | ✅ | ❌ | ✅ | ✅ | ✅ |
| mailer | ✅ | ❌ | ❌ | ✅ | ❌ | ✅ |
| cable / sse | ✅ / ✅ | ❌ / ✅ | ❌ / ❌ | ✅ / ✅ | ❌ / ✅ | ❌ |
| auth | sessões | tokens | ❌ | sessões + OIDC + MFA | JWT (resource server) | ❌ |
| policy | ✅ | ✅ | ❌ | ✅ + RBAC/ABAC + auditoria | ✅ | ❌ |
| i18n | ✅ | ✅ | ❌ | ✅ | ❌ | ❌ |
| telemetry | ✅ | ✅ | logs | ✅ completa + SLOs | ✅ | ✅ |
| crypto (perfil) | `hybrid` | `hybrid` | `hybrid` | `hybrid` ou `fips` | `hybrid` | `hybrid` |
| messaging | ❌ | ❌ | ❌ | ✅ | ✅ | ✅ |
| multi-tenant | ❌ | ❌ | ❌ | ✅ | ❌ | ❌ |
| ai_dev | ✅ | ✅ | ✅ | ✅ + zonas protegidas estritas | ✅ | ✅ |

**Presets de organização:** uma empresa pode publicar o próprio preset (`rors new loja --preset @acme/padrao`), com módulos, configurações, skills e templates corporativos.

### Ativar e desativar depois da criação

```bash
rors feature list                    # estado atual, origem e dependências
rors feature enable cable            # ativa: Cargo feature, config padrão, rota /cable, cliente TS, testes
rors feature enable messaging --broker rabbitmq
rors feature disable mailer          # mostra o impacto antes e pede confirmação
```

O `enable` e o `disable` são **transações de projeto**: mostram o diff, aplicam tudo ou nada e rodam `rors verify` no fim.

```text
$ rors feature disable mailer
  Impacto da desativação de `mailer`:
   ✗ 2 mailers em uso: accounts::AccountMailer, orders::OrderMailer
   ✗ `auth` depende de `mailer` para confirmação de e-mail e reset de senha
  Opções:
   1) Manter `mailer` (cancelar)
   2) Desativar e trocar a confirmação de e-mail por magic link via SMS (requer `notifications`)
   3) Desativar `mailer` e as funções de e-mail do `auth` (remove 2 fluxos e 4 páginas)
```

### Grafo de dependências entre módulos

O framework conhece as dependências, e o `rors check config` impede combinações inválidas:

| Módulo | Exige | Observação |
|--------|-------|------------|
| `auth` (sessões) | `web`, `record` | Com `kv`, as sessões podem ir para o Redis |
| `auth` (confirmação por e-mail) | `mailer` | Ou um canal alternativo de notificação |
| `policy` com Cedar | `policy` | — |
| `ssr` | frontend React | Inválido com `frontend = "none"` ou `"htmx"` |
| `graphql` subscriptions | `cable` | — |
| `es` com KurrentDB | `es` | Com PostgreSQL, exige `record` |
| `messaging` | Outbox (`record`) | O bus de desenvolvimento usa o banco |
| `ai_runtime` com MCP da aplicação | `web`, `auth` (OAuth) | — |

## 17.3 Hierarquia de configuração

Cada valor efetivo vem da camada mais específica que o define:

```mermaid
flowchart LR
    A[Padrões do framework<br/>versão fixada] --> B[rors.toml]
    B --> C[config/*.toml]
    C --> D[config/&lt;env&gt;.toml]
    D --> E[Variáveis de ambiente<br/>RORS__WEB__TIMEOUT]
    E --> F[Flags de linha de comando]
    F --> G((Valor efetivo<br/>global))
    G --> H[slice.toml<br/>por fatia]
    H --> I["#[action(...)]<br/>por rota"]
    I --> J[Feature flags em runtime<br/>por tenant / usuário]
```

| Granularidade | Onde | Exemplo |
|---------------|------|---------|
| Global | `rors.toml`, `config/*.toml` | `web.timeout = "10s"` |
| Ambiente | `config/production.toml`, variáveis `RORS__*` | `telemetry.otel.ratio = 0.05` em produção |
| Fatia | `slice.toml` | `[slice.overrides] web.timeout = "30s"` na fatia `reports` |
| Escopo de rotas | `routes.rs` | `r.scope("/admin", …).layer(...)` |
| Action | Atributo | `#[action(timeout = "60s", body_limit = "50MB", rate_limit = "5/min", decompress = true)]` |
| Tenant / usuário (runtime) | Feature flags (§17.7) | Novo checkout só para 10% dos tenants |

> **Estado:** os três atributos já existem: `body_limit` ([ADR 0139](decisoes/0139-body-limit-por-action.md)), `timeout` ([ADR 0140](decisoes/0140-timeout-por-action.md)) e `rate_limit` ([ADR 0141](decisoes/0141-rate-limit-por-action.md)). A ordem entre eles é livre, depois do método e do path.

### Transparência: de onde veio cada valor?

```text
$ rors config show web.timeout --origin --env production
  web.timeout = "10s"
    ├─ framework default (defaults 1.0) ............ "30s"
    ├─ config/default.toml:4 ....................... "15s"
    └─ env RORS__WEB__TIMEOUT (production) ......... "10s"   ← efetivo
  overrides:
    └─ app/src/features/reports/slice.toml:7 ....... "30s"   (fatia reports)

$ rors config explain web.timeout
  Tempo máximo de processamento de uma requisição antes de responder 503.
  Tipo: Duration · Padrão: 30s · Recarregável: sim · Desde: 0.1
```

### Configuração tipada e validada

- Toda chave tem **tipo, padrão, documentação e faixa válida**, definidos em Rust (`#[derive(Config)]`). Isso vale também para a configuração da aplicação (`AppConfig`).
- **Chave desconhecida é erro** (acaba com erros de digitação silenciosos), e o erro sugere a mais próxima: `web.timout → você quis dizer web.timeout?`.
- Um **JSON Schema** é gerado para o editor (autocompletar e validação dos `.toml` no VS Code e JetBrains), e o mesmo schema fica disponível para agentes via MCP (`config.schema`).
- Chaves marcadas como **recarregáveis** (nível de log, rate limits, feature flags, amostragem) mudam sem restart. As demais exigem restart, e o framework avisa.

## 17.4 Versão dos padrões (`defaults_version`)

Inspirado no `config.load_defaults` do Rails: quando uma nova versão do RoRs muda um padrão, projetos existentes **não mudam de comportamento sem querer**.

```toml
[app]
rors = "1.3"
defaults_version = "1.0"     # padrões congelados na 1.0 enquanto o projeto não optar pelos novos
```

```bash
rors upgrade defaults --to 1.3 --dry-run   # lista cada padrão que mudaria, com o motivo e o impacto
rors upgrade defaults --to 1.3 --only security.csp,web.compression   # adoção gradual
```

## 17.5 Substituir componentes (escape hatches)

Todo componente central é definido por uma **trait pública** e tem uma implementação padrão substituível:

```rust
App::builder()
    .replace::<dyn SessionStore>(MyDynamoSessionStore::new())
    .replace::<dyn JobBackend>(SqsJobBackend::from_env())
    .replace::<dyn Pluralizer>(PortuguesePluralizer)          // convenções de nomes em português
    .replace::<dyn ErrorRenderer>(MyBrandedErrorPages)
    .middleware(|stack| {
        stack.remove::<Compression>()                            // compressão feita pelo CDN
             .insert_before::<Csrf>(MyAuditLayer::new())
             .configure::<RateLimit>(|r| r.store(MyStore))
    })
    .build()
```

| Ponto de extensão | Padrão | Pode ser substituído por |
|-------------------|--------|--------------------------|
| Store de sessão, cache, rate limit | Cookie/memória/banco | Redis, DynamoDB, implementação própria |
| Backend de jobs | Tabela no banco | Redis, RabbitMQ, SQS, próprio |
| Broker de eventos | Bus em processo + outbox | Qualquer adaptador de mensageria |
| Convenções de nomes | Inglês (`Product` → `products`) | Pluralizador próprio, nomes de tabela explícitos, prefixos |
| Tipo de chave primária | UUIDv7 | bigint, ULID, tipo próprio |
| Pilha de middleware | 15 camadas padrão (ver [Sistema Web](08-sistema-web.md)) | Remover, reordenar, inserir, configurar |
| Renderização de erros | Páginas e Problem Details padrão | Implementação própria |
| Serialização | JSON (serde) | MessagePack, CBOR, Protobuf |
| Templates dos geradores | Oficiais | `.rors/templates/` (por gerador, por arquivo) |
| Estrutura de pastas | `app/src/features/*` | `[layout] features_dir = "src/modules"` |
| Frontend | React + Bridge | Leptos, HTMX, SPA própria, nenhum |
| Provedores de IA, skills, agentes | Oficiais | Projeto e organização (ver [IA nativa](14-ia-nativa.md)) |

### `rors eject`: assumir o código

Quando configurar não basta, o desenvolvedor pode **copiar a implementação para dentro do projeto** e passar a mantê-la (o mesmo modelo do shadcn/ui):

```bash
rors eject middleware csrf        # copia o código para app/src/shared/middleware/csrf.rs e registra o substituto
rors eject templates scaffold     # copia os templates do gerador para .rors/templates/scaffold/
rors eject dockerfile
rors eject k8s
```

O `rors upgrade` avisa quando um componente ejetado recebeu correções no framework, com o diff, para que o time decida se incorpora a mudança.

## 17.6 Desativar proteções de segurança: permitido, mas nunca silencioso

O desenvolvedor tem a palavra final, inclusive sobre segurança. A regra é: **pode desativar, mas fica registrado e visível.**

| Ação | Como | Consequência |
|------|------|--------------|
| Desativar em uma rota | `#[csrf(skip, reason = "webhook assinado por HMAC")]` | Aparece no `rors check security` como exceção justificada |
| Desativar globalmente em dev/test | `config/development.toml` | Permitido sem fricção |
| Desativar globalmente em produção | `[security.allow_insecure] csp = "motivo…"` | Aviso em todo build e no boot, entrada no log de auditoria e, se as zonas protegidas estiverem ativas, aprovação humana obrigatória |
| Perfil criptográfico `classical` | `crypto.profile = "classical"` | Aviso permanente e item no `rors crypto audit` |
| Verificações do `rors verify` | `[verify] skip = ["diff_coverage"]` | Registrado no relatório do verify e no `rors ai report` |

Nenhuma proteção é removida sem que exista uma linha de texto, em um arquivo versionado, explicando por quê.

> **Estado (`[verify] skip`):** lida só do `rors.toml`. Cada etapa listada sai do `rors verify` como `skipped`, com o motivo "desligada em `[verify] skip` no rors.toml", no terminal e no `--json`, e o `rors ai report` mostra quais estão desligadas (`verify_skip` no JSON). Valem os nomes das etapas (`fmt`, `clippy`, `test`, `config`, `authz`, `tenant`, `security`, `crypto`, `boundaries`, `migrations`, `i18n`, `contracts`, `web`, `quality`, `context`, `budgets` e `memory`); `diff_coverage` ainda não existe. A etapa `protected` não pode ser pulada, porque é ela que exige a aprovação humana; pedir isso, ou um nome desconhecido, gera o aviso `RORS-CFG-002` no topo do relatório (`warnings`) e não desliga nada.

> **Estado (M4.1, [ADR 0012](decisoes/0012-protecoes-http-padrao.md)):** fora de `development` e `test`, `security.csrf.enabled = false`, `security.headers.enabled = false`, `security.headers.csp = ""` e `security.rate_limit.enabled = false` impedem o boot (`RORS-SEC-003`), a menos que o motivo esteja em `[security.allow_insecure]` (`csrf`, `headers`, `csp` ou `rate_limit`). O motivo precisa estar num arquivo versionado: um que venha de variável de ambiente é ignorado, com aviso. Um ambiente que o framework não reconhece, como `staging` ou `prod`, segue as regras de produção. Com o motivo, a aplicação sobe e registra um aviso. As isenções de CSRF por path usam `[[security.csrf.skip]]` com `reason` obrigatório (`RORS-SEC-004`). A aprovação por zonas protegidas já existe: com `[ai.protected]` no `rors.toml`, a etapa `protected` do `rors verify` trata como protegido todo `config/*.toml` cujo `[security.allow_insecure]` ou `[[security.csrf.skip]]` mudou desde a base, mesmo fora de `paths`, e falha com `RORS-AI-001` sem `Approved-By:` (um TOML inválido que cita essas isenções também conta). O aviso no build também existe: o `rors build` lista cada proteção desligada em `[security.allow_insecure]` fora de `development.toml` e `test.toml`, com o motivo (`insecure` no `--json`). O `rors check security` lista as exceções (`allow_insecure`, `csrf_skip` e `skip_authz`), cada uma com o motivo ([ADR 0137](decisoes/0137-check-security.md)). O log de auditoria também existe ([ADR 0136](decisoes/0136-log-de-auditoria.md)): o aviso do boot sai no alvo `rors.audit`, com `code = "RORS-SEC-003"`, `event = "security.insecure"`, `env`, `protection` (`csrf`, `csrf.token`, `headers`, `csp` ou `rate_limit`) e `reason`; o coletor o separa filtrando pelo alvo.
>
> O destino de webhook enviado com `outgoing_webhooks.<nome>.allow_private_networks = true` também vai ao log de auditoria no boot, fora de `development` e `test`. O registro leva `RORS-HOOK-005`, `event = "webhooks.private_networks"` e o nome do destino, sem a URL ([ADR 0429](decisoes/0429-auditoria-de-destino-aberto-a-redes-privadas.md)).

## 17.7 Feature flags da aplicação (runtime)

Além de ligar e desligar **módulos do framework**, os projetos precisam ligar e desligar **funcionalidades de negócio** sem deploy. O módulo `rors-flags` é compatível com o padrão **OpenFeature** (CNCF):

```rust
#[derive(Flag)]
#[flag(key = "checkout.novo_fluxo", default = false, owner = "time-checkout", expires = "2027-06-30")]
pub struct NovoCheckout;

if ctx.flags().enabled::<NovoCheckout>(&user).await {
    // …
}
```

```tsx
const novoCheckout = useFlag("checkout.novo_fluxo");   // tipado e gerado
```

| Recurso | Detalhe |
|---------|---------|
| Regras | Por ambiente, tenant, usuário, papel, porcentagem (rollout gradual), atributo, horário |
| Armazenamento | Arquivo (`config/flags.toml`), banco (editável no `rors-admin`) ou provedor OpenFeature externo (LaunchDarkly, Unleash, Flagsmith, flagd…) |
| Tipos | Booleanas, variantes (A/B), valores (números, strings, JSON tipado) |
| Kill switch | `#[flag(kill_switch)]` desliga uma funcionalidade instantaneamente em incidentes |
| Higiene | Flags com dono e data de expiração. O `rors check flags` aponta flags vencidas ou sem uso no código |
| Observabilidade | A avaliação da flag vira atributo no span (`feature_flag.key`, `feature_flag.variant`), o que permite comparar métricas por variante |
| Action e rota | `#[action(flag = NovoCheckout)]` retorna 404 quando a flag está desligada para o usuário |

## 17.8 Configuração e agentes de IA

O mesmo controle vale para o desenvolvimento com IA. Tudo em `[ai]` é configurável: adaptadores, ferramentas MCP habilitadas, perfis de permissão, zonas protegidas, orçamentos, skills ativas e memória (ver [IA nativa](14-ia-nativa.md#1412-configuração-rorstoml)).

```toml
[ai.mcp.tools]
disable = ["db_migrate"]               # este projeto não deixa agentes migrarem nem o banco de dev

[ai.skills]
disable = ["rors-page"]                # projeto só de API, sem páginas
```

Para complementar uma skill oficial, sem trocá-la, não há chave: a skill do projeto declara `extends: rors-page` no próprio cabeçalho do `SKILL.md` (docs/14 §14.6).

Disponível hoje: `ai.permissions.default` (`read` por padrão), `ai.mcp.audit` (`true` por padrão) `ai.mcp.tools.disable` e `ai.skills.disable` (listas vazias por padrão; [ADRs 0122](decisoes/0122-ferramentas-mcp-desligadas.md) e [0123](decisoes/0123-skills-desligadas.md)) `ai.budgets.max_file_lines` (400; [ADR 0124](decisoes/0124-orcamento-de-tamanho-de-arquivo.md)) `ai.budgets.max_fn_lines` (60; [ADR 0125](decisoes/0125-orcamento-de-tamanho-de-funcao.md)) `ai.adapters` (sem adaptadores extras por padrão; [ADR 0127](decisoes/0127-adaptadores-copilot-e-cursor.md); com os do projeto em `.rors/ai/adapters/`, [ADR 0211](decisoes/0211-adaptadores-do-projeto.md)) e `ai.protected.paths`/`patterns`/`owners` (sem zonas por padrão; [ADR 0129](decisoes/0129-zonas-protegidas.md)), lidos só do `rors.toml`. As demais chaves de `[ai]` são planejadas.

Os agentes consultam `config.schema`, `config.show` e `config.explain` via MCP, então sabem **o que está ativo neste projeto** e não sugerem recursos desligados.

## 17.9 Resumo das garantias

| Garantia | Mecanismo |
|----------|-----------|
| Funciona sem configurar nada | Padrões por preset, `defaults_version` |
| Tudo é configurável | Configuração tipada em camadas, com escopo por fatia e por action |
| Tudo é ativável/desativável | Módulos como Cargo features + `rors feature enable/disable` transacional |
| Tudo é substituível | Traits públicas, `replace`, middleware editável, `rors eject` |
| Nada muda sem você saber | Origem de cada valor, padrões versionados, `upgrade --dry-run` |
| Combinações inválidas não chegam à produção | Grafo de dependências + `rors check config` |
| Segurança sob controle do dono do projeto | Pode desativar, mas sempre com justificativa registrada |
| Funcionalidades de negócio controláveis em runtime | `rors-flags` (OpenFeature) |
