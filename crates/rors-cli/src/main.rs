//! `rors`: CLI do Rust on Rails.

mod adapters;
mod adapters_add;
mod bootstrap;
mod boundaries;
mod budgets;
mod context;
mod coolify;
mod crypto_check;
mod crypto_inventory;
mod data;
mod deploy;
mod devserver;
mod firewall;
mod fix;
mod frontend_budget;
mod generate;
mod i18n_check;
mod impact;
mod k8s;
mod lint;
mod mcp;
mod memory;
mod memory_compact;
mod monitoring;
mod onprem;
mod process;
mod protected;
mod quality;
mod release;
mod report;
mod sbom;
mod security_check;
mod security_scan;
mod skills;
mod slice_agents;
mod templates;
mod testcmd;
mod verify;
mod workers;
mod workspace;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "rors", version, about = "Rust on Rails: produtividade de Rails com o compilador do Rust")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Cria um novo projeto
    New {
        /// Nome do projeto (vira o nome do crate em snake_case)
        name: String,
        /// fullstack | api | minimal | microservice | @org/preset
        #[arg(long, default_value = "fullstack")]
        preset: String,
        /// Atalho para `--preset api`: só API, sem `web/`
        #[arg(long, conflicts_with_all = ["preset", "microservice"])]
        api: bool,
        /// Atalho para `--preset microservice`: API sem `web/`, com a fila de jobs ligada
        #[arg(long, conflicts_with = "preset")]
        microservice: bool,
        /// Diretório de destino (padrão: ./<nome>)
        #[arg(long)]
        path: Option<PathBuf>,
        /// Usa o framework a partir deste caminho local (crates/rors)
        #[arg(long)]
        rors_path: Option<PathBuf>,
        /// Não inicializa um repositório git
        #[arg(long)]
        no_git: bool,
        /// Não cria o Dockerfile, o .dockerignore nem o deploy/docker-compose.yml
        #[arg(long)]
        no_docker: bool,
        /// Banco: sqlite (padrão), postgres (desenvolvimento; testes em SQLite) ou none
        #[arg(long = "db", default_value = "sqlite", value_parser = clap::builder::PossibleValuesParser::new(generate::Database::NAMES))]
        database: String,
    },
    /// Geradores
    #[command(alias = "g", subcommand)]
    Generate(GenerateCmd),
    /// Sobe o servidor de desenvolvimento
    #[command(alias = "s")]
    Server {
        /// Porta pública (padrão: `server.port` da configuração)
        #[arg(long)]
        port: Option<u16>,
        /// Ambiente (padrão: development)
        #[arg(long)]
        env: Option<String>,
        /// Só sobe a aplicação (`cargo run -- serve`), sem recompilar ao salvar
        #[arg(long)]
        no_watch: bool,
        /// Não roda o worker de jobs no processo da aplicação, mesmo com `jobs.worker_in_server`
        #[arg(long)]
        no_worker: bool,
    },
    /// Clippy e regras do RoRs (fronteiras entre fatias) como diagnósticos com arquivo e linha
    Lint {
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Aplica as correções automáticas (rustfmt e sugestões do clippy marcadas como seguras) e lista os arquivos alterados
    Fix {
        /// Só uma correção: `fmt` ou `clippy`
        #[arg(long)]
        only: Option<String>,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Fatias, rotas e testes afetados por uma mudança (arquivos dados ou `--diff`); não compila
    Impact {
        /// Arquivos alterados; sem eles, usa `--diff`
        files: Vec<String>,
        /// Compara com uma referência Git (padrão `HEAD`), incluindo arquivos não rastreados
        #[arg(long, num_args = 0..=1, default_missing_value = "HEAD", conflicts_with = "files")]
        diff: Option<String>,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Testes do projeto (Rust e, se `web/package.json` tiver o script `test`, o frontend)
    Test {
        /// Só os testes de uma fatia: `features::<fatia>::` e `tests/<fatia>.rs`, `tests/<fatia>_*.rs`
        #[arg(long)]
        slice: Option<String>,
        /// Filtro de nome repassado ao `cargo test`
        filter: Option<String>,
        /// Roda de novo a cada mudança em src/, tests/ e config/
        #[arg(long)]
        watch: bool,
        /// Não roda os testes de web/
        #[arg(long)]
        no_web: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long, conflicts_with = "watch")]
        json: bool,
        /// Só os testes afetados pelo que mudou desde a referência Git (`HEAD` por padrão; `--impact=develop`)
        #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "HEAD", conflicts_with_all = ["slice", "watch"])]
        impact: Option<String>,
    },
    /// Lista as rotas da aplicação
    Routes {
        #[arg(long)]
        json: bool,
    },
    /// Checagens estáticas da aplicação
    #[command(subcommand)]
    Check(CheckCmd),
    /// Grava os arquivos gerados (`contracts.ts`, `routes.ts`, com I18n `i18n.ts` e, com actions em `/api`, `openapi.json`) em `frontend.generated_dir`
    Contracts {
        /// Só confere se os arquivos estão em dia (falha com RORS-CONTRACT-003)
        #[arg(long)]
        check: bool,
        /// Grava o openapi.json mesmo com quebras de compatibilidade (sem isto, RORS-CONTRACT-006)
        #[arg(long, conflicts_with = "check")]
        allow_breaking: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// Configuração efetiva, origem dos valores e documentação das chaves
    #[command(subcommand)]
    Config(ConfigCmd),
    /// Criptografia do projeto: inventário (CBOM)
    #[command(subcommand)]
    Crypto(CryptoCmd),
    /// Segurança do projeto: varredura completa
    #[command(subcommand)]
    Security(SecurityCmd),
    /// Banco de dados: migrations
    #[command(subcommand)]
    Db(DbCmd),
    /// Definição de pronto: formatação, lint, testes e configuração
    Verify {
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
        /// Na etapa `test`, só os testes afetados desde a referência Git (`HEAD` por padrão; `--impact=develop`)
        #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "HEAD")]
        impact: Option<String>,
    },
    /// Build de release: verify, frontend, `cargo build --release` e o pacote em target/rors/<app>
    Build {
        /// Não roda o `rors verify` antes (por sua conta)
        #[arg(long)]
        skip_verify: bool,
        /// Também gera a imagem Docker a partir do Dockerfile (`rors generate dockerfile`)
        #[arg(long)]
        docker: bool,
        /// Não grava o SBOM (sbom.cdx.json, CycloneDX) no pacote
        #[arg(long)]
        no_sbom: bool,
        /// Plataforma do binário (ex.: x86_64-unknown-linux-musl), instalada com `rustup target add`
        #[arg(long, value_name = "PLATAFORMA")]
        target: Option<String>,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Publica a aplicação
    #[command(subcommand)]
    Deploy(DeployCmd),
    /// Verifica o ambiente de desenvolvimento
    Doctor,
    /// Servidor MCP do projeto (stdio) para agentes de IA
    Mcp {
        /// Restringe o perfil configurado em `ai.permissions.default` (só restringe)
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(["read", "develop"]))]
        profile: Option<String>,
    },
    /// Recursos para agentes de IA: skills
    #[command(subcommand)]
    Ai(AiCmd),
    /// Explica um código de erro, uma chave de configuração, uma action ou um Record
    #[command(after_help = "Exemplos:
  rors explain RORS-DB-012              o que o código significa e como corrigir
  rors explain web.timeout              documentação de uma chave de configuração
  rors explain action products.create   rota, acesso e pilha de middleware efetiva
  rors explain model Product            colunas, associações, schema e SQL do Record")]
    Explain {
        /// `RORS-<ÁREA>-<NNN>`, uma chave de configuração, `action <nome>` ou `model <Record>`
        #[arg(required = true, num_args = 1..=2, value_names = ["ALVO", "NOME"])]
        target: Vec<String>,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
        /// Ambiente da aplicação (para `action` e `model`)
        #[arg(long)]
        env: Option<String>,
    },
}

/// Ajuda dos campos dos geradores de dados.
const FIELDS_HELP: &str = "Campos `nome:tipo[:modificador…]`.

Tipos: string, text, integer, bigint, float, boolean, date, datetime, binary, json (um valor JSON
qualquer, rors::record::Json<serde_json::Value>; fora do scaffold), uuid (rors::record::Uuid, na forma
8-4-4-4-12; a factory usa Uuid::now_v7()), references, enum{a,b} (enum Rust `<Record><Campo>` com #[derive(DbEnum)], gravado como texto; ponha entre aspas
no shell: 'status:enum{draft,published}').
Modificadores: um número depois de string (limite de caracteres: name:string:120; padrão 255),
null (aceita NULL; campo Option), uniq (único), index (índice),
default=<valor> (valor padrão da coluna, só no banco; string, text, integer, bigint, float, boolean e enum).
`categoria:references` cria `categoria_id`, a chave estrangeira, o índice e o `belongs_to(Categoria)`;
o Record `Categoria` já precisa existir.

Exemplo: rors g resource Product name:string:uniq price_cents:integer category:references";

