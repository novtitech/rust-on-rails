//! Composição da aplicação (`App::builder()`), boot validado e servidor HTTP.

use std::any::type_name;
use std::fmt;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use axum::Router;
use axum::http::HeaderName;
use axum::routing::get;
use rors_core::admin::{DatabaseAdmin, MigrationState};
use rors_core::config::{Config, ConfigError, ConfigLoader, LogFormat};
use rors_core::{Ctx, Services};
use serde::de::DeserializeOwned;
use toml::Value;

use crate::action::{RouteProblem, RouteTable, format_routes};
use crate::error::AppError;
use crate::middleware::apply_default_stack;

type BootHook = Box<dyn FnOnce(&Config, &mut Services) -> Result<(), BootError> + Send>;

/// Erro devolvido por um gancho de [`AppBuilder::on_boot`].
pub type BootHookError = Box<dyn std::error::Error + Send + Sync + 'static>;
type RoutesHook = Box<dyn FnOnce(Router<Ctx>) -> Router<Ctx> + Send>;
/// Serviço exigido: nome legível + verificação de presença no registro.
type Requirement = (&'static str, fn(&Services) -> bool);

/// Erro de boot: a aplicação não sobe com configuração, serviços ou rotas inválidos.
#[derive(Debug)]
#[non_exhaustive]
pub enum BootError {
    Config(ConfigError),
    MissingServices(Vec<&'static str>),
    Routes(Vec<RouteProblem>),
    InvalidHeader(String),
    /// Um gancho de [`AppBuilder::on_boot`] falhou; a mensagem traz o código do erro.
    Hook(BootHookError),
}

impl fmt::Display for BootError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BootError::Config(e) => write!(f, "{e}"),
            BootError::MissingServices(names) => {
                writeln!(f, "[RORS-CORE-002] serviços exigidos e não registrados:")?;
                for n in names {
                    writeln!(f, "  - {n} (registre com `.provide::<{n}>(...)`)")?;
                }
                Ok(())
            }
            BootError::Routes(problems) => {
                writeln!(f, "tabela de rotas inválida:")?;
                for p in problems {
                    writeln!(f, "  - {p}")?;
                }
                Ok(())
            }
            BootError::InvalidHeader(h) => write!(f, "[RORS-CFG-004] web.request_id_header inválido: `{h}`"),
            BootError::Hook(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for BootError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            BootError::Config(e) => Some(e),
            BootError::Hook(e) => e.source(),
            _ => None,
        }
    }
}

impl From<ConfigError> for BootError {
    fn from(e: ConfigError) -> Self {
        BootError::Config(e)
    }
}

/// Construtor da aplicação.
#[must_use]
pub struct AppBuilder {
    root: Option<PathBuf>,
    env: Option<String>,
    env_vars: Option<Vec<(String, String)>>,
    overrides: Vec<(String, Value)>,
    services: Services,
    required: Vec<Requirement>,
    hooks: Vec<BootHook>,
    routes: Vec<RoutesHook>,
}

impl fmt::Debug for AppBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppBuilder")
            .field("root", &self.root)
            .field("env", &self.env)
            .field("services", &self.services)
            .finish_non_exhaustive()
    }
}

fn has<T: ?Sized + Send + Sync + 'static>(s: &Services) -> bool {
    s.contains::<T>()
}

impl AppBuilder {
    fn new() -> Self {
        Self {
            root: None,
            env: None,
            env_vars: None,
            overrides: Vec::new(),
            services: Services::default(),
            required: Vec::new(),
            hooks: Vec::new(),
            routes: Vec::new(),
        }
    }

    /// Raiz do projeto (onde ficam `rors.toml` e `config/`). Se o diretório não existir
    /// (ex.: binário em produção), usa `RORS_ROOT` ou o diretório atual.
    pub fn root(mut self, root: impl Into<PathBuf>) -> Self {
        self.root = Some(root.into());
        self
    }

