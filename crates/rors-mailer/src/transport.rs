//! O serviço [`Mailer`] e os transportes: arquivo, memória e SMTP.

use std::fmt;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport as _, Tokio1Executor};
use rors_core::Config;
use rors_core::config::MailerSection;

use crate::message::mailbox;
use crate::{Mail, MailError};

/// Quantos e-mails a entrega em memória guarda (os mais antigos saem).
const MEMORY_LIMIT: usize = 1000;

enum Transport {
    File(PathBuf),
    Memory(Mutex<Vec<Mail>>),
    Smtp(AsyncSmtpTransport<Tokio1Executor>),
}

/// Entrega e-mails pelo transporte de `mailer.delivery`. Registrado por `.mailer()`; use
/// `ctx.mailer()`.
pub struct Mailer {
    from: Mailbox,
    from_raw: String,
    transport: Transport,
}

impl fmt::Debug for Mailer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let transport = match &self.transport {
            Transport::File(dir) => format!("file({})", dir.display()),
            Transport::Memory(_) => "memory".into(),
            Transport::Smtp(_) => "smtp".into(),
        };
        f.debug_struct("Mailer").field("transport", &transport).finish_non_exhaustive()
    }
}

/// `mailer.file_dir` relativa à raiz, sem sair dela.
fn confined(dir: &str) -> Result<&std::path::Path, MailError> {
    use std::path::Component;
    let path = std::path::Path::new(dir);
    let inside =
        !dir.trim().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if inside {
        Ok(path)
    } else {
        Err(MailError::Config(format!(
            "`mailer.file_dir = \"{dir}\"` precisa ser uma pasta relativa à raiz do projeto, sem `..`"
        )))
    }
}

fn relaxed(env: &str) -> bool {
    matches!(env, "development" | "test")
}

impl Mailer {
    /// Monta o mailer de `[mailer]`.
    ///
    /// # Errors
    ///
    /// `RORS-MAIL-001`: remetente ausente ou inválido, `delivery` desconhecida, entrega local
    /// fora de `development`/`test`, SMTP sem servidor ou sem TLS fora de `development`/`test`.
    pub fn from_config(config: &Config) -> Result<Self, MailError> {
        let section = &config.framework().mailer;
        let env = config.env();
        let invalid = |msg: String| MailError::Config(msg);
        if section.from.trim().is_empty() {
            return Err(invalid(
                "defina o remetente em `mailer.from` (ex.: `\"Loja <nao-responda@loja.com>\"`)".into(),
            ));
        }
        let from = mailbox(&section.from).map_err(|e| invalid(format!("`mailer.from`: {e}")))?;
        let delivery = match section.delivery.as_str() {
            "auto" if env == "development" => "file",
            "auto" if env == "test" => "memory",
            "auto" => {
                return Err(invalid(format!(
                    "`mailer.delivery = \"auto\"` não entrega e-mails no ambiente `{env}`; configure `delivery = \"smtp\"` e `[mailer.smtp]`"
                )));
            }
            other => other,
        };
        let transport = match delivery {
            "file" | "memory" if !relaxed(env) => {
                return Err(invalid(format!(
                    "`mailer.delivery = \"{delivery}\"` só vale em `development` e `test`; no ambiente `{env}`, use `smtp`"
                )));
            }
            "file" => Transport::File(config.root().join(confined(&section.file_dir)?)),
            "memory" => Transport::Memory(Mutex::new(Vec::new())),
            "smtp" => Transport::Smtp(smtp(section, env)?),
            other => {
                return Err(invalid(format!(
                    "`mailer.delivery = \"{other}\"` desconhecida; use `auto`, `file`, `memory` ou `smtp`"
                )));
            }
        };
        Ok(Self { from, from_raw: section.from.trim().to_owned(), transport })
    }