#[derive(Debug, Subcommand)]
enum GenerateCmd {
    /// Nova fatia vertical em src/features/<nome>
    Slice { name: String },
    /// Nova action em uma fatia existente
    Action {
        slice: String,
        function: String,
        #[arg(long, default_value = "GET")]
        method: String,
        #[arg(long)]
        path: Option<String>,
        /// Nome da rota (padrão: <fatia>.<função>)
        #[arg(long)]
        name: Option<String>,
    },
    /// Nova migration; o nome escolhe o corpo (CreateX, AddXToY, RemoveXFromY, AddIndexToY)
    Migration {
        /// Nome em CamelCase, como CreateProducts ou AddSkuToProducts
        name: String,
        #[arg(long_help = FIELDS_HELP)]
        /// Campos `nome:tipo[:null|uniq|index|default=<valor>]` (veja --help)
        fields: Vec<String>,
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Renomeia uma coluna sem janela: a coluna nova, o `dual_write` no Record e a cópia em lotes (expand/contract)
    #[command(name = "rename_column", alias = "rename-column")]
    RenameColumn {
        /// Record em CamelCase, como Product
        record: String,
        /// Campo de hoje, que é a coluna a renomear, como stock
        field: String,
        /// Nome da coluna nova, como quantity
        column: String,
        /// Fase do expand/contract: expand (a coluna nova, o dual_write e a cópia) ou switch (o campo com o nome novo, no deploy seguinte)
        #[arg(long, default_value = "expand")]
        phase: String,
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Nova migration de dados em db/data_migrations/ (lotes retomáveis, rodada por `rors db data`)
    #[command(name = "data_migration", alias = "data-migration")]
    DataMigration {
        /// Nome em CamelCase, como BackfillProductSlugs
        name: String,
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Novo ADR em docs/decisions/ com o número seguinte e o modelo (Contexto, Decisão, Alternativas, Consequências)
    Decision {
        /// Título da decisão, como "Filas no PostgreSQL"
        title: String,
        /// Mostra o que seria criado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Novo Record: migration, Record, changeset e teste de persistência
    Model {
        /// Nome do Record em CamelCase, como Product
        name: String,
        /// Campos `nome:tipo[:null|uniq|index|default=<valor>]` (veja --help)
        #[arg(long_help = FIELDS_HELP)]
        fields: Vec<String>,
        /// Fatia de destino (padrão: a tabela, como `products`)
        #[arg(long = "in")]
        slice: Option<String>,
        /// Record de uma organização (exige `generate tenant`): a coluna `organization_id` e
        /// `#[record(tenant = "organization_id")]`
        #[arg(long)]
        tenant: bool,
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Recurso JSON: o mesmo do model, mais as 5 actions e o teste HTTP
    Resource {
        /// Nome do Record em CamelCase, como Product
        name: String,
        /// Campos `nome:tipo[:null|uniq|index|default=<valor>]` (veja --help)
        #[arg(long_help = FIELDS_HELP)]
        fields: Vec<String>,
        /// Fatia de destino (padrão: a tabela, como `products`)
        #[arg(long = "in")]
        slice: Option<String>,
        /// Record de uma organização (exige `generate tenant`): as actions pedem login e o
        /// subdomínio da organização
        #[arg(long)]
        tenant: bool,
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// API JSON versionada (`/api/v1/...`) sobre um Record existente, com Resource próprio, policy e teste
    Api {
        /// Nome do Record existente em CamelCase, como Product
        name: String,
        /// Versão no caminho e no nome das rotas
        #[arg(long, default_value = "v1")]
        version: String,
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Autenticação: fatia `accounts` (cadastro, login, logout, troca de senha) com sessões no banco
    Auth {
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Tokens de API pessoais na fatia `accounts` (exige `generate auth`): só o hash no banco,
    /// vencimento e `Authorization: Bearer` nas APIs geradas
    ApiTokens {
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Confirmação de e-mail na fatia `accounts` (exige `generate auth`): link de uso único por
    /// e-mail, só o hash no banco, e `confirmed_user` para exigir o e-mail confirmado
    EmailConfirmation {
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Login por link enviado ao e-mail na fatia `accounts` (exige `generate auth`): link de uso
    /// único e curto (15 minutos), só o hash no banco, sem revelar quais e-mails têm conta
    MagicLink {
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Papéis e permissões na fatia `accounts` (exige `generate auth`): o enum `Perm`, as tabelas
    /// `roles`, `role_permissions` e `user_roles`, `permissions_of` e `GET /permissions`
    Rbac {
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Organizações como tenant na fatia `accounts` (exige `generate auth`): as tabelas `organizations`
    /// e `memberships`, o resolvedor pelo subdomínio de `app.url` e `GET /organization`
    Tenant {
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Job em segundo plano numa fatia: `#[derive(Job)]` e `Perform` em jobs.rs, teste e a fila, se faltar
    Job {
        /// Fatia existente, como `orders`
        slice: String,
        /// Nome do job em CamelCase, como `SendInvoice`
        name: String,
        /// Fila (padrão: `default`)
        #[arg(long)]
        queue: Option<String>,
        /// Job agendado, com uma expressão cron em UTC, como "30 3 * * *" ou "@daily"
        #[arg(long)]
        cron: Option<String>,
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Monitoramento: regras e alertas do Prometheus, ServiceMonitor, PrometheusRule, dashboards do Grafana e SLOs
    Monitoring {
        /// Regras do Prometheus e objetos do Prometheus Operator
        #[arg(long)]
        prometheus: bool,
        /// Dashboards do Grafana (visão geral, banco, jobs e runtime) e o provisionamento
        #[arg(long)]
        grafana: bool,
        /// Alertas de burn rate em múltiplas janelas dos SLOs de config/slo.toml
        #[arg(long)]
        slo: bool,
        /// Mostra o que seria criado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Página React pelo Bridge: action GET e props em pages.rs, componente em web/src/pages/ e teste
    Page {
        /// `<fatia>/<Pagina>`, como `orders/Checkout`
        page: String,
        /// Caminho da rota (padrão: `/<fatia>/<pagina-em-kebab>`)
        #[arg(long)]
        path: Option<String>,
        /// Prop adiada de exemplo, em snake_case: calculada só na recarga parcial do `<Deferred>`
        #[arg(long, value_name = "PROP")]
        defer: Option<String>,
        /// Põe a página no menu do AppLayout (web/src/layouts/nav.ts)
        #[arg(long)]
        nav: bool,
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Layout de uma pasta de páginas: web/src/pages/<pasta>/layout.tsx, dentro do AppLayout
    Layout {
        /// Pasta em web/src/pages/, como `admin` ou `admin/reports`
        dir: String,
        /// Mostra o que seria criado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Porta de uma fatia: trait em ports.rs, adaptador e falso em src/infra/, registro no app e teste (nível 3)
    Port {
        /// Fatia existente, como `orders`
        slice: String,
        /// Nome da porta em CamelCase, como `PaymentGateway`
        name: String,
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// E-mails de uma fatia: struct com `#[derive(MailTemplate)]` em mailers.rs, templates de texto e HTML e teste
    Mailer {
        /// Fatia existente, como `accounts`
        slice: String,
        /// Nomes dos e-mails em snake_case, como `boas_vindas pedido_enviado`
        #[arg(required = true)]
        emails: Vec<String>,
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// deploy/docker-compose.yml de desenvolvimento: Mailpit e o PostgreSQL local
    Compose {
        /// Mostra o que seria criado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Dockerfile multi-stage (cargo-chef, distroless, sem root) e .dockerignore
    Dockerfile {
        /// Mostra o que seria criado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Unidades systemd com hardening para `serve`, `worker` e `db migrate` em deploy/systemd/
    Systemd {
        /// Pasta de instalação no servidor (padrão: /srv/<app>)
        #[arg(long)]
        path: Option<String>,
        /// Duas portas para o blue/green atrás do rors-proxy (ex.: 3001,3002): gera <app>@.service
        #[arg(long, value_delimiter = ',')]
        proxy_ports: Option<Vec<u16>>,
        /// Grupo de worker com filas próprias (repetível): gera <app>-worker-<nome>.service com
        /// `worker --queues`, no lugar de <app>-worker.service
        #[arg(long = "worker", value_name = "NOME=FILAS")]
        workers: Vec<String>,
        /// Mostra o que seria criado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// CRUD com páginas: o mesmo do resource, mais 4 páginas React, formulário e policy (projeto fullstack)
    Scaffold {
        /// Nome do Record em CamelCase, como Product
        name: String,
        /// Campos `nome:tipo[:null|uniq|index|default=<valor>]` (veja --help)
        #[arg(long_help = FIELDS_HELP)]
        fields: Vec<String>,
        /// Fatia de destino (padrão: a tabela, como `products`)
        #[arg(long = "in")]
        slice: Option<String>,
        /// Cada registro é do usuário logado: `user:references`, dono vindo da sessão, lista só dele e
        /// policy pelo dono (exige `rors generate auth`)
        #[arg(long)]
        owner: bool,
        /// Mostra o que seria criado ou alterado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Alias de compatibilidade com o Rails: no RoRs não há controllers
    Controller {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
enum DeployCmd {
    /// Kubernetes: grava os manifestos Kustomize em deploy/k8s/ (aplicar no cluster é planejado)
    K8s(Box<K8sArgs>),
    /// Coolify: grava o Docker Compose do app em deploy/coolify/ (fazer o deploy pela API é planejado)
    Coolify {
        /// Formato: `compose`, o Docker Compose que o Coolify lê do repositório
        #[arg(long, value_parser = ["compose"])]
        eject: Option<String>,
        /// Imagem pronta com tag fixa ou digest (`ghcr.io/org/app:1.4.2`); sem ela, o Coolify constrói pelo Dockerfile
        #[arg(long)]
        image: Option<String>,
        /// Um PostgreSQL no mesmo recurso, com o usuário e a senha gerados pelo Coolify
        #[arg(long)]
        with_postgres: bool,
        /// Um Mailpit no mesmo recurso, que captura os e-mails do app sem entregá-los
        #[arg(long)]
        with_mailpit: bool,
        /// Um SeaweedFS (S3) no mesmo recurso, com os arquivos do `.storage()` num bucket privado
        #[arg(long)]
        with_seaweedfs: bool,
        /// Mostra o que seria criado, sem escrever
        #[arg(long)]
        dry_run: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Servidores Linux por SSH: envia o pacote do `rors build`, migra, troca a release e confere o /ready
    Onprem {
        /// Volta cada host para a release anterior à ativa
        #[arg(long)]
        rollback: bool,
        /// Prepara os hosts para o primeiro deploy (usuário, pastas, /etc/<app>/env, unidades, sudoers), sem sobrescrever
        #[arg(long, conflicts_with_all = ["rollback", "skip_build", "skip_verify"], requires = "admin")]
        bootstrap: bool,
        /// Usuário do ssh para o --bootstrap: root ou com sudo sem senha (`root`, `admin`…)
        #[arg(long, requires = "bootstrap")]
        admin: Option<String>,
        /// Com --bootstrap: mostra o script de cada host sem conectar
        #[arg(long, requires = "bootstrap")]
        dry_run: bool,
        /// Com --bootstrap: aceita unidades de deploy/systemd/ diferentes das geradas cujo SHA-256 é este (o do --dry-run)
        #[arg(long, requires = "bootstrap", value_name = "SHA256")]
        accept_units: Option<String>,
        /// Com --bootstrap: aplica [onprem.firewall] e [onprem.node_exporter] cuja política tem este SHA-256 (o do --dry-run)
        #[arg(long, requires = "bootstrap", value_name = "SHA256")]
        accept_firewall: Option<String>,
        /// Usa o pacote do último `rors build` em vez de compilar
        #[arg(long, conflicts_with = "rollback")]
        skip_build: bool,
        /// Não roda o `rors verify` no build (por sua conta)
        #[arg(long, conflicts_with = "rollback")]
        skip_verify: bool,
        /// Aceita um build com mudanças não commitadas (marcado com dirty no /metrics e nos logs)
        #[arg(long, conflicts_with = "rollback")]
        allow_dirty: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
}

/// As opções do `rors deploy k8s`, numa caixa: a variante seria a maior do `DeployCmd`.
#[derive(Debug, clap::Args)]
struct K8sArgs {
    /// Formato dos manifestos: `kustomize` (o Helm é planejado)
    #[arg(long, value_parser = ["kustomize"])]
    eject: Option<String>,
    /// Imagem com tag fixa (`ghcr.io/org/app:1.4.2`) ou digest (`ghcr.io/org/app@sha256:…`); padrão `<app>:<versão do Cargo.toml>`
    #[arg(long)]
    image: Option<String>,
    /// Domínio do Ingress com TLS; sem ele, nada de Ingress
    #[arg(long)]
    host: Option<String>,
    /// Escala o worker pela fila de jobs com o KEDA (PostgreSQL)
    #[arg(long)]
    keda: bool,
    /// Gateway (`[namespace/]nome[:listener]`) do Gateway API: um HTTPRoute para o --host no lugar do Ingress
    #[arg(long, requires = "host")]
    gateway: Option<String>,
    /// ClusterSecretStore do External Secrets Operator que cria os Secrets do app
    #[arg(long, value_name = "STORE")]
    external_secrets: Option<String>,
    /// Um Deployment de worker por grupo de filas, como `critico=critical` (repita para mais grupos)
    #[arg(long = "worker", value_name = "NOME=FILAS")]
    workers: Vec<String>,
    /// Escala o web também por requisições por segundo, com o KEDA: o alvo por réplica
    #[arg(long, value_name = "REQ_POR_S", requires = "prometheus")]
    rps: Option<u32>,
    /// Canary do web com o Argo Rollouts, abortado se um SLO de config/slo.toml estourar
    #[arg(long, requires = "prometheus")]
    rollouts: bool,
    /// Endereço do Prometheus que raspa o /metrics do app, para o --rps e o --rollouts (ex.: http://prometheus.monitoring:9090)
    #[arg(long, value_name = "URL")]
    prometheus: Option<String>,
    /// Mínimo e máximo de réplicas do web no HPA (ou no ScaledObject do --rps); padrão 2-10
    #[arg(long, value_name = "MIN-MAX")]
    web_replicas: Option<String>,
    /// Mínimo e máximo de réplicas de cada worker no KEDA (exige --keda); padrão 1-10; repetível, com <grupo>:… para um grupo do --worker
    #[arg(long, value_name = "MIN-MAX", requires = "keda")]
    worker_replicas: Vec<String>,
    /// Recursos do contêiner do web: cpu=250m,memory=256Mi,memory-limit=1Gi (a memória também em Ki, Ti, k, M, G e T); padrão 100m, 128Mi e 512Mi
    #[arg(long, value_name = "RECURSOS")]
    web_resources: Option<String>,
    /// Recursos do contêiner de cada worker, no mesmo formato do --web-resources; repetível, com <grupo>:… para um grupo do --worker
    #[arg(long, value_name = "RECURSOS")]
    worker_resources: Vec<String>,
    /// Recursos do contêiner do Job da migração, no mesmo formato do --web-resources; padrão, os do web
    #[arg(long, value_name = "RECURSOS")]
    migrate_resources: Option<String>,
    /// Prazo do Job da migração (activeDeadlineSeconds), de 1m a 24h, em s, m ou h; padrão 10m
    #[arg(long, value_name = "PRAZO")]
    migrate_timeout: Option<String>,
    /// Passos do canary do --rollouts, <peso>:<pausa>,… (ex.: 10:5m,25:10m,50:manual); padrão 20:5m,50:5m
    #[arg(long, value_name = "PASSOS", requires = "rollouts")]
    canary_steps: Option<String>,
    /// Mostra o que seria criado, sem escrever
    #[arg(long)]
    dry_run: bool,
    /// Resultado estruturado para agentes e CI
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Subcommand)]
enum SecurityCmd {
    /// check security, crypto e authz, cargo deny, cargo audit e npm (ou pnpm) audit numa varredura só
    Scan {
        /// Relatório estruturado para agentes e CI
        #[arg(long)]
        json: bool,
        /// Sem rede: banco local do RustSec e sem npm (ou pnpm) audit
        #[arg(long)]
        offline: bool,
        /// Pula o check authz, que compila o app
        #[arg(long)]
        no_authz: bool,
    },
}

#[derive(Debug, Subcommand)]
enum CryptoCmd {
    /// CBOM (CycloneDX 1.6) dos algoritmos que as crates do Cargo.lock proveem, com o estado quântico de cada um
    Inventory {
        /// O documento CycloneDX 1.6 em JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum CheckCmd {
    /// Algoritmos depreciados, chaves RSA/ECDSA novas e chaves privadas no código de src/ (RORS-SEC-030 a 032)
    Crypto {
        #[arg(long)]
        json: bool,
    },
    /// Lista as actions de comando sem `authorize!(..)?;` nem `skip_authz` e falha se houver (RORS-SEC-020); avisa das leituras por `{id}` sem `Load`
    Authz {
        #[arg(long)]
        json: bool,
    },
    /// Regras de fronteira entre fatias (API pública, `slice.toml`, domínio puro, infra, ciclos); não compila
    Boundaries {
        #[arg(long)]
        json: bool,
    },
    /// Traduções dos `.ftl`: chave que falta em algum idioma (RORS-I18N-006) e chave sem uso em src/ ou web/src/ (aviso); não compila
    I18n {
        #[arg(long)]
        json: bool,
    },
    /// Exceções de segurança com o motivo (`allow_insecure`, `csrf.skip`, `skip_authz`); isenção de CSRF sem motivo falha (RORS-SEC-004); não compila
    Security {
        #[arg(long)]
        json: bool,
    },
    /// Lista os Records com `#[record(tenant = "..")]` e o resolvedor de `.tenant::<T>()`; avisa se faltar (RORS-DB-046)
    Tenant {
        #[arg(long)]
        json: bool,
    },
    /// Prepara no banco, sem executar, cada consulta `sql!` do app e falha se ele recusar alguma (RORS-SQL-008)
    Sql {
        #[arg(long)]
        json: bool,
        /// Ambiente (RORS_ENV) do banco conferido; padrão: development
        #[arg(long)]
        env: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigCmd {
    /// Valor efetivo (todas as chaves ou uma)
    Show {
        key: Option<String>,
        #[arg(long)]
        origin: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// Documentação de uma chave
    Explain { key: String },
    /// Valida configuração, serviços e rotas sem subir o servidor
    Check {
        #[arg(long)]
        env: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum AiCmd {
    /// Instala as skills (oficiais e de .rors/ai/skills/) em .claude/skills/
    Sync {
        /// Substitui também arquivos alterados localmente
        #[arg(long)]
        force: bool,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Lista as skills efetivas e a origem de cada uma
    Skills {
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Memória versionada do projeto (.rors/ai/memory/)
    #[command(subcommand)]
    Memory(MemoryCmd),
    /// Adaptadores para ferramentas de IA (do framework e de .rors/ai/adapters/)
    #[command(subcommand)]
    Adapters(AdaptersCmd),
    /// Resume a proveniência pelos trailers: commits com IA, revisados e aprovados
    Report {
        /// Só os commits depois desta referência (ex.: origin/develop); sem ela, todo o histórico
        #[arg(long)]
        since: Option<String>,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Monta o pacote mínimo de contexto para uma tarefa (fatias, rotas, código, memórias)
    Context {
        /// A tarefa, nas palavras do domínio (ex.: "cupom de desconto no checkout")
        task: String,
        /// Orçamento de tokens (ex.: 30k); sem ele, `ai.budgets.context_default_tokens` ou 30k
        #[arg(long)]
        budget: Option<String>,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum AdaptersCmd {
    /// Lista os adaptadores, onde cada um grava e se `ai.adapters` o liga
    List {
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Liga um adaptador em `ai.adapters`; um novo ganha a definição em .rors/ai/adapters/<nome>.toml
    #[command(after_help = "Exemplos:
  rors ai adapters add copilot                                  liga o adaptador do framework
  rors ai adapters add windsurf --path .windsurf/rules/rors.md  cria um adaptador do projeto")]
    Add {
        /// Nome do adaptador (minúsculas, dígitos e `-`)
        name: String,
        /// Onde a ferramenta lê as instruções, relativo à raiz (só para um adaptador novo)
        #[arg(long)]
        path: Option<String>,
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum MemoryCmd {
    /// Confere as memórias: inválidas (RORS-AI-013) e obsoletas, com refs que sumiram (RORS-AI-012)
    Check {
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
    /// Sugere a fusão de memórias parecidas e a remoção das obsoletas (não altera arquivos)
    Compact {
        /// Resultado estruturado para agentes e CI
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum DbCmd {
    /// Aplica as migrations pendentes
    Migrate {
        #[arg(long)]
        env: Option<String>,
    },
    /// Desfaz as últimas migrations aplicadas
    Rollback {
        /// Quantas migrations desfazer
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        steps: u32,
        #[arg(long)]
        env: Option<String>,
    },
    /// Estado de cada migration
    Status {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// Riscos das migrations para o deploy (NOT NULL sem padrão, rename, drop, índice); não usa o banco
    Lint {
        #[arg(long)]
        json: bool,
    },
    /// Roda as migrations de dados pendentes em lotes retomáveis (`status`: só o progresso)
    Data {
        /// `status` mostra o progresso sem rodar nada
        #[arg(value_parser = ["status"])]
        action: Option<String>,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// Consulta SQL somente leitura (SELECT/WITH) em development/test, com colunas sensíveis mascaradas
    Query {
        /// Uma única consulta `SELECT` ou `WITH`
        sql: String,
        /// Máximo de linhas (padrão 100, até 1000)
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..=1000))]
        limit: Option<u16>,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// Abre o psql ou o sqlite3 no banco do app; fora de development e test, só leitura (RORS-DB-025)
    Console {
        /// Permite gravar fora de development e test
        #[arg(long)]
        write: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// Cria o banco da URL, se não existir
    Create {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// Apaga o banco (development/test, build de depuração e banco local; ou RORS__DATABASE__ALLOW_DROP=true)
    Drop {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// Grava os dados iniciais (`.seeds(..)` em App::builder())
    Seed {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// create + migrate + seed
    Setup {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// drop + setup (mesmas condições do `db drop`)
    Reset {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// Desfaz e aplica de novo as últimas migrations
    Redo {
        /// Quantas migrations refazer
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        steps: u32,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
    /// Regenera db/schema.rs a partir do banco (lido por `sql!` na compilação)
    Schema {
        /// Só confere se o arquivo está em dia (falha com RORS-DB-019 se não estiver)
        #[arg(long)]
        check: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        env: Option<String>,
    },
}

/// Pilha da thread que roda a CLI: a da thread principal do Linux.
const STACK_BYTES: usize = 8 * 1024 * 1024;

fn main() -> ExitCode {
    // A thread principal do Windows tem 1 MiB de pilha, e o `Cli::parse` de um build de
    // depuração (dezenas de subcomandos) passa disso: o `rors` abortava antes de qualquer saída.
    // A CLI roda numa thread com a pilha do Linux em todas as plataformas.
    let cli = std::thread::Builder::new().name("rors".to_owned()).stack_size(STACK_BYTES).spawn(cli_main);
    match cli.map(std::thread::JoinHandle::join) {
        Ok(Ok(code)) => code,
        // O pânico já saiu no stderr pelo hook padrão.
        Ok(Err(_)) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("✗ não foi possível criar a thread da CLI: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cli_main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("✗ {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        Cmd::New { name, preset, api, microservice, path, rors_path, no_git, no_docker, database } => {
            let preset = match (api, microservice) {
                (true, _) => "api".to_owned(),
                (_, true) => "microservice".to_owned(),
                _ => preset,
            };
            let docker = if no_docker { Docker::Skip } else { Docker::Create };
            cmd_new(&name, &preset, path, rors_path, NewFlags { no_git, docker }, generate::Database::parse(&database)?)
        }
        Cmd::Generate(g) => cmd_generate(g),
        Cmd::Server { port, env, no_watch, no_worker } => {
            let worker = if no_worker { devserver::Worker::Off } else { devserver::Worker::FromConfig };
            if !no_watch {
                return devserver::run(&devserver::Options { root: project_root()?, port, env, worker });
            }
            let root = project_root()?;
            let mut args = vec!["serve".to_owned()];
            push_opt(&mut args, "--port", port.map(|p| p.to_string()));
            push_opt(&mut args, "--env", env);
            cargo_run_with(&root, &args, false, worker.env())
        }
        Cmd::Lint { json } => lint::run(&project_root()?, json),
        Cmd::Fix { only, json } => fix::run(&project_root()?, only.as_deref(), json),
        Cmd::Impact { files, diff, json } => {
            let source = if files.is_empty() {
                impact::Source::Diff(diff.unwrap_or_else(|| "HEAD".to_owned()))
            } else {
                impact::Source::Files(files)
            };
            impact::run(&project_root()?, &source, json)
        }
        Cmd::Test { slice, filter, watch, no_web, json, impact } => {
            testcmd::run(&project_root()?, &testcmd::Options { slice, filter, watch, json, no_web, impact })
        }
        Cmd::Contracts { check, allow_breaking, json, env } => {
            let root = project_root()?;
            let mut args = vec!["contracts".to_owned()];
            if check {
                args.push("--check".into());
            }
            if allow_breaking {
                args.push("--allow-breaking".into());
            }
            if json {
                args.push("--json".into());
            }
            push_opt(&mut args, "--env", env);
            cargo_run(&root, &args, true)
        }
        Cmd::Check(CheckCmd::Boundaries { json }) => boundaries::run(&project_root()?, json),
        Cmd::Check(CheckCmd::I18n { json }) => i18n_check::run(&project_root()?, json),
        Cmd::Check(CheckCmd::Security { json }) => security_check::run(&project_root()?, json),
        Cmd::Check(CheckCmd::Crypto { json }) => crypto_check::run(&project_root()?, json),
        Cmd::Check(CheckCmd::Authz { json }) => {
            let root = project_root()?;
            let mut args = vec!["check".to_owned(), "authz".to_owned()];
            if json {
                args.push("--json".into());
            }
            cargo_run(&root, &args, true)
        }
        Cmd::Check(CheckCmd::Tenant { json }) => {
            let root = project_root()?;
            let mut args = vec!["check".to_owned(), "tenant".to_owned()];
            if json {
                args.push("--json".into());
            }
            cargo_run(&root, &args, true)
        }
        Cmd::Check(CheckCmd::Sql { json, env }) => {
            let root = project_root()?;
            let mut args = vec!["check".to_owned(), "sql".to_owned()];
            if json {
                args.push("--json".into());
            }
            push_opt(&mut args, "--env", env);
            cargo_run(&root, &args, true)
        }
        Cmd::Routes { json } => {
            let root = project_root()?;
            let mut args = vec!["routes".to_owned()];
            if json {
                args.push("--json".into());
            }
            cargo_run(&root, &args, true)
        }
        Cmd::Config(c) => {
            let root = project_root()?;
            let args = match c {
                ConfigCmd::Show { key, origin, json, env } => {
                    let mut a = vec!["config".to_owned(), "show".to_owned()];
                    a.extend(key);
                    if origin {
                        a.push("--origin".into());
                    }
                    if json {
                        a.push("--json".into());
                    }
                    push_opt(&mut a, "--env", env);
                    a
                }
                ConfigCmd::Explain { key } => vec!["config".into(), "explain".into(), key],
                ConfigCmd::Check { env } => {
                    let mut a = vec!["config".to_owned(), "check".to_owned()];
                    push_opt(&mut a, "--env", env);
                    a
                }
            };
            cargo_run(&root, &args, true)
        }
        Cmd::Db(c) => {
            let root = project_root()?;
            let args = match c {
                DbCmd::Migrate { env } => {
                    let mut a = vec!["db".to_owned(), "migrate".to_owned()];
                    push_opt(&mut a, "--env", env);
                    a
                }
                DbCmd::Rollback { steps, env } => {
                    let mut a = vec!["db".to_owned(), "rollback".to_owned(), "--steps".to_owned(), steps.to_string()];
                    push_opt(&mut a, "--env", env);
                    a
                }
                DbCmd::Status { json, env } => {
                    let mut a = vec!["db".to_owned(), "status".to_owned()];
                    if json {
                        a.push("--json".into());
                    }
                    push_opt(&mut a, "--env", env);
                    a
                }
                DbCmd::Lint { json } => {
                    let mut a = vec!["db".to_owned(), "lint".to_owned()];
                    if json {
                        a.push("--json".into());
                    }
                    a
                }
                DbCmd::Data { action, json, env } => {
                    let mut a = vec!["db".to_owned(), "data".to_owned()];
                    a.extend(action);
                    if json {
                        a.push("--json".into());
                    }
                    push_opt(&mut a, "--env", env);
                    a
                }
                DbCmd::Query { sql, limit, json, env } => {
                    let mut a = vec!["db".to_owned(), "query".to_owned(), sql];
                    push_opt(&mut a, "--limit", limit.map(|n| n.to_string()));
                    if json {
                        a.push("--json".into());
                    }
                    push_opt(&mut a, "--env", env);
                    a
                }
                DbCmd::Console { write, env } => {
                    let mut a = vec!["db".to_owned(), "console".to_owned()];
                    if write {
                        a.push("--write".into());
                    }
                    push_opt(&mut a, "--env", env);
                    a
                }
                DbCmd::Create { json, env } => lifecycle_args("create", None, json, env),
                DbCmd::Drop { json, env } => lifecycle_args("drop", None, json, env),
                DbCmd::Seed { json, env } => lifecycle_args("seed", None, json, env),
                DbCmd::Setup { json, env } => lifecycle_args("setup", None, json, env),
                DbCmd::Reset { json, env } => lifecycle_args("reset", None, json, env),
                DbCmd::Redo { steps, json, env } => lifecycle_args("redo", Some(steps), json, env),
                DbCmd::Schema { check, json, env } => {
                    let mut a = vec!["db".to_owned(), "schema".to_owned()];
                    if check {
                        a.push("--check".into());
                    }
                    if json {
                        a.push("--json".into());
                    }
                    push_opt(&mut a, "--env", env);
                    a
                }
            };
            cargo_run(&root, &args, true)
        }
        Cmd::Verify { json, impact } => verify::run(&project_root()?, json, impact.as_deref()),
        Cmd::Deploy(DeployCmd::K8s(args)) => {
            let K8sArgs {
                eject,
                image,
                host,
                keda,
                gateway,
                external_secrets,
                workers,
                rps,
                rollouts,
                prometheus,
                web_replicas,
                worker_replicas,
                web_resources,
                worker_resources,
                migrate_resources,
                canary_steps,
                migrate_timeout,
                dry_run,
                json,
            } = *args;
            if eject.is_none() {
                anyhow::bail!(
                    "aplicar no cluster direto é planejado: use `rors deploy k8s --eject kustomize` e o `kubectl apply -k`"
                );
            }
            if prometheus.is_some() && rps.is_none() && !rollouts {
                anyhow::bail!("--prometheus serve ao --rps e ao --rollouts: informe um deles");
            }
            let root = project_root()?;
            let opts = k8s::Options {
                image: image.as_deref(),
                host: host.as_deref(),
                keda,
                gateway: gateway.as_deref(),
                external_secrets: external_secrets.as_deref(),
                workers: &workers,
                rps: rps.zip(prometheus.as_deref()).map(|(target, prometheus)| k8s::Rps { target, prometheus }),
                rollouts: prometheus.as_deref().filter(|_| rollouts),
                web_replicas: web_replicas.as_deref(),
                worker_replicas: &worker_replicas,
                web_resources: web_resources.as_deref(),
                worker_resources: &worker_resources,
                migrate_resources: migrate_resources.as_deref(),
                canary_steps: canary_steps.as_deref(),
                migrate_timeout: migrate_timeout.as_deref(),
            };
            let plan = k8s::kustomize(&root, &opts)?;
            let next = if opts.external_secrets.is_some() { k8s::NEXT_EXTERNAL } else { k8s::NEXT };
            cmd_data(&root, plan, Output { dry_run, json, next }, &[])
        }
        Cmd::Deploy(DeployCmd::Coolify {
            eject,
            image,
            with_postgres,
            with_mailpit,
            with_seaweedfs,
            dry_run,
            json,
        }) => {
            if eject.is_none() {
                anyhow::bail!(
                    "o deploy direto pela API do Coolify é planejado: use `rors deploy coolify --eject compose` e crie o \
                     recurso Docker Compose no Coolify"
                );
            }
            let root = project_root()?;
            let plan = coolify::compose(
                &root,
                &coolify::Options { image: image.as_deref(), with_postgres, with_mailpit, with_seaweedfs },
            )?;
            cmd_data(&root, plan, Output { dry_run, json, next: coolify::NEXT }, &[])
        }
        Cmd::Deploy(DeployCmd::Onprem {
            bootstrap: true, admin, dry_run, accept_units, accept_firewall, json, ..
        }) => bootstrap::run(
            &project_root()?,
            &bootstrap::BootstrapOpts {
                admin: admin.unwrap_or_default(),
                dry_run,
                accept_units,
                accept_firewall,
                json,
            },
        ),
        Cmd::Deploy(DeployCmd::Onprem { rollback, skip_build, skip_verify, allow_dirty, json, .. }) => {
            onprem::run(&project_root()?, onprem::DeployOpts { rollback, skip_build, skip_verify, allow_dirty, json })
        }
        Cmd::Build { skip_verify, docker, no_sbom, target, json } => {
            release::run(&project_root()?, release::BuildOpts { skip_verify, docker, json, sbom: !no_sbom, target })
        }
        Cmd::Doctor => Ok(doctor()),
        Cmd::Crypto(CryptoCmd::Inventory { json }) => crypto_inventory::run(&project_root()?, json),
        Cmd::Security(SecurityCmd::Scan { json, offline, no_authz }) => {
            security_scan::run(&project_root()?, json, security_scan::Options { offline, no_authz })
        }
        Cmd::Mcp { profile } => mcp::run(profile.as_deref()),
        Cmd::Explain { target, json, env } => match target.as_slice() {
            [kind, name] if kind == "action" || kind == "model" => {
                let mut args = vec!["explain".to_owned(), kind.clone(), name.clone()];
                if json {
                    args.push("--json".into());
                }
                push_opt(&mut args, "--env", env);
                cargo_run(&project_root()?, &args, true)
            }
            [code] => cmd_explain(code, json),
            _ => bail!(
                "use `rors explain <código|chave>`, `rors explain action <nome>` ou `rors explain model <Record>`"
            ),
        },
        Cmd::Ai(AiCmd::Sync { force, json }) => cmd_ai_sync(force, json),
        Cmd::Ai(AiCmd::Skills { json }) => cmd_ai_skills(json),
        Cmd::Ai(AiCmd::Context { task, budget, json }) => cmd_ai_context(&task, budget.as_deref(), json),
        Cmd::Ai(AiCmd::Report { since, json }) => cmd_ai_report(since.as_deref(), json),
        Cmd::Ai(AiCmd::Memory(MemoryCmd::Check { json })) => cmd_memory_check(json),
        Cmd::Ai(AiCmd::Memory(MemoryCmd::Compact { json })) => cmd_memory_compact(json),
        Cmd::Ai(AiCmd::Adapters(AdaptersCmd::List { json })) => cmd_ai_adapters_list(json),
        Cmd::Ai(AiCmd::Adapters(AdaptersCmd::Add { name, path, json })) => {
            cmd_ai_adapters_add(&name, path.as_deref(), json)
        }
    }
}

fn cmd_ai_sync(force: bool, json: bool) -> Result<ExitCode> {
    let root = project_root()?;
    let (mut synced, mut warnings) = skills::sync(&root, force)?;
    // `AGENTS.md` de cada fatia, gerado do `slice.toml` (ADR 0126).
    let (slices, slice_warnings) = slice_agents::sync(&root)?;
    synced.extend(slices);
    warnings.extend(slice_warnings);
    // Revisores obrigatórios das zonas protegidas no `.github/CODEOWNERS` (ADR 0130).
    synced.extend(protected::sync_codeowners(&root)?);
    if json {
        // `partial`: alguma skill instalada foi alterada à mão e ficou desatualizada.
        let status = if synced.iter().any(|s| s.action == "skipped") { "partial" } else { "ok" };
        let report = serde_json::json!({ "tool": "ai.sync", "status": status, "skills": synced, "warnings": warnings });
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(ExitCode::SUCCESS);
    }
    for w in &warnings {
        eprintln!("⚠ {w}");
    }
    for s in &synced {
        let label = match s.action {
            "create" => "  create  ",
            "update" => "  update  ",
            "remove" => "  remove  ",
            "skipped" => "  ⚠ mantido",
            _ => "  ok      ",
        };
        println!("{label} {}", s.path);
    }
    if synced.iter().any(|s| s.action == "skipped" && s.path.starts_with(skills::INSTALL_DIR)) {
        println!(
            "\n  ⚠ Arquivos marcados como mantidos foram editados à mão (diferem do que o sync instalou). Personalize em {}/<nome>/SKILL.md\n    \
             e rode `rors ai sync --force` para substituí-los.",
            skills::PROJECT_DIR
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_ai_adapters_list(json: bool) -> Result<ExitCode> {
    let root = project_root()?;
    let mut warnings = Vec::new();
    let list = adapters::resolve(&root, &mut warnings);
    if json {
        let report =
            serde_json::json!({ "tool": "ai.adapters", "status": "ok", "adapters": list, "warnings": warnings });
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(ExitCode::SUCCESS);
    }
    for w in &warnings {
        eprintln!("⚠ {w}");
    }
    for a in &list {
        let origin = if a.origin == skills::Origin::Framework { "framework" } else { "projeto" };
        let state = if a.enabled { "ligado" } else { "desligado" };
        println!("  {:<16} {:<9} {:<9} {}", a.name, origin, state, a.path);
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_ai_adapters_add(name: &str, path: Option<&str>, json: bool) -> Result<ExitCode> {
    let root = project_root()?;
    let added = adapters_add::add(&root, name, path)?;
    if json {
        let report = serde_json::json!({
            "tool": "ai.adapters.add",
            "status": "ok",
            "name": added.name,
            "created": added.created,
            "updated": added.updated,
            "next": "rors ai sync",
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(ExitCode::SUCCESS);
    }
    for file in &added.created {
        println!("  create   {file}");
    }
    for file in &added.updated {
        println!("  update   {file}");
    }
    if added.created.is_empty() && added.updated.is_empty() {
        println!("  ok       `{name}` já estava ligado");
    }
    println!("\n  ✔ Próximo passo: rors ai sync");
    Ok(ExitCode::SUCCESS)
}

fn cmd_memory_compact(json: bool) -> Result<ExitCode> {
    let report = memory_compact::compact(&project_root()?);
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(ExitCode::SUCCESS);
    }
    for m in &report.merges {
        println!(
            "  ⇢ fundir {} em {} (semelhança {:.2}): {} → {}",
            m.fold, m.keep, m.similarity, m.fold_path, m.keep_path
        );
    }
    for r in &report.removals {
        println!(
            "  ✗ remover ou atualizar {} (obsoleta; {} não existe(m) mais): {}",
            r.id,
            r.missing.join(", "),
            r.path
        );
    }
    if report.invalid > 0 {
        println!("  ⚠ {} arquivo(s) inválido(s) ficaram de fora; rode `rors ai memory check`", report.invalid);
    }
    if report.status == "ok" {
        println!("  nada a consolidar em {}", memory::MEMORY_DIR);
    } else {
        println!("\n  Nada foi alterado: aplique as sugestões num PR, para a revisão humana.");
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_memory_check(json: bool) -> Result<ExitCode> {
    let report = memory::check(&project_root()?);
    let code = if report.status == "ok" { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(code);
    }
    for issue in &report.invalid {
        println!("  ✗ [{}] {}: {}", issue.code, issue.path, issue.message);
    }
    for m in &report.memories {
        if m.status == "ok" {
            println!("  ✔ {:<18} {}", m.id, m.path);
        } else {
            println!("  ⚠ [RORS-AI-012] {} obsoleta: {} não existe(m) mais ({})", m.id, m.missing.join(", "), m.path);
        }
    }
    if report.memories.is_empty() && report.invalid.is_empty() {
        println!("  nenhuma memória em {}", memory::MEMORY_DIR);
    }
    if report.status != "ok" {
        println!("\n  Revise as memórias marcadas: atualize refs e `verified_at`, ou apague a memória (via PR).");
    }
    Ok(code)
}

fn cmd_ai_context(task: &str, budget: Option<&str>, json: bool) -> Result<ExitCode> {
    let root = project_root()?;
    let pack = context::pack(&root, task, budget.map(context::parse_budget).transpose()?)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&pack)?);
    } else {
        for w in &pack.warnings {
            eprintln!("⚠ {w}");
        }
        print!("{}", context::markdown(&pack));
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_ai_report(since: Option<&str>, json: bool) -> Result<ExitCode> {
    let root = project_root()?;
    let report = report::report(&root, since)?;
    if json {
        let value = serde_json::json!({ "tool": "ai.report", "status": "ok", "report": report });
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else {
        print!("{}", report::text(&report));
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_ai_skills(json: bool) -> Result<ExitCode> {
    let root = project_root().ok();
    let (list, warnings) = skills::effective(root.as_deref());
    if json {
        let report = serde_json::json!({ "tool": "ai.skills", "status": "ok", "skills": list, "warnings": warnings });
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(ExitCode::SUCCESS);
    }
    for w in &warnings {
        eprintln!("⚠ {w}");
    }
    for s in &list {
        let origin = match s.origin {
            skills::Origin::Framework => "framework",
            skills::Origin::Project => "projeto",
        };
        println!("  {:<22} {:<9} {}", s.name, origin, s.description);
        if !s.extended_by.is_empty() {
            println!("  {:<22} {:<9} + complemento do projeto: {}", "", "", s.extended_by.join(", "));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_explain(code: &str, json: bool) -> Result<ExitCode> {
    match mcp::tools::explain(code) {
        Ok(value) if json => println!("{}", serde_json::to_string_pretty(&value)?),
        Ok(value) => {
            let text = |k: &str| value.get(k).and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();
            if text("kind") == "error_code" {
                println!(
                    "{}\n\n  {}\n\n  Como corrigir: {}\n  Detalhes: {}",
                    text("code"),
                    text("summary"),
                    text("fix"),
                    text("doc")
                );
            } else {
                println!(
                    "{} ({})\n\n  {}\n\n  Veja também: rors config explain {}",
                    text("key"),
                    text("type"),
                    text("description"),
                    text("key")
                );
            }
        }
        Err(e) if json => {
            println!("{}", serde_json::to_string_pretty(&e.to_json())?);
            return Ok(ExitCode::FAILURE);
        }
        Err(e) => bail!("[{}] {}", e.code, e.message),
    }
    Ok(ExitCode::SUCCESS)
}

/// Argumentos de `db create | drop | seed | setup | reset | redo` para o binário (ADR 0053).
fn lifecycle_args(action: &str, steps: Option<u32>, json: bool, env: Option<String>) -> Vec<String> {
    let mut a = vec!["db".to_owned(), action.to_owned()];
    if let Some(n) = steps {
        a.push("--steps".into());
        a.push(n.to_string());
    }
    if json {
        a.push("--json".into());
    }
    push_opt(&mut a, "--env", env);
    a
}

fn push_opt(args: &mut Vec<String>, flag: &str, value: Option<String>) {
    if let Some(v) = value {
        args.push(flag.to_owned());
        args.push(v);
    }
}

/// Procura `rors.toml` a partir do diretório atual, subindo até a raiz.
fn project_root() -> Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    cwd.ancestors()
        .find(|dir| dir.join("rors.toml").is_file() && dir.join("Cargo.toml").is_file())
        .map(Path::to_path_buf)
        .context("nenhum projeto RoRs encontrado (rors.toml) neste diretório ou acima; crie um com `rors new <nome>`")
}

fn cargo_run(root: &Path, args: &[String], quiet: bool) -> Result<ExitCode> {
    cargo_run_with(root, args, quiet, None)
}

/// Como [`cargo_run`], com uma variável de ambiente a mais para a aplicação.
fn cargo_run_with(root: &Path, args: &[String], quiet: bool, env: Option<(&str, &str)>) -> Result<ExitCode> {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root).arg("run");
    if let Some((key, value)) = env {
        cmd.env(key, value);
    }
    if quiet {
        cmd.arg("--quiet");
    }
    cmd.arg("--").args(args);
    let status = cmd.status().context("não foi possível executar `cargo` (está no PATH?)")?;
    Ok(status.code().and_then(|c| u8::try_from(c).ok()).map_or(ExitCode::FAILURE, ExitCode::from))
}

/// Caminho local do framework, quando esta CLI foi compilada a partir do repositório.
fn local_rors_path() -> Option<PathBuf> {
    let candidate = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?.join("rors");
    candidate.join("Cargo.toml").is_file().then_some(candidate)
}

fn print_changes(root: &Path, changes: &[generate::Change]) {
    for c in changes {
        let action = match c.action {
            "create" => "  create",
            _ => "  update",
        };
        println!("{action}  {}", root.join(&c.path).display().to_string().replace('\\', "/"));
    }
}

/// Se o `rors new` cria os arquivos de contêiner (ADR 0445).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Docker {
    Create,
    Skip,
}

/// As escolhas do `rors new` além do nome, do preset e do banco.
#[derive(Debug, Clone, Copy)]
struct NewFlags {
    no_git: bool,
    docker: Docker,
}

fn cmd_new(
    name: &str,
    preset: &str,
    path: Option<PathBuf>,
    rors_path: Option<PathBuf>,
    flags: NewFlags,
    database: generate::Database,
) -> Result<ExitCode> {
    let NewFlags { no_git, docker } = flags;
    let (name, dir) = project_name_and_dir(name, path)?;
    let name = name.as_str();
    let rors_path = rors_path.or_else(local_rors_path);
    let rors_dep = generate::rors_dependency(rors_path.as_deref(), database);
    let rors_dev_dep = generate::rors_dev_dependency(rors_path.as_deref(), database);
    let opts = generate::NewProject { name, preset, rors_dep, rors_dev_dep, database };
    let mut changes = generate::new_project(&dir, &opts)?;
    let mut docker_warnings = Vec::new();
    if docker == Docker::Create {
        let (files, warnings) = deploy::new_project_files(&dir)?;
        changes.extend(files);
        docker_warnings = warnings;
    }
    print_changes(&dir, &changes);
    for warning in &docker_warnings {
        println!("  ⚠ Dockerfile: {warning}");
    }

    if !no_git && !dir.join(".git").exists() {
        let ok = Command::new("git").current_dir(&dir).args(["init", "--quiet"]).status().is_ok_and(|s| s.success());
        println!("     {}  git init", if ok { "run" } else { "skip" });
    }
    if rors_path.is_none() {
        println!(
            "\n  ⚠ O rors ainda não está publicado no crates.io. Use --rors-path <caminho>/crates/rors\n    ou edite a dependência em Cargo.toml."
        );
    }
    let krate = heck::ToSnakeCase::to_snake_case(name);
    let migrate = match database {
        generate::Database::None => String::new(),
        generate::Database::Sqlite => "\n      rors db setup".to_owned(),
        generate::Database::Postgres => {
            format!("\n      rors db setup   # cria {krate}_development (ou defina RORS__DATABASE__URL)")
        }
    };
    let web =
        if preset == "fullstack" { "\n      (cd web && npm install && npm run dev)   # em outro terminal" } else { "" };
    println!(
        "\n  ✔ Pronto! Próximos passos:\n      cd {}{migrate}{web}\n      rors server\n      rors verify",
        dir.display().to_string().replace('\\', "/")
    );
    if preset == "microservice" {
        println!("\n  A fila de jobs está ligada: em produção, rode também o worker (`<app> worker`).");
    }
    Ok(ExitCode::SUCCESS)
}

/// O nome do projeto e a pasta: `rors new caminho/loja`, sem `--path`, cria `caminho/loja` com
/// o nome `loja`, como o `cargo new`.
fn project_name_and_dir(name: &str, path: Option<PathBuf>) -> Result<(String, PathBuf)> {
    if let Some(dir) = path {
        return Ok((name.to_owned(), dir));
    }
    let dir = PathBuf::from(name);
    let last =
        dir.file_name().and_then(|n| n.to_str()).filter(|n| !n.is_empty() && *n != "..").with_context(|| {
            format!("`{name}` não termina num nome de projeto: use `rors new <nome> --path <pasta>`")
        })?;
    Ok((last.to_owned(), dir))
}

/// Segundos desde 1970 (carimbo das migrations).
fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Formata os arquivos Rust escritos por um gerador (os `use` acrescentados ficam na ordem do
/// `rustfmt`). `mod.rs`, `lib.rs` e `main.rs` ficam de fora: o `rustfmt` desceria nos módulos
/// filhos e reformataria arquivos que o gerador não tocou (os `mod` já entram em ordem). Sem
/// `rustfmt`, só avisa: o código continua válido.
fn format_rust(root: &Path, changes: &[generate::Change], quiet: bool) {
    let declares_modules = |p: &Path| p.file_name().is_some_and(|n| n == "mod.rs" || n == "lib.rs" || n == "main.rs");
    let files: Vec<PathBuf> = changes
        .iter()
        .filter(|c| c.path.extension().is_some_and(|e| e == "rs") && !declares_modules(&c.path))
        .map(|c| root.join(&c.path))
        .collect();
    if files.is_empty() {
        return;
    }
    let ok = Command::new("rustfmt")
        .args(["--edition", &project_edition(root)])
        .args(&files)
        // stdout do `rors mcp` é o canal do protocolo: nada do rustfmt pode sair nele.
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok && !quiet {
        println!("  ⚠ rustfmt não rodou nos arquivos gerados; rode `cargo fmt` antes do `rors verify`");
    }
}

/// Edição do Rust declarada no `Cargo.toml` do projeto (padrão: 2024).
pub(crate) fn project_edition(root: &Path) -> String {
    std::fs::read_to_string(root.join("Cargo.toml"))
        .ok()
        .and_then(|manifest| {
            manifest.lines().find_map(|l| {
                let value = l.trim().strip_prefix("edition")?.trim_start().strip_prefix('=')?;
                Some(value.trim().trim_matches('"').to_owned())
            })
        })
        .unwrap_or_else(|| "2024".to_owned())
}

/// Saída de `generate --json`: estável para agentes e CI.
#[derive(serde::Serialize)]
struct GenerateReport<'a> {
    tool: &'a str,
    status: &'a str,
    dry_run: bool,
    changes: Vec<ChangeJson>,
    warnings: Vec<&'a str>,
}

#[derive(serde::Serialize)]
struct ChangeJson {
    action: &'static str,
    path: String,
}

const PUBLIC_ROUTES_WARNING: &str = "As rotas geradas são públicas, inclusive as que alteram dados. Antes de expô-las, \
                                     exija login e chame `authorize!(sua_policy(..))?` nas que alteram dados; \
                                     `rors check authz` lista as que faltam.";

/// O aviso do `resource --tenant` (ADR 0411): as rotas pedem login e a organização.
const TENANT_ROUTES_WARNING: &str = "As rotas geradas pedem login e a organização do subdomínio: todo membro dela lê e \
                                     altera. Onde só alguns podem, chame `authorize!(sua_policy(..))?`.";

/// O aviso das rotas do `generate resource`.
fn resource_warning(tenant: bool) -> &'static str {
    if tenant { TENANT_ROUTES_WARNING } else { PUBLIC_ROUTES_WARNING }
}

/// Como os geradores de dados mostram o resultado.
#[derive(Debug, Clone, Copy)]
struct Output {
    dry_run: bool,
    json: bool,
    /// Próximo passo sugerido depois de gravar.
    next: &'static str,
}

const NEXT_MIGRATE: &str = "rors db migrate";

/// Depois da fase "switch" de `rename_column` (ADR 0415): o compilador aponta os usos do campo antigo.
const NEXT_CHECK: &str = "cargo check";

fn cmd_data(root: &Path, plan: data::Plan, out: Output, warnings: &[&str]) -> Result<ExitCode> {
    let changes = plan.apply(root, out.dry_run)?;
    if !out.dry_run {
        format_rust(root, &changes, out.json);
    }
    if out.json {
        let report = GenerateReport {
            tool: "generate",
            status: "ok",
            dry_run: out.dry_run,
            changes: changes
                .iter()
                .map(|c| ChangeJson { action: c.action, path: c.path.display().to_string().replace('\\', "/") })
                .collect(),
            warnings: warnings.to_vec(),
        };
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(ExitCode::SUCCESS);
    }
    // caminhos relativos à raiz do projeto
    print_changes(Path::new(""), &changes);
    for warning in warnings {
        println!("\n  ⚠ {warning}");
    }
    if out.dry_run {
        println!("\n  (simulação: nada foi escrito)");
    } else {
        println!("\n  ✔ Próximo passo: {}", out.next);
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_generate(g: GenerateCmd) -> Result<ExitCode> {
    let root = project_root()?;
    let changes = match g {
        GenerateCmd::Migration { name, fields, dry_run, json } => {
            let data::MigrationPlan { plan, warnings } = data::migration(&root, &name, &fields, now_secs())?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            return cmd_data(&root, plan, Output { dry_run, json, next: NEXT_MIGRATE }, &warnings);
        }
        GenerateCmd::DataMigration { name, dry_run, json } => {
            let data::DataMigrationPlan { plan, warnings } = data::data_migration(&root, &name, now_secs())?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            let next = "escreva o lote no arquivo gerado e rode `rors db data`";
            return cmd_data(&root, plan, Output { dry_run, json, next }, &warnings);
        }
        GenerateCmd::Decision { title, dry_run, json } => {
            let plan = data::decision(&root, &title, now_secs())?;
            let next = "escreva o Contexto, a Decisão e as Alternativas e abra o PR; o ADR entra no `memory_search`";
            return cmd_data(&root, plan, Output { dry_run, json, next }, &[]);
        }
        GenerateCmd::Model { name, fields, slice, tenant, dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let opts =
                data::DataOpts { record: &name, fields: &fields, slice: slice.as_deref(), crate_name: &krate, tenant };
            return cmd_data(
                &root,
                data::model(&root, &opts, now_secs())?,
                Output { dry_run, json, next: NEXT_MIGRATE },
                &[],
            );
        }
        GenerateCmd::Resource { name, fields, slice, tenant, dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let opts =
                data::DataOpts { record: &name, fields: &fields, slice: slice.as_deref(), crate_name: &krate, tenant };
            let plan = data::resource(&root, &opts, now_secs())?;
            let warning = resource_warning(tenant);
            return cmd_data(&root, plan, Output { dry_run, json, next: NEXT_MIGRATE }, &[warning]);
        }
        GenerateCmd::Api { name, version, dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let opts = data::ApiOpts { record: &name, version: &version, crate_name: &krate };
            let (plan, warnings) = data::api_with_warning(&root, &opts)?;
            let next = "rors verify (e escreva a policy em policies.rs antes de publicar)";
            return cmd_data(&root, plan, Output { dry_run, json, next }, &warnings);
        }
        GenerateCmd::RenameColumn { record, field, column, phase, dry_run, json } => {
            let phase = data::RenamePhase::parse(&phase)?;
            let opts = data::RenameOpts { record: &record, field: &field, column: &column, phase };
            let data::AuthPlan { plan, warnings } = data::rename_column(&root, &opts, now_secs())?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            let next = if phase == data::RenamePhase::Switch { NEXT_CHECK } else { NEXT_MIGRATE };
            return cmd_data(&root, plan, Output { dry_run, json, next }, &warnings);
        }
        GenerateCmd::Auth { dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let data::AuthPlan { plan, warnings } = data::auth(&root, &krate, now_secs())?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            return cmd_data(&root, plan, Output { dry_run, json, next: NEXT_MIGRATE }, &warnings);
        }
        GenerateCmd::ApiTokens { dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let data::AuthPlan { plan, warnings } = data::api_tokens(&root, &krate, now_secs())?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            return cmd_data(&root, plan, Output { dry_run, json, next: NEXT_MIGRATE }, &warnings);
        }
        GenerateCmd::EmailConfirmation { dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let data::AuthPlan { plan, warnings } = data::email_confirmation(&root, &krate, now_secs())?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            return cmd_data(&root, plan, Output { dry_run, json, next: NEXT_MIGRATE }, &warnings);
        }
        GenerateCmd::MagicLink { dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let data::AuthPlan { plan, warnings } = data::magic_link(&root, &krate, now_secs())?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            return cmd_data(&root, plan, Output { dry_run, json, next: NEXT_MIGRATE }, &warnings);
        }
        GenerateCmd::Rbac { dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let data::AuthPlan { plan, warnings } = data::rbac(&root, &krate, now_secs())?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            return cmd_data(&root, plan, Output { dry_run, json, next: NEXT_MIGRATE }, &warnings);
        }
        GenerateCmd::Tenant { dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let data::AuthPlan { plan, warnings } = data::tenant(&root, &krate, now_secs())?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            return cmd_data(&root, plan, Output { dry_run, json, next: NEXT_MIGRATE }, &warnings);
        }
        GenerateCmd::Job { slice, name, queue, cron, dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let opts = data::JobOpts {
                slice: &slice,
                name: &name,
                queue: queue.as_deref(),
                cron: cron.as_deref(),
                crate_name: &krate,
            };
            let data::JobPlan { plan, warnings } = data::job(&root, &opts, now_secs())?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            return cmd_data(&root, plan, Output { dry_run, json, next: NEXT_MIGRATE }, &warnings);
        }
        GenerateCmd::Monitoring { prometheus, grafana, slo, dry_run, json } => {
            let targets = monitoring::Targets { prometheus, grafana, slo };
            let plan = monitoring::generate(&root, targets)?;
            let next = monitoring::next_step(targets);
            let warnings = monitoring::warnings(&root, targets);
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            return cmd_data(&root, plan, Output { dry_run, json, next }, &warnings);
        }
        GenerateCmd::Page { page, path, defer, nav, dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let opts =
                data::PageOpts { page: &page, path: path.as_deref(), defer: defer.as_deref(), nav, crate_name: &krate };
            let plan = data::page(&root, &opts)?;
            let next = "rors contracts (os tipos das props) e escreva a página";
            return cmd_data(&root, plan, Output { dry_run, json, next }, &[data::PAGE_WARNING]);
        }
        GenerateCmd::Layout { dir, dry_run, json } => {
            let data::LayoutPlan { plan, warnings } = data::layout(&root, &dir)?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            let next = "escreva a moldura; as páginas da pasta já a usam (o acesso continua na action)";
            return cmd_data(&root, plan, Output { dry_run, json, next }, &warnings);
        }
        GenerateCmd::Port { slice, name, dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let opts = data::PortOpts { slice: &slice, name: &name, crate_name: &krate };
            let data::PortPlan { plan, warnings } = data::port(&root, &opts)?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            let next = "declare as operações na trait, implemente o adaptador e o falso e rode `rors test`";
            return cmd_data(&root, plan, Output { dry_run, json, next }, &warnings);
        }
        GenerateCmd::Mailer { slice, emails, dry_run, json } => {
            let data::MailerPlan { plan, warnings } = data::mailer(&root, &slice, &emails)?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            let next = "escreva os templates e os campos de cada e-mail, e rode `rors verify`";
            return cmd_data(&root, plan, Output { dry_run, json, next }, &warnings);
        }
        GenerateCmd::Compose { dry_run, json } => {
            let plan = deploy::compose(&root)?;
            let next = "docker compose -f deploy/docker-compose.yml up -d (veja o topo do arquivo)";
            return cmd_data(&root, plan, Output { dry_run, json, next }, &[]);
        }
        GenerateCmd::Dockerfile { dry_run, json } => {
            let deploy::DockerPlan { plan, warnings } = deploy::dockerfile(&root)?;
            let warnings: Vec<&str> = warnings.iter().map(String::as_str).collect();
            let next = "docker build -t <nome> . (veja os comandos no topo do Dockerfile)";
            return cmd_data(&root, plan, Output { dry_run, json, next }, &warnings);
        }
        GenerateCmd::Systemd { path, proxy_ports, workers, dry_run, json } => {
            let plan = deploy::systemd(&root, path.as_deref(), proxy_ports.as_deref(), &workers)?;
            let next = "copie as unidades para /etc/systemd/system/ no servidor (veja o topo de cada arquivo)";
            return cmd_data(&root, plan, Output { dry_run, json, next }, &[]);
        }
        GenerateCmd::Scaffold { name, fields, slice, owner, dry_run, json } => {
            let krate = generate::crate_name(&root)?;
            let opts = data::DataOpts {
                record: &name,
                fields: &fields,
                slice: slice.as_deref(),
                crate_name: &krate,
                tenant: false,
            };
            if owner {
                let plan = data::scaffold_with(&root, &opts, now_secs(), data::Owner::SignedInUser)?;
                let next = "rors db migrate && rors contracts";
                return cmd_data(&root, plan, Output { dry_run, json, next }, &data::scaffold_warnings(&fields, true));
            }
            let plan = data::scaffold(&root, &opts, now_secs())?;
            let next = "rors db migrate && rors contracts (e escreva a policy em policies.rs antes de publicar)";
            return cmd_data(&root, plan, Output { dry_run, json, next }, &data::scaffold_warnings(&fields, false));
        }
        GenerateCmd::Slice { name } => generate::slice(&root, &name)?,
        GenerateCmd::Action { slice, function, method, path, name } => generate::action(
            &root,
            &generate::NewAction {
                slice: &slice,
                function: &function,
                method: &method,
                path: path.as_deref(),
                route_name: name.as_deref(),
            },
        )?,
        GenerateCmd::Controller { args } => {
            let resource = args.first().map_or("recurso", String::as_str);
            bail!(
                "no RoRs não existem controllers: cada caso de uso é uma action (uma função).\n  \
                 Para um recurso com banco e as 5 actions JSON:\n    rors generate resource {} name:string\n  \
                 Para actions avulsas:\n    rors generate slice <fatia>\n    rors generate action <fatia> <funcao> --method GET --path /{}",
                heck::ToUpperCamelCase::to_upper_camel_case(resource),
                heck::ToKebabCase::to_kebab_case(resource)
            )
        }
    };
    print_changes(Path::new(""), &changes);
    format_rust(&root, &changes, false);
    Ok(ExitCode::SUCCESS)
}

fn tool_version(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").trim().to_owned())
}

fn doctor() -> ExitCode {
    let checks: [(&str, &str, &[&str], bool); 6] = [
        ("cargo", "cargo", &["--version"], true),
        ("rustc", "rustc", &["--version"], true),
        ("rustfmt", "cargo", &["fmt", "--version"], false),
        ("clippy", "cargo", &["clippy", "--version"], false),
        ("git", "git", &["--version"], false),
        ("node (frontend, versões futuras)", "node", &["--version"], false),
    ];
    let mut failed = false;
    println!("rors {} · diagnóstico do ambiente\n", env!("CARGO_PKG_VERSION"));
    for (label, program, args, required) in checks {
        match tool_version(program, args) {
            Some(v) => println!("  ✔ {label:<34} {v}"),
            None if required => {
                failed = true;
                println!("  ✗ {label:<34} não encontrado (obrigatório)");
            }
            None => println!("  ⚠ {label:<34} não encontrado (opcional)"),
        }
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_as_the_project_name_uses_its_last_part() {
        let (name, dir) = project_name_and_dir("/tmp/projetos/loja", None).unwrap();
        assert_eq!((name.as_str(), dir), ("loja", PathBuf::from("/tmp/projetos/loja")));
        let (name, dir) = project_name_and_dir("loja", None).unwrap();
        assert_eq!((name.as_str(), dir), ("loja", PathBuf::from("loja")));
        let (name, dir) = project_name_and_dir("minha-loja", Some(PathBuf::from("/srv/x"))).unwrap();
        assert_eq!((name.as_str(), dir), ("minha-loja", PathBuf::from("/srv/x")));
        assert!(project_name_and_dir("..", None).is_err());
    }
}
