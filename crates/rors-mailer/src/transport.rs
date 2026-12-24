//! O serviço [`Mailer`] e os transportes: arquivo, memória e SMTP.

use std::fmt;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Certificate, CertificateStore, Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport as _, Tokio1Executor};
use rors_core::admin::AdminFuture;
use rors_core::config::MailerSection;
use rors_core::{CapturedMail, Config, MailOutbox};

use crate::message::mailbox;
use crate::{Mail, MailError};

/// Quantos e-mails a entrega em memória guarda (os mais antigos saem).
const MEMORY_LIMIT: usize = 1000;

/// Cópia em JSON maior que isto não é lida pelo painel.
const MAX_CAPTURED_BYTES: u64 = 5 * 1024 * 1024;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// O e-mail como o painel o mostra.
fn capture(id: String, mail: &Mail, from: &str) -> CapturedMail {
    CapturedMail::new(
        id,
        now_ms(),
        mail.from().unwrap_or(from),
        mail.to().to_vec(),
        mail.reply_to().map(str::to_owned),
        mail.subject(),
        mail.text(),
        mail.html().map(str::to_owned),
    )
}

enum Transport {
    File(PathBuf),
    /// Os entregues, com o id e o instante, do mais antigo ao mais novo.
    Memory(Mutex<Vec<(CapturedMail, Mail)>>),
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
            "smtp" => Transport::Smtp(smtp(section, env, config.root())?),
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
                sent.push((
                    capture(uuid::Uuid::now_v7().simple().to_string(), mail, &self.from_raw),
                    mail.clone().with_default_from(&self.from_raw),
                ));
            }
            Transport::File(dir) => {
                tokio::fs::create_dir_all(dir)
                    .await
                    .map_err(|e| MailError::Delivery(format!("não foi possível criar {}: {e}", dir.display())))?;
                let id = uuid::Uuid::now_v7().simple().to_string();
                let path = dir.join(format!("{id}.eml"));
                tokio::fs::write(&path, message.formatted())
                    .await
                    .map_err(|e| MailError::Delivery(format!("não foi possível gravar {}: {e}", path.display())))?;
                // A cópia estruturada que o painel lê (`/_rors/mail`), mesmo vinda de outro
                // processo (o worker); o `.eml` continua para abrir num cliente de e-mail.
                let json = serde_json::to_vec(&capture(id.clone(), mail, &self.from_raw))
                    .map_err(|e| MailError::Delivery(format!("não foi possível serializar o e-mail: {e}")))?;
                let json_path = dir.join(format!("{id}.json"));
                tokio::fs::write(&json_path, json).await.map_err(|e| {
                    MailError::Delivery(format!("não foi possível gravar {}: {e}", json_path.display()))
                })?;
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
            Transport::Memory(sent) => {
                sent.lock().map(|s| s.iter().map(|(_, mail)| mail.clone()).collect()).unwrap_or_default()
            }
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

/// Lê as cópias em JSON da entrega `file`, das mais novas às mais antigas (o id é um UUID v7,
/// então a ordem do nome é a da data). Arquivos com outro nome, grandes demais ou ilegíveis
/// ficam de fora.
async fn read_captured(dir: &std::path::Path, limit: usize) -> Result<Vec<CapturedMail>, std::io::Error> {
    let mut ids = Vec::new();
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        // Nenhum e-mail entregue ainda.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name();
        if let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json"))
            && CapturedMail::is_valid_id(id)
        {
            ids.push(id.to_owned());
        }
    }
    ids.sort_unstable_by(|a, b| b.cmp(a));
    let mut mails = Vec::new();
    for id in ids {
        if mails.len() >= limit {
            break;
        }
        if let Some(mail) = read_one(dir, &id).await {
            mails.push(mail);
        }
    }
    Ok(mails)
}

async fn read_one(dir: &std::path::Path, id: &str) -> Option<CapturedMail> {
    if !CapturedMail::is_valid_id(id) {
        return None;
    }
    let path = dir.join(format!("{id}.json"));
    let meta = tokio::fs::symlink_metadata(&path).await.ok()?;
    if !meta.is_file() || meta.len() > MAX_CAPTURED_BYTES {
        return None;
    }
    let bytes = tokio::fs::read(&path).await.ok()?;
    serde_json::from_slice::<CapturedMail>(&bytes).ok().filter(|m| m.id == id)
}