    /// Entrega agora. Em actions, prefira [`Mail::deliver_later`]: a requisição não espera o
    /// SMTP e o envio é refeito se falhar.
    ///
    /// # Errors
    ///
    /// `RORS-MAIL-002` (mensagem inválida) ou `RORS-MAIL-003` (o transporte falhou).
    pub async fn deliver(&self, mail: &Mail) -> Result<(), MailError> {
        let message = mail.to_message(&self.from)?;
        match &self.transport {
            Transport::Memory(sent) => {
                let mut sent =
                    sent.lock().map_err(|_| MailError::Delivery("caixa de saída em memória corrompida".into()))?;
                if sent.len() >= MEMORY_LIMIT {
                    sent.remove(0);
                }
                sent.push(mail.clone().with_default_from(&self.from_raw));
            }
            Transport::File(dir) => {
                tokio::fs::create_dir_all(dir)
                    .await
                    .map_err(|e| MailError::Delivery(format!("não foi possível criar {}: {e}", dir.display())))?;
                let name = format!("{}.eml", uuid::Uuid::now_v7().simple());
                let path = dir.join(name);
                tokio::fs::write(&path, message.formatted())
                    .await
                    .map_err(|e| MailError::Delivery(format!("não foi possível gravar {}: {e}", path.display())))?;
                tracing::info!(path = %path.display(), "e-mail gravado em arquivo (mailer.delivery = file)");
            }
            Transport::Smtp(smtp) => {
                smtp.send(message).await.map_err(|e| delivery_error(&e))?;
            }
        }
        // Endereços são dados pessoais: o log leva só a contagem.
        tracing::debug!(recipients = mail.to().len(), "e-mail entregue");
        Ok(())
    }

    /// Os e-mails entregues em memória (`delivery = "memory"`, o padrão em `test`), do mais
    /// antigo ao mais novo, com o remetente efetivo. Vazio nos outros transportes.
    pub fn deliveries(&self) -> Vec<Mail> {
        match &self.transport {
            Transport::Memory(sent) => sent.lock().map(|s| s.clone()).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Esvazia a caixa de saída em memória.
    pub fn clear_deliveries(&self) {
        if let Transport::Memory(sent) = &self.transport
            && let Ok(mut sent) = sent.lock()
        {
            sent.clear();
        }
    }
}

/// Erro de entrega sem o texto do servidor: a resposta SMTP costuma repetir o endereço do
/// destinatário (`550 5.1.1 <ana@…>: User unknown`), e este erro vai para o log e para a tabela
/// de jobs. Fica o tipo da falha e o código.
fn delivery_error(e: &lettre::transport::smtp::Error) -> MailError {
    let kind = if e.is_permanent() {
        "o servidor SMTP recusou de forma permanente"
    } else if e.is_transient() {
        "o servidor SMTP recusou por enquanto"
    } else if e.is_timeout() {
        "prazo `mailer.smtp.timeout` estourado"
    } else if e.is_tls() {
        "falha de TLS (certificado ou negociação)"
    } else if e.is_client() {
        // Mensagens do próprio `lettre` (ex.: o servidor não oferece STARTTLS), sem dados.
        return MailError::Delivery(e.to_string());
    } else {
        "falha de conexão ou de protocolo"
    };
    MailError::Delivery(match e.status() {
        Some(code) => format!("{kind} (código {code})"),
        None => kind.to_owned(),
    })
}

fn smtp(section: &MailerSection, env: &str) -> Result<AsyncSmtpTransport<Tokio1Executor>, MailError> {
    let smtp = &section.smtp;
    let invalid = |msg: String| MailError::Config(msg);
    if smtp.host.trim().is_empty() {
        return Err(invalid("`mailer.delivery = \"smtp\"` sem servidor: defina `mailer.smtp.host`".into()));
    }
    let timeout = smtp.timeout.as_duration();
    if timeout.is_zero() || timeout > Duration::from_secs(300) {
        return Err(invalid("`mailer.smtp.timeout` precisa estar entre `1s` e `5m`".into()));
    }
    let builder = match smtp.tls.as_str() {
        "starttls" => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&smtp.host),
        "tls" => AsyncSmtpTransport::<Tokio1Executor>::relay(&smtp.host),
        "none" if relaxed(env) => Ok(AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&smtp.host)),
        "none" => {
            return Err(invalid(format!(
                "`mailer.smtp.tls = \"none\"` envia senha e e-mails sem criptografia; só é aceito em `development` e `test` (ambiente `{env}`)"
            )));
        }
        other => return Err(invalid(format!("`mailer.smtp.tls = \"{other}\"` desconhecido; use `starttls`, `tls` ou `none`"))),
    }
    .map_err(|e| invalid(format!("`mailer.smtp.host`: {e}")))?;
    let mut builder = builder.port(smtp.port).timeout(Some(timeout));
    if !smtp.username.is_empty() {
        builder = builder.credentials(Credentials::new(smtp.username.clone(), smtp.password.clone()));
    } else if !smtp.password.is_empty() {
        return Err(invalid("`mailer.smtp.password` sem `mailer.smtp.username`".into()));
    }
    Ok(builder.build())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rors_core::ConfigLoader;
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

