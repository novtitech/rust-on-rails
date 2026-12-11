//! Binário `rors-proxy`: `run`, `check`, `status`, `switch` (ADR 0038) e `unit` (ADR 0040).

#[cfg(unix)]
mod cli {
    use std::path::PathBuf;
    use std::process::ExitCode;
    use std::time::Duration;

    use clap::{Parser, Subcommand};
    use rors_core::HumanDuration;
    use rors_proxy::config::{DEFAULT_CONFIG, DEFAULT_CONTROL};
    use rors_proxy::control::{self, ControlRequest, ControlResponse};
    use rors_proxy::{Proxy, ProxyConfig};

    /// Proxy reverso do Rust on Rails: roteia por host e troca o upstream depois do /ready.
    #[derive(Debug, Parser)]
    #[command(name = "rors-proxy", version)]
    struct Cli {
        #[command(subcommand)]
        cmd: Cmd,
    }

    #[derive(Debug, Subcommand)]
    enum Cmd {
        /// Sobe o proxy e atende até SIGTERM ou Ctrl+C.
        Run {
            #[arg(long, default_value = DEFAULT_CONFIG)]
            config: PathBuf,
        },
        /// Confere o proxy.toml sem subir nada.
        Check {
            #[arg(long, default_value = DEFAULT_CONFIG)]
            config: PathBuf,
        },
        /// Mostra os apps, o upstream ativo e as requisições em andamento.
        Status {
            #[arg(long, default_value = DEFAULT_CONTROL)]
            socket: PathBuf,
            #[arg(long)]
            json: bool,
        },
        /// Imprime a unidade systemd do proxy, com hardening.
        Unit {
            /// Caminho do binário no servidor.
            #[arg(long, default_value = rors_proxy::unit::DEFAULT_BINARY)]
            binary: PathBuf,
            #[arg(long, default_value = DEFAULT_CONFIG)]
            config: PathBuf,
        },
        /// Troca o upstream de um app quando o /ready do novo responder 200.
        Switch {
            /// Nome do app no proxy.toml.
            app: String,
            /// Novo upstream (`127.0.0.1:3001`).
            upstream: String,
            #[arg(long, default_value = DEFAULT_CONTROL)]
            socket: PathBuf,
            /// Espera pelo /ready do novo upstream (até 10 min).
            #[arg(long, default_value = "60s")]
            timeout: HumanDuration,
            #[arg(long)]
            json: bool,
        },
    }