    pub fn env(mut self, env: impl Into<String>) -> Self {
        self.env = Some(env.into());
        self
    }

    /// Usa estas variáveis em vez das do processo (útil em testes).
    pub fn env_vars<I, K, V>(mut self, vars: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        self.env_vars = Some(vars.into_iter().map(|(k, v)| (k.into(), v.into())).collect());
        self
    }

    /// Define uma chave de configuração com precedência máxima.
    pub fn set(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.overrides.push((key.into(), value.into()));
        self
    }

    /// Registra um serviço (tipo concreto ou trait object): `provide::<dyn Gateway>(Arc::new(Stripe))`.
    /// Registrar de novo o mesmo tipo substitui a implementação anterior.
    pub fn provide<T: ?Sized + Send + Sync + 'static>(mut self, service: Arc<T>) -> Self {
        self.services.insert::<T>(service);
        self
    }

    /// Exige que o serviço `T` esteja registrado: sem ele, a aplicação não sobe.
    pub fn require<T: ?Sized + Send + Sync + 'static>(mut self) -> Self {
        self.required.push((type_name::<T>(), has::<T>));
        self
    }

    /// Lê `[settings]` como `T`, valida no boot e registra como serviço (`ctx.get::<T>()`).
    pub fn settings<T: DeserializeOwned + Send + Sync + 'static>(mut self) -> Self {
        self.hooks.push(Box::new(|config, services| {
            let value: T = config.settings()?;
            services.insert(Arc::new(value));
            Ok(())
        }));
        self.required.push((type_name::<T>(), has::<T>));
        self
    }

    /// Executa `hook` no boot, com a configuração carregada, para registrar serviços que
    /// dependem dela (ex.: `.database()`). Um erro impede a aplicação de subir.
    ///
    /// Os ganchos rodam na ordem em que foram declarados, antes da checagem de `require`.
    pub fn on_boot<F, E>(mut self, hook: F) -> Self
    where
        F: FnOnce(&Config, &mut Services) -> Result<(), E> + Send + 'static,
        E: Into<BootHookError>,
    {
        self.hooks.push(Box::new(|config, services| hook(config, services).map_err(|e| BootError::Hook(e.into()))));
        self
    }

    /// Escape hatch: rotas Axum adicionais, fora da convenção `#[action]`.
    pub fn routes(mut self, f: impl FnOnce(Router<Ctx>) -> Router<Ctx> + Send + 'static) -> Self {
        self.routes.push(Box::new(f));
        self
    }

    fn resolve_root(&self) -> PathBuf {
        if let Some(root) = &self.root
            && root.is_dir()
        {
            return root.clone();
        }
        if let Some(root) = std::env::var_os("RORS_ROOT") {
            return PathBuf::from(root);
        }
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }

    /// Carrega a configuração, valida serviços e rotas e monta o roteador.
    pub fn build(mut self) -> Result<App, BootError> {
        let mut loader = ConfigLoader::new(self.resolve_root());
        if let Some(env) = self.env.take() {
            loader = loader.env(env);
        }
        if let Some(vars) = self.env_vars.take() {
            loader = loader.env_vars(vars);
        }
        for (k, v) in self.overrides.drain(..) {
            loader = loader.set(k, v);
        }
        let config = loader.load()?;

        let mut services = std::mem::take(&mut self.services);
        for hook in self.hooks.drain(..) {
            hook(&config, &mut services)?;
        }
        let missing: Vec<_> =
            self.required.iter().filter(|(_, check)| !check(&services)).map(|(name, _)| *name).collect();
        if !missing.is_empty() {
            return Err(BootError::MissingServices(missing));
        }

        let web = config.framework().web.clone();
        let header = HeaderName::try_from(web.request_id_header.as_str())
            .map_err(|_| BootError::InvalidHeader(web.request_id_header.clone()))?;
        let table = RouteTable::collect(&[("GET", web.health_path.as_str())]).map_err(BootError::Routes)?;

        let ctx = Ctx::new(config, services);
        let mut router = table.router();
        for hook in self.routes.drain(..) {
            router = hook(router);
        }
        let router = router
            .route(&web.health_path, get(|| async { "ok" }))
            .fallback(|| async { AppError::not_found("Rota não encontrada.") })
            .with_state(ctx.clone());
        let router = apply_default_stack(router, web.timeout.as_duration(), header);

        Ok(App { ctx, router, table })
    }
}