impl MailOutbox for Mailer {
    fn transport(&self) -> &'static str {
        match &self.transport {
            Transport::File(_) => "file",
            Transport::Memory(_) => "memory",
            Transport::Smtp(_) => "smtp",
        }
    }

    fn captured(&self, limit: usize) -> AdminFuture<'_, Vec<CapturedMail>> {
        Box::pin(async move {
            match &self.transport {
                Transport::Memory(sent) => Ok(sent
                    .lock()
                    .map(|s| s.iter().rev().take(limit).map(|(c, _)| c.clone()).collect())
                    .unwrap_or_default()),
                Transport::File(dir) => Ok(read_captured(dir, limit).await?),
                Transport::Smtp(_) => Ok(Vec::new()),
            }
        })
    }

    fn captured_mail<'a>(&'a self, id: &'a str) -> AdminFuture<'a, Option<CapturedMail>> {
        Box::pin(async move {
            match &self.transport {
                Transport::Memory(sent) => {
                    Ok(sent.lock().ok().and_then(|s| s.iter().find(|(c, _)| c.id == id).map(|(c, _)| c.clone())))
                }
                Transport::File(dir) => Ok(read_one(dir, id).await),
                Transport::Smtp(_) => Ok(None),
            }
        })
    }

    fn previews(&self) -> Vec<rors_core::MailPreview> {
        crate::preview::list(&crate::MAIL_PREVIEWS)
    }

    fn preview(&self, name: &str) -> Option<Result<CapturedMail, String>> {
        crate::preview::render(&crate::MAIL_PREVIEWS, name, &self.from_raw)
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

fn smtp(
    section: &MailerSection,
    env: &str,
    root: &std::path::Path,
) -> Result<AsyncSmtpTransport<Tokio1Executor>, MailError> {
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
        "none" if smtp.allow_insecure_plaintext => {
            plaintext_on_the_internal_network(smtp, env)?;
            Ok(AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&smtp.host))
        }
        "none" => {
            return Err(invalid(format!(
                "`mailer.smtp.tls = \"none\"` envia senha e e-mails sem criptografia; só é aceito em `development` e `test` \
                 (ambiente `{env}`), ou com `mailer.smtp.allow_insecure_plaintext = true` para um servidor da rede interna \
                 sem autenticação, como o Mailpit de um Docker Compose"
            )));
        }
        other => return Err(invalid(format!("`mailer.smtp.tls = \"{other}\"` desconhecido; use `starttls`, `tls` ou `none`"))),
    }
    .map_err(|e| invalid(format!("`mailer.smtp.host`: {e}")))?;
    let mut builder = builder.port(smtp.port).timeout(Some(timeout));
    if !smtp.ca_file.is_empty() {
        // As mesmas regras do `starttls` e do `tls`, com só as CAs do arquivo como raízes.
        let params = own_ca(smtp, root)?;
        builder = builder.tls(match smtp.tls.as_str() {
            "tls" => Tls::Wrapper(params),
            _ => Tls::Required(params),
        });
    }
    if !smtp.username.is_empty() {
        builder = builder.credentials(Credentials::new(smtp.username.clone(), smtp.password.clone()));
    } else if !smtp.password.is_empty() {
        return Err(invalid("`mailer.smtp.password` sem `mailer.smtp.username`".into()));
    }
    Ok(builder.build())
}

/// O TLS com as CAs do `mailer.smtp.ca_file`, e só elas (ADR 0476), conferido no boot. A
/// mensagem cita o caminho configurado, nunca o conteúdo do arquivo.
fn own_ca(smtp: &rors_core::config::SmtpSection, root: &std::path::Path) -> Result<TlsParameters, MailError> {
    let bad = |what: &str| MailError::Config(format!("`mailer.smtp.ca_file = \"{}\"` {what}", smtp.ca_file));
    if smtp.tls == "none" {
        return Err(MailError::Config(
            "`mailer.smtp.ca_file` só vale com `mailer.smtp.tls = \"starttls\"` ou `\"tls\"`; sem TLS, não há \
             certificado para conferir"
                .to_owned(),
        ));
    }
    let pem = std::fs::read(root.join(&smtp.ca_file))
        .map_err(|_| bad("não pôde ser lido: confira o caminho, relativo à raiz do projeto"))?;
    let cert = Certificate::from_pem(&pem).map_err(|_| bad("não tem nenhum certificado PEM válido"))?;
    TlsParameters::builder(smtp.host.trim().to_owned())
        // Só as CAs do arquivo: as raízes públicas não entram. Os testes não pegam a troca por
        // `Default`, porque o `lettre` não expõe as raízes de um `TlsParameters` (ADR 0476).
        .certificate_store(CertificateStore::None)
        .add_root_certificate(cert)
        .build_rustls()
        .map_err(|_| bad("tem um certificado que não serve como CA"))
}