    pub(crate) fn main() -> ExitCode {
        let cli = Cli::parse();
        let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
            Ok(rt) => rt,
            Err(e) => {
                eprintln!("✗ não foi possível iniciar o runtime: {e}");
                return ExitCode::FAILURE;
            }
        };
        runtime.block_on(async move {
            match cli.cmd {
                Cmd::Run { config } => run(&config).await,
                Cmd::Check { config } => check(&config),
                Cmd::Unit { binary, config } => match rors_proxy::unit::systemd_unit(&binary, &config) {
                    Ok(unit) => {
                        print!("{unit}");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("✗ {e}");
                        ExitCode::FAILURE
                    }
                },
                Cmd::Status { socket, json } => {
                    let reply = control::request(&socket, &ControlRequest::Status, Duration::from_secs(10)).await;
                    report(reply, json, |r| {
                        println!(
                            "{:<20} {:<22} {:>9} {:>10} {:>7}  HOSTS",
                            "APP", "UPSTREAM", "ANDAMENTO", "ATENDIDAS", "TÚNEIS"
                        );
                        for a in &r.apps {
                            println!(
                                "{:<20} {:<22} {:>9} {:>10} {:>7}  {}",
                                a.name,
                                a.upstream.to_string(),
                                a.in_flight,
                                a.requests,
                                a.tunnels,
                                a.hosts.join(", ")
                            );
                        }
                    })
                }
                Cmd::Switch { app, upstream, socket, timeout, json } => {
                    let wait = timeout.as_duration();
                    let timeout_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
                    let request = ControlRequest::Switch { app: app.clone(), upstream, timeout_ms: Some(timeout_ms) };
                    // O proxy espera o /ready; o cliente espera um pouco mais que ele.
                    let reply = control::request(&socket, &request, wait + Duration::from_secs(10)).await;
                    report(reply, json, |r| {
                        let previous = r.previous.map(|p| p.to_string()).unwrap_or_default();
                        let new = r.upstream.map(|p| p.to_string()).unwrap_or_default();
                        println!("✔ {app}: {previous} → {new}");
                    })
                }
            }
        })
    }

    fn report(
        reply: Result<ControlResponse, control::ClientError>,
        json: bool,
        human: impl FnOnce(&ControlResponse),
    ) -> ExitCode {
        match reply {
            Ok(r) if json => {
                println!("{}", serde_json::to_string_pretty(&r).unwrap_or_default());
                if r.ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
            }
            Ok(r) if r.ok => {
                human(&r);
                ExitCode::SUCCESS
            }
            Ok(r) => {
                eprintln!("✗ [{}] {}", r.code.unwrap_or_default(), r.error.unwrap_or_default());
                ExitCode::FAILURE
            }
            Err(e) => {
                eprintln!("✗ {e}");
                ExitCode::FAILURE
            }
        }
    }

    fn check(path: &std::path::Path) -> ExitCode {
        match ProxyConfig::load(path).map_err(|e| e.to_string()).and_then(|cfg| {
            rors_proxy::check_tls(&cfg).map_err(|e| e.to_string())?;
            Ok(cfg)
        }) {
            Ok(cfg) => {
                let https = cfg.https.map(|a| format!(", HTTPS em {a}")).unwrap_or_default();
                println!("✔ {} válido: {} app(s), HTTP em {}{https}", path.display(), cfg.apps.len(), cfg.http);
                for app in &cfg.apps {
                    println!("  {} → {} ({})", app.name, app.upstream, app.hosts.join(", "));
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("✗ {e}");
                ExitCode::FAILURE
            }
        }
    }

    async fn run(path: &std::path::Path) -> ExitCode {
        let filter = tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
        tracing_subscriber::fmt().with_env_filter(filter).init();
        // Antes de tudo: sem tratador, o SIGHUP de um `systemctl reload` encerraria o proxy, e o
        // systemd não reinicia uma saída por SIGHUP (ADR 0063).
        let hangup = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()) {
            Ok(signal) => Some(signal),
            Err(error) => {
                tracing::warn!(%error, "sem o tratador de SIGHUP: a recarga dos certificados exige reiniciar o proxy");
                None
            }
        };
        // Também antes do "iniciado": um `systemctl stop` logo depois da partida precisa do
        // encerramento gracioso, não da ação padrão do sinal (que sai com falha).
        let stop = StopSignals::install();
        let config = match ProxyConfig::load(path) {
            Ok(cfg) => cfg,
            Err(e) => {
                eprintln!("✗ {e}");
                return ExitCode::FAILURE;
            }
        };
        let proxy = match Proxy::bind(&config).await {
            Ok(proxy) => proxy,
            Err(e) => {
                eprintln!("✗ {e}");
                return ExitCode::FAILURE;
            }
        };
        let addr = proxy.http_addr().map(|a| a.to_string()).unwrap_or_default();
        tracing::info!(%addr, control = %config.server.control.display(), apps = config.apps.len(), "rors-proxy iniciado");
        if let Some(hangup) = hangup {
            tokio::spawn(reload_on_sighup(hangup, proxy.cert_reloader()));
        }
        proxy.run(stop.wait()).await;
        tracing::info!("rors-proxy encerrado");
        ExitCode::SUCCESS
    }

    /// `SIGHUP` (`systemctl reload rors-proxy`) recarrega os certificados dos mesmos arquivos.
    /// Um erro mantém os certificados em uso e aparece no log. Sem HTTPS, não há o que recarregar.
    async fn reload_on_sighup(mut hangup: tokio::signal::unix::Signal, reloader: Option<rors_proxy::CertReloader>) {
        while hangup.recv().await.is_some() {
            match &reloader {
                Some(reloader) => match reloader.reload() {
                    Ok(()) => tracing::info!("certificados recarregados"),
                    Err(error) => tracing::error!(%error, "recarga recusada; os certificados em uso continuam"),
                },
                None => tracing::info!("SIGHUP recebido: sem `server.https`, não há certificados a recarregar"),
            }
        }
    }

    /// `SIGTERM` e `SIGINT`, registrados na partida.
    struct StopSignals {
        term: Option<tokio::signal::unix::Signal>,
        interrupt: Option<tokio::signal::unix::Signal>,
    }

    impl StopSignals {
        fn install() -> Self {
            let install = |kind| match tokio::signal::unix::signal(kind) {
                Ok(signal) => Some(signal),
                Err(error) => {
                    tracing::warn!(%error, "sem um tratador de sinal de parada: o sinal encerra o proxy sem esperar");
                    None
                }
            };
            Self {
                term: install(tokio::signal::unix::SignalKind::terminate()),
                interrupt: install(tokio::signal::unix::SignalKind::interrupt()),
            }
        }

        /// Termina no primeiro dos dois sinais (sem um deles, só o outro vale).
        async fn wait(self) {
            async fn recv(signal: Option<tokio::signal::unix::Signal>) {
                match signal {
                    Some(mut s) => {
                        s.recv().await;
                    }
                    None => std::future::pending::<()>().await,
                }
            }
            tokio::select! {
                () = recv(self.term) => {},
                () = recv(self.interrupt) => {},
            }
        }
    }
}

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    cli::main()
}

#[cfg(not(unix))]
fn main() -> std::process::ExitCode {
    eprintln!("✗ o rors-proxy roda em Linux (socket de controle Unix); veja docs/11-deploy.md");
    std::process::ExitCode::FAILURE
}