/// Aplicação pronta para servir ou testar.
#[derive(Debug)]
pub struct App {
    ctx: Ctx,
    router: Router,
    table: RouteTable,
}

impl App {
    pub fn builder() -> AppBuilder {
        AppBuilder::new()
    }

    pub fn ctx(&self) -> &Ctx {
        &self.ctx
    }

    pub fn routes(&self) -> &RouteTable {
        &self.table
    }

    /// Roteador completo (com estado e middleware), útil para testes e embutir em outro servidor.
    pub fn router(&self) -> Router {
        self.router.clone()
    }

    /// Sobe o servidor HTTP e encerra graciosamente com Ctrl+C / SIGTERM.
    pub async fn serve(self) -> std::io::Result<()> {
        let fw = self.ctx.config().framework().clone();
        init_tracing(&fw.log.level, fw.log.format);
        let listener = tokio::net::TcpListener::bind((fw.server.host.as_str(), fw.server.port)).await?;
        let addr = listener.local_addr()?;
        println!(
            "  RoRs {} · {} · {}\n  ▸ app     http://{addr}\n  ▸ rotas   {} actions · health em {}",
            env!("CARGO_PKG_VERSION"),
            fw.app.name,
            self.ctx.env(),
            self.table.actions().len(),
            fw.web.health_path,
        );
        tracing::info!(%addr, env = self.ctx.env(), "servidor iniciado");
        axum::serve(listener, self.router).with_graceful_shutdown(shutdown_signal()).await?;
        tracing::info!("servidor encerrado");
        Ok(())
    }
}

/// Inicializa os logs (idempotente).
pub fn init_tracing(level: &str, format: LogFormat) {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_new(level).unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    let _ = match format {
        LogFormat::Json => builder.json().try_init(),
        LogFormat::Pretty => builder.compact().try_init(),
    };
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}

// ---------------------------------------------------------------------------------------------
// Linha de comando do binário da aplicação
// ---------------------------------------------------------------------------------------------

const HELP: &str = "\
Uso: <app> [comando] [opções]

Comandos:
  serve                     sobe o servidor HTTP (padrão)
  routes [--json]           lista as rotas
  config show [chave] [--origin] [--json]
                            mostra a configuração efetiva e de onde veio cada valor
  config explain <chave>    documentação de uma chave
  config check              valida configuração, serviços, rotas e a conexão com o banco
  db migrate                aplica as migrations pendentes
  db rollback [--steps N]   desfaz as N últimas migrations (padrão: 1)
  db status [--json]        estado de cada migration
  help                      esta ajuda

Opções globais:
  --env <nome>              ambiente (padrão: RORS_ENV ou development)
  --port <n>                sobrescreve server.port
  --host <endereço>         sobrescreve server.host
";

struct Cli {
    positional: Vec<String>,
    json: bool,
    origin: bool,
    steps: Option<u32>,
}