    fn config(env: &str, root: &std::path::Path, keys: &[(&str, &str)]) -> Config {
        let mut loader = ConfigLoader::new(root)
            .env(env)
            .env_vars(Vec::<(String, String)>::new())
            .set("mailer.from", "Loja <loja@exemplo.com>");
        for (k, v) in keys {
            loader = loader.set(*k, *v);
        }
        loader.load().unwrap()
    }

    fn boot_err(env: &str, keys: &[(&str, &str)]) -> String {
        let dir = tempfile::tempdir().unwrap();
        Mailer::from_config(&config(env, dir.path(), keys)).unwrap_err().to_string()
    }

    fn mail() -> Mail {
        Mail::new("ana@exemplo.com", "Bem-vinda").with_text("Olá, Ana")
    }

    #[test]
    fn auto_delivery_is_local_in_development_and_test_and_refused_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            format!("{:?}", Mailer::from_config(&config("development", dir.path(), &[])).unwrap()).contains("file(")
        );
        assert!(format!("{:?}", Mailer::from_config(&config("test", dir.path(), &[])).unwrap()).contains("memory"));
        let e = boot_err("production", &[]);
        assert!(e.contains("RORS-MAIL-001") && e.contains("delivery = \"smtp\""), "{e}");
        assert!(boot_err("production", &[("mailer.delivery", "file")]).contains("só vale em `development` e `test`"));
        assert!(boot_err("staging", &[("mailer.delivery", "memory")]).contains("só vale"));
    }

    #[test]
    fn smtp_requires_a_host_and_tls_outside_development() {
        assert!(boot_err("production", &[("mailer.delivery", "smtp")]).contains("mailer.smtp.host"));
        let e = boot_err(
            "production",
            &[("mailer.delivery", "smtp"), ("mailer.smtp.host", "smtp.exemplo.com"), ("mailer.smtp.tls", "none")],
        );
        assert!(e.contains("sem criptografia"), "{e}");
        assert!(
            boot_err("test", &[("mailer.delivery", "smtp"), ("mailer.smtp.host", "h"), ("mailer.smtp.tls", "ssl")])
                .contains("desconhecido")
        );
        assert!(
            boot_err("test", &[("mailer.delivery", "smtp"), ("mailer.smtp.host", "h"), ("mailer.smtp.password", "x")])
                .contains("username")
        );
        let dir = tempfile::tempdir().unwrap();
        let keys = [("mailer.delivery", "smtp"), ("mailer.smtp.host", "smtp.exemplo.com")];
        Mailer::from_config(&config("production", dir.path(), &keys)).expect("starttls com host basta");
    }

    #[test]
    fn the_sender_is_required_and_validated() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = ConfigLoader::new(dir.path()).env("test").env_vars(Vec::<(String, String)>::new()).load().unwrap();
        assert!(Mailer::from_config(&cfg).unwrap_err().to_string().contains("mailer.from"));
        assert!(boot_err("test", &[("mailer.from", "loja\r\nBcc: x@y.com")]).contains("`mailer.from`"));
        assert!(boot_err("test", &[("mailer.delivery", "pombo")]).contains("desconhecida"));
    }

    #[tokio::test]
    async fn memory_delivery_keeps_the_mail_with_the_effective_sender() {
        let dir = tempfile::tempdir().unwrap();
        let mailer = Mailer::from_config(&config("test", dir.path(), &[])).unwrap();
        mailer.deliver(&mail()).await.unwrap();
        let sent = mailer.deliveries();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].from(), Some("Loja <loja@exemplo.com>"));
        assert_eq!(sent[0].subject(), "Bem-vinda");
        assert!(
            mailer
                .deliver(&Mail::new("x", "y").with_text("z"))
                .await
                .unwrap_err()
                .to_string()
                .contains("RORS-MAIL-002")
        );
        assert_eq!(mailer.deliveries().len(), 1, "inválido não entra na caixa");
        mailer.clear_deliveries();
        assert!(mailer.deliveries().is_empty());
    }

    #[tokio::test]
    async fn file_delivery_writes_an_eml_under_the_project_root() {
        let dir = tempfile::tempdir().unwrap();
        let mailer =
            Mailer::from_config(&config("development", dir.path(), &[("mailer.file_dir", "tmp/caixa")])).unwrap();
        mailer.deliver(&mail()).await.unwrap();
        let files: Vec<_> =
            std::fs::read_dir(dir.path().join("tmp/caixa")).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].extension().and_then(|e| e.to_str()), Some("eml"));
        let raw = std::fs::read_to_string(&files[0]).unwrap();
        assert!(raw.contains("To: ana@exemplo.com") && raw.contains("Subject: Bem-vinda"), "{raw}");
        assert!(mailer.deliveries().is_empty());
    }

    /// Servidor SMTP mínimo: responde aos comandos e devolve tudo o que recebeu.
    async fn fake_smtp(auth: bool) -> (u16, tokio::task::JoinHandle<String>) {
        fake_smtp_with(auth, b"250 OK\r\n").await
    }

    /// Como [`fake_smtp`], com a resposta dada ao `RCPT TO`.
    async fn fake_smtp_with(auth: bool, rcpt_reply: &'static [u8]) -> (u16, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let (read, mut write) = socket.into_split();
            let mut lines = BufReader::new(read).lines();
            let mut log = String::new();
            write.write_all(b"220 fake ESMTP\r\n").await.unwrap();
            let mut in_data = false;
            while let Some(line) = lines.next_line().await.unwrap() {
                log.push_str(&line);
                log.push('\n');
                if in_data {
                    if line == "." {
                        in_data = false;
                        write.write_all(b"250 OK\r\n").await.unwrap();
                    }
                    continue;
                }
                let upper = line.to_ascii_uppercase();
                let reply: &[u8] = if upper.starts_with("EHLO") {
                    if auth { b"250-fake\r\n250 AUTH PLAIN LOGIN\r\n" } else { b"250 fake\r\n" }
                } else if upper.starts_with("AUTH") {
                    b"235 OK\r\n"
                } else if upper.starts_with("RCPT") {
                    rcpt_reply
                } else if upper.starts_with("DATA") {
                    in_data = true;
                    b"354 vai\r\n"
                } else if upper.starts_with("QUIT") {
                    write.write_all(b"221 tchau\r\n").await.unwrap();
                    break;
                } else {
                    b"250 OK\r\n"
                };
                write.write_all(reply).await.unwrap();
            }
            log
        });
        (port, server)
    }

    #[tokio::test]
    async fn smtp_delivery_speaks_to_the_server() {
        let (port, server) = fake_smtp(true).await;
        let dir = tempfile::tempdir().unwrap();
        let port = port.to_string();
        let keys = [
            ("mailer.delivery", "smtp"),
            ("mailer.smtp.host", "127.0.0.1"),
            ("mailer.smtp.tls", "none"),
            ("mailer.smtp.username", "loja"),
            ("mailer.smtp.password", "s3nh4"),
        ];
        let cfg = ConfigLoader::new(dir.path())
            .env("test")
            .env_vars(Vec::<(String, String)>::new())
            .set("mailer.from", "Loja <loja@exemplo.com>")
            .set("mailer.smtp.port", port.parse::<i64>().unwrap());
        let cfg = keys.iter().fold(cfg, |c, (k, v)| c.set(*k, *v)).load().unwrap();
        let mailer = Mailer::from_config(&cfg).unwrap();
        mailer.deliver(&mail()).await.unwrap();
        drop(mailer);
        let log = tokio::time::timeout(Duration::from_secs(5), server).await.unwrap().unwrap();
        assert!(log.contains("MAIL FROM:<loja@exemplo.com>"), "{log}");
        assert!(log.contains("RCPT TO:<ana@exemplo.com>"), "{log}");
        assert!(log.contains("AUTH"), "{log}");
        assert!(log.contains("Subject: Bem-vinda"), "{log}");
    }

    #[tokio::test]
    async fn smtp_failures_are_delivery_errors() {
        let dir = tempfile::tempdir().unwrap();
        // Porta fechada: a conexão é recusada.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = i64::from(listener.local_addr().unwrap().port());
        drop(listener);
        let cfg = ConfigLoader::new(dir.path())
            .env("test")
            .env_vars(Vec::<(String, String)>::new())
            .set("mailer.from", "loja@exemplo.com")
            .set("mailer.delivery", "smtp")
            .set("mailer.smtp.host", "127.0.0.1")
            .set("mailer.smtp.tls", "none")
            .set("mailer.smtp.timeout", "2s")
            .set("mailer.smtp.port", port)
            .load()
            .unwrap();
        let err = Mailer::from_config(&cfg).unwrap().deliver(&mail()).await.unwrap_err().to_string();
        assert!(err.contains("RORS-MAIL-003"), "{err}");
    }

    fn smtp_config(dir: &std::path::Path, port: u16, tls: &str) -> Config {
        ConfigLoader::new(dir)
            .env("test")
            .env_vars(Vec::<(String, String)>::new())
            .set("mailer.from", "loja@exemplo.com")
            .set("mailer.delivery", "smtp")
            .set("mailer.smtp.host", "127.0.0.1")
            .set("mailer.smtp.tls", tls)
            .set("mailer.smtp.username", "loja")
            .set("mailer.smtp.password", "s3nh4")
            .set("mailer.smtp.timeout", "5s")
            .set("mailer.smtp.port", i64::from(port))
            .load()
            .unwrap()
    }

    #[tokio::test]
    async fn starttls_is_required_before_any_credential_or_address_goes_out() {
        // O servidor não oferece STARTTLS: a entrega falha antes do AUTH e do MAIL FROM.
        let (port, server) = fake_smtp(true).await;
        let dir = tempfile::tempdir().unwrap();
        let err = Mailer::from_config(&smtp_config(dir.path(), port, "starttls")).unwrap().deliver(&mail()).await;
        let err = err.unwrap_err().to_string();
        assert!(err.contains("RORS-MAIL-003") && err.contains("STARTTLS"), "{err}");
        let log = tokio::time::timeout(Duration::from_secs(5), server).await.unwrap().unwrap();
        assert!(!log.contains("AUTH") && !log.contains("MAIL FROM"), "{log}");
    }

    #[tokio::test]
    async fn server_replies_with_addresses_stay_out_of_the_error() {
        let reply = b"550 5.1.1 <ana@exemplo.com>: Recipient address rejected: User unknown\r\n";
        let (port, server) = fake_smtp_with(true, reply).await;
        let dir = tempfile::tempdir().unwrap();
        let err = Mailer::from_config(&smtp_config(dir.path(), port, "none")).unwrap().deliver(&mail()).await;
        let err = err.unwrap_err().to_string();
        assert!(err.contains("RORS-MAIL-003") && err.contains("permanente") && err.contains("550"), "{err}");
        assert!(!err.contains("ana@exemplo.com") && !err.contains("User unknown"), "{err}");
        drop(server);
    }

    #[test]
    fn the_file_dir_stays_inside_the_project() {
        for dir in ["../fora", "/tmp/mails", "tmp/../../fora", ""] {
            let e = boot_err("development", &[("mailer.file_dir", dir)]);
            assert!(e.contains("RORS-MAIL-001") && e.contains("relativa à raiz"), "{dir}: {e}");
        }
    }
}