/// Confere o SMTP sem TLS fora de `development` e `test` (ADR 0469): só para um servidor da
/// rede interna e sem usuário, porque a senha iria aberta. Avisa no log quando aceita.
fn plaintext_on_the_internal_network(smtp: &rors_core::config::SmtpSection, env: &str) -> Result<(), MailError> {
    let invalid = |msg: &str| Err(MailError::Config(msg.to_owned()));
    if !rors_core::net::is_internal_host(smtp.host.trim()) {
        return invalid(
            "com `mailer.smtp.allow_insecure_plaintext`, `tls = \"none\"` só vale para um servidor da rede interna: um \
             nome sem ponto (`mailpit`), `localhost` ou um IP privado; fora dela, use `starttls` ou `tls`",
        );
    }
    if !smtp.username.is_empty() || !smtp.password.is_empty() {
        return invalid(
            "`mailer.smtp.allow_insecure_plaintext` não aceita `mailer.smtp.username` nem `password`: sem TLS, a senha \
             iria aberta pela rede; use `starttls` ou `tls` num servidor com autenticação",
        );
    }
    tracing::warn!(
        env,
        host = %smtp.host,
        "mailer.smtp.allow_insecure_plaintext: os e-mails vão ao servidor SMTP sem criptografia, pela rede interna"
    );
    Ok(())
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
    fn plaintext_smtp_in_production_is_only_for_an_internal_server_without_a_password() {
        let plaintext = |host: &'static str, extra: &[(&'static str, &'static str)]| {
            let mut keys = vec![("mailer.delivery", "smtp"), ("mailer.smtp.host", host), ("mailer.smtp.tls", "none")];
            keys.extend_from_slice(extra);
            let dir = tempfile::tempdir().unwrap();
            Mailer::from_config(&insecure(&keys, dir.path())).map(|_| ()).map_err(|e| e.to_string())
        };
        for internal in ["mailpit", "localhost", "10.0.1.7", "::1"] {
            plaintext(internal, &[]).unwrap_or_else(|e| panic!("{internal}: {e}"));
        }
        for public in ["smtp.exemplo.com", "8.8.8.8", "134744072", "169.254.169.254"] {
            let err = plaintext(public, &[]).unwrap_err();
            assert!(
                err.contains("RORS-MAIL-001") && err.contains("só vale para um servidor da rede interna"),
                "{public}: {err}"
            );
        }
        let err = plaintext("mailpit", &[("mailer.smtp.username", "loja")]).unwrap_err();
        assert!(err.contains("a senha") && err.contains("iria aberta"), "{err}");
        let err = plaintext("mailpit", &[("mailer.smtp.password", "s3nh4")]).unwrap_err();
        assert!(err.contains("iria aberta") && !err.contains("s3nh4"), "{err}");

        let off = boot_err(
            "production",
            &[("mailer.delivery", "smtp"), ("mailer.smtp.host", "mailpit"), ("mailer.smtp.tls", "none")],
        );
        assert!(off.contains("mailer.smtp.allow_insecure_plaintext = true"), "sem a chave, a mensagem ensina: {off}");
        let dir = tempfile::tempdir().unwrap();
        let keys = [("mailer.delivery", "smtp"), ("mailer.smtp.host", "smtp.exemplo.com")];
        Mailer::from_config(&insecure(&keys, dir.path())).expect("a chave não muda nada com `starttls`");
    }

    /// A configuração de produção com `keys` e `mailer.smtp.allow_insecure_plaintext = true`.
    fn insecure(keys: &[(&str, &str)], root: &std::path::Path) -> Config {
        let loader = ConfigLoader::new(root)
            .env("production")
            .env_vars(Vec::<(String, String)>::new())
            .set("mailer.from", "Loja <loja@exemplo.com>")
            .set("mailer.smtp.allow_insecure_plaintext", true);
        keys.iter().fold(loader, |l, (k, v)| l.set(*k, *v)).load().unwrap()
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
        let mut files: Vec<_> =
            std::fs::read_dir(dir.path().join("tmp/caixa")).unwrap().map(|e| e.unwrap().path()).collect();
        files.sort();
        assert_eq!(files.len(), 2, "o `.eml` e a cópia em JSON do painel");
        assert_eq!(files[0].extension().and_then(|e| e.to_str()), Some("eml"));
        assert_eq!(files[1].extension().and_then(|e| e.to_str()), Some("json"));
        assert_eq!(files[0].file_stem(), files[1].file_stem(), "mesmo id");
        let raw = std::fs::read_to_string(&files[0]).unwrap();
        assert!(raw.contains("To: ana@exemplo.com") && raw.contains("Subject: Bem-vinda"), "{raw}");
        assert!(mailer.deliveries().is_empty());
    }

    #[tokio::test]
    async fn the_outbox_lists_file_deliveries_newest_first_and_reads_one_by_id() {
        let dir = tempfile::tempdir().unwrap();
        let mailer = Mailer::from_config(&config("development", dir.path(), &[])).unwrap();
        assert_eq!(MailOutbox::transport(&mailer), "file");
        assert!(mailer.captured(10).await.unwrap().is_empty(), "pasta ainda não existe");

        mailer.deliver(&mail()).await.unwrap();
        mailer.deliver(&Mail::new("bia@exemplo.com", "Segundo").with_text("oi")).await.unwrap();
        // Lixo na pasta não atrapalha.
        let folder = dir.path().join("tmp/mails");
        std::fs::write(folder.join("nao-e-id.json"), "{}").unwrap();
        std::fs::write(folder.join(format!("{}.json", "f".repeat(32))), "não é json").unwrap();

        let list = mailer.captured(10).await.unwrap();
        let subjects: Vec<_> = list.iter().map(|m| m.subject.as_str()).collect();
        assert_eq!(subjects, ["Segundo", "Bem-vinda"]);
        assert_eq!(list[1].to, ["ana@exemplo.com"]);
        assert_eq!(list[1].from, "Loja <loja@exemplo.com>", "o remetente efetivo");
        assert_eq!(mailer.captured(1).await.unwrap().len(), 1);

        let one = mailer.captured_mail(&list[1].id).await.unwrap().expect("pelo id");
        assert_eq!(one, list[1]);
        for bad in ["../../etc/passwd", "", &"F".repeat(32), &"f".repeat(32)] {
            assert!(mailer.captured_mail(bad).await.unwrap().is_none(), "{bad:?}");
        }
    }

    #[tokio::test]
    async fn the_outbox_lists_memory_deliveries_and_nothing_for_smtp() {
        let dir = tempfile::tempdir().unwrap();
        let mailer = Mailer::from_config(&config("test", dir.path(), &[])).unwrap();
        assert_eq!(MailOutbox::transport(&mailer), "memory");
        mailer.deliver(&mail()).await.unwrap();
        let list = mailer.captured(10).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].subject, "Bem-vinda");
        assert!(CapturedMail::is_valid_id(&list[0].id));
        assert_eq!(mailer.captured_mail(&list[0].id).await.unwrap().as_ref(), Some(&list[0]));
        assert_eq!(mailer.deliveries().len(), 1, "o `Mail` original continua em `deliveries`");

        let smtp = Mailer::from_config(&config(
            "test",
            dir.path(),
            &[("mailer.delivery", "smtp"), ("mailer.smtp.host", "localhost")],
        ))
        .unwrap();
        assert_eq!(MailOutbox::transport(&smtp), "smtp");
        assert!(smtp.captured(10).await.unwrap().is_empty());
        assert!(smtp.captured_mail(&list[0].id).await.unwrap().is_none());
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
            converse(socket, auth, rcpt_reply).await
        });
        (port, server)
    }

    /// O diálogo do servidor SMTP falso sobre qualquer conexão: responde aos comandos e devolve
    /// tudo o que recebeu.
    async fn converse<S>(socket: S, auth: bool, rcpt_reply: &'static [u8]) -> String
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        {
            let (read, mut write) = tokio::io::split(socket);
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
        }
    }

    /// Um servidor SMTP falso com TLS desde a conexão (`tls = "tls"`) em `localhost`, com o
    /// certificado de uma CA criada no teste. Devolve a porta, o PEM da CA e o que ele recebeu,
    /// vazio se o cliente desistiu no handshake.
    async fn fake_smtps() -> (u16, String, tokio::task::JoinHandle<String>) {
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        params.distinguished_name.push(rcgen::DnType::CommonName, "CA de teste do rors-mailer");
        let ca = params.self_signed(&ca_key).unwrap();
        let issuer = rcgen::Issuer::new(params, ca_key);
        let key = rcgen::KeyPair::generate().unwrap();
        let cert =
            rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap().signed_by(&key, &issuer).unwrap();
        let provider = std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let private = rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert.der().clone()], private.into())
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(config));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            match acceptor.accept(socket).await {
                Ok(tls) => converse(tls, true, b"250 OK\r\n").await,
                Err(_) => String::new(),
            }
        });
        (port, ca.pem(), server)
    }

    fn smtps_config(dir: &std::path::Path, port: u16, ca_file: Option<&str>) -> Config {
        let loader = ConfigLoader::new(dir)
            .env("production")
            .env_vars(Vec::<(String, String)>::new())
            .set("mailer.from", "loja@exemplo.com")
            .set("mailer.delivery", "smtp")
            .set("mailer.smtp.host", "localhost")
            .set("mailer.smtp.tls", "tls")
            .set("mailer.smtp.username", "loja")
            .set("mailer.smtp.password", "s3nh4")
            .set("mailer.smtp.timeout", "5s")
            .set("mailer.smtp.port", i64::from(port));
        match ca_file {
            Some(file) => loader.set("mailer.smtp.ca_file", file),
            None => loader,
        }
        .load()
        .unwrap()
    }

    /// ADR 0476: com `mailer.smtp.ca_file`, o mailer confia só nas CAs do arquivo; sem ele, as
    /// raízes públicas não conhecem uma CA própria, e nada sai antes do handshake.
    #[tokio::test]
    async fn smtp_over_tls_trusts_only_the_cas_of_ca_file() {
        let dir = tempfile::tempdir().unwrap();
        let (port, ca_pem, server) = fake_smtps().await;
        std::fs::write(dir.path().join("smtp-ca.pem"), &ca_pem).unwrap();
        let mailer = Mailer::from_config(&smtps_config(dir.path(), port, Some("smtp-ca.pem"))).unwrap();
        // O prazo transforma um modo trocado (STARTTLS contra TLS desde a conexão, que esperam um
        // pelo outro) em falha, em vez de travar o teste.
        let sent = tokio::time::timeout(Duration::from_secs(10), mailer.deliver(&mail())).await;
        sent.expect("a entrega termina").expect("TLS com a CA própria");
        drop(mailer);
        let log = tokio::time::timeout(Duration::from_secs(5), server).await.unwrap().unwrap();
        assert!(log.contains("AUTH") && log.contains("MAIL FROM:<loja@exemplo.com>"), "{log}");

        let (port, _, server) = fake_smtps().await;
        let mailer = Mailer::from_config(&smtps_config(dir.path(), port, None)).unwrap();
        let err = mailer.deliver(&mail()).await.unwrap_err().to_string();
        assert!(err.contains("RORS-MAIL-003"), "{err}");
        drop(mailer);
        let log = tokio::time::timeout(Duration::from_secs(5), server).await.unwrap().unwrap();
        assert!(log.is_empty(), "sem a CA, nem a senha nem o endereço saem: {log}");
    }

    #[test]
    fn a_bad_ca_file_or_one_without_tls_is_refused_at_boot() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("vazio.pem"), "nada aqui\n").unwrap();
        let garbage = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
        std::fs::write(dir.path().join("lixo.pem"), garbage).unwrap();
        for (file, expected) in [
            ("nao-existe.pem", "não pôde ser lido"),
            ("vazio.pem", "não tem nenhum certificado PEM válido"),
            ("lixo.pem", "não serve como CA"),
        ] {
            let err = Mailer::from_config(&smtps_config(dir.path(), 465, Some(file))).unwrap_err().to_string();
            assert!(err.contains("mailer.smtp.ca_file") && err.contains(expected), "{file}: {err}");
            assert!(!err.contains("nada aqui") && !err.contains("AAAA"), "o conteúdo do arquivo fica fora: {err}");
        }
        let err = boot_err(
            "test",
            &[
                ("mailer.delivery", "smtp"),
                ("mailer.smtp.host", "localhost"),
                ("mailer.smtp.tls", "none"),
                ("mailer.smtp.ca_file", "smtp-ca.pem"),
            ],
        );
        assert!(err.contains("só vale com `mailer.smtp.tls = \"starttls\"`"), "{err}");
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