fn parse_cli(mut builder: AppBuilder, args: Vec<String>) -> Result<(AppBuilder, Cli), String> {
    let mut positional = Vec::new();
    let (mut json, mut origin, mut steps) = (false, false, None);
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--origin" => origin = true,
            "--steps" => {
                let n: u32 = it
                    .next()
                    .ok_or("--steps exige um valor")?
                    .parse()
                    .ok()
                    .filter(|n| *n >= 1)
                    .ok_or("--steps precisa ser um número inteiro maior que zero")?;
                steps = Some(n);
            }
            "--env" => builder = builder.env(it.next().ok_or("--env exige um valor")?),
            "--port" => {
                let port: i64 =
                    it.next().ok_or("--port exige um valor")?.parse().map_err(|_| "--port precisa ser um número")?;
                builder = builder.set("server.port", port);
            }
            "--host" => builder = builder.set("server.host", it.next().ok_or("--host exige um valor")?),
            "-h" | "--help" => positional.push("help".into()),
            other if other.starts_with("--") => return Err(format!("opção desconhecida `{other}`")),
            other => positional.push(other.to_owned()),
        }
    }
    Ok((builder, Cli { positional, json, origin, steps }))
}

/// Valor de configuração pronto para exibir, com segredos mascarados.
fn render_value(key: &str, v: &Value) -> String {
    match Config::display_value(key, v) {
        Value::String(s) => format!("\"{s}\""),
        other => other.to_string(),
    }
}

/// `db migrate | rollback | status`, pela porta [`DatabaseAdmin`] registrada por `.database()`.
async fn run_db(app: &App, action: &str, cli: &Cli) -> ExitCode {
    let Some(admin) = app.ctx().try_get::<dyn DatabaseAdmin>() else {
        eprintln!(
            "✗ [RORS-DB-010] esta aplicação não usa banco de dados. Ative a feature `sqlite` ou `postgres` do \
             crate `rors`, chame `.database()` em `App::builder()` e defina `RORS__DATABASE__URL`"
        );
        return ExitCode::FAILURE;
    };
    let (result, verb) = match action {
        "migrate" => (admin.migrate().await, "aplicada"),
        "rollback" => (admin.rollback(cli.steps.unwrap_or(1)).await, "desfeita"),
        "status" => (admin.status().await, ""),
        other => {
            eprintln!(
                "subcomando desconhecido `db {other}`; use `db migrate`, `db rollback` ou `db status`

{HELP}"
            );
            return ExitCode::from(2);
        }
    };
    let migrations = match result {
        Ok(list) => list,
        Err(e) => {
            eprintln!("✗ {e}");
            return ExitCode::FAILURE;
        }
    };

    if cli.json {
        let report = serde_json::json!({ "command": action, "database": admin.describe(), "migrations": migrations });
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
        return ExitCode::SUCCESS;
    }
    println!("  banco: {}", admin.describe());
    match action {
        "status" if migrations.is_empty() => println!("  nenhuma migration declarada"),
        "status" => {
            for m in &migrations {
                let mark = match m.state {
                    MigrationState::Applied => "✔",
                    MigrationState::Pending => "·",
                    MigrationState::MissingFromCode => "⚠",
                    _ => "?",
                };
                let at = m.applied_at.as_deref().map(|a| format!("  ({a})")).unwrap_or_default();
                println!("  {mark} {}_{:<40} {}{at}", m.version, m.name, m.state);
            }
        }
        "migrate" if migrations.is_empty() => println!("✔ nenhuma migration pendente"),
        "rollback" if migrations.is_empty() => println!("✔ nenhuma migration aplicada para desfazer"),
        _ => {
            for m in &migrations {
                println!("  ▸ {verb} {}_{}", m.version, m.name);
            }
            println!("✔ {} migration(s) {verb}(s)", migrations.len());
        }
    }
    ExitCode::SUCCESS
}

/// Ponto de entrada do binário da aplicação: interpreta a linha de comando e executa.
pub async fn run(builder: AppBuilder) -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (builder, cli) = match parse_cli(builder, args) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("erro: {e}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    let words: Vec<&str> = cli.positional.iter().map(String::as_str).collect();

    if matches!(words.as_slice(), ["help"]) {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if let ["config", "explain", key] = words.as_slice() {
        return match Config::explain(key) {
            Some(doc) => {
                let default = Config::defaults().get(key).map(|v| render_value(key, v)).unwrap_or_default();
                println!(
                    "{}\n  {}\n  Tipo: {} · Padrão: {} · Recarregável: {} · Sensível: {} · Desde: {}",
                    doc.key,
                    doc.description,
                    doc.kind,
                    default,
                    if doc.reloadable { "sim" } else { "não" },
                    if doc.sensitive { "sim (valor mascarado na saída)" } else { "não" },
                    doc.since
                );
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("chave sem documentação ou desconhecida: `{key}`");
                ExitCode::FAILURE
            }
        };
    }

    let app = match builder.build() {
        Ok(app) => app,
        Err(e) => {
            eprintln!("✗ a aplicação não pôde iniciar\n{e}");
            return ExitCode::FAILURE;
        }
    };

    match words.as_slice() {
        [] | ["serve"] => match app.serve().await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("✗ erro no servidor: {e}");
                ExitCode::FAILURE
            }
        },
        ["routes"] => {
            let infos = app.routes().infos();
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&infos).unwrap_or_default());
            } else {
                print!("{}", format_routes(&infos));
            }
            ExitCode::SUCCESS
        }
        ["config", "check"] => {
            let cfg = app.ctx().config();
            println!("✔ configuração, serviços e rotas válidos (ambiente: {})", cfg.env());
            let reserved = cfg.reserved_sections();
            if !reserved.is_empty() {
                println!("  ⚠ seções aceitas, mas ainda não interpretadas por esta versão: {}", reserved.join(", "));
            }
            if let Some(admin) = app.ctx().try_get::<dyn DatabaseAdmin>() {
                match admin.check().await {
                    Ok(()) => println!("✔ banco acessível ({})", admin.describe()),
                    Err(e) => {
                        eprintln!(
                            "✗ banco inacessível ({})
{e}",
                            admin.describe()
                        );
                        return ExitCode::FAILURE;
                    }
                }
            }
            ExitCode::SUCCESS
        }
        ["db", action] => run_db(&app, action, &cli).await,
        ["config", "show", rest @ ..] => {
            let cfg = app.ctx().config();
            match rest {
                [] => {
                    let entries = cfg.entries();
                    if cli.json {
                        let json: Vec<_> = entries
                            .iter()
                            .map(|e| {
                                serde_json::json!({
                                    "key": e.key,
                                    "value": Config::display_value(&e.key, &e.value).to_string(),
                                    "source": e.source.to_string(),
                                })
                            })
                            .collect();
                        println!("{}", serde_json::to_string_pretty(&json).unwrap_or_default());
                    } else {
                        let w = entries.iter().map(|e| e.key.len()).max().unwrap_or(0);
                        for e in entries {
                            println!("{:<w$} = {:<24} # {}", e.key, render_value(&e.key, &e.value), e.source);
                        }
                    }
                    ExitCode::SUCCESS
                }
                [key] => match cfg.get(key) {
                    Some(value) => {
                        println!("{key} = {}", render_value(key, value));
                        if cli.origin {
                            let layers = cfg.origins(key);
                            for (i, layer) in layers.iter().enumerate() {
                                let last = i + 1 == layers.len();
                                println!(
                                    "  {} {} → {}{}",
                                    if last { "└─" } else { "├─" },
                                    layer.source,
                                    render_value(key, &layer.value),
                                    if last { "   ← efetivo" } else { "" }
                                );
                            }
                        }
                        ExitCode::SUCCESS
                    }
                    None => {
                        eprintln!("chave não encontrada: `{key}`");
                        ExitCode::FAILURE
                    }
                },
                _ => {
                    eprintln!("uso: config show [chave] [--origin]");
                    ExitCode::from(2)
                }
            }
        }
        other => {
            eprintln!("comando desconhecido: `{}`\n\n{HELP}", other.join(" "));
            ExitCode::from(2)
        }
    }
}
