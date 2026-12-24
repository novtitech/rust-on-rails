//! Configuração em camadas com origem rastreável.
//!
//! Ordem de precedência (a última vence):
//!
//! 1. padrões do framework (`FrameworkConfig::default()`)
//! 2. `rors.toml`
//! 3. `config/default.toml`
//! 4. `config/<env>.toml`
//! 5. variáveis de ambiente `RORS__SECAO__CHAVE` (ex.: `RORS__SERVER__PORT=8080`)
//! 6. valores definidos por código (`ConfigLoader::set`) ou pela linha de comando
//!
//! Cada valor efetivo guarda o histórico das camadas que o definiram, consultável com
//! [`Config::origins`]. Chaves desconhecidas são erro, com sugestão da chave mais próxima.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::duration::HumanDuration;

/// Seções interpretadas pelo framework nesta versão.
pub const FRAMEWORK_SECTIONS: &[&str] = &[
    "app",
    "server",
    "web",
    "log",
    "database",
    "security",
    "frontend",
    "jobs",
    "mailer",
    "i18n",
    "metrics",
    "panel",
    "webhooks",
    "outgoing_webhooks",
    "storage",
    "cache",
];

/// Seção livre para a configuração da aplicação, lida com [`Config::settings`].
pub const SETTINGS_SECTION: &str = "settings";

/// Seções previstas na arquitetura e aceitas em `rors.toml`, mas ainda não interpretadas
/// por esta versão do framework. São aceitas para que projetos possam declará-las já,
/// e [`Config::reserved_sections`] permite avisar o usuário.
pub const RESERVED_SECTIONS: &[&str] =
    &["features", "conventions", "architecture", "ai", "messaging", "telemetry", "verify"];

/// Variável de ambiente que escolhe o ambiente (`development`, `test`, `production`…).
pub const ENV_VAR: &str = "RORS_ENV";

/// Prefixo das variáveis de ambiente que sobrescrevem chaves de configuração.
pub const ENV_PREFIX: &str = "RORS__";

// ---------------------------------------------------------------------------------------------
// Configuração tipada do framework
// ---------------------------------------------------------------------------------------------

/// Configuração tipada das seções interpretadas pelo framework.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct FrameworkConfig {
    pub app: AppSection,
    pub server: ServerSection,
    pub web: WebSection,
    pub log: LogSection,
    pub database: DatabaseSection,
    pub security: SecuritySection,
    pub frontend: FrontendSection,
    pub jobs: JobsSection,
    pub mailer: MailerSection,
    pub i18n: I18nSection,
    pub metrics: MetricsSection,
    pub panel: PanelSection,
    /// Fontes de webhooks recebidos (`[webhooks.<nome>]`, ADR 0361), pelo nome.
    pub webhooks: BTreeMap<String, WebhookSection>,
    /// Destinos de webhooks enviados (`[outgoing_webhooks.<nome>]`, ADR 0426), pelo nome.
    pub outgoing_webhooks: BTreeMap<String, OutgoingWebhookSection>,
    /// Arquivos guardados pela aplicação (`[storage]`, ADR 0431).
    pub storage: StorageSection,
    /// Cache de valores da aplicação (`[cache]`, ADR 0462).
    pub cache: CacheSection,
}

/// O cache da aplicação, `[cache]` (ADR 0462), conferido pelo `.cache()` no boot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct CacheSection {
    /// `memory` (padrão), na memória do processo; `database`, na tabela `rors_cache` (ADR 0463);
    /// ou `null`, que não guarda nada.
    pub store: String,
    /// Mais valores guardados ao mesmo tempo (padrão 10 000); no `database`, conferido na purga.
    pub max_entries: usize,
    /// Maior valor aceito, em bytes, depois de convertido em JSON (padrão 1 MiB).
    pub max_value_bytes: usize,
    /// Junta as chamadas simultâneas do `fetch` para a mesma chave (padrão `true`, ADR 0464).
    pub single_flight: bool,
    /// Separa as chaves por tenant (padrão `true`, ADR 0477): dentro de `with_tenant`, a chave
    /// guardada ganha o prefixo `tenant:<id>:`, e o prefixo fica reservado.
    pub scope_by_tenant: bool,
    /// Prazo de cada operação do `database` (padrão `1s`, de `1ms` a `1m`, ADR 0479).
    pub timeout: HumanDuration,
}

impl Default for CacheSection {
    fn default() -> Self {
        Self {
            store: "memory".into(),
            max_entries: 10_000,
            max_value_bytes: 1024 * 1024,
            single_flight: true,
            scope_by_tenant: true,
            timeout: HumanDuration::from_secs(1),
        }
    }
}

/// Onde a aplicação guarda arquivos, `[storage]` (ADR 0431), conferida pelo `.storage()` no boot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct StorageSection {
    /// `disk` (padrão) ou `memory` (só em `development` e `test`).
    pub service: String,
    /// Pasta dos arquivos do `disk`, relativa à raiz do projeto ou absoluta (padrão `storage`).
    pub root: String,
    /// Maior arquivo aceito, em bytes (padrão 25 MiB).
    pub max_object_bytes: u64,
    /// O serviço `s3`, `[storage.s3]` (ADR 0443).
    pub s3: S3Section,
}

impl Default for StorageSection {
    fn default() -> Self {
        Self {
            service: "disk".into(),
            root: "storage".into(),
            max_object_bytes: 25 * 1024 * 1024,
            s3: S3Section::default(),
        }
    }
}

/// O serviço `s3` do `.storage()`, `[storage.s3]` (ADR 0443): o AWS S3 ou um compatível
/// (Cloudflare R2, MinIO, Tigris).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct S3Section {
    /// O bucket dos arquivos (obrigatório com `storage.service = "s3"`).
    pub bucket: String,
    /// A região da assinatura (padrão `us-east-1`).
    pub region: String,
    /// O endereço do serviço; vazio usa `https://s3.<region>.amazonaws.com`.
    pub endpoint: String,
    /// O bucket no caminho (`<endpoint>/<bucket>/<chave>`), não no host (padrão `false`).
    pub path_style: bool,
    /// Aceita um `endpoint` `http://` fora de `development` e `test`, só para um host da rede
    /// interna (padrão `false`, ADR 0468): um nome sem ponto, `localhost` ou um IP privado, pela regra de
    /// [`crate::net::is_internal_host`].
    pub allow_insecure_http: bool,
    /// O endereço das URLs assinadas, que o navegador usa (ADR 0472); vazio usa o `endpoint`.
    /// Para um bucket na rede interna, um domínio `https://` que o proxy repassa a ele.
    pub public_endpoint: String,
    /// Arquivo PEM com as CAs em que o cliente confia no `endpoint` `https://` (ADR 0475),
    /// relativo à raiz do projeto; vazio (padrão) usa as raízes públicas embutidas. Com ele, só
    /// essas CAs valem.
    pub ca_file: String,
    /// O id da chave de acesso; sensível, defina por `RORS__STORAGE__S3__ACCESS_KEY_ID`.
    pub access_key_id: String,
    /// O segredo da chave de acesso; sensível, defina por `RORS__STORAGE__S3__SECRET_ACCESS_KEY`.
    pub secret_access_key: String,
    /// Prazo de cada operação, da conexão ao fim do corpo (padrão `30s`).
    pub timeout: HumanDuration,
    /// Tamanho de cada parte do envio em partes, em bytes (padrão 8 MiB, ADR 0448): um arquivo
    /// gravado em *streaming* maior que isto vai em partes, e só uma fica na memória.
    pub part_size: u64,
}

impl Default for S3Section {
    fn default() -> Self {
        Self {
            bucket: String::new(),
            region: "us-east-1".into(),
            endpoint: String::new(),
            path_style: false,
            allow_insecure_http: false,
            public_endpoint: String::new(),
            ca_file: String::new(),
            access_key_id: String::new(),
            secret_access_key: String::new(),
            timeout: HumanDuration::from_secs(30),
            part_size: 8 * 1024 * 1024,
        }
    }
}

impl fmt::Debug for S3Section {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let masked = |v: &str| if v.is_empty() { "" } else { "****" };
        f.debug_struct("S3Section")
            .field("bucket", &self.bucket)
            .field("region", &self.region)
            .field("endpoint", &self.endpoint)
            .field("path_style", &self.path_style)
            .field("allow_insecure_http", &self.allow_insecure_http)
            .field("public_endpoint", &self.public_endpoint)
            .field("ca_file", &self.ca_file)
            .field("access_key_id", &masked(&self.access_key_id))
            .field("secret_access_key", &masked(&self.secret_access_key))
            .field("timeout", &self.timeout)
            .field("part_size", &self.part_size)
            .finish()
    }
}

/// Menor e maior tamanho de parte aceitos em `storage.s3.part_size`: o S3 exige ao menos
/// 5 MiB por parte (menos a última), e o teto limita a memória de cada gravação.
pub const S3_PART_SIZE_RANGE: std::ops::RangeInclusive<u64> = 5 * 1024 * 1024..=512 * 1024 * 1024;

/// Menor e maior prazo aceitos em `storage.s3.timeout`.
pub const S3_TIMEOUT_RANGE: std::ops::RangeInclusive<std::time::Duration> =
    std::time::Duration::from_secs(1)..=std::time::Duration::from_secs(600);

/// Um destino de webhooks enviados, `[outgoing_webhooks.<nome>]` (ADR 0426): a URL que recebe,
/// o segredo da assinatura, o cabeçalho, o prazo e se a URL pode apontar para uma rede privada.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct OutgoingWebhookSection {
    /// URL `https://` que recebe o `POST`; sensível, porque muitas URLs de webhook levam um
    /// token no caminho.
    pub url: String,
    /// Segredo do HMAC-SHA256; sensível, defina por `RORS__OUTGOING_WEBHOOKS__<NOME>__SECRET`.
    pub secret: String,
    /// Cabeçalho com `t=<segundos>,v1=<hex>` (padrão `webhook-signature`).
    pub header: String,
    /// Prazo de cada tentativa, da conexão aos cabeçalhos da resposta (padrão `10s`).
    pub timeout: HumanDuration,
    /// Aceita uma URL que resolve para loopback, rede privada ou link-local (padrão `false`).
    pub allow_private_networks: bool,
}

impl Default for OutgoingWebhookSection {
    fn default() -> Self {
        Self {
            url: String::new(),
            secret: String::new(),
            header: "webhook-signature".into(),
            timeout: HumanDuration::from_secs(10),
            allow_private_networks: false,
        }
    }
}

impl fmt::Debug for OutgoingWebhookSection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let masked = |v: &str| if v.is_empty() { "" } else { "****" };
        f.debug_struct("OutgoingWebhookSection")
            .field("url", &masked(&self.url))
            .field("secret", &masked(&self.secret))
            .field("header", &self.header)
            .field("timeout", &self.timeout)
            .field("allow_private_networks", &self.allow_private_networks)
            .finish()
    }
}

/// Menor e maior prazo aceitos em `outgoing_webhooks.<nome>.timeout`.
pub const OUTGOING_WEBHOOK_TIMEOUT_RANGE: std::ops::RangeInclusive<std::time::Duration> =
    std::time::Duration::from_secs(1)..=std::time::Duration::from_secs(60);

/// Uma fonte de webhooks recebidos, `[webhooks.<nome>]` (ADR 0361): o segredo compartilhado
/// com quem envia, o cabeçalho da assinatura e a tolerância do horário.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct WebhookSection {
    /// Segredo do HMAC-SHA256; sensível, defina por `RORS__WEBHOOKS__<NOME>__SECRET`.
    pub secret: String,
    /// Cabeçalho com `t=<segundos>,v1=<hex>` (padrão `webhook-signature`).
    pub header: String,
    /// Diferença máxima entre o `t` assinado e o relógio do servidor (padrão `5m`).
    pub tolerance: HumanDuration,
    /// Por quanto tempo o id de uma entrega é lembrado por `first_delivery` (padrão `72h`).
    pub remember: HumanDuration,
}

impl Default for WebhookSection {
    fn default() -> Self {
        Self {
            secret: String::new(),
            header: "webhook-signature".into(),
            tolerance: HumanDuration::from_secs(300),
            remember: HumanDuration::from_secs(72 * 3600),
        }
    }
}

impl fmt::Debug for WebhookSection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebhookSection")
            .field("secret", &if self.secret.is_empty() { "" } else { "****" })
            .field("header", &self.header)
            .field("tolerance", &self.tolerance)
            .field("remember", &self.remember)
            .finish()
    }
}

/// Menor segredo aceito em `[webhooks.<nome>]`, em bytes: 32, o tamanho da saída do SHA-256.
pub const MIN_WEBHOOK_SECRET_BYTES: usize = 32;
/// Menor e maior prazo aceitos em `webhooks.<nome>.remember`.
pub const WEBHOOK_REMEMBER_RANGE: std::ops::RangeInclusive<std::time::Duration> =
    std::time::Duration::from_secs(60)..=std::time::Duration::from_secs(30 * 24 * 3600);
/// Maior tolerância aceita em `webhooks.<nome>.tolerance`.
pub const MAX_WEBHOOK_TOLERANCE: std::time::Duration = std::time::Duration::from_secs(3600);

/// Painel de desenvolvimento em `/_rors` (ADR 0035).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct PanelSection {
    /// Liga o painel; mesmo ligado, ele só existe em `development` e `test`.
    pub enabled: bool,
    pub path: String,
    /// Requisições recentes guardadas em memória.
    pub max_requests: usize,
}

impl Default for PanelSection {
    fn default() -> Self {
        Self { enabled: true, path: "/_rors".into(), max_requests: 200 }
    }
}

impl PanelSection {
    /// Ambientes em que o painel pode existir.
    pub const ENVS: [&'static str; 2] = ["development", "test"];

    /// Se o painel fica ativo em `env`: ligado e num ambiente local.
    #[must_use]
    pub fn active_in(&self, env: &str) -> bool {
        self.enabled && Self::ENVS.contains(&env)
    }
}

/// Endpoint de métricas Prometheus (ADR 0028).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct MetricsSection {
    pub enabled: bool,
    pub path: String,
    /// Token exigido em `Authorization: Bearer`; sensível, defina por `RORS__METRICS__TOKEN`.
    pub token: String,
    /// Redes que leem sem token, em conexões diretas (sem cabeçalho de proxy).
    pub allow_networks: Vec<String>,
}

impl Default for MetricsSection {
    fn default() -> Self {
        Self { enabled: true, path: "/metrics".into(), token: String::new(), allow_networks: Vec::new() }
    }
}

impl fmt::Debug for MetricsSection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MetricsSection")
            .field("enabled", &self.enabled)
            .field("path", &self.path)
            .field("token", &if self.token.is_empty() { "" } else { "****" })
            .field("allow_networks", &self.allow_networks)
            .finish()
    }
}

/// Idiomas das mensagens (ADR 0026).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct I18nSection {
    /// Idioma usado quando a requisição não pede nenhum disponível; precisa existir em
    /// `config/locales/`.
    pub default_locale: String,
    /// Parâmetro de query que escolhe o idioma da requisição (`?locale=en`); vazio desliga.
    pub query_param: String,
    /// Chave da sessão com o idioma preferido do usuário (gravado por `Locale::remember`);
    /// vazio desliga.
    pub session_key: String,
}

impl Default for I18nSection {
    fn default() -> Self {
        Self { default_locale: "pt-BR".into(), query_param: "locale".into(), session_key: "locale".into() }
    }
}

/// Envio de e-mail (ADR 0023).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct MailerSection {
    /// `auto` (arquivo em `development`, memória em `test`, recusado nos demais), `file`,
    /// `memory` ou `smtp`.
    pub delivery: String,
    /// Remetente padrão (`"Loja <nao-responda@loja.com>"`).
    pub from: String,
    /// Pasta dos `.eml` gravados com `delivery = "file"`, relativa à raiz do projeto.
    pub file_dir: String,
    pub smtp: SmtpSection,
}

impl Default for MailerSection {
    fn default() -> Self {
        Self {
            delivery: "auto".into(),
            from: String::new(),
            file_dir: "tmp/mails".into(),
            smtp: SmtpSection::default(),
        }
    }
}

/// Servidor SMTP de `[mailer.smtp]`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct SmtpSection {
    pub host: String,
    pub port: u16,
    /// `starttls` (padrão), `tls` (TLS desde a conexão, porta 465) ou `none` (só em
    /// `development` e `test`).
    pub tls: String,
    /// Aceita `tls = "none"` fora de `development` e `test`, só para um servidor da rede interna
    /// e sem autenticação (padrão `false`, ADR 0469), como o Mailpit de um Docker Compose.
    pub allow_insecure_plaintext: bool,
    /// Arquivo PEM com as CAs em que o cliente confia no servidor (ADR 0476), relativo à raiz do
    /// projeto; vazio (padrão) usa as raízes públicas embutidas. Com ele, só essas CAs valem.
    pub ca_file: String,
    pub username: String,
    /// Senha do SMTP; sensível, defina por `RORS__MAILER__SMTP__PASSWORD`.
    pub password: String,
    /// Prazo de conexão e de cada comando.
    pub timeout: HumanDuration,
}

impl Default for SmtpSection {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 587,
            tls: "starttls".into(),
            allow_insecure_plaintext: false,
            ca_file: String::new(),
            username: String::new(),
            password: String::new(),
            timeout: HumanDuration::from_secs(10),
        }
    }
}

impl fmt::Debug for SmtpSection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmtpSection")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("tls", &self.tls)
            .field("allow_insecure_plaintext", &self.allow_insecure_plaintext)
            .field("ca_file", &self.ca_file)
            .field("username", &self.username)
            .field("password", &if self.password.is_empty() { "" } else { "****" })
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// Jobs em segundo plano na tabela `rors_jobs` (ADR 0022).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct JobsSection {
    /// Filas que o worker processa, em ordem de prioridade.
    pub queues: Vec<String>,
    /// Jobs executados ao mesmo tempo por processo.
    pub concurrency: u32,
    /// Intervalo entre consultas quando as filas estão vazias.
    pub poll_interval: HumanDuration,
    /// Prazo de uma execução; acima dele, a tentativa falha.
    pub timeout: HumanDuration,
    /// Depois deste tempo sem terminar, um job travado (worker que caiu) volta à fila.
    pub lock_timeout: HumanDuration,
    /// O `serve` também roda um worker no mesmo processo.
    pub worker_in_server: bool,
    /// O worker também roda o agendador dos jobs com `cron` (ADR 0046).
    pub scheduler_in_worker: bool,
    /// No desligamento, quanto esperar os jobs em execução antes de interrompê-los e
    /// devolvê-los à fila.
    pub shutdown_timeout: HumanDuration,
}

impl Default for JobsSection {
    fn default() -> Self {
        Self {
            queues: vec!["default".into(), "mailers".into()],
            concurrency: 5,
            poll_interval: HumanDuration::from_secs(1),
            timeout: HumanDuration::from_secs(300),
            lock_timeout: HumanDuration::from_secs(1800),
            worker_in_server: false,
            scheduler_in_worker: true,
            shutdown_timeout: HumanDuration::from_secs(20),
        }
    }
}

/// Frontend da aplicação (docs/05, ADR 0015): páginas `Page` com o Bridge e os assets do Vite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct FrontendSection {
    /// `none` (sem frontend) ou `react` (Bridge + React + Vite).
    pub kind: String,
    /// Chave da entrada no manifest do Vite (relativa a `web/`).
    pub entry: String,
    /// Saída do `vite build`, relativa à raiz do projeto; `assets/` é servida em `/build/assets/`.
    pub build_dir: String,
    /// Servidor de desenvolvimento do Vite (`http://localhost:5173`); só em `development` e `test`.
    pub dev_server: String,
    /// Pasta dos tipos TypeScript gerados por `contracts` (`contracts.ts`, `routes.ts`).
    pub generated_dir: String,
    /// `id` do elemento onde o React monta a página.
    pub root_id: String,
    /// Atributo `lang` do `<html>`.
    pub lang: String,
    /// Orçamento de tamanho das páginas, conferido pelo `rors build` (ADR 0354).
    pub budget: FrontendBudget,
}

/// `[frontend.budget]`: o `rors build` falha se o JavaScript de uma página passar do limite
/// (docs/05 §5.10, ADR 0354).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct FrontendBudget {
    /// Bytes de JavaScript de cada página (`"150KB"`, `"200KiB"`); vazio desliga.
    pub page_js: String,
    /// Bytes de CSS de cada página, no mesmo formato (ADR 0355); vazio desliga.
    pub page_css: String,
    /// Como os arquivos são medidos (ADR 0358): `raw` (padrão) ou `gzip`.
    pub measure: BudgetMeasure,
}

/// Como o orçamento de `[frontend.budget]` mede cada arquivo (ADR 0358).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum BudgetMeasure {
    /// O tamanho do arquivo no disco.
    #[default]
    Raw,
    /// O tamanho do arquivo comprimido com gzip (nível 6), próximo do que a rede transfere.
    Gzip,
}

/// Maior orçamento aceito: acima disso, o orçamento não conferiria nada.
const MAX_BUDGET_BYTES: u64 = 1 << 30;

impl FrontendBudget {
    /// O orçamento de `page_js` em bytes, ou `None` desligado (vazio).
    ///
    /// # Errors
    ///
    /// O texto da correção, se o valor não for um tamanho de 1 byte a 1 GiB.
    pub fn page_js_bytes(&self) -> Result<Option<u64>, String> {
        budget_bytes("page_js", &self.page_js)
    }

    /// O orçamento de `page_css` em bytes, ou `None` desligado (vazio).
    ///
    /// # Errors
    ///
    /// O texto da correção, se o valor não for um tamanho de 1 byte a 1 GiB.
    pub fn page_css_bytes(&self) -> Result<Option<u64>, String> {
        budget_bytes("page_css", &self.page_css)
    }
}

fn budget_bytes(key: &str, value: &str) -> Result<Option<u64>, String> {
    let text = value.trim();
    if text.is_empty() {
        return Ok(None);
    }
    parse_bytes(text).map(Some).map_err(|problem| format!("`frontend.budget.{key} = \"{value}\"`: {problem}"))
}

/// `"150KB"`, `"200KiB"`, `"1024"`: bytes. `KB`, `MB` e `GB` são potências de 1000; `KiB`,
/// `MiB` e `GiB`, de 1024.
fn parse_bytes(text: &str) -> Result<u64, String> {
    let split = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (digits, unit) = text.split_at(split);
    let multiplier: u64 = match unit.trim() {
        "" | "B" => 1,
        "KB" => 1_000,
        "MB" => 1_000_000,
        "GB" => 1_000_000_000,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        other => return Err(format!("unidade desconhecida `{other}`; use B, KB, MB, GB, KiB, MiB ou GiB")),
    };
    let number: u64 = digits.parse().map_err(|_| "esperado um número inteiro antes da unidade".to_owned())?;
    number
        .checked_mul(multiplier)
        .filter(|b| (1..=MAX_BUDGET_BYTES).contains(b))
        .ok_or_else(|| "o orçamento precisa ficar entre 1 byte e 1 GiB".to_owned())
}

impl Default for FrontendSection {
    fn default() -> Self {
        Self {
            kind: "none".into(),
            entry: "src/main.tsx".into(),
            build_dir: "public/build".into(),
            dev_server: String::new(),
            generated_dir: "web/src/generated".into(),
            root_id: "app".into(),
            lang: "pt-BR".into(),
            budget: FrontendBudget::default(),
        }
    }
}

impl FrontendSection {
    /// O Bridge com React está ligado?
    pub fn is_react(&self) -> bool {
        self.kind == "react"
    }
}

/// Proteções HTTP padrão (docs/09, ADR 0012).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct SecuritySection {
    pub csrf: CsrfSection,
    pub headers: HeadersSection,
    pub rate_limit: RateLimitSection,
    pub password: PasswordSection,
    pub session: SessionSection,
    /// CORS (ADR 0143): outras origens que o navegador deixa ler as respostas. Sem `origins`,
    /// nenhum cabeçalho CORS é enviado.
    pub cors: CorsSection,
    /// O que o `check authz` exige das actions (ADR 0416).
    pub authz: AuthzSection,
    /// Motivo para desligar uma proteção em produção; vazio = não permitido (docs/17 §17.6).
    pub allow_insecure: AllowInsecureSection,
}

/// Uma regra de `[security]` que o ambiente viola: o código estável e a mensagem de correção.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SecurityIssue {
    /// `RORS-SEC-003` ou `RORS-SEC-006`.
    pub code: &'static str,
    pub message: String,
}

impl SecuritySection {
    /// A regra que vale só fora de `development` e `test` violada em `env`, se houver
    /// (ADR 0188): uma proteção desligada sem motivo em `allow_insecure` (`RORS-SEC-003`) ou
    /// senhas abaixo do mínimo da OWASP (`RORS-SEC-006`). O boot e o `rors check security`
    /// conferem a mesma regra.
    pub fn strict_issue(&self, env: &str) -> Option<SecurityIssue> {
        if matches!(env, "development" | "test") {
            return None;
        }
        let allow = &self.allow_insecure;
        let refuse = |what: &str, key: &str| SecurityIssue {
            code: "RORS-SEC-003",
            message: format!(
                "{what} está desligado no ambiente `{env}` sem motivo registrado; religue-o ou escreva o motivo em `security.allow_insecure.{key}` num arquivo de configuração versionado (decisão revisada). Só `development` e `test` dispensam o motivo"
            ),
        };
        if !self.csrf.enabled && allow.csrf.trim().is_empty() {
            return Some(refuse("`security.csrf`", "csrf"));
        }
        if !self.headers.enabled && allow.headers.trim().is_empty() {
            return Some(refuse("`security.headers`", "headers"));
        }
        if self.headers.enabled && self.headers.csp.trim().is_empty() && allow.csp.trim().is_empty() {
            return Some(refuse("a CSP (`security.headers.csp` vazio)", "csp"));
        }
        // Sem regras, o limite está ligado só no nome.
        let rate_limit_off = !self.rate_limit.enabled || self.rate_limit.rules.is_empty();
        if rate_limit_off && allow.rate_limit.trim().is_empty() {
            return Some(refuse("`security.rate_limit`", "rate_limit"));
        }
        if self.password.check_range().is_ok() && !self.password.meets_owasp_minimum() {
            return Some(SecurityIssue {
                code: "RORS-SEC-006",
                message: format!(
                    "`[security.password]` (memory_kib = {}, iterations = {}) está abaixo do mínimo da OWASP no ambiente `{env}`; use o padrão (19456 KiB × 2) ou outra combinação recomendada. Parâmetros baixos só em `development` e `test`",
                    self.password.memory_kib, self.password.iterations
                ),
            });
        }
        None
    }
}

/// CORS por path (ADR 0143). Desligado enquanto `origins` estiver vazio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct CorsSection {
    /// Origens aceitas (`https://app.exemplo.com`), ou `["*"]` para qualquer uma sem credenciais.
    pub origins: Vec<String>,
    /// Prefixos de path cobertos, por segmento (`/api` cobre `/api/x`).
    pub paths: Vec<String>,
    /// Métodos que outra origem pode usar.
    pub methods: Vec<String>,
    /// Cabeçalhos de requisição que outra origem pode enviar.
    pub headers: Vec<String>,
    /// Cabeçalhos de resposta que o JavaScript da outra origem pode ler
    /// (`Access-Control-Expose-Headers`), além dos simples (`Content-Type` e afins).
    pub expose_headers: Vec<String>,
    /// Envia `Access-Control-Allow-Credentials: true` (cookies de outra origem). Exige as
    /// origens também em `security.csrf.trusted_origins` e proíbe `*`.
    pub credentials: bool,
    /// Quanto o navegador guarda a resposta do preflight (até 24h).
    pub max_age: HumanDuration,
}

impl Default for CorsSection {
    fn default() -> Self {
        Self {
            origins: Vec::new(),
            paths: vec!["/".into()],
            methods: ["GET", "POST", "PUT", "PATCH", "DELETE"].map(String::from).to_vec(),
            headers: ["authorization", "content-type"].map(String::from).to_vec(),
            expose_headers: Vec::new(),
            credentials: false,
            max_age: HumanDuration::from_secs(600),
        }
    }
}

/// Proteção contra CSRF por Fetch Metadata e `Origin`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct CsrfSection {
    pub enabled: bool,
    /// Origens de outro site aceitas em requisições que mudam estado (`https://admin.exemplo.com`).
    pub trusted_origins: Vec<String>,
    /// Paths isentos, cada um com o motivo (ex.: webhook assinado por HMAC).
    pub skip: Vec<CsrfSkip>,
    /// Token sincronizado (camada 3): exigido em requisições que mudam estado e trazem os
    /// cookies da aplicação.
    pub token: bool,
    /// Cookie legível pelo JavaScript com o token mascarado (o axios do Inertia o devolve em
    /// `X-XSRF-TOKEN`).
    pub cookie_name: String,
    /// Cookie `HttpOnly` com o segredo do token.
    pub secret_cookie_name: String,
}

impl Default for CsrfSection {
    fn default() -> Self {
        Self {
            enabled: true,
            trusted_origins: Vec::new(),
            skip: Vec::new(),
            token: true,
            cookie_name: "XSRF-TOKEN".into(),
            secret_cookie_name: "__Host-rors_csrf".into(),
        }
    }
}

/// Path isento da proteção contra CSRF.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct CsrfSkip {
    /// Path exato ou prefixo (`/webhooks` cobre `/webhooks/stripe`).
    pub path: String,
    /// Por que a isenção é segura; obrigatório.
    pub reason: String,
}

impl CsrfSkip {
    /// Isenta `path` (e o que está abaixo dele) pelo motivo `reason`.
    pub fn new(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self { path: path.into(), reason: reason.into() }
    }
}

/// Cabeçalhos de segurança aplicados a toda resposta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct HeadersSection {
    pub enabled: bool,
    /// `Content-Security-Policy`; `{nonce}` vira o nonce da requisição. Vazio desliga a CSP.
    pub csp: String,
    /// `Strict-Transport-Security`, enviado só no ambiente `production`. Vazio desliga.
    pub hsts: String,
    pub referrer_policy: String,
    /// `Permissions-Policy` (ADR 0117): os recursos do navegador que a página pode pedir.
    /// Vazio desliga.
    pub permissions_policy: String,
    /// Trusted Types (ADR 0118): acrescenta `require-trusted-types-for 'script'` à CSP.
    pub trusted_types: bool,
    /// `Cross-Origin-Embedder-Policy` (ADR 0138): `require-corp` ou `credentialless`. Vazio
    /// (padrão) desliga.
    pub coep: String,
    /// Caminho que recebe os relatórios de violação da CSP (ADR 0119), posto no `report-uri`
    /// da política. Vazio desliga.
    pub csp_report_path: String,
}

/// `Permissions-Policy` padrão: nega câmera, microfone, localização, sensores de movimento,
/// pagamento e USB, que uma aplicação web comum não usa. Quem usa libera o recurso na chave.
pub const DEFAULT_PERMISSIONS_POLICY: &str =
    "accelerometer=(), camera=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=()";

/// CSP estrita padrão: scripts só com nonce (`strict-dynamic`), sem `unsafe-inline`.
pub const DEFAULT_CSP: &str = "default-src 'self'; script-src 'nonce-{nonce}' 'strict-dynamic'; style-src 'self' 'nonce-{nonce}'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'";

impl Default for HeadersSection {
    fn default() -> Self {
        Self {
            enabled: true,
            csp: DEFAULT_CSP.into(),
            hsts: "max-age=63072000; includeSubDomains".into(),
            referrer_policy: "strict-origin-when-cross-origin".into(),
            permissions_policy: DEFAULT_PERMISSIONS_POLICY.into(),
            trusted_types: false,
            coep: String::new(),
            csp_report_path: "/_rors/csp-report".into(),
        }
    }
}

/// Limite de requisições por GCRA, em memória local (docs/09 §9.6, ADR 0013).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct RateLimitSection {
    pub enabled: bool,
    /// Proxies (IP ou CIDR) cujo `X-Forwarded-For` é aceito para descobrir o IP do cliente.
    pub trusted_proxies: Vec<String>,
    /// O cabeçalho que os proxies confiáveis preenchem (ADR 0176).
    pub forwarded_header: ForwardedHeader,
    /// Mais chaves acompanhadas por regra (memória limitada).
    pub max_keys: usize,
    /// Prefixo que agrupa endereços IPv6 numa mesma chave (padrão `/64`).
    pub ipv6_prefix: u8,
    /// Regras; definir a lista substitui a padrão.
    pub rules: Vec<RateLimitRule>,
}

impl Default for RateLimitSection {
    fn default() -> Self {
        Self {
            enabled: true,
            trusted_proxies: Vec::new(),
            forwarded_header: ForwardedHeader::XForwardedFor,
            max_keys: 100_000,
            ipv6_prefix: 64,
            rules: vec![RateLimitRule::new("global", "300/min")],
        }
    }
}

/// O cabeçalho em que os proxies de `trusted_proxies` registram o cliente (ADR 0176).
///
/// Só um vale: um proxy que acrescenta a um deles repassa o outro como o cliente o escreveu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ForwardedHeader {
    /// `X-Forwarded-For: 203.0.113.7, 10.0.0.2` (padrão).
    #[default]
    XForwardedFor,
    /// `Forwarded: for=203.0.113.7, for=10.0.0.2` (RFC 7239).
    Forwarded,
}

/// Regra de limite: quais requisições (`path`, `methods`), por qual chave e com qual taxa.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct RateLimitRule {
    pub name: String,
    /// Prefixo de path, por segmento (`/api` cobre `/api/x`). `/` cobre tudo.
    pub path: String,
    /// Métodos cobertos; vazio = todos.
    pub methods: Vec<String>,
    /// Partes da chave: `ip`, `path`, `token` (o Bearer, como hash), `user` (o usuário da
    /// sessão, como hash, ADR 0422), `tenant` (o id do tenant resolvido, ADR 0419),
    /// `header:<nome>` ou `query:<nome>` (o parâmetro da query string, decodificado e só como
    /// hash).
    pub key: Vec<String>,
    /// Taxa: `N/s`, `N/min`, `N/h` ou `N/d`.
    pub limit: String,
    /// Requisições seguidas aceitas com a cota cheia; `0` = o próprio `N` do limite.
    pub burst: u32,
    /// `none` (padrão) ou `exponential` (ADR 0120): quem estoura o limite fica bloqueado por
    /// uma janela, e cada novo estouro dobra o bloqueio, até 24 h.
    pub penalty: String,
    /// Nome de uma action (`account.login`, ADR 0121): a regra vale só para a rota dela, no
    /// lugar de `path` e `methods`.
    pub action: String,
}

impl RateLimitRule {
    /// Regra por IP para todas as requisições, com a taxa `limit` (ex.: `"300/min"`).
    pub fn new(name: impl Into<String>, limit: impl Into<String>) -> Self {
        Self { name: name.into(), limit: limit.into(), ..Self::default() }
    }
}

impl Default for RateLimitRule {
    fn default() -> Self {
        Self {
            name: String::new(),
            path: "/".into(),
            methods: Vec::new(),
            key: vec!["ip".into()],
            limit: String::new(),
            burst: 0,
            penalty: "none".into(),
            action: String::new(),
        }
    }
}

/// Parâmetros do Argon2id para senhas (`rors::auth::Passwords`, ADR 0014).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct PasswordSection {
    /// Memória por hash, em KiB.
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
    /// Hashes calculados ao mesmo tempo pelas versões `*_async`; `0` = número de CPUs.
    pub max_concurrent: u32,
}

impl Default for PasswordSection {
    /// Recomendação da OWASP: 19 MiB, 2 iterações, 1 via.
    fn default() -> Self {
        Self { memory_kib: 19_456, iterations: 2, parallelism: 1, max_concurrent: 0 }
    }
}

impl PasswordSection {
    /// Os parâmetros cabem no Argon2id e num servidor (memória até 4 GiB, até 64 iterações e
    /// 16 vias)?
    ///
    /// # Errors
    ///
    /// O que está fora da faixa.
    pub fn check_range(&self) -> Result<(), String> {
        if !(1..=16).contains(&self.parallelism) {
            return Err(format!("`security.password.parallelism = {}` precisa estar entre 1 e 16", self.parallelism));
        }
        if !(1..=64).contains(&self.iterations) {
            return Err(format!("`security.password.iterations = {}` precisa estar entre 1 e 64", self.iterations));
        }
        let min_memory = 8 * self.parallelism;
        if self.memory_kib < min_memory || self.memory_kib > 4 * 1024 * 1024 {
            return Err(format!(
                "`security.password.memory_kib = {}` precisa estar entre {min_memory} (8 × parallelism) e 4194304 (4 GiB)",
                self.memory_kib
            ));
        }
        if self.max_concurrent > 1024 {
            return Err(format!(
                "`security.password.max_concurrent = {}` precisa estar entre 0 (número de CPUs) e 1024",
                self.max_concurrent
            ));
        }
        Ok(())
    }

    /// Atende ao mínimo da OWASP (de 47 MiB × 1 a 7 MiB × 5: memória ≥ 7 MiB e memória ×
    /// iterações ≥ 35840 KiB)?
    pub fn meets_owasp_minimum(&self) -> bool {
        self.memory_kib >= 7_168 && u64::from(self.memory_kib) * u64::from(self.iterations) >= 35_840
    }
}

/// Sessões de navegador com token opaco (`rors::Session`, ADR 0018).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct SessionSection {
    /// Onde as sessões ficam: `memory` ou `database` (tabela `rors_sessions`, com `.database()`).
    pub store: String,
    /// Nome do cookie da sessão; o prefixo `__Host-` impede que um subdomínio o defina.
    pub cookie_name: String,
    /// Cookies com `Secure`; `false` só em `development` e `test`.
    pub secure: bool,
    /// `lax` ou `strict`.
    pub same_site: String,
    /// Sessão sem uso por mais que isto expira.
    pub idle_timeout: HumanDuration,
    /// Duração máxima de uma sessão, desde o login ou a criação.
    pub max_age: HumanDuration,
    /// Sessões guardadas pelo armazenamento em memória (o padrão sem outro registrado).
    pub max_memory_sessions: u32,
}

impl Default for SessionSection {
    fn default() -> Self {
        Self {
            store: "memory".into(),
            cookie_name: "__Host-rors_session".into(),
            secure: true,
            same_site: "lax".into(),
            idle_timeout: HumanDuration::from_secs(12 * 3600),
            max_age: HumanDuration::from_secs(7 * 86_400),
            max_memory_sessions: 50_000,
        }
    }
}

/// `[security.authz]` (ADR 0416): o que o `rors check authz` exige das actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct AuthzSection {
    /// As leituras com `{id}` no caminho que não decidem acesso (sem `Load`, `authorize!` nem
    /// `skip_authz`, ADR 0376).
    pub reads_by_id: ReadsById,
}

/// O que o `check authz` faz com uma leitura por `{id}` que não decide acesso (ADR 0416).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ReadsById {
    /// Lista como aviso; o `check authz` passa.
    #[default]
    Warn,
    /// Falha com `RORS-SEC-022`, como uma action de comando sem autorização.
    Deny,
}

impl ReadsById {
    /// O nome na configuração (`warn` ou `deny`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Warn => "warn",
            Self::Deny => "deny",
        }
    }
}

/// Motivos para desligar proteções em produção. Vazio = a proteção não pode ser desligada lá.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct AllowInsecureSection {
    pub csrf: String,
    pub headers: String,
    pub csp: String,
    pub rate_limit: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppSection {
    /// Nome da aplicação (usado em logs, telemetria e no binário).
    pub name: String,
    /// Versão do RoRs com a qual o projeto foi criado.
    pub rors: String,
    /// Versão dos padrões adotados pelo projeto (ver `rors upgrade defaults`).
    pub defaults_version: String,
    /// Preset usado na criação do projeto.
    pub preset: String,
    /// Endereço público da aplicação (`https://loja.com`), base dos links enviados por e-mail.
    /// Vazio por padrão: quem monta links pede o valor com [`AppSection::public_url`].
    pub url: String,
}

impl AppSection {
    /// `app.url` sem a barra final, pronto para montar links (`{url}/password/reset`).
    ///
    /// Links enviados por e-mail nunca saem do cabeçalho `Host` da requisição, que o cliente
    /// controla; por isso o endereço vem da configuração.
    ///
    /// # Errors
    ///
    /// `RORS-CFG-002` quando `app.url` está vazia.
    pub fn public_url(&self) -> Result<&str, ConfigError> {
        let url = self.url.trim_end_matches('/');
        if url.is_empty() {
            return Err(ConfigError::Invalid(
                "`app.url` está vazia, e os links enviados por e-mail precisam dela; \
                 defina o endereço público da aplicação (ex.: `RORS__APP__URL=https://loja.com`)"
                    .into(),
            ));
        }
        Ok(url)
    }
}

impl Default for AppSection {
    fn default() -> Self {
        Self {
            name: "rors-app".into(),
            rors: crate::DEFAULTS_VERSION.into(),
            defaults_version: crate::DEFAULTS_VERSION.into(),
            preset: "fullstack".into(),
            url: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerSection {
    pub host: String,
    pub port: u16,
    pub shutdown_timeout: HumanDuration,
    pub tls: TlsSection,
}

impl Default for ServerSection {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 3000,
            shutdown_timeout: HumanDuration::from_secs(10),
            tls: TlsSection::default(),
        }
    }
}

/// HTTPS no servidor embutido (ADR 0027); ligado quando `cert` e `key` estão definidos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct TlsSection {
    /// Cadeia de certificados em PEM, relativa à raiz do projeto ou absoluta.
    pub cert: String,
    /// Chave privada em PEM (PKCS#8, PKCS#1 ou SEC1), relativa à raiz do projeto ou absoluta.
    pub key: String,
    /// `"1.2"` (padrão) ou `"1.3"`.
    pub min_version: String,
    /// `hybrid` (padrão: X25519MLKEM768 preferido, clássico para clientes antigos) ou
    /// `hybrid_only` (só X25519MLKEM768; exige `min_version = "1.3"`).
    pub key_exchange: String,
    /// Prazo para o cliente concluir o handshake.
    pub handshake_timeout: HumanDuration,
    /// Handshakes em andamento ao mesmo tempo; acima disso, a conexão nova é fechada.
    pub max_handshakes: u32,
    /// Handshakes em andamento ao mesmo tempo vindos de um mesmo IP.
    pub max_handshakes_per_ip: u32,
}

impl Default for TlsSection {
    fn default() -> Self {
        Self {
            cert: String::new(),
            key: String::new(),
            min_version: "1.2".into(),
            key_exchange: "hybrid".into(),
            handshake_timeout: HumanDuration::from_secs(10),
            max_handshakes: 1024,
            max_handshakes_per_ip: 16,
        }
    }
}

impl TlsSection {
    /// `true` com `cert` ou `key` definidos.
    pub fn enabled(&self) -> bool {
        !self.cert.is_empty() || !self.key.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebSection {
    pub timeout: HumanDuration,
    pub health_path: String,
    /// Readiness (ADR 0029): banco acessível, migrations aplicadas e fora do desligamento.
    pub ready_path: String,
    /// Prazo de cada verificação do readiness.
    pub ready_timeout: HumanDuration,
    pub request_id_header: String,
    /// Lê o `traceparent` (W3C Trace Context) da requisição (ADR 0183).
    pub traceparent: bool,
    /// Onde o documento OpenAPI 3.1 das actions em `/api` é servido (ADR 0075); vazio desliga.
    pub openapi_path: String,
    /// Serve o OpenAPI também fora de `development` e `test`. Desligado por padrão: o `///` das
    /// actions e dos contratos vira texto público.
    pub openapi_public: bool,
    /// Página HTML que mostra o documento OpenAPI (ADR 0195), servida quando ele é; vazio desliga.
    pub openapi_docs_path: String,
    /// Requisições atendidas ao mesmo tempo (ADR 0142); acima disso, `503` na hora. `0` desliga.
    pub max_concurrent_requests: usize,
    /// `ETag` nas respostas `200` de `GET` e `304` com `If-None-Match` (ADR 0163).
    pub etag: bool,
    /// Gzip nas respostas de texto quando o `Accept-Encoding` aceita (ADR 0388).
    pub compression: bool,
    /// Corpo da requisição com `Content-Encoding: gzip` descomprimido antes da action, até o
    /// limite de corpo da rota (ADR 0408).
    pub request_decompression: bool,
    /// Prefixos depreciados (`[[web.deprecations]]`), com `Deprecation`, `Sunset` e `Link`
    /// nas respostas (ADR 0164).
    pub deprecations: Vec<Deprecation>,
    /// `Idempotency-Key` em `POST` e `PATCH` (ADR 0167).
    pub idempotency: IdempotencySection,
    /// Onde ficam os ids das entregas de webhook já recebidas (ADR 0362): `memory` ou `database`.
    pub webhook_deliveries: String,
}

/// `[web.idempotency]`: a repetição de um `POST` ou `PATCH` com o mesmo `Idempotency-Key`
/// devolve a resposta guardada em vez de executar de novo (ADR 0167).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IdempotencySection {
    pub enabled: bool,
    /// Quanto tempo a resposta fica guardada.
    pub ttl: HumanDuration,
    /// Chaves guardadas ao mesmo tempo, por processo.
    pub max_keys: usize,
    /// Onde as chaves ficam: `memory` (por processo) ou `database` (tabela `rors_idempotency`,
    /// compartilhada entre instâncias, com `.database()`; ADR 0202).
    pub store: String,
}

impl Default for IdempotencySection {
    fn default() -> Self {
        Self { enabled: true, ttl: HumanDuration::from_secs(24 * 3600), max_keys: 10_000, store: "memory".into() }
    }
}

/// Um prefixo de rotas depreciado, como uma versão antiga da API (ADR 0164).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deprecation {
    /// Prefixo das rotas (`/api/v1`), comparado por segmento.
    pub path: String,
    /// Desde quando está depreciado (`AAAA-MM-DD`, UTC): o cabeçalho `Deprecation`.
    pub since: String,
    /// Quando deixa de responder (`AAAA-MM-DD`, UTC), no cabeçalho `Sunset`; vazio omite.
    #[serde(default)]
    pub sunset: String,
    /// Página que explica a migração, no `Link` com `rel="deprecation"`; vazio omite.
    #[serde(default)]
    pub link: String,
}

impl Deprecation {
    /// Dias desde 1970-01-01 de `since`, se for uma data válida.
    pub fn since_days(&self) -> Option<i64> {
        civil_days(&self.since)
    }

    /// Dias desde 1970-01-01 de `sunset`; `None` vazio ou inválido.
    pub fn sunset_days(&self) -> Option<i64> {
        civil_days(&self.sunset)
    }
}

/// Dias desde 1970-01-01 de uma data `AAAA-MM-DD` (calendário gregoriano, anos 1970 a 9999).
pub fn civil_days(date: &str) -> Option<i64> {
    let mut parts = date.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some()
        || year.len() != 4
        || month.len() != 2
        || day.len() != 2
        || !date.bytes().all(|b| b.is_ascii_digit() || b == b'-')
    {
        return None;
    }
    let (y, m, d): (i64, i64, i64) = (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let month_days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if y < 1970 || !(1..=month_days).contains(&d) {
        return None;
    }
    // Algoritmo de Howard Hinnant (`days_from_civil`), com o ano começando em março.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

impl WebSection {
    /// Se o documento OpenAPI é servido em `env`: com caminho, em `development` e `test`, e nos
    /// demais só com `openapi_public`.
    pub fn openapi_served_in(&self, env: &str) -> bool {
        !self.openapi_path.is_empty() && (self.openapi_public || matches!(env, "development" | "test"))
    }
}

impl Default for WebSection {
    fn default() -> Self {
        Self {
            timeout: HumanDuration::from_secs(30),
            health_path: "/up".into(),
            ready_path: "/ready".into(),
            ready_timeout: HumanDuration::from_secs(3),
            request_id_header: "x-request-id".into(),
            traceparent: true,
            openapi_path: "/api/openapi.json".into(),
            openapi_public: false,
            openapi_docs_path: "/api/docs".into(),
            max_concurrent_requests: 1024,
            etag: true,
            compression: true,
            request_decompression: false,
            deprecations: Vec::new(),
            idempotency: IdempotencySection::default(),
            webhook_deliveries: "memory".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogSection {
    /// Filtro no formato do `tracing` (`info`, `debug`, `rors_web=debug,info`…).
    pub level: String,
    pub format: LogFormat,
    /// Campos dos logs com o valor trocado por `[FILTERED]`: os cujo nome contém um destes
    /// textos, sem diferenciar maiúsculas (ADR 0197). Vazio desliga.
    pub filter_fields: Vec<String>,
    /// Mais eventos por segundo de cada callsite (cada `info!(..)` do código); o excedente é
    /// descartado e resumido (ADR 0198). `0` desliga.
    pub callsite_limit: u32,
    /// Só 1 de cada N eventos `debug` e `trace` de cada callsite é gravado (ADR 0200); `1`
    /// grava todos.
    pub debug_sample: u32,
}

/// Os nomes filtrados por padrão nos logs, os mesmos do `#[derive(RedactedDebug)]` (ADR 0191).
pub const DEFAULT_FILTER_FIELDS: [&str; 7] =
    ["password", "token", "secret", "authorization", "api_key", "cpf", "card_number"];

/// O padrão de `log.callsite_limit`: eventos por segundo de cada callsite.
pub const DEFAULT_CALLSITE_LIMIT: u32 = 200;

/// Mais nomes em `log.filter_fields`: cada campo de cada evento é comparado com todos.
pub const MAX_FILTER_FIELDS: usize = 64;

impl Default for LogSection {
    fn default() -> Self {
        Self {
            level: "info".into(),
            format: LogFormat::Pretty,
            filter_fields: DEFAULT_FILTER_FIELDS.iter().map(|&name| name.to_owned()).collect(),
            callsite_limit: DEFAULT_CALLSITE_LIMIT,
            debug_sample: 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    /// Legível, para desenvolvimento.
    #[default]
    Pretty,
    /// Uma linha JSON por evento, para produção.
    Json,
}

/// Seção `[database]`: conexão com o banco de dados (ADR 0003).
///
/// Sem `url`, a aplicação não tem banco. O `Debug` mascara a senha da URL.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseSection {
    /// URL de conexão (`postgres://usuario:senha@host/banco`, `sqlite://db/dev.sqlite3`).
    /// Sensível: prefira `RORS__DATABASE__URL` a gravá-la em arquivo versionado.
    pub url: String,
    /// URL de uma réplica de leitura, usada por `db.reader()` (ADR 0157). Vazia: as leituras
    /// vão para o primário. Sensível, como a `url`.
    pub reader_url: String,
    /// Por quanto tempo, depois de uma requisição de escrita, as leituras de `db.reader()` do
    /// mesmo cliente vão para o primário (*sticky reads*, ADR 0207). `0s` desliga.
    pub sticky_reads: HumanDuration,
    /// Permite PostgreSQL remoto sem TLS verificado fora de `development`/`test`. **Inseguro.**
    pub allow_insecure_tls: bool,
    /// Regenera `db/schema.rs` depois de `db migrate` e `db rollback` em `development`, quando
    /// o projeto tem `db/migrations/` (ADR 0008).
    pub dump_schema: bool,
    /// Permite `db drop` e `db reset` em qualquer ambiente (ADR 0053). **Destrutivo:** só vale
    /// por variável de ambiente.
    pub allow_drop: bool,
    pub pool: PoolSection,
    /// Detector de N+1 nas requisições (ADR 0036).
    pub n_plus_one: NPlusOneMode,
    /// Execuções do mesmo `SELECT` numa requisição que marcam um provável N+1.
    pub n_plus_one_threshold: u64,
    /// Quanto uma migration espera por um lock de tabela no PostgreSQL antes de desistir
    /// (`lock_timeout`, ADR 0339). `0s` desliga.
    pub migration_lock_timeout: HumanDuration,
    /// Modo do journal dos bancos SQLite em arquivo (ADR 0473). `wal` (padrão): quem lê não
    /// espera quem escreve. Não se aplica ao SQLite em memória nem ao PostgreSQL.
    pub sqlite_journal_mode: SqliteJournalMode,
}

/// Modo do journal do SQLite em arquivo (`PRAGMA journal_mode`, ADR 0473).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SqliteJournalMode {
    /// *Write-ahead log*: leituras e uma escrita ao mesmo tempo, com os arquivos `-wal` e `-shm`
    /// ao lado do banco. Exige o banco num disco local (não funciona em sistema de arquivos de rede).
    #[default]
    Wal,
    /// O journal de reversão do SQLite: quem escreve tranca o arquivo e quem lê espera.
    Delete,
}

impl SqliteJournalMode {
    /// O valor do `PRAGMA journal_mode`.
    #[must_use]
    pub fn as_pragma(self) -> &'static str {
        match self {
            Self::Wal => "WAL",
            Self::Delete => "DELETE",
        }
    }
}

/// O que fazer com um provável N+1 numa requisição (ADR 0036).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum NPlusOneMode {
    /// `warn` em `development`, `raise` em `test`, `off` nos demais.
    #[default]
    Auto,
    /// Aviso no log (`rors.n_plus_one`) e marca no painel.
    Warn,
    /// A requisição responde `500` com `RORS-DB-020`.
    Raise,
    /// Não mede.
    Off,
}

impl NPlusOneMode {
    /// O modo efetivo em `env` (`Auto` resolvido).
    #[must_use]
    pub fn resolve(self, env: &str) -> Self {
        match (self, env) {
            (Self::Auto, "development") => Self::Warn,
            (Self::Auto, "test") => Self::Raise,
            (Self::Auto, _) => Self::Off,
            (mode, _) => mode,
        }
    }
}

impl Default for DatabaseSection {
    fn default() -> Self {
        Self {
            url: String::new(),
            reader_url: String::new(),
            sticky_reads: HumanDuration::from_secs(5),
            allow_insecure_tls: false,
            dump_schema: true,
            allow_drop: false,
            pool: PoolSection::default(),
            n_plus_one: NPlusOneMode::Auto,
            n_plus_one_threshold: 5,
            migration_lock_timeout: HumanDuration::from_secs(10),
            sqlite_journal_mode: SqliteJournalMode::Wal,
        }
    }
}

impl DatabaseSection {
    /// Indica se há um banco configurado (`url` não vazia).
    pub fn is_configured(&self) -> bool {
        !self.url.trim().is_empty()
    }

    /// URL com a senha mascarada, segura para logs e mensagens de erro.
    pub fn masked_url(&self) -> String {
        mask_url(&self.url)
    }
}

impl fmt::Debug for DatabaseSection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatabaseSection")
            .field("url", &self.masked_url())
            .field("reader_url", &mask_url(&self.reader_url))
            .field("sticky_reads", &self.sticky_reads)
            .field("allow_insecure_tls", &self.allow_insecure_tls)
            .field("allow_drop", &self.allow_drop)
            .field("dump_schema", &self.dump_schema)
            .field("pool", &self.pool)
            .field("n_plus_one", &self.n_plus_one)
            .field("n_plus_one_threshold", &self.n_plus_one_threshold)
            .field("migration_lock_timeout", &self.migration_lock_timeout)
            .field("sqlite_journal_mode", &self.sqlite_journal_mode)
            .finish()
    }
}

/// Seção `[database.pool]`: limites do pool de conexões.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PoolSection {
    pub max_connections: u32,
    pub min_connections: u32,
    pub acquire_timeout: HumanDuration,
    pub idle_timeout: HumanDuration,
}

impl Default for PoolSection {
    fn default() -> Self {
        Self {
            max_connections: 10,
            min_connections: 0,
            acquire_timeout: HumanDuration::from_secs(3),
            idle_timeout: HumanDuration::from_secs(600),
        }
    }
}

/// Mascara a senha de uma URL de conexão: a parte após `:` no *userinfo* e parâmetros de
/// consulta cujo nome (decodificado) contém `password`. O restante (esquema, host, banco)
/// é preservado para que a URL continue útil em diagnósticos.
///
/// Pensada para URLs malformadas também: o *userinfo* vai até o **último** `@` da URL
/// inteira, então uma senha com `?`, `#`, `/`, `:` ou `@` sem codificação continua
/// mascarada. Na dúvida, mascara-se mais do que o necessário, nunca menos.
pub fn mask_url(url: &str) -> String {
    const MASK: &str = "****";

    let (mut out, rest) = match url.split_once("://") {
        Some((scheme, rest)) => match rest.rsplit_once('@') {
            // Só há senha no userinfo se houver `:` antes do último `@`.
            Some((info, after)) if info.contains(':') => {
                let user = info.split_once(':').map_or(info, |(user, _)| user);
                (format!("{scheme}://{user}:{MASK}@"), after)
            }
            _ => (format!("{scheme}://"), rest),
        },
        None => (String::new(), url),
    };

    match rest.split_once('?') {
        Some((path, query)) => {
            let params: Vec<String> = query
                .split('&')
                .map(|pair| match pair.split_once('=') {
                    Some((name, _)) if percent_decode(name).to_ascii_lowercase().contains("password") => {
                        format!("{name}={MASK}")
                    }
                    _ => pair.to_owned(),
                })
                .collect();
            out.push_str(path);
            out.push('?');
            out.push_str(&params.join("&"));
        }
        None => out.push_str(rest),
    }
    out
}

/// Decodifica `%XX` (para comparar nomes de parâmetro como `pass%77ord`); sequências
/// inválidas ficam como estão.
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b, hex) {
            (b'%', Some(decoded)) => {
                out.push(decoded);
                i += 3;
            }
            _ => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------------------------------------------------------------------------------------------
// Documentação das chaves (`rors config explain`)
// ---------------------------------------------------------------------------------------------

/// Documentação de uma chave de configuração do framework.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeyDoc {
    pub key: &'static str,
    pub description: &'static str,
    pub kind: &'static str,
    /// Se a chave pode mudar sem reiniciar o processo (suporte a recarga chega em versões futuras).
    pub reloadable: bool,
    /// Valor secreto: aparece mascarado em `config show` e `config explain`.
    pub sensitive: bool,
    pub since: &'static str,
}

pub const KEY_DOCS: &[KeyDoc] = &[
    KeyDoc {
        key: "app.name",
        description: "Nome da aplicação, usado em logs, telemetria e no binário.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.1",
    },
    KeyDoc {
        key: "app.rors",
        description: "Versão do RoRs com a qual o projeto foi criado.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.1",
    },
    KeyDoc {
        key: "app.defaults_version",
        description: "Versão dos padrões do framework adotados pelo projeto. Atualize com `rors upgrade defaults`.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.1",
    },
    KeyDoc {
        key: "app.preset",
        description: "Preset usado na criação do projeto (fullstack, api, minimal ou preset de organização).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.1",
    },
    KeyDoc {
        key: "app.url",
        description: "Endereço público da aplicação (`https://loja.com`), base dos links enviados por e-mail (reset de senha). \
                      Precisa ser `http(s)://host[:porta][/caminho]`, sem consulta nem fragmento; fora de `development` e `test`, só `https`.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "server.host",
        description: "Endereço em que o servidor HTTP escuta.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.1",
    },
    KeyDoc {
        key: "server.port",
        description: "Porta do servidor HTTP. Use 0 para uma porta livre aleatória.",
        kind: "integer (0-65535)",
        reloadable: false,
        sensitive: false,
        since: "0.1",
    },
    KeyDoc {
        key: "server.shutdown_timeout",
        description: "Tempo máximo para drenar requisições em andamento ao encerrar.",
        kind: "duration",
        reloadable: false,
        sensitive: false,
        since: "0.1",
    },
    KeyDoc {
        key: "server.tls.cert",
        description: "Cadeia de certificados do HTTPS embutido, em PEM (o certificado do servidor primeiro), relativa à raiz do projeto ou absoluta. Com `server.tls.key`, o servidor passa a aceitar só HTTPS; vazia (padrão), serve HTTP, para ficar atrás de um proxy com TLS. Exige a feature `tls` do `rors` (`RORS-TLS-002`). Em Unix, o `SIGHUP` relê o certificado e a chave dos mesmos caminhos sem reiniciar (ADR 0244); trocar o caminho exige reiniciar.",
        kind: "string (caminho)",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "server.tls.key",
        description: "Chave privada do certificado, em PEM (PKCS#8, PKCS#1 ou SEC1), relativa à raiz do projeto ou absoluta. Deixe o arquivo fora do git e legível só pelo usuário do processo; a configuração guarda só o caminho.",
        kind: "string (caminho)",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "server.tls.min_version",
        description: "Versão mínima do TLS: `1.2` (padrão; o TLS 1.3 é preferido sempre que o cliente o oferece) ou `1.3`. O X25519MLKEM768 só existe no TLS 1.3: um cliente que negocia o 1.2 fica sem proteção pós-quântica. Sem clientes antigos, use `1.3`.",
        kind: "string (`1.2` | `1.3`)",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "server.tls.key_exchange",
        description: "Troca de chaves: `hybrid` (padrão: X25519MLKEM768, resistente a computadores quânticos, preferido, com X25519 e curvas NIST para clientes que não o oferecem) ou `hybrid_only` (recusa quem não oferece X25519MLKEM768; exige `min_version = \"1.3\"`).",
        kind: "string (`hybrid` | `hybrid_only`)",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "server.tls.handshake_timeout",
        description: "Prazo para o cliente concluir o handshake TLS (padrão `10s`, de `1s` a `60s`); conexões lentas são fechadas sem ocupar o servidor.",
        kind: "duração",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "server.tls.max_handshakes",
        description: "Handshakes TLS em andamento ao mesmo tempo (padrão `1024`, até `100000`). Acima disso, a conexão nova é fechada na hora, sem travar as que já estão sendo atendidas.",
        kind: "integer",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "server.tls.max_handshakes_per_ip",
        description: "Handshakes TLS em andamento ao mesmo tempo vindos de um mesmo IP (padrão `16`, até `server.tls.max_handshakes`): um host sozinho não ocupa todas as vagas. Atrás de um balanceador TCP (camada 4), todas as conexões chegam do IP dele; aumente o valor nesse caso.",
        kind: "integer",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.timeout",
        description: "Tempo máximo de processamento de uma requisição antes de responder 503.",
        kind: "duration",
        reloadable: true,
        sensitive: false,
        since: "0.1",
    },
    KeyDoc {
        key: "web.max_concurrent_requests",
        description: "Requisições atendidas ao mesmo tempo por processo (padrão 1024). Acima disso, a requisição recebe `503` (`RORS-WEB-503`) com `Retry-After: 1` na hora, sem esperar vaga: sob sobrecarga, o app recusa o excesso em vez de ficar lento para todos. O health check (`web.health_path`) não conta. `0` desliga o limite.",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.deprecations",
        description: "Prefixos depreciados `[[web.deprecations]]`, como uma versão antiga da API: `path` (prefixo literal, sem parâmetros `{id}`, comparado por segmento: `/api/v1` cobre `/api/v1/products`, não `/api/v10`), `since` (`AAAA-MM-DD`, UTC; obrigatório), `sunset` (`AAAA-MM-DD`, a partir de `since`; opcional) e `link` (URL `https://` ou `http://` da página de migração; opcional). Toda resposta no prefixo, inclusive as de erro, leva `Deprecation: @<segundos>` (RFC 9745), `Sunset` com a data HTTP (RFC 8594) e `Link: <url>; rel=\"deprecation\"`. Com prefixos aninhados, vale o mais longo. As operações do prefixo saem com `deprecated: true` no OpenAPI. A rota continua respondendo: desligá-la é tirar as actions. Lista vazia por padrão.",
        kind: "array de tabelas",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.idempotency.enabled",
        description: "`Idempotency-Key` em `POST` e `PATCH` (padrão `true`): a primeira requisição com a chave executa e a resposta (até 1 MiB, status abaixo de 500) fica guardada; uma repetição com a mesma chave e o mesmo corpo, do mesmo cliente (o mesmo `Authorization` e o mesmo cookie de sessão), recebe a resposta guardada com `Idempotent-Replayed: true`, sem executar a action de novo. A mesma chave com outro corpo é `422` (`RORS-WEB-007`); uma repetição enquanto a primeira ainda roda é `409` (`RORS-WEB-006`). A chave tem de 16 a 255 caracteres ASCII visíveis (`400` fora disso), e o corpo da requisição, até 1 MiB (`413`). Requisições sem o cabeçalho não mudam. O armazenamento é em memória, por processo. `false` desliga.",
        kind: "booleano",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.idempotency.ttl",
        description: "Quanto tempo a resposta de uma `Idempotency-Key` fica guardada (padrão `24h`, de 1 s a 7 dias).",
        kind: "duration",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.idempotency.store",
        description: "Onde ficam as chaves e as respostas da `Idempotency-Key`: `memory` (padrão, por processo) ou `database` (tabela `rors_idempotency`, compartilhada entre instâncias; exige `.database()` e uma migration com `rors::idempotency::create_idempotency_table`). No banco, uma execução em andamento reserva a chave pelo maior prazo das rotas mais 30s, e uma falha do banco é `503` (`RORS-WEB-009`).",
        kind: "\"memory\" | \"database\"",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.webhook_deliveries",
        description: "Onde ficam os ids das entregas de webhook já recebidas, lidos por `Webhook::first_delivery` (ADR 0362): `memory` (padrão, por processo, até 100 000 ids) ou `database` (tabela `rors_webhook_deliveries`, compartilhada entre instâncias; exige `.database()` e uma migration com `rors::webhook::create_webhook_deliveries_table`). Uma falha do armazenamento é `503` (`RORS-WEB-012`), e quem envia tenta de novo.",
        kind: "\"memory\" | \"database\"",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "web.idempotency.max_keys",
        description: "Chaves de idempotência guardadas ao mesmo tempo, por processo (padrão 10000, de 1 a 1000000). Cheio, as vencidas saem primeiro; sem nenhuma vencida, a requisição executa sem guardar a resposta, e um aviso vai para o log.",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.etag",
        description: "`ETag` forte (hash SHA-256 do corpo) nas respostas `200` de `GET` com corpo de até 1 MiB, e `304 Not Modified` sem corpo quando o `If-None-Match` da requisição traz a mesma etiqueta: o cliente não baixa de novo o que já tem (padrão `true`). Respostas com `ETag` próprio, com `Cache-Control: no-store` ou com corpo em stream passam sem ele. `false` desliga.",
        kind: "booleano",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.compression",
        description: "Gzip (nível 6) nas respostas `200` de texto (HTML, JSON, XML, JavaScript, SVG) de 1 KiB a 8 MiB quando o `Accept-Encoding` da requisição aceita, com `Vary: Accept-Encoding` (padrão `true`). Stream, SSE, `HEAD`, respostas com `Content-Encoding` próprio ou `Cache-Control: no-transform` passam intactas, e o `ETag` continua o do corpo sem compressão. `false` desliga, como quando a compressão fica num proxy ou CDN.",
        kind: "booleano",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "web.request_decompression",
        description: "Descomprime o corpo das requisições com `Content-Encoding: gzip` antes da sessão, da idempotência e da action, que recebem o corpo já sem compressão (padrão `false`). O corpo comprimido e o descomprimido respeitam o limite de corpo da rota (`body_limit` da action, ou 2 MiB): acima dele, `413` (`RORS-WEB-413`), sem descomprimir o resto. Outra codificação é `415` (`RORS-WEB-415`) e um gzip corrompido é `400` (`RORS-WEB-400`). Desligada, o corpo chega à action como veio, com o `Content-Encoding`.",
        kind: "booleano",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "jobs.queues",
        description: "Filas que o worker (`worker`, ou o `serve` com `jobs.worker_in_server`) processa, em ordem de prioridade: a primeira com jobs prontos é atendida antes (padrão `[\"default\", \"mailers\"]`; `mailers` é a fila de `deliver_later`). Nomes com letras ASCII minúsculas, dígitos, `_` e `-`.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "jobs.concurrency",
        description: "Jobs executados ao mesmo tempo por processo (padrão `5`, de 1 a 256). Cada job que usa o banco ocupa uma conexão: mantenha abaixo de `database.pool.max_connections`, ainda mais com `jobs.worker_in_server`, em que o HTTP divide o mesmo pool (o worker avisa no log ao iniciar).",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "jobs.poll_interval",
        description: "Intervalo entre consultas à tabela `rors_jobs` quando não há jobs prontos (padrão `1s`, de `10ms` a `1m`).",
        kind: "duração",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "jobs.timeout",
        description: "Prazo de uma execução de job (padrão `5m`); acima dele, a tentativa falha (`RORS-JOB-004`) e o job volta à fila com espera crescente.",
        kind: "duração",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "jobs.lock_timeout",
        description: "Depois deste tempo sem terminar, um job em execução é considerado de um worker que caiu e volta à fila (padrão `30m`). Precisa ser maior que `jobs.timeout`.",
        kind: "duração",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "jobs.worker_in_server",
        description: "O `serve` também roda um worker no mesmo processo (padrão `false`; use o comando `worker` em produção para escalar à parte). Exige `.jobs()`.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "jobs.scheduler_in_worker",
        description: "O worker (e o `serve` com `jobs.worker_in_server`) também roda o agendador, que enfileira os jobs com `#[job(cron = \"…\")]` no horário (padrão `true`). Vários processos podem rodá-lo juntos: cada horário é enfileirado uma vez só. Com `false`, rode o comando `scheduler` à parte.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "jobs.shutdown_timeout",
        description: "No desligamento (Ctrl+C, SIGTERM), quanto o worker espera os jobs em execução (padrão `20s`, até `1h`; use menos que o prazo do orquestrador antes do SIGKILL). Depois disso, interrompe os jobs e os devolve à fila sem gastar a tentativa.",
        kind: "duração",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "i18n.default_locale",
        description: "Idioma padrão das mensagens (padrão `pt-BR`): usado quando nem `?locale`, nem a sessão, nem o `Accept-Language` pedem um idioma disponível, e quando falta uma chave. Com `.i18n(..)`, precisa existir em `config/locales/<idioma>/`, ou o boot falha (`RORS-I18N-001`).",
        kind: "string (idioma)",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "i18n.query_param",
        description: "Parâmetro de query que escolhe o idioma da requisição (padrão `locale`: `?locale=en`), antes da sessão e do `Accept-Language`. Um valor que não é um idioma carregado é ignorado. Vazio desliga.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "i18n.session_key",
        description: "Chave da sessão com o idioma preferido do usuário (padrão `locale`), gravado por `locale.remember(&session)`; vale depois de `?locale` e antes do `Accept-Language`. Vazio desliga, e `remember` responde `RORS-I18N-005`.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "cache.store",
        description: "Onde o `.cache()` guarda os valores (ADR 0462): `memory` (padrão), na memória do processo, que cada instância tem a sua e perde ao reiniciar; `database` (ADR 0463), na tabela `rors_cache` do banco da aplicação, compartilhada entre as instâncias (precisa de `.database()` antes de `.cache()` e da tabela criada por `rors::cache::create_cache_table` numa migration); ou `null`, que não guarda nada (todo `fetch` calcula de novo), para desligar o cache sem mudar o código. Outro valor impede o boot (`RORS-CACHE-001`).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "cache.max_entries",
        description: "Mais valores guardados ao mesmo tempo (padrão `10000`, de 1 a 10 milhões). Cheio, o `memory` tira primeiro os vencidos e depois os que venceriam antes. No `database` (ADR 0463), o mesmo acontece na purga, a cada 256 gravações de cada processo, e entre uma purga e outra a tabela passa do limite por algumas linhas. Fora da faixa impede o boot (`RORS-CACHE-001`).",
        kind: "integer",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "cache.max_value_bytes",
        description: "Maior valor aceito, em bytes, depois de convertido em JSON (padrão `1048576`, 1 MiB; de 1 byte a 64 MiB). Um valor maior não é guardado: `put` recusa com `RORS-CACHE-003`, e `fetch` devolve o valor calculado sem guardá-lo. Fora da faixa impede o boot (`RORS-CACHE-001`).",
        kind: "integer",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "cache.timeout",
        description: "Prazo de cada operação do serviço `database` (ADR 0479), padrão `1s`, de `1ms` a `1m`: o cache não pode custar mais que o cálculo. Estourado, `get`, `put` e `delete` falham com `RORS-CACHE-006`, e o `fetch` calcula o valor, registra a falha no log (`warn`) e não grava. Fora da faixa, o boot falha (`RORS-CACHE-001`). O `memory` e o `null` não esperam por nada.",
        kind: "duration",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "cache.scope_by_tenant",
        description: "Separa as chaves do cache por tenant (ADR 0477): dentro de um escopo de tenant (a camada `Tenant` da requisição, um job ou `with_tenant`), a chave guardada ganha o prefixo `tenant:<id>:`, e o mesmo `fetch(\"painel\")` guarda um valor por tenant. Sem escopo, ou em `across_tenants`, a chave é a da aplicação. O prefixo `tenant:` fica reservado e é recusado nas chaves (`RORS-CACHE-002`), e o limite de 250 bytes vale para a chave com o prefixo. `false` desliga: a chave é a mesma para todos os tenants, e o que os separa precisa estar na chave.",
        kind: "bool",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "cache.single_flight",
        description: "Junta as chamadas simultâneas do `fetch` para a mesma chave vazia, dentro do processo (ADR 0464; padrão `true`): a primeira calcula e guarda, e as outras esperam por ela e leem o valor guardado, em vez de repetir a consulta cara ao mesmo tempo. Se a primeira não guardou (erro, valor grande demais, cancelada), cada uma das outras calcula. Com `false`, toda chamada sem valor calcula. Não vale no `null`.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.service",
        description: "Onde o `.storage()` guarda os arquivos (ADR 0431): `disk` (padrão), na pasta `storage.root`; `s3`, num bucket do AWS S3 ou compatível, configurado em `[storage.s3]` (ADR 0443); ou `memory`, que perde tudo ao reiniciar e só vale em `development` e `test`. Outro valor impede o boot (`RORS-STOR-001`).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.root",
        description: "Pasta dos arquivos do serviço `disk` (padrão `storage`), relativa à raiz do projeto ou absoluta, como um volume montado. Sem `..`; o boot cria a pasta e recusa uma que não consegue criar (`RORS-STOR-001`). Fica fora do controle de versão.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.max_object_bytes",
        description: "Maior arquivo aceito por `put`, em bytes (padrão `26214400`, 25 MiB; de 1 a 5 GiB). Acima disso, `put` recusa com `RORS-STOR-003` antes de gravar, e `get` recusa um arquivo maior que o limite.",
        kind: "integer",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.s3.bucket",
        description: "Bucket dos arquivos do serviço `s3` (ADR 0443). Obrigatório com `storage.service = \"s3\"`: de 3 a 63 caracteres entre letras minúsculas, dígitos, `.` e `-`, começando e terminando em letra ou dígito. Inválido ou vazio impede o boot (`RORS-STOR-001`).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.s3.region",
        description: "Região do bucket, usada na assinatura SigV4 e no endereço padrão (padrão `us-east-1`). O R2 usa `auto`.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.s3.endpoint",
        description: "Endereço do serviço compatível com S3 (`https://<conta>.r2.cloudflarestorage.com`, `https://fly.storage.tigris.dev`). Vazio usa `https://s3.<region>.amazonaws.com`. Precisa ser `https://`; `http://` só em `development` e `test`, como um MinIO local, ou com `storage.s3.allow_insecure_http` para um host da rede interna. Sem usuário, senha, consulta nem fragmento.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.s3.path_style",
        description: "Põe o bucket no caminho (`<endpoint>/<bucket>/<chave>`) em vez do host (`<bucket>.<host>`), padrão `false`. Ligue para o MinIO e para buckets com `.` no nome, cujo host não bate com o certificado.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.s3.allow_insecure_http",
        description: "Aceita um `storage.s3.endpoint` `http://` em `production`, padrão `false`. Só vale para um host da rede interna: um nome sem ponto que começa por letra (o serviço `seaweedfs` de um Docker Compose), `localhost` ou um IP privado ou de loopback. Os arquivos trafegam sem criptografia entre o app e o bucket; o boot avisa no log.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.s3.ca_file",
        description: "Arquivo PEM com as CAs em que o cliente do S3 confia no `endpoint` `https://` (ADR 0475), para um S3 com certificado de uma CA própria, como um SeaweedFS ou MinIO na rede interna; relativo à raiz do projeto. Vazio (padrão): as raízes públicas embutidas. Com ele, só as CAs do arquivo valem, e as públicas deixam de valer. Conferido no boot: o arquivo precisa ter ao menos um certificado, e a chave é recusada com um `endpoint` `http://`.",
        kind: "string (caminho)",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.s3.public_endpoint",
        description: "Endereço do bucket nas URLs assinadas (`presigned_download`, `presigned_upload`), o que o navegador usa; vazio (padrão) usa `storage.s3.endpoint`. Para um bucket na rede interna (`allow_insecure_http`), um domínio `https://` que o proxy repassa ao bucket mantendo o `Host`, como `https://arquivos.loja.com`: a assinatura vale para esse host. Precisa ser `https://` fora de `development` e `test`; sem usuário, senha, caminho nem consulta.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.s3.access_key_id",
        description: "Id da chave de acesso ao bucket. Obrigatório com o serviço `s3`; defina por `RORS__STORAGE__S3__ACCESS_KEY_ID`, nunca no `rors.toml` versionado.",
        kind: "string",
        reloadable: false,
        sensitive: true,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.s3.secret_access_key",
        description: "Segredo da chave de acesso, que assina as requisições (SigV4, ADR 0442). Obrigatório com o serviço `s3`; defina por `RORS__STORAGE__S3__SECRET_ACCESS_KEY`, nunca no `rors.toml` versionado.",
        kind: "string",
        reloadable: false,
        sensitive: true,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.s3.timeout",
        description: "Prazo de cada operação no bucket, da conexão ao fim do corpo (padrão `30s`, de `1s` a `10m`). Estourado, a operação falha com `RORS-STOR-004`.",
        kind: "duration",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "storage.s3.part_size",
        description: "Tamanho de cada parte do envio em partes do serviço `s3`, em bytes (padrão `8388608`, 8 MiB; de 5 MiB a 512 MiB; ADR 0448). Uma gravação em *streaming* (`put_stream`, upload) maior que isto vai em partes, com só uma parte na memória de cada vez; menor, vai num `PUT` só. O prazo de cada parte é o maior entre `storage.s3.timeout` e o tempo de enviá-la a 1 MiB/s. Fora da faixa, o boot recusa (`RORS-STOR-001`).",
        kind: "integer",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "mailer.delivery",
        description: "Como os e-mails saem: `auto` (padrão: arquivos `.eml` em `development`, cada um com uma cópia `.json` lida pelo painel `/_rors/mail`; memória em `test`; recusa nos demais ambientes), `file`, `memory` ou `smtp`. Fora de `development` e `test`, só `smtp` é aceito.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "mailer.from",
        description: "Remetente padrão dos e-mails, como `\"Loja <nao-responda@loja.com>\"`. Obrigatório com `.mailer()`.",
        kind: "string (endereço)",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "mailer.file_dir",
        description: "Pasta, relativa à raiz do projeto, onde `delivery = \"file\"` grava cada e-mail como `.eml` (padrão `tmp/mails`). Os arquivos podem conter links com token: não os versione.",
        kind: "string (caminho)",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "mailer.smtp.host",
        description: "Servidor SMTP (obrigatório com `delivery = \"smtp\"`).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "mailer.smtp.port",
        description: "Porta do SMTP (padrão `587`; use `465` com `tls = \"tls\"`).",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "mailer.smtp.tls",
        description: "TLS do SMTP: `starttls` (padrão, obrigatório; a conexão falha se o servidor não oferecer), `tls` (TLS desde a conexão) ou `none` (texto puro, só em `development` e `test`, para um servidor local como o Mailpit, ou com `mailer.smtp.allow_insecure_plaintext`). O certificado é sempre verificado.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "mailer.smtp.ca_file",
        description: "Arquivo PEM com as CAs em que o mailer confia no servidor SMTP (ADR 0476), para um servidor com certificado de uma CA própria; relativo à raiz do projeto. Vazio (padrão): as raízes públicas embutidas. Com ele, só as CAs do arquivo valem, com `tls = \"starttls\"` ou `\"tls\"`. Conferido no boot: o arquivo precisa ter ao menos um certificado que sirva como CA, e a chave é recusada com `tls = \"none\"`.",
        kind: "string (caminho)",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "mailer.smtp.allow_insecure_plaintext",
        description: "Aceita `mailer.smtp.tls = \"none\"` em `production`, padrão `false`. Só vale para um servidor da rede interna (um nome sem ponto como o `mailpit` de um Docker Compose, `localhost` ou um IP privado) e sem `mailer.smtp.username`, porque a senha iria aberta. Os e-mails trafegam sem criptografia até o servidor; o boot avisa no log.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "mailer.smtp.username",
        description: "Usuário do SMTP; vazio: sem autenticação.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "metrics.enabled",
        description: "Liga o endpoint de métricas Prometheus (padrão `true`): duração e quantidade de requisições por rota e requisições em andamento.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "metrics.path",
        description: "Caminho do endpoint de métricas (padrão `/metrics`). Fora do acesso permitido, responde `404`.",
        kind: "string (caminho)",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "metrics.token",
        description: "Token que libera as métricas em `Authorization: Bearer <token>`, de qualquer origem (pelo menos 32 caracteres). Sensível: defina por `RORS__METRICS__TOKEN`. É o jeito de ler atrás de um proxy.",
        kind: "string",
        reloadable: false,
        sensitive: true,
        since: "0.5",
    },
    KeyDoc {
        key: "metrics.allow_networks",
        description: "Redes (IP ou CIDR) que leem as métricas sem token (padrão: nenhuma, só o token libera). Só vale para conexões diretas: com um cabeçalho de proxy (`X-Forwarded-For`, `Forwarded`, `Via`…) ou vinda de `security.rate_limit.trusted_proxies`, só o token libera. Não use a própria máquina (`127.0.0.1`) se um proxy local repassa tráfego externo. Redes que cobrem tudo (`0.0.0.0/0`) são recusadas.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "webhooks.<nome>.secret",
        description: "Segredo compartilhado com quem envia os webhooks da fonte `<nome>` (ADR 0361), usado como chave do HMAC-SHA256. Obrigatório, com pelo menos 32 bytes; defina por `RORS__WEBHOOKS__<NOME>__SECRET`, nunca no `rors.toml` versionado. Sem a fonte configurada, o boot recusa a action que recebe `Webhook` dela (`RORS-WEB-011`).",
        kind: "string",
        reloadable: false,
        sensitive: true,
        since: "0.6",
    },
    KeyDoc {
        key: "webhooks.<nome>.header",
        description: "Cabeçalho com a assinatura `t=<segundos unix>,v1=<hex>` (padrão `webhook-signature`); o HMAC é do texto `<t>.<corpo>`. Vários `v1=` são aceitos durante a troca do segredo.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "webhooks.<nome>.tolerance",
        description: "Diferença máxima, para mais ou para menos, entre o `t` assinado e o relógio do servidor (padrão `5m`, de `1s` a `1h`). Fora dela, a entrega é recusada como repetição (`401 RORS-WEB-010`).",
        kind: "duração",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "webhooks.<nome>.remember",
        description: "Por quanto tempo o id de uma entrega da fonte é lembrado por `Webhook::first_delivery` (padrão `72h`, de `1m` a `30d`): uma nova tentativa de quem envia, com o mesmo id, dentro do prazo, devolve `false`. Use pelo menos o prazo de novas tentativas de quem envia.",
        kind: "duração",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "outgoing_webhooks.<nome>.url",
        description: "URL que recebe os webhooks enviados ao destino `<nome>` (ADR 0426), por `POST` com o corpo JSON. Obrigatória, `https://` (o `http://` só vale em `development` e `test`), sem usuário e senha. Sensível, porque muitas URLs de webhook levam um token: defina por `RORS__OUTGOING_WEBHOOKS__<NOME>__URL`. A entrega recusa um host que resolve para loopback, rede privada, link-local ou outro endereço que não é público (`RORS-HOOK-002`), salvo com `allow_private_networks`.",
        kind: "string",
        reloadable: false,
        sensitive: true,
        since: "0.6",
    },
    KeyDoc {
        key: "outgoing_webhooks.<nome>.secret",
        description: "Segredo combinado com quem recebe os webhooks do destino `<nome>` (ADR 0426), a chave do HMAC-SHA256 da assinatura. Obrigatório, com pelo menos 32 bytes; defina por `RORS__OUTGOING_WEBHOOKS__<NOME>__SECRET`, nunca no `rors.toml` versionado.",
        kind: "string",
        reloadable: false,
        sensitive: true,
        since: "0.6",
    },
    KeyDoc {
        key: "outgoing_webhooks.<nome>.header",
        description: "Cabeçalho com a assinatura `t=<segundos unix>,v1=<hex>`, o HMAC-SHA256 de `<t>.<corpo>` (padrão `webhook-signature`), o mesmo formato que `Webhook<S>` confere na entrada. Cada tentativa assina de novo, com o horário dela. Cabeçalhos que a entrega já manda ou que mudam o enquadramento (`host`, `content-length`, `content-type`, `transfer-encoding`, `connection`, `user-agent`, `webhook-id`, `webhook-event` e afins) são recusados.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "outgoing_webhooks.<nome>.timeout",
        description: "Prazo de cada tentativa de entrega, da resolução do host aos cabeçalhos da resposta (padrão `10s`, de `1s` a `1m`). Estourado, a tentativa falha (`RORS-HOOK-003`) e o job tenta de novo.",
        kind: "duração",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "outgoing_webhooks.<nome>.allow_private_networks",
        description: "Aceita uma URL cujo host resolve para loopback, rede privada ou outro endereço que não é público (padrão `false`). Desligado, a entrega recusa o destino (`RORS-HOOK-002`), contra SSRF. Ligado, link-local e os metadados de nuvem (`169.254.169.254`) continuam recusados. Fora de `development` e `test`, o boot registra o destino no log de auditoria (`RORS-HOOK-005`). Ligue só para um destino interno conhecido, ou nos testes com um servidor local.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "panel.enabled",
        description: "Liga o painel de desenvolvimento (padrão `true`). Mesmo ligado, ele só existe em `development` e `test`, e só responde a conexões diretas do loopback; nos demais casos o caminho responde `404`.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "panel.path",
        description: "Caminho do painel (padrão `/_rors`). Os e-mails capturados ficam em `<path>/mail`. A API em JSON fica em `<path>/api/requests`, `<path>/api/routes`, `<path>/api/jobs`, `<path>/api/migrations` e `<path>/api/mail`.",
        kind: "string (caminho)",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "panel.max_requests",
        description: "Requisições recentes que o painel guarda em memória (padrão `200`, de 1 a 10000). As mais antigas saem primeiro.",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "mailer.smtp.password",
        description: "Senha do SMTP. Sensível: defina por `RORS__MAILER__SMTP__PASSWORD`, não em arquivo versionado.",
        kind: "string",
        reloadable: false,
        sensitive: true,
        since: "0.5",
    },
    KeyDoc {
        key: "mailer.smtp.timeout",
        description: "Prazo para conectar e para cada comando SMTP (padrão `10s`).",
        kind: "duração",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "frontend.kind",
        description: "Frontend da aplicação: `none` (padrão, sem páginas) ou `react` (Bridge + React + Vite, `rors::Page`). `leptos` e `htmx` são planejados.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "frontend.entry",
        description: "Entrada do Vite, como aparece no manifest (padrão `src/main.tsx`, relativa a `web/`).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "frontend.build_dir",
        description: "Pasta da saída do `vite build`, relativa à raiz do projeto e dentro dela (padrão `public/build`, sem `.` nem `..`, `RORS-VIEW-001`). Só a subpasta `assets/` é servida, em `/build/assets/`. Fora de `development` e `test`, o manifest `.vite/manifest.json` precisa existir no boot (`RORS-VIEW-002`).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "frontend.dev_server",
        description: "URL do servidor de desenvolvimento do Vite (ex.: `http://localhost:5173`); vazio = usa o manifest. Só é aceito em `development` e `test` (`RORS-VIEW-001`), e a CSP passa a permitir essa origem.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "frontend.generated_dir",
        description: "Pasta, relativa à raiz do projeto, em que `rors contracts` grava `contracts.ts` (tipos de `#[derive(Contract)]`) e `routes.ts` (rotas tipadas). Padrão `web/src/generated`; sem `.` nem `..`.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "frontend.root_id",
        description: "`id` do elemento em que o React monta a página (padrão `app`).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "frontend.lang",
        description: "Atributo `lang` do `<html>` do shell das páginas (padrão `pt-BR`).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "frontend.budget.page_js",
        description: "Orçamento de JavaScript de cada página (ex.: `\"150KB\"`; `KB`/`MB` em potências de 1000, `KiB`/`MiB` de 1024; de 1 byte a 1 GiB). O `rors build` soma, pelo manifest do Vite, os arquivos `.js` que a entrada `frontend.entry` e cada página (entrada dinâmica) carregam pelos `imports` estáticos, sem compressão, e falha com `RORS-VIEW-006` se uma passar. Vazio (padrão) desliga.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "frontend.budget.measure",
        description: "Como o `rors build` mede cada arquivo nos orçamentos `page_js` e `page_css`: `raw` (padrão, o tamanho no disco) ou `gzip` (o tamanho comprimido com gzip no nível 6, perto do que a rede transfere). Outro valor é recusado ao carregar a configuração.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "frontend.budget.page_css",
        description: "Orçamento de CSS de cada página, no formato de `frontend.budget.page_js`. O `rors build` soma, pelo manifest do Vite, o `css` e os arquivos `.css` da entrada, da página e dos `imports` estáticos das duas, sem compressão, e falha com `RORS-VIEW-006` se uma passar. Vazio (padrão) desliga.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "web.health_path",
        description: "Caminho do health check de liveness.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.1",
    },
    KeyDoc {
        key: "web.ready_path",
        description: "Caminho do readiness (padrão `/ready`): `200` com o banco acessível e as migrations aplicadas, `503` com uma verificação falhando ou durante o desligamento. Responde só o nome e o estado de cada verificação, sem detalhes do erro (que vão para o log).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.ready_timeout",
        description: "Prazo de cada verificação do readiness (padrão `3s`, de `100ms` a `30s`); estourado, a verificação conta como falha.",
        kind: "duração",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.openapi_path",
        description: "Caminho do documento OpenAPI 3.1 das actions em `/api` (padrão `/api/openapi.json`), servido só quando há alguma, em `development` e `test` (nos demais ambientes, com `web.openapi_public`); vazio desliga. O documento lista as rotas de `/api`, os parâmetros e os tipos, e publica a primeira linha do `///` de cada action e o `///` dos contratos e dos seus campos.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.openapi_docs_path",
        description: "Caminho da página HTML que mostra o documento OpenAPI (padrão `/api/docs`): operações, parâmetros, respostas e esquemas, montada no servidor, sem JavaScript, com link para o `web.openapi_path`. É servida quando o documento é (em `development` e `test`, ou com `web.openapi_public`); vazio desliga.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.openapi_public",
        description: "Serve o OpenAPI (`web.openapi_path`) também fora de `development` e `test`, como em produção (padrão `false`). Ligue só depois de conferir que o `///` das actions em `/api` e dos contratos que elas usam pode ser lido por qualquer pessoa.",
        kind: "bool",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "web.request_id_header",
        description: "Header usado para propagar o identificador da requisição.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.1",
    },
    KeyDoc {
        key: "web.traceparent",
        description: "Lê o `traceparent` (W3C Trace Context) da requisição (padrão `true`): um cabeçalho válido da versão `00` põe o `trace_id` no span `request` dos logs, e o extrator `TraceContext` continua aquele trace nas chamadas de saída, com o `tracestate` recebido (validado; inválido ou acima de 32 membros ou 512 bytes, é descartado), e dá o `baggage` (W3C Baggage; inválido ou acima de 64 membros ou 8192 bytes, é descartado). Um cabeçalho inválido é ignorado. `false` ignora todos, e cada `TraceContext` abre um trace novo.",
        kind: "bool",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "log.level",
        description: "Filtro de logs no formato do tracing (ex.: `info`, `rors_web=debug,info`).",
        kind: "string",
        reloadable: true,
        sensitive: false,
        since: "0.1",
    },
    KeyDoc {
        key: "log.format",
        description: "Formato dos logs: `pretty` (desenvolvimento) ou `json` (produção).",
        kind: "\"pretty\" | \"json\"",
        reloadable: false,
        sensitive: false,
        since: "0.1",
    },
    KeyDoc {
        key: "log.filter_fields",
        description: "Campos dos logs cujo valor sai como `[FILTERED]`: os que têm no nome um destes textos, sem diferenciar maiúsculas (padrão: `password`, `token`, `secret`, `authorization`, `api_key`, `cpf` e `card_number`). Vale para os eventos e spans no terminal, em `pretty` e `json`, e para as linhas do painel e do `logs_tail`. Cada item tem letras ASCII, dígitos ou `_`, até 64 itens; a lista substitui o padrão, e vazia desliga.",
        kind: "string[]",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "log.callsite_limit",
        description: "Mais eventos de log por segundo de cada callsite (cada `tracing::info!(..)` do código, padrão 200). O excedente é descartado antes de ser formatado, no terminal e no painel, e um aviso no alvo `rors.log` resume a cada segundo quantos foram descartados e de onde. Cada callsite tem o próprio contador, e o alvo `rors.audit` nunca é descartado. `0` desliga; no máximo 1000000.",
        kind: "integer",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "log.debug_sample",
        description: "Amostra dos eventos `debug` e `trace`: só 1 de cada N de cada callsite é gravado (o 1º, o N+1º…), antes do `log.callsite_limit`; `info` e acima e o alvo `rors.audit` passam todos. Padrão `1` (grava todos); o `config/production.toml` gerado usa `10`. De 1 a 1000000.",
        kind: "integer",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "database.url",
        description: "URL de conexão com o banco (`postgres://…` ou `sqlite://…`). Vazia: aplicação sem banco. \
                      Sensível: defina por `RORS__DATABASE__URL`, não em arquivo versionado.",
        kind: "string (URL)",
        reloadable: false,
        sensitive: true,
        since: "0.3",
    },
    KeyDoc {
        key: "database.reader_url",
        description: "URL de uma réplica de leitura, do mesmo banco que `database.url`, usada por `db.reader()` e `ctx.db().reader()` (ADR 0157). Vazia (padrão): as leituras vão para o primário. Usa o mesmo `[database.pool]` e as mesmas exigências de TLS. Sensível: defina por `RORS__DATABASE__READER_URL`.",
        kind: "string (URL)",
        reloadable: false,
        sensitive: true,
        since: "0.5",
    },
    KeyDoc {
        key: "database.sqlite_journal_mode",
        description: "Modo do journal dos bancos SQLite em arquivo (ADR 0473), aplicado a cada conexão (`PRAGMA journal_mode`). `wal` (padrão): quem lê não espera quem escreve, e uma conexão aberta antes de uma migration enxerga as tabelas novas mesmo com outra conexão escrevendo; cria os arquivos `-wal` e `-shm` ao lado do banco e exige disco local (não funciona em sistema de arquivos de rede). `delete`: o journal de reversão, em que quem escreve tranca o arquivo. Um banco existente muda de modo na primeira conexão. Não se aplica ao SQLite em memória nem ao PostgreSQL.",
        kind: "string (`wal`, `delete`)",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "database.sticky_reads",
        description: "Leituras no primário depois de uma escrita (*sticky reads*, ADR 0207), só com `database.reader_url`: numa requisição que não é `GET`, `HEAD` ou `OPTIONS`, `db.reader()` usa o primário, e a resposta leva o cookie `__Host-rors_primary`, que mantém as leituras do mesmo cliente no primário por este prazo, enquanto a réplica alcança (padrão `5s`, até `5m`). `0s` desliga: `db.reader()` sempre usa a réplica.",
        kind: "duração (`\"5s\"`)",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "database.allow_insecure_tls",
        description: "Fora de `development` e `test`, o PostgreSQL remoto exige `sslmode=verify-full` ou `verify-ca` na URL. `true` desliga essa exigência (tráfego e senha podem ser lidos ou alterados na rede).",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.3",
    },
    KeyDoc {
        key: "database.dump_schema",
        description: "Regenera `db/schema.rs` a partir do banco depois de `db migrate` e `db rollback` no ambiente `development`, quando o projeto tem `db/migrations/` (código-fonte presente). O arquivo é lido por `sql!` na compilação. `false` desliga; `db schema` continua disponível.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "database.allow_drop",
        description: "Permite `db drop` e `db reset`, que apagam o banco inteiro, em qualquer ambiente. Desligado (padrão), esses comandos só rodam em `development` e `test`, num build de depuração e com o banco nesta máquina (SQLite, ou PostgreSQL por socket ou loopback); nos demais casos falham com `RORS-DB-022`. **Destrutivo:** só vale por variável de ambiente, numa execução pontual (`RORS__DATABASE__ALLOW_DROP=true`); gravada em arquivo, é recusada.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "database.n_plus_one",
        description: "Detector de N+1: o mesmo `SELECT` repetido `database.n_plus_one_threshold` vezes numa requisição. `auto` (padrão) avisa em `development`, falha em `test` e desliga nos demais; `warn` avisa no log (`rors.n_plus_one`, `RORS-DB-020`) e marca no painel; `raise` responde `500` com `RORS-DB-020`; `off` não mede.",
        kind: "string (`auto`, `warn`, `raise`, `off`)",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "database.migration_lock_timeout",
        description: "Quanto cada migration espera por um lock de tabela no PostgreSQL antes de desistir (`lock_timeout`, ADR 0339; padrão `10s`, até `10m`). Enquanto um `ALTER TABLE` espera o lock, as consultas que chegam depois dele na mesma tabela também esperam: o prazo curto evita que uma transação longa da aplicação pare o app. Passado o prazo, a migration é desfeita (`RORS-DB-040`) e pode ser rodada de novo. Vale também para cada lote de `db data` (ADR 0341): o lote é desfeito (`RORS-DB-041`) e a próxima execução retoma do mesmo cursor. `0s` desliga. No SQLite, não se aplica.",
        kind: "duração (`\"10s\"`)",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "database.n_plus_one_threshold",
        description: "Execuções do mesmo `SELECT` (mesmo SQL, valores diferentes) numa requisição que marcam um provável N+1 (padrão `5`, de 2 a 1000).",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "database.pool.max_connections",
        description: "Número máximo de conexões abertas no pool (mínimo 1).",
        kind: "integer",
        reloadable: false,
        sensitive: false,
        since: "0.3",
    },
    KeyDoc {
        key: "database.pool.min_connections",
        description: "Conexões mantidas abertas mesmo ociosas (não pode passar de `max_connections`).",
        kind: "integer",
        reloadable: false,
        sensitive: false,
        since: "0.3",
    },
    KeyDoc {
        key: "database.pool.acquire_timeout",
        description: "Tempo máximo de espera por uma conexão livre do pool antes de falhar.",
        kind: "duration",
        reloadable: false,
        sensitive: false,
        since: "0.3",
    },
    KeyDoc {
        key: "database.pool.idle_timeout",
        description: "Tempo após o qual uma conexão ociosa acima de `min_connections` é fechada.",
        kind: "duration",
        reloadable: false,
        sensitive: false,
        since: "0.3",
    },
    KeyDoc {
        key: "security.csrf.enabled",
        description: "Recusa requisições que mudam estado (POST, PUT, PATCH, DELETE) vindas de outra origem, por `Sec-Fetch-Site` e `Origin` (`403 RORS-SEC-002`). Requisições sem esses cabeçalhos (clientes que não são navegadores) e com `Authorization: Bearer` sem `Cookie` passam. Desligar fora de `development` e `test` exige `security.allow_insecure.csrf`.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.cors.origins",
        description: "Origens de outro site que o navegador deixa ler as respostas (CORS), no formato `https://host[:porta]`, ou `[\"*\"]` para qualquer origem sem credenciais. Vazio (padrão) desliga o CORS: nenhum cabeçalho `Access-Control-*` é enviado. Escritas de outra origem continuam passando pelo CSRF (`Authorization: Bearer` ou `security.csrf.trusted_origins`). Origem inválida impede o boot (`RORS-SEC-004`).",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.cors.paths",
        description: "Prefixos de path em que o CORS vale, por segmento (`/api` cobre `/api/x`, não `/apix`). Padrão `[\"/\"]`.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.cors.methods",
        description: "Métodos que outra origem pode usar, respondidos no preflight. Padrão `[\"GET\", \"POST\", \"PUT\", \"PATCH\", \"DELETE\"]`.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.cors.headers",
        description: "Cabeçalhos que outra origem pode enviar, respondidos no preflight. Padrão `[\"authorization\", \"content-type\"]`; um preflight que pede outro cabeçalho fica sem permissão.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.cors.expose_headers",
        description: "Cabeçalhos de resposta que o JavaScript da outra origem pode ler (`Access-Control-Expose-Headers`), como `x-total-count` ou `etag`. Padrão `[]`: só os cabeçalhos simples (`Content-Type`, `Cache-Control` e afins). `*` e `set-cookie` não são aceitos (`RORS-SEC-004`): liste os nomes.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.cors.credentials",
        description: "Envia `Access-Control-Allow-Credentials: true`, e o navegador manda os cookies da aplicação nas requisições de outra origem (padrão `false`). Com `true`, `*` em `origins` impede o boot, e cada origem precisa estar também em `security.csrf.trusted_origins` (`RORS-SEC-004`).",
        kind: "bool",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.cors.max_age",
        description: "Quanto o navegador guarda a resposta do preflight (`Access-Control-Max-Age`). Padrão `10m`; no máximo `24h`.",
        kind: "duration",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.csrf.trusted_origins",
        description: "Origens de outro site aceitas em requisições que mudam estado, no formato `https://host[:porta]` (sem path).",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.csrf.skip",
        description: "Paths isentos da proteção contra CSRF, cada um com motivo obrigatório: `[[security.csrf.skip]] path = \"/webhooks\"`, `reason = \"assinado por HMAC\"`. Um path cobre os que estão abaixo dele; `/` é recusado (use `security.csrf.enabled`).",
        kind: "array de tabelas",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.csrf.token",
        description: "Token sincronizado contra CSRF (padrão `true`): requisições `POST`, `PUT`, `PATCH` e `DELETE` que trazem o cookie da sessão ou o do segredo precisam enviar o token em `X-XSRF-TOKEN` ou `X-CSRF-Token` (`403 RORS-SEC-007`). O token vai mascarado no cookie `security.csrf.cookie_name`, que o axios do Inertia devolve sozinho. Isenções de `security.csrf.skip` e `Authorization: Bearer` sem cookie também valem aqui.",
        kind: "booleano",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.csrf.cookie_name",
        description: "Cookie legível pelo JavaScript com o token mascarado (padrão `XSRF-TOKEN`, o nome que o axios lê).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.csrf.secret_cookie_name",
        description: "Cookie `HttpOnly` com o segredo do token (padrão `__Host-rors_csrf`). Com `security.session.secure = false`, use um nome sem `__Host-`.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.session.store",
        description: "Onde as sessões ficam: `memory` (padrão; somem ao reiniciar e não são compartilhadas entre instâncias) ou `database` (tabela `rors_sessions`, criada por uma migration com `rors::auth::create_sessions_table`; exige `.database()`). Um `dyn SessionStore` registrado com `.provide(..)` tem precedência sobre os dois.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.session.cookie_name",
        description: "Cookie da sessão (padrão `__Host-rors_session`), com `HttpOnly`, `Path=/` e sem `Domain`. Guarda um token aleatório de 256 bits; o armazenamento só conhece o SHA-256 dele.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.session.secure",
        description: "`Secure` nos cookies de sessão e de CSRF (padrão `true`; navegadores aceitam em `http://localhost`). `false` só em `development` e `test`, e então os nomes não podem usar `__Host-` (`RORS-SEC-004`).",
        kind: "booleano",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.session.same_site",
        description: "`SameSite` dos cookies: `lax` (padrão) ou `strict`. `none` é recusado (`RORS-SEC-004`).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.session.idle_timeout",
        description: "Sessão sem requisições por mais que isto expira (padrão `12h`).",
        kind: "duração",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.session.max_age",
        description: "Duração máxima de uma sessão, contada da criação ou do último `login` (padrão `7d`); também é o `Max-Age` do cookie.",
        kind: "duração",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.session.max_memory_sessions",
        description: "Sessões no armazenamento em memória, usado quando nenhum `dyn SessionStore` foi registrado (padrão `50000`; até ~4 KiB de valores cada). Cheio, descarta as expiradas, depois as anônimas e as usadas há mais tempo, um décimo de cada vez. Em memória, as sessões somem ao reiniciar e não são compartilhadas entre instâncias.",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.headers.enabled",
        description: "Aplica os cabeçalhos de segurança a toda resposta: CSP, `X-Content-Type-Options: nosniff`, `Referrer-Policy`, `Cross-Origin-Opener-Policy` e, fora de `development` e `test`, HSTS. Desligar fora desses ambientes exige `security.allow_insecure.headers`.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.headers.csp",
        description: "Valor de `Content-Security-Policy`. `{nonce}` vira o nonce da requisição (extrator `CspNonce`). O padrão é estrito: scripts só com nonce e `strict-dynamic`. Vazio desliga a CSP, o que fora de `development` e `test` exige `security.allow_insecure.csp`.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.headers.hsts",
        description: "Valor de `Strict-Transport-Security`, enviado fora de `development` e `test` e validado em todos os ambientes. Vazio desliga.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.headers.referrer_policy",
        description: "Valor de `Referrer-Policy`.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.headers.csp_report_path",
        description: "Caminho que recebe os relatórios de violação da CSP (padrão `/_rors/csp-report`), acrescentado à política como `report-uri`. O endpoint aceita `POST` com até 16 KiB, responde sempre `204`, registra no log `rors.csp` só a diretiva, a origem bloqueada e o path da página (no máximo 10 linhas por segundo) e conta `rors_csp_violations_total{directive}` no `/metrics`. Fica isento de CSRF, porque o navegador envia o relatório com os cookies. Vazio desliga; sem CSP, não é montado.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.headers.trusted_types",
        description: "Trusted Types (padrão `false`): acrescenta `require-trusted-types-for 'script'` à CSP, e o navegador recusa atribuir texto a `innerHTML`, `eval` e afins sem passar por uma política. Exige a CSP ligada (`RORS-SEC-004`). Confira antes as bibliotecas do frontend: as que escrevem HTML direto param de funcionar.",
        kind: "bool",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.headers.coep",
        description: "Valor de `Cross-Origin-Embedder-Policy`: `require-corp` (todo recurso de outra origem precisa de CORP ou CORS) ou `credentialless` (recursos de outra origem sem CORS são pedidos sem cookies). Junto do `Cross-Origin-Opener-Policy: same-origin`, que já é enviado, isola a página (`crossOriginIsolated`). Vazio (padrão) desliga: com ele ligado, imagens, fontes e scripts de outra origem sem esses cabeçalhos param de carregar. Outro valor impede o boot (`RORS-SEC-004`).",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.headers.permissions_policy",
        description: "Valor de `Permissions-Policy` (padrão: nega `accelerometer`, `camera`, `geolocation`, `gyroscope`, `magnetometer`, `microphone`, `payment` e `usb`). Para usar um recurso, troque o `()` dele, ex.: `geolocation=(self)`. Vazio desliga o cabeçalho. Validado em todos os ambientes.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.allow_insecure.csrf",
        description: "Motivo para desligar `security.csrf` fora de `development` e `test`. Vazio (padrão) impede o boot com a proteção desligada (`RORS-SEC-003`); preenchido, o boot registra um aviso. Lido só de arquivos e do código: vindo de variável de ambiente, é ignorado com aviso.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.allow_insecure.headers",
        description: "Motivo para desligar `security.headers` fora de `development` e `test`. Vazio (padrão) impede o boot com os cabeçalhos desligados (`RORS-SEC-003`). Lido só de arquivos e do código.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.allow_insecure.csp",
        description: "Motivo para deixar `security.headers.csp` vazio fora de `development` e `test`. Vazio (padrão) impede o boot sem CSP (`RORS-SEC-003`). Lido só de arquivos e do código.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.authz.reads_by_id",
        description: "O que o `rors check authz` faz com as leituras (`GET`) com `{id}` no caminho que não decidem acesso: sem `Load<R, P>`, `authorize!(..)?;` nem `skip_authz`. `warn` (padrão) as lista como aviso; `deny` faz o `check authz` falhar com `RORS-SEC-022`, e o `rors verify` também, no CI.",
        kind: "string (`warn`, `deny`)",
        reloadable: false,
        sensitive: false,
        since: "0.6",
    },
    KeyDoc {
        key: "security.rate_limit.enabled",
        description: "Limita requisições por GCRA em memória local; acima do limite, `429 RORS-SEC-005` com `Retry-After`, `RateLimit-Policy` e `RateLimit`. Desligar fora de `development` e `test` exige `security.allow_insecure.rate_limit`.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.rate_limit.trusted_proxies",
        description: "Proxies (IP ou CIDR, ex.: `10.0.0.0/8`) cujo `X-Forwarded-For` (ou `Forwarded`, conforme `security.rate_limit.forwarded_header`) é aceito para descobrir o IP do cliente, no limite de requisições e no extrator `ClientIp`. Vazio (padrão): vale o IP da conexão, e o cabeçalho é ignorado.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.rate_limit.forwarded_header",
        description: "O cabeçalho em que os proxies de `trusted_proxies` registram o cliente: `x-forwarded-for` (padrão) ou `forwarded` (RFC 7239, o parâmetro `for=` de cada elemento). Só o escolhido é lido, da direita para a esquerda, no limite de requisições e no extrator `ClientIp`; o outro é ignorado, porque um proxy que só acrescenta a um deles repassa o outro como o cliente o escreveu. Um `for=` oculto (`_nome`) ou `unknown` encerra a leitura no último proxy confiável.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.rate_limit.max_keys",
        description: "Mais chaves (IPs, tokens…) acompanhadas por regra. Cheia, a tabela descarta as chaves já liberadas (no máximo uma varredura por segundo) e, se ainda faltar espaço, uma chave qualquer, que recomeça com a cota cheia; toda chave nova é contada.",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.rate_limit.ipv6_prefix",
        description: "Endereços IPv6 contam pela rede deste tamanho (padrão `64`, de 32 a 128): quem tem um `/64` não escapa do limite trocando de endereço. IPv4 conta por endereço.",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.rate_limit.rules",
        description: "Regras `[[security.rate_limit.rules]]` com `name` (letras ASCII, dígitos, `_`, `.`, `-`), `path` (prefixo ASCII, padrão `/`), `methods` (vazio = todos; `GET` cobre também `HEAD`), `key` (`ip`, `path`, `token` (o Bearer, só como hash), `user` (o usuário da sessão, `Session::subject`, só como hash: a regra é conferida com a sessão carregada e só nas requisições com alguém logado), `tenant` (o id que o `ResolveTenant` do app resolveu: a regra é conferida depois da resolução e só nas requisições com tenant; sem `.tenant::<T>()` no app, o boot falha com `RORS-SEC-004`), `header:<nome>` (`authorization`, `proxy-authorization`, `cookie` e `x-api-key` só como hash), `query:<nome>` (os valores do parâmetro da query string, decodificados e só como hash); padrão `[\"ip\"]`), `limit` (`N/s`, `N/min`, `N/h`, `N/d`), `burst` (requisições seguidas aceitas com a cota cheia; padrão: o `N`) `action` (nome de uma action, ex.: `account.login`: a regra vale só para o método e a rota dela, no lugar de `path` e `methods`, e uma action que não existe impede o boot) e `penalty` (`none`, o padrão, ou `exponential`: o estouro bloqueia a chave por uma janela do `limit`, cada novo estouro dobra o bloqueio até 24 h, e um período sem estouros do tamanho do último bloqueio zera a contagem). Toda regra que casa se aplica, e uma recusa não consome cota das outras. Definir a lista substitui a padrão (`global`, `300/min` por IP); lista vazia equivale a desligar o limite. O health check (`web.health_path`) é isento. Sem o cabeçalho de uma chave `header:` (ou o parâmetro de uma `query:`), a parte vale `-`; esses valores vêm do cliente, então combine `header:` e `query:` com `ip`.",
        kind: "array de tabelas",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.password.memory_kib",
        description: "Memória do Argon2id por hash de senha, em KiB (padrão OWASP: 19456 = 19 MiB). Fora de `development` e `test`, os parâmetros precisam atender ao mínimo da OWASP (memória ≥ 7168 e memória × iterações ≥ 35840), senão o boot falha (`RORS-SEC-006`).",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.password.iterations",
        description: "Iterações do Argon2id (padrão OWASP: 2), de 1 a 64. Hashes antigos com parâmetros diferentes são marcados para refazer (`Verification::ValidNeedsRehash`).",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.password.parallelism",
        description: "Vias do Argon2id (padrão: 1), de 1 a 16.",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.password.max_concurrent",
        description: "Quantos hashes de senha `hash_async` e `verify_async` calculam ao mesmo tempo (`0`, o padrão, = número de CPUs; até 1024). Os demais esperam a vez: limita o pico de memória (cada hash usa `memory_kib`) e de CPU sob muitos logins simultâneos.",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "security.allow_insecure.rate_limit",
        description: "Motivo para desligar `security.rate_limit` fora de `development` e `test` (ex.: limite aplicado no gateway). Vazio (padrão) impede o boot com o limite desligado (`RORS-SEC-003`). Lido só de arquivos e do código.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "architecture.enforce_boundaries",
        description: "Quando uma violação das fronteiras entre fatias (`rors check boundaries`, `RORS-ARCH-*`) falha o `rors verify`: `true` sempre, `false` nunca (só aviso, inclusive no CI). Sem a chave, aviso localmente e falha no CI. O `rors new` grava `true`. Lida só do `rors.toml`; valor inválido conta como `true` com aviso `RORS-ARCH-007`.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "architecture.default_slice_level",
        description: "`level` (1 a 5) do `slice.toml` criado pelos geradores de fatia (`rors new`, `generate slice`, `model`, `resource`, `scaffold`, `auth`). Padrão 1. Lida só do `rors.toml`; valor inválido usa 1 com aviso `RORS-ARCH-007`.",
        kind: "integer",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.permissions.default",
        description: "Perfil do `rors mcp`: `read` (padrão: consulta, verificação e geradores em simulação) ou `develop` (grava com geradores e migra o banco de desenvolvimento). Lida só do `rors.toml` (outras camadas são ignoradas com aviso). Valor inválido cai para `read` com aviso `RORS-AI-003`; `rors mcp --profile` só restringe.",
        kind: "string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.mcp.audit",
        description: "Registra cada chamada de ferramenta do `rors mcp` em `.rors/ai/audit.jsonl` (ferramenta, argumentos sem segredos, resultado, cliente e horário). Lida só do `rors.toml`. Padrão `true`.",
        kind: "boolean",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.mcp.tools.disable",
        description: "Ferramentas do `rors mcp` desligadas neste projeto (ex.: `[\"db_migrate\", \"generate\"]`): somem do `tools/list` e a chamada é negada com `RORS-AI-014` e registrada como `denied`. Lida só do `rors.toml`; nome desconhecido gera aviso `RORS-AI-003`. Padrão: lista vazia.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.skills.disable",
        description: "Skills (oficiais ou do projeto) desligadas neste projeto (ex.: `[\"rors-page\"]`): saem de `rors ai skills`, dos prompts do `rors mcp` e do `rors ai sync`, que apaga a cópia instalada em `.claude/skills/` se não foi editada à mão. Lida só do `rors.toml`; nome desconhecido gera aviso `RORS-AI-003`. Padrão: lista vazia.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.budgets.max_file_lines",
        description: "Orçamento de linhas por arquivo `.rs` de `src/`: acima dele, a etapa `budgets` do `rors verify` avisa com `RORS-AI-015` (nunca falha). Lida só do `rors.toml`; `0` desliga; valor inválido usa o padrão com aviso `RORS-AI-003`. Padrão `400`.",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.budgets.max_fn_lines",
        description: "Orçamento de linhas por função em `src/` (da assinatura ao fim do corpo; `#[test]` e `#[cfg(test)]` não contam): acima dele, a etapa `budgets` do `rors verify` avisa com `RORS-AI-016` (nunca falha). Lida só do `rors.toml`; `0` desliga; valor inválido usa o padrão com aviso `RORS-AI-003`. Padrão `60`.",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.budgets.max_complexity",
        description: "Orçamento de complexidade ciclomática por função em `src/` (1 + cada `if`, laço, braço de `match` além do primeiro, `&&` e `||`; testes não contam): acima dele, a etapa `budgets` do `rors verify` avisa com `RORS-AI-018` (nunca falha). Lida só do `rors.toml`; `0` desliga; valor inválido usa o padrão com aviso `RORS-AI-003`. Padrão `15`.",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.budgets.context_default_tokens",
        description: "Orçamento padrão, em tokens, do pacote de contexto (`rors ai context` sem `--budget` e `context_pack` sem `budget`). Lida só do `rors.toml`; valor fora de 1000 a 400000 usa o padrão com aviso `RORS-AI-003`. Padrão `30000`.",
        kind: "inteiro",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "verify.skip",
        description: "Etapas do `rors verify` desligadas: saem como `skipped` com o motivo no relatório, e o `rors ai report` lista quais são (docs/17 §17.6). Nomes: `fmt`, `clippy`, `test`, `config`, `authz`, `security`, `boundaries`, `migrations`, `i18n`, `contracts`, `web`, `quality`, `context`, `budgets` e `memory`. A `protected` não pode ser pulada. Nome desconhecido é ignorado com aviso `RORS-CFG-002`. Lida só do `rors.toml`. Padrão `[]`.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.quality.require_tests_for",
        description: "Tipos de mudança que pedem teste da fatia no mesmo diff, conferidos na etapa `quality` do `rors verify` desde a base (`--impact`, `RORS_VERIFY_BASE` ou `HEAD`): `command` (arquivo com action que não é `GET`), `policy` (`policies.rs`, `policy.rs`) e `domain` (`domain.rs`, `domain/`). Sem teste, aviso `RORS-AI-020`; nunca falha. `[]` desliga; item desconhecido é ignorado com aviso `RORS-AI-003`. Lida só do `rors.toml`. Padrão `[\"command\", \"policy\", \"domain\"]`.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.memory.dirs",
        description: "Pastas lidas pela busca de memórias (`memory_search` e `rors ai context`). A pasta `.rors/ai/memory` é lida sempre; as demais trazem ADRs (`.md`, fora o `README.md`) como resultados do tipo `decision`, que também só entram por padrão depois de revisados. `[\".rors/ai/memory\"]` desliga os ADRs. Caminhos relativos à raiz, sem `..`, `\\` nem glob, até 8; entrada inválida é ignorada com aviso `RORS-AI-003`. Lida só do `rors.toml`. Padrão `[\".rors/ai/memory\", \"docs/decisions\"]`.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.memory.stale_check",
        description: "Confere, na etapa `memory` do `rors verify`, se as `refs` das memórias ainda existem (`RORS-AI-012`). `false` deixa na etapa só as memórias inválidas; o `rors ai memory check` e a busca continuam marcando e escondendo as obsoletas. Lida só do `rors.toml`; valor que não é booleano usa o padrão com aviso `RORS-AI-003`. Padrão `true`.",
        kind: "booleano",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.adapters",
        description: "Ferramentas de IA para as quais o `rors ai sync` instala adaptadores: `agents-md` e `claude` estão sempre ativos; `copilot` grava `.github/copilot-instructions.md` e `cursor` grava `.cursor/rules/rors.mdc`, ambos apontando para o `AGENTS.md`; os demais nomes são os adaptadores do projeto, em `.rors/ai/adapters/<nome>.toml` (`path` e `text`; `rors ai adapters add`). Lida só do `rors.toml`; nome desconhecido ou definição inválida geram aviso `RORS-AI-003`. Padrão: nenhum adaptador extra.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.protected.paths",
        description: "Zonas protegidas por caminho (globs: `**` atravessa pastas, `*` e `?` ficam num segmento), como `[\"**/policies.rs\", \"src/features/accounts/**\"]`. Com a seção `[ai.protected]` presente, a etapa `protected` do `rors verify` falha com `RORS-AI-001` para alteração desde a base (`--impact <ref>`, `RORS_VERIFY_BASE` ou `HEAD`) sem `Approved-By:` em todos os commits que a trazem; o `rors.toml` é sempre protegido. Lida só do `rors.toml`. Padrão: sem a seção, nada é protegido.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.protected.patterns",
        description: "Trechos que tornam protegida uma alteração em qualquer arquivo quando aparecem numa linha acrescentada (ex.: `[\"skip_authz =\", \"#[csrf(skip\", \"drop_table\"]`). Mesmas regras de aprovação de `ai.protected.paths`. Lida só do `rors.toml`.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
    KeyDoc {
        key: "ai.protected.owners",
        description: "Revisores obrigatórios das zonas protegidas (`@pessoa`, `@org/time` ou e-mail). Com a lista, o `rors ai sync` mantém em `.github/CODEOWNERS` um bloco com o `rors.toml` e cada `ai.protected.paths` para esses revisores, ao fim do arquivo (vale a última regra), e a etapa `context` do `rors verify` avisa com `RORS-AI-017` quando o bloco fica para trás. Lida só do `rors.toml`. Padrão: sem revisores, sem bloco.",
        kind: "array de string",
        reloadable: false,
        sensitive: false,
        since: "0.5",
    },
];

// ---------------------------------------------------------------------------------------------
// Origem dos valores
// ---------------------------------------------------------------------------------------------

/// De onde veio um valor de configuração.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Padrão do framework.
    Default,
    /// Arquivo TOML (caminho relativo à raiz do projeto, quando possível).
    File(PathBuf),
    /// Variável de ambiente.
    Env(String),
    /// Definido por código ou pela linha de comando.
    Override,
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Default => write!(f, "padrão do framework (defaults {})", crate::DEFAULTS_VERSION),
            Source::File(path) => write!(f, "{}", path.display().to_string().replace('\\', "/")),
            Source::Env(var) => write!(f, "variável de ambiente {var}"),
            Source::Override => f.write_str("definido por código ou linha de comando"),
        }
    }
}

/// Uma camada que definiu um valor.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub source: Source,
    pub value: Value,
}

/// Uma chave folha com seu valor efetivo e a camada que o definiu.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigEntry {
    pub key: String,
    pub value: Value,
    pub source: Source,
}

// ---------------------------------------------------------------------------------------------
// Erros
// ---------------------------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("não foi possível ler {path}: {err}")]
    Io {
        path: PathBuf,
        #[source]
        err: std::io::Error,
    },
    #[error("erro de sintaxe em {path}: {message}")]
    Parse { path: PathBuf, message: String },
    #[error("[RORS-CFG-001] chave desconhecida `{key}` (definida em {origin}){hint}")]
    UnknownKey { key: String, origin: Source, suggestion: Option<String>, hint: String },
    #[error("[RORS-CFG-002] configuração inválida: {0}")]
    Invalid(String),
    #[error("[RORS-CFG-003] seção [settings] inválida: {0}")]
    Settings(String),
}

impl ConfigError {
    fn unknown_key(key: String, origin: Source, suggestion: Option<String>) -> Self {
        let hint = suggestion.as_ref().map(|s| format!(". Você quis dizer `{s}`?")).unwrap_or_default();
        ConfigError::UnknownKey { key, origin, suggestion, hint }
    }
}

// ---------------------------------------------------------------------------------------------
// Carregamento
// ---------------------------------------------------------------------------------------------

/// Carrega a configuração de um projeto, camada por camada.
#[derive(Debug, Clone)]
pub struct ConfigLoader {
    root: PathBuf,
    env: Option<String>,
    env_vars: Option<Vec<(String, String)>>,
    overrides: Vec<(String, Value)>,
}

impl ConfigLoader {
    /// `root` é a raiz do projeto (onde fica o `rors.toml`).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), env: None, env_vars: None, overrides: Vec::new() }
    }

    /// Força o ambiente (por padrão: `RORS_ENV` ou `development`).
    pub fn env(mut self, env: impl Into<String>) -> Self {
        self.env = Some(env.into());
        self
    }

    /// Usa estas variáveis de ambiente em vez das do processo (útil em testes).
    pub fn env_vars<I, K, V>(mut self, vars: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        self.env_vars = Some(vars.into_iter().map(|(k, v)| (k.into(), v.into())).collect());
        self
    }

    /// Define um valor com a maior precedência (código ou linha de comando).
    pub fn set(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.overrides.push((key.into(), value.into()));
        self
    }

    pub fn load(self) -> Result<Config, ConfigError> {
        let vars = self.env_vars.clone().unwrap_or_else(|| std::env::vars().collect());

        let env = self
            .env
            .clone()
            .or_else(|| vars.iter().find(|(k, _)| k == ENV_VAR).map(|(_, v)| v.clone()))
            .filter(|e| !e.trim().is_empty())
            .unwrap_or_else(|| "development".into());

        let defaults = match Value::try_from(FrameworkConfig::default()) {
            Ok(Value::Table(t)) => t,
            _ => unreachable!("FrameworkConfig sempre serializa como tabela"),
        };

        let mut merged = Table::new();
        let mut origins: BTreeMap<String, Vec<Layer>> = BTreeMap::new();
        merge(&mut merged, defaults.clone(), "", &Source::Default, &mut origins);

        // Arquivos
        let files = [
            self.root.join("rors.toml"),
            self.root.join("config").join("default.toml"),
            self.root.join("config").join(format!("{env}.toml")),
        ];
        for path in files {
            if let Some(table) = read_toml(&path)? {
                let rel = path.strip_prefix(&self.root).unwrap_or(&path).to_path_buf();
                merge(&mut merged, table, "", &Source::File(rel), &mut origins);
            }
        }

        // Variáveis de ambiente
        let mut env_layers: Vec<_> = vars
            .iter()
            .filter_map(|(k, v)| k.strip_prefix(ENV_PREFIX).map(|rest| (k.clone(), rest.to_owned(), v.clone())))
            .collect();
        env_layers.sort();
        for (var, rest, raw) in env_layers {
            let path: Vec<String> = rest.split("__").map(|s| s.to_ascii_lowercase()).collect();
            if path.iter().any(|s| s.is_empty()) {
                continue;
            }
            let table = nested_table(&path, parse_env_value(&raw));
            merge(&mut merged, table, "", &Source::Env(var), &mut origins);
        }

        // Overrides
        for (key, value) in self.overrides {
            let path: Vec<String> = key.split('.').map(str::to_owned).collect();
            let table = nested_table(&path, value);
            merge(&mut merged, table, "", &Source::Override, &mut origins);
        }

        validate_keys(&merged, &defaults, &origins)?;

        let framework_table: Table = merged
            .iter()
            .filter(|(k, _)| FRAMEWORK_SECTIONS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let framework = FrameworkConfig::deserialize(Value::Table(framework_table))
            .map_err(|e| ConfigError::Invalid(e.to_string()))?;
        validate_framework(&framework, &env)?;

        Ok(Config { env, root: self.root, framework, merged, origins })
    }
}

/// `[web.idempotency]` (ADR 0167): limites que mantêm a memória do armazenamento sob controle.
/// `[webhooks.<nome>]` (ADR 0361): nome, segredo, cabeçalho e tolerância utilizáveis.
fn validate_webhooks(sources: &BTreeMap<String, WebhookSection>) -> Result<(), ConfigError> {
    for (name, source) in sources {
        let invalid = |msg: String| ConfigError::Invalid(format!("`webhooks.{name}`: {msg}"));
        let valid_name = !name.is_empty()
            && name.len() <= 64
            && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !valid_name {
            return Err(invalid("o nome da fonte usa só letras minúsculas, dígitos e `_` (até 64)".into()));
        }
        if source.secret.len() < MIN_WEBHOOK_SECRET_BYTES {
            return Err(invalid(format!(
                "`secret` precisa de pelo menos {MIN_WEBHOOK_SECRET_BYTES} bytes; defina-o por `RORS__WEBHOOKS__{}__SECRET` com o segredo que quem envia usa",
                name.to_ascii_uppercase()
            )));
        }
        if header_token(&source.header).is_none() {
            return Err(invalid(format!("`header = \"{}\"` não é um nome de cabeçalho HTTP válido", source.header)));
        }
        let tolerance = source.tolerance.as_duration();
        if tolerance < std::time::Duration::from_secs(1) || tolerance > MAX_WEBHOOK_TOLERANCE {
            return Err(invalid(format!("`tolerance = \"{}\"` precisa ficar entre 1s e 1h", source.tolerance)));
        }
        if !WEBHOOK_REMEMBER_RANGE.contains(&source.remember.as_duration()) {
            return Err(invalid(format!("`remember = \"{}\"` precisa ficar entre 1m e 30d", source.remember)));
        }
    }
    Ok(())
}

/// `[outgoing_webhooks.<nome>]` (ADR 0426): nome, URL, segredo, cabeçalho e prazo utilizáveis.
/// Uma URL `http://` só vale em `development` e `test`.
fn validate_outgoing_webhooks(
    destinations: &BTreeMap<String, OutgoingWebhookSection>,
    env: &str,
) -> Result<(), ConfigError> {
    for (name, dest) in destinations {
        let invalid = |msg: String| ConfigError::Invalid(format!("`outgoing_webhooks.{name}`: {msg}"));
        let valid_name = !name.is_empty()
            && name.len() <= 64
            && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !valid_name {
            return Err(invalid("o nome do destino usa só letras minúsculas, dígitos e `_` (até 64)".into()));
        }
        let upper = name.to_ascii_uppercase();
        if let Err(problem) = outgoing_url_problem(&dest.url, env) {
            return Err(invalid(format!("`url` {problem}; defina-a por `RORS__OUTGOING_WEBHOOKS__{upper}__URL`")));
        }
        if dest.secret.len() < MIN_WEBHOOK_SECRET_BYTES {
            return Err(invalid(format!(
                "`secret` precisa de pelo menos {MIN_WEBHOOK_SECRET_BYTES} bytes; defina-o por \
                 `RORS__OUTGOING_WEBHOOKS__{upper}__SECRET` com o segredo combinado com quem recebe"
            )));
        }
        match header_token(&dest.header) {
            None => {
                return Err(invalid(format!("`header = \"{}\"` não é um nome de cabeçalho HTTP válido", dest.header)));
            }
            Some(name) if RESERVED_OUTGOING_HEADERS.contains(&name.as_str()) => {
                return Err(invalid(format!(
                    "`header = \"{}\"` é um cabeçalho que a entrega já manda ou que muda o enquadramento \
                     da requisição; use outro nome, como `webhook-signature`",
                    dest.header
                )));
            }
            Some(_) => {}
        }
        if !OUTGOING_WEBHOOK_TIMEOUT_RANGE.contains(&dest.timeout.as_duration()) {
            return Err(invalid(format!("`timeout = \"{}\"` precisa ficar entre 1s e 1m", dest.timeout)));
        }
    }
    Ok(())
}

/// O que impede a URL de um destino de webhooks enviados (ADR 0426): vazia, sem `https://`
/// (o `http://` vale em `development` e `test`), com usuário e senha, sem host, longa ou com
/// espaços. A forma completa é conferida de novo na entrega.
fn outgoing_url_problem(url: &str, env: &str) -> Result<(), String> {
    if url.is_empty() {
        return Err("é obrigatória".into());
    }
    if url.len() > 2048 || !url.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("precisa ter até 2048 caracteres ASCII, sem espaços".into());
    }
    let rest = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(rest), _) => rest,
        (None, Some(rest)) if matches!(env, "development" | "test") => rest,
        (None, Some(_)) => {
            return Err(format!("usa `http://`, que só vale em development e test (ambiente `{env}`); use `https://`"));
        }
        (None, None) => return Err("precisa começar com `https://`".into()),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return Err("não pode levar usuário nem senha (`usuario:senha@`); autentique pela assinatura".into());
    }
    if authority.is_empty() || authority.starts_with(':') {
        return Err("não tem host".into());
    }
    Ok(())
}

/// O nome do cabeçalho em minúsculas, se for um `token` do HTTP (RFC 9110 §5.6.2).
/// Cabeçalhos que a entrega de webhooks já manda ou que mudam o enquadramento da requisição:
/// não servem para a assinatura (ADR 0426).
const RESERVED_OUTGOING_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "content-type",
    "transfer-encoding",
    "connection",
    "te",
    "trailer",
    "upgrade",
    "keep-alive",
    "proxy-connection",
    "user-agent",
    "webhook-id",
    "webhook-event",
];

/// `esquema://host[:porta]` de uma URL, sem caminho, query nem usuário: o que dá para mostrar
/// de uma URL de webhook, que costuma levar token.
fn url_origin(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return if url.is_empty() { String::new() } else { "****".into() };
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    format!("{scheme}://{host}/****")
}

fn header_token(name: &str) -> Option<String> {
    let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
    (!name.is_empty() && name.len() <= 64 && name.bytes().all(token)).then(|| name.to_ascii_lowercase())
}

fn validate_idempotency(section: &IdempotencySection) -> Result<(), ConfigError> {
    let ttl = section.ttl.as_duration();
    if ttl < std::time::Duration::from_secs(1) || ttl > std::time::Duration::from_secs(7 * 24 * 3600) {
        return Err(ConfigError::Invalid(format!(
            "`web.idempotency.ttl = \"{}\"` precisa ficar entre 1s e 7d",
            section.ttl
        )));
    }
    if !matches!(section.store.as_str(), "memory" | "database") {
        return Err(ConfigError::Invalid(format!(
            "`web.idempotency.store = \"{}\"` não existe; use `memory` ou `database`",
            section.store
        )));
    }
    if !(1..=1_000_000).contains(&section.max_keys) {
        return Err(ConfigError::Invalid(format!(
            "`web.idempotency.max_keys = {}` precisa ficar entre 1 e 1000000",
            section.max_keys
        )));
    }
    Ok(())
}

/// `log.filter_fields` (ADR 0197): nomes simples, para a comparação ser previsível.
fn validate_filter_fields(names: &[String]) -> Result<(), ConfigError> {
    if names.len() > MAX_FILTER_FIELDS {
        return Err(ConfigError::Invalid(format!(
            "`log.filter_fields` tem {} itens; o máximo é {MAX_FILTER_FIELDS}",
            names.len()
        )));
    }
    for name in names {
        if name.is_empty() || name.len() > 64 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(ConfigError::Invalid(format!(
                "`log.filter_fields` tem {name:?}: cada item precisa ter de 1 a 64 letras ASCII, dígitos ou `_` (ex.: \"password\")"
            )));
        }
    }
    Ok(())
}

/// `[[web.deprecations]]` (ADR 0164): prefixos, datas e links que viram cabeçalhos válidos.
fn validate_deprecations(rules: &[Deprecation]) -> Result<(), ConfigError> {
    let invalid = |i: usize, msg: String| ConfigError::Invalid(format!("`web.deprecations[{i}]`: {msg}"));
    for (i, rule) in rules.iter().enumerate() {
        let path_ok = rule.path.starts_with('/')
            && rule.path.len() <= 256
            && rule.path.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'?' | b'#' | b'{' | b'}'));
        if !path_ok {
            return Err(invalid(
                i,
                format!(
                    "`path = {:?}` precisa ser um prefixo literal: começar com `/`, sem espaços, `?`, `#` nem parâmetros (`{{id}}`), até 256 caracteres",
                    rule.path
                ),
            ));
        }
        let Some(since) = rule.since_days() else {
            return Err(invalid(
                i,
                format!("`since = {:?}` precisa ser uma data `AAAA-MM-DD` a partir de 1970", rule.since),
            ));
        };
        if !rule.sunset.is_empty() {
            match rule.sunset_days() {
                None => {
                    return Err(invalid(
                        i,
                        format!("`sunset = {:?}` precisa ser uma data `AAAA-MM-DD` ou vazio", rule.sunset),
                    ));
                }
                Some(sunset) if sunset < since => {
                    return Err(invalid(
                        i,
                        format!("`sunset` ({}) vem antes de `since` ({})", rule.sunset, rule.since),
                    ));
                }
                Some(_) => {}
            }
        }
        let link_ok = rule.link.is_empty()
            || ((rule.link.starts_with("https://") || rule.link.starts_with("http://"))
                && rule.link.len() <= 2048
                && rule.link.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'<' | b'>' | b'"')));
        if !link_ok {
            return Err(invalid(
                i,
                format!("`link = {:?}` precisa ser uma URL `https://` ou `http://` sem espaços nem `<>\"`", rule.link),
            ));
        }
    }
    Ok(())
}

/// Regras entre chaves que o tipo sozinho não expressa.
fn validate_framework(framework: &FrameworkConfig, env: &str) -> Result<(), ConfigError> {
    validate_app_url(&framework.app.url, env)?;
    validate_tls(&framework.server.tls)?;
    validate_metrics(&framework.metrics, &framework.web.health_path)?;
    validate_ready(&framework.web, &framework.metrics)?;
    validate_panel(&framework.panel, &framework.web, &framework.metrics)?;
    validate_deprecations(&framework.web.deprecations)?;
    validate_idempotency(&framework.web.idempotency)?;
    validate_webhooks(&framework.webhooks)?;
    validate_outgoing_webhooks(&framework.outgoing_webhooks, env)?;
    if !matches!(framework.web.webhook_deliveries.as_str(), "memory" | "database") {
        return Err(ConfigError::Invalid(format!(
            "`web.webhook_deliveries = \"{}\"` não existe; use `memory` ou `database`",
            framework.web.webhook_deliveries
        )));
    }
    framework.frontend.budget.page_js_bytes().map_err(ConfigError::Invalid)?;
    framework.frontend.budget.page_css_bytes().map_err(ConfigError::Invalid)?;
    if framework.database.sticky_reads.as_duration() > std::time::Duration::from_secs(300) {
        return Err(ConfigError::Invalid(format!(
            "`database.sticky_reads = \"{}\"` passa de 5m; use um prazo próximo do atraso da réplica, ou `0s` para desligar",
            framework.database.sticky_reads
        )));
    }
    if framework.database.migration_lock_timeout.as_duration() > std::time::Duration::from_secs(600) {
        return Err(ConfigError::Invalid(format!(
            "`database.migration_lock_timeout = \"{}\"` passa de 10m; use alguns segundos, ou `0s` para desligar",
            framework.database.migration_lock_timeout
        )));
    }
    validate_filter_fields(&framework.log.filter_fields)?;
    if !(1..=1_000_000).contains(&framework.log.debug_sample) {
        return Err(ConfigError::Invalid(format!(
            "`log.debug_sample = {}` precisa ficar entre 1 (grava todos) e 1000000",
            framework.log.debug_sample
        )));
    }
    if framework.log.callsite_limit > 1_000_000 {
        return Err(ConfigError::Invalid(format!(
            "`log.callsite_limit = {}` precisa ficar entre 0 (desligado) e 1000000",
            framework.log.callsite_limit
        )));
    }
    // O semáforo do limite não aceita qualquer `usize`; um milhão já é mais que um processo atende.
    if framework.web.max_concurrent_requests > 1_000_000 {
        return Err(ConfigError::Invalid(format!(
            "`web.max_concurrent_requests = {}` precisa ficar entre 0 (desligado) e 1000000",
            framework.web.max_concurrent_requests
        )));
    }
    if !(2..=1000).contains(&framework.database.n_plus_one_threshold) {
        return Err(ConfigError::Invalid("`database.n_plus_one_threshold` precisa ficar entre 2 e 1000".into()));
    }
    let pool = &framework.database.pool;
    if pool.max_connections == 0 {
        return Err(ConfigError::Invalid("`database.pool.max_connections` precisa ser pelo menos 1".into()));
    }
    if pool.min_connections > pool.max_connections {
        return Err(ConfigError::Invalid(format!(
            "`database.pool.min_connections` ({}) é maior que `database.pool.max_connections` ({}); \
             reduza o mínimo ou aumente o máximo",
            pool.min_connections, pool.max_connections
        )));
    }
    Ok(())
}

/// `web.ready_path`: caminho fixo e próprio; `web.ready_timeout` numa faixa útil.
fn validate_ready(web: &WebSection, metrics: &MetricsSection) -> Result<(), ConfigError> {
    let path = web.ready_path.as_str();
    if !path.starts_with('/') || path.len() < 2 || path.contains(['{', '}', '*', '?', '#', ' ']) {
        return Err(ConfigError::Invalid(format!(
            "`web.ready_path` ({path:?}) precisa ser um caminho fixo como \"/ready\""
        )));
    }
    if path == web.health_path || (metrics.enabled && path == metrics.path) {
        return Err(ConfigError::Invalid(
            "`web.ready_path` precisa ser diferente de `web.health_path` e de `metrics.path`".into(),
        ));
    }
    let openapi = web.openapi_path.as_str();
    if !openapi.is_empty() {
        if !openapi.starts_with('/') || openapi.len() < 2 || openapi.contains(['{', '}', '*', '?', '#', ' ']) {
            return Err(ConfigError::Invalid(format!(
                "`web.openapi_path` ({openapi:?}) precisa ser um caminho fixo como \"/api/openapi.json\" (ou vazio, para desligar)"
            )));
        }
        if openapi == web.health_path || openapi == path || (metrics.enabled && openapi == metrics.path) {
            return Err(ConfigError::Invalid(
                "`web.openapi_path` precisa ser diferente de `web.health_path`, `web.ready_path` e `metrics.path`"
                    .into(),
            ));
        }
    }
    let docs = web.openapi_docs_path.as_str();
    if !docs.is_empty() {
        if !docs.starts_with('/') || docs.len() < 2 || docs.contains(['{', '}', '*', '?', '#', ' ']) {
            return Err(ConfigError::Invalid(format!(
                "`web.openapi_docs_path` ({docs:?}) precisa ser um caminho fixo como \"/api/docs\" (ou vazio, para desligar)"
            )));
        }
        if docs == web.health_path || docs == path || docs == openapi || (metrics.enabled && docs == metrics.path) {
            return Err(ConfigError::Invalid(
                "`web.openapi_docs_path` precisa ser diferente de `web.health_path`, `web.ready_path`, `web.openapi_path` e `metrics.path`"
                    .into(),
            ));
        }
    }
    let timeout = web.ready_timeout.as_duration();
    if timeout < std::time::Duration::from_millis(100) || timeout > std::time::Duration::from_secs(30) {
        return Err(ConfigError::Invalid("`web.ready_timeout` precisa ficar entre 100ms e 30s".into()));
    }
    Ok(())
}

/// `[metrics]`: caminho próprio e token longo o bastante. As redes são conferidas pelo
/// `rors-web`, que já interpreta CIDR.
fn validate_metrics(metrics: &MetricsSection, health_path: &str) -> Result<(), ConfigError> {
    if !metrics.enabled {
        return Ok(());
    }
    let path = metrics.path.as_str();
    if !path.starts_with('/') || path.len() < 2 || path.contains(['{', '}', '*', '?', '#', ' ']) {
        return Err(ConfigError::Invalid(format!(
            "`metrics.path` ({path:?}) precisa ser um caminho fixo como \"/metrics\""
        )));
    }
    if path == health_path {
        return Err(ConfigError::Invalid("`metrics.path` não pode ser o mesmo de `web.health_path`".into()));
    }
    if !metrics.token.is_empty() && metrics.token.len() < 32 {
        return Err(ConfigError::Invalid(
            "`metrics.token` precisa de pelo menos 32 caracteres; gere com `openssl rand -hex 32`".into(),
        ));
    }
    Ok(())
}

/// `[panel]`: caminho fixo, próprio e sem conflito com os do framework; limite de memória.
fn validate_panel(panel: &PanelSection, web: &WebSection, metrics: &MetricsSection) -> Result<(), ConfigError> {
    if !panel.enabled {
        return Ok(());
    }
    let path = panel.path.as_str();
    if !path.starts_with('/') || path.len() < 2 || path.ends_with('/') || path.contains(['{', '}', '*', '?', '#', ' '])
    {
        return Err(ConfigError::Invalid(format!(
            "`panel.path` ({path:?}) precisa ser um caminho fixo como \"/_rors\", sem `/` no fim"
        )));
    }
    let taken = [web.health_path.as_str(), web.ready_path.as_str()]
        .into_iter()
        .chain((!web.openapi_path.is_empty()).then_some(web.openapi_path.as_str()))
        .chain((!web.openapi_docs_path.is_empty()).then_some(web.openapi_docs_path.as_str()))
        .chain(metrics.enabled.then_some(metrics.path.as_str()));
    for other in taken {
        if other == path || other.starts_with(&format!("{path}/")) {
            return Err(ConfigError::Invalid(format!(
                "`panel.path` ({path:?}) conflita com {other:?}, já usado pelo framework; escolha outro caminho"
            )));
        }
    }
    if !(1..=10_000).contains(&panel.max_requests) {
        return Err(ConfigError::Invalid("`panel.max_requests` precisa ficar entre 1 e 10000".into()));
    }
    Ok(())
}

/// `[server.tls]`: os dois arquivos ou nenhum, versão e troca de chaves conhecidas.
fn validate_tls(tls: &TlsSection) -> Result<(), ConfigError> {
    if !tls.enabled() {
        return Ok(());
    }
    if tls.cert.trim().is_empty() || tls.key.trim().is_empty() {
        return Err(ConfigError::Invalid(
            "`server.tls.cert` e `server.tls.key` andam juntos: defina os dois (ou nenhum, para servir HTTP)".into(),
        ));
    }
    if !matches!(tls.min_version.as_str(), "1.2" | "1.3") {
        return Err(ConfigError::Invalid(format!(
            "`server.tls.min_version` ({:?}) precisa ser \"1.2\" ou \"1.3\"",
            tls.min_version
        )));
    }
    match tls.key_exchange.as_str() {
        "hybrid" => {}
        "hybrid_only" if tls.min_version == "1.3" => {}
        "hybrid_only" => {
            return Err(ConfigError::Invalid(
                "`server.tls.key_exchange = \"hybrid_only\"` exige `server.tls.min_version = \"1.3\"`: o X25519MLKEM768 só existe no TLS 1.3".into(),
            ));
        }
        other => {
            return Err(ConfigError::Invalid(format!(
                "`server.tls.key_exchange` ({other:?}) precisa ser \"hybrid\" ou \"hybrid_only\""
            )));
        }
    }
    let timeout = tls.handshake_timeout.as_duration();
    if timeout < std::time::Duration::from_secs(1) || timeout > std::time::Duration::from_secs(60) {
        return Err(ConfigError::Invalid("`server.tls.handshake_timeout` precisa ficar entre 1s e 60s".into()));
    }
    if !(1..=100_000).contains(&tls.max_handshakes) {
        return Err(ConfigError::Invalid("`server.tls.max_handshakes` precisa ficar entre 1 e 100000".into()));
    }
    if tls.max_handshakes_per_ip == 0 || tls.max_handshakes_per_ip > tls.max_handshakes {
        return Err(ConfigError::Invalid(format!(
            "`server.tls.max_handshakes_per_ip` precisa ficar entre 1 e `server.tls.max_handshakes` ({})",
            tls.max_handshakes
        )));
    }
    Ok(())
}

/// `app.url`: vazia, ou `http(s)://host[:porta][/caminho]` sem consulta, fragmento, credenciais
/// nem espaços; `http` só em `development` e `test`.
fn validate_app_url(url: &str, env: &str) -> Result<(), ConfigError> {
    if url.is_empty() {
        return Ok(());
    }
    let invalid = |why: &str| {
        ConfigError::Invalid(format!(
            "`app.url` ({url:?}) {why}; use o endereço público da aplicação, como `https://loja.com`"
        ))
    };
    let rest = if let Some(rest) = url.strip_prefix("https://") {
        rest
    } else if let Some(rest) = url.strip_prefix("http://") {
        if !matches!(env, "development" | "test") {
            return Err(invalid(&format!(
                "usa `http`, que só é aceito em `development` e `test` (ambiente atual: `{env}`)"
            )));
        }
        rest
    } else {
        return Err(invalid("precisa começar com `https://`"));
    };
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid("contém espaço ou caractere de controle"));
    }
    // `\` vira `/` nos navegadores (`https://evil.com\.loja.com` aponta para `evil.com`).
    if url.contains(['\\', '<', '>', '"', '`', '{', '}', '|', '^']) {
        return Err(invalid("contém um caractere que não pode aparecer numa URL"));
    }
    if url.contains(['?', '#']) {
        return Err(invalid("não pode ter consulta (`?`) nem fragmento (`#`)"));
    }
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.contains('@') {
        return Err(invalid("não pode ter usuário nem senha"));
    }
    let (host, port) = match authority.strip_prefix('[') {
        // IPv6: `[::1]:3000`
        Some(inside) => match inside.split_once(']') {
            Some((ip, after))
                if !ip.is_empty() && ip.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.') =>
            {
                match after {
                    "" => (ip, None),
                    _ => match after.strip_prefix(':') {
                        Some(port) => (ip, Some(port)),
                        None => return Err(invalid("tem um endereço IPv6 malformado")),
                    },
                }
            }
            _ => return Err(invalid("tem um endereço IPv6 malformado")),
        },
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    let valid_name = authority.starts_with('[')
        || (!host.is_empty()
            && !host.starts_with(['.', '-'])
            && !host.ends_with('-')
            && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'));
    if host.is_empty() || !valid_name {
        return Err(invalid("não tem um nome de servidor válido (letras, dígitos, `.` e `-`)"));
    }
    if let Some(port) = port
        && !(port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p > 0))
    {
        return Err(invalid("tem uma porta inválida (use um número de 1 a 65535)"));
    }
    Ok(())
}

fn read_toml(path: &Path) -> Result<Option<Table>, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(ConfigError::Io { path: path.to_path_buf(), err }),
    };
    text.parse::<Table>().map(Some).map_err(|e| ConfigError::Parse { path: path.to_path_buf(), message: e.to_string() })
}

/// Interpreta o valor de uma variável de ambiente como valor TOML (inteiro, booleano,
/// array…). Se não for TOML válido, usa a string como está.
fn parse_env_value(raw: &str) -> Value {
    format!("v = {raw}")
        .parse::<Table>()
        .ok()
        .and_then(|mut t| t.remove("v"))
        .unwrap_or_else(|| Value::String(raw.to_owned()))
}

fn nested_table(path: &[String], value: Value) -> Table {
    let mut value = value;
    for segment in path.iter().skip(1).rev() {
        let mut t = Table::new();
        t.insert(segment.clone(), value);
        value = Value::Table(t);
    }
    let mut root = Table::new();
    if let Some(first) = path.first() {
        root.insert(first.clone(), value);
    }
    root
}

fn join(prefix: &str, key: &str) -> String {
    if prefix.is_empty() { key.to_owned() } else { format!("{prefix}.{key}") }
}

fn merge(dst: &mut Table, src: Table, prefix: &str, source: &Source, origins: &mut BTreeMap<String, Vec<Layer>>) {
    for (key, value) in src {
        let path = join(prefix, &key);
        match value {
            Value::Table(src_table) => {
                let slot = dst.entry(key).or_insert_with(|| Value::Table(Table::new()));
                if !slot.is_table() {
                    *slot = Value::Table(Table::new());
                }
                if let Value::Table(dst_table) = slot {
                    merge(dst_table, src_table, &path, source, origins);
                }
            }
            leaf => {
                origins.entry(path).or_default().push(Layer { source: source.clone(), value: leaf.clone() });
                dst.insert(key, leaf);
            }
        }
    }
}

fn first_source_under(origins: &BTreeMap<String, Vec<Layer>>, path: &str) -> Source {
    let nested = format!("{path}.");
    origins
        .iter()
        .filter(|(k, _)| k.as_str() == path || k.starts_with(&nested))
        .flat_map(|(_, layers)| layers.iter())
        .map(|l| l.source.clone())
        .find(|s| *s != Source::Default)
        .unwrap_or(Source::Default)
}

fn suggest<'a>(input: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<String> {
    candidates
        .into_iter()
        .map(|c| (strsim::jaro_winkler(input, c), c))
        .filter(|(score, _)| *score >= 0.8)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, c)| c.to_owned())
}

fn validate_keys(merged: &Table, defaults: &Table, origins: &BTreeMap<String, Vec<Layer>>) -> Result<(), ConfigError> {
    let allowed_top: Vec<&str> =
        FRAMEWORK_SECTIONS.iter().chain(RESERVED_SECTIONS).copied().chain([SETTINGS_SECTION]).collect();

    for (key, value) in merged {
        // `[webhooks.<nome>]` e `[outgoing_webhooks.<nome>]` têm nomes livres: os campos de
        // cada um são conferidos pelo `deny_unknown_fields` da seção.
        if key == "webhooks" || key == "outgoing_webhooks" {
            continue;
        }
        if FRAMEWORK_SECTIONS.contains(&key.as_str()) {
            if let (Value::Table(user), Some(Value::Table(schema))) = (value, defaults.get(key)) {
                validate_section(user, schema, key, origins)?;
            }
        } else if !allowed_top.contains(&key.as_str()) {
            return Err(ConfigError::unknown_key(
                key.clone(),
                first_source_under(origins, key),
                suggest(key, allowed_top.iter().copied()),
            ));
        }
    }
    Ok(())
}

fn validate_section(
    user: &Table,
    schema: &Table,
    prefix: &str,
    origins: &BTreeMap<String, Vec<Layer>>,
) -> Result<(), ConfigError> {
    for (key, value) in user {
        let path = join(prefix, key);
        match schema.get(key) {
            None => {
                let suggestion = suggest(key, schema.keys().map(String::as_str)).map(|s| join(prefix, &s));
                return Err(ConfigError::unknown_key(path.clone(), first_source_under(origins, &path), suggestion));
            }
            Some(Value::Table(inner_schema)) => {
                if let Value::Table(inner_user) = value {
                    validate_section(inner_user, inner_schema, &path, origins)?;
                }
            }
            Some(_) => {}
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Configuração carregada
// ---------------------------------------------------------------------------------------------

/// Configuração efetiva de um projeto.
#[derive(Debug, Clone)]
pub struct Config {
    env: String,
    root: PathBuf,
    framework: FrameworkConfig,
    merged: Table,
    origins: BTreeMap<String, Vec<Layer>>,
}

impl Config {
    /// Configuração só com os padrões (útil em testes).
    #[expect(clippy::expect_used, reason = "os padrões do framework são constantes e cobertos por testes")]
    pub fn defaults() -> Self {
        ConfigLoader::new(PathBuf::from("."))
            .env_vars(Vec::<(String, String)>::new())
            .env("test")
            .load()
            .expect("os padrões do framework são sempre válidos")
    }

    pub fn env(&self) -> &str {
        &self.env
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Seções tipadas do framework.
    pub fn framework(&self) -> &FrameworkConfig {
        &self.framework
    }

    /// Valor efetivo de uma chave (`"server.port"`), inclusive de seções reservadas e de `settings`.
    pub fn get(&self, key: &str) -> Option<&Value> {
        let mut segments = key.split('.');
        let mut value = self.merged.get(segments.next()?)?;
        for segment in segments {
            value = value.as_table()?.get(segment)?;
        }
        Some(value)
    }

    /// Histórico das camadas que definiram a chave, da menos para a mais específica.
    pub fn origins(&self, key: &str) -> &[Layer] {
        self.origins.get(key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Todas as chaves folha com valor efetivo e origem, em ordem alfabética.
    pub fn entries(&self) -> Vec<ConfigEntry> {
        let mut out = Vec::new();
        flatten(&self.merged, "", &mut |key, value| {
            let source = self
                .origins
                .get(&key)
                .and_then(|layers| layers.last())
                .map(|l| l.source.clone())
                .unwrap_or(Source::Default);
            out.push(ConfigEntry { key, value: value.clone(), source });
        });
        out.sort_by(|a, b| a.key.cmp(&b.key));
        out
    }

    /// Documentação de uma chave do framework.
    pub fn explain(key: &str) -> Option<&'static KeyDoc> {
        // `webhooks.payments.secret` é documentada como `webhooks.<nome>.secret`, e o mesmo
        // vale para `outgoing_webhooks.<nome>` (ADR 0426).
        let generic;
        let named = ["webhooks", "outgoing_webhooks"].into_iter().find_map(|section| {
            let field = key.strip_prefix(section)?.strip_prefix('.')?.split_once('.')?.1;
            Some((section, field))
        });
        let key = match named {
            Some((section, field)) => {
                generic = format!("{section}.<nome>.{field}");
                generic.as_str()
            }
            None => key,
        };
        KEY_DOCS.iter().find(|d| d.key == key)
    }

    /// Indica se a chave guarda um segredo (ver [`KeyDoc::sensitive`]).
    pub fn is_sensitive(key: &str) -> bool {
        Self::explain(key).is_some_and(|d| d.sensitive)
    }

    /// Valor pronto para exibição: segredos mascarados, demais chaves como estão.
    ///
    /// Use sempre que um valor de configuração for impresso (CLI, logs, respostas).
    /// Tabelas (`config show database`) são percorridas e seus segredos também mascarados.
    pub fn display_value(key: &str, value: &Value) -> Value {
        match value {
            Value::Table(table) => {
                Value::Table(table.iter().map(|(k, v)| (k.clone(), Self::display_value(&join(key, k), v))).collect())
            }
            _ if !Self::is_sensitive(key) => value.clone(),
            // A URL de um webhook enviado leva o token no caminho ou na query: só o esquema e o
            // host aparecem (ADR 0426).
            Value::String(s) if key.starts_with("outgoing_webhooks.") && key.ends_with(".url") => {
                Value::String(url_origin(s))
            }
            // URLs de conexão continuam úteis no diagnóstico; outros segredos somem por inteiro.
            Value::String(s) if key.ends_with("url") => Value::String(mask_url(s)),
            Value::String(s) if s.is_empty() => Value::String(String::new()),
            _ => Value::String("****".into()),
        }
    }

    /// Seções reservadas presentes na configuração (aceitas, mas ainda não interpretadas).
    pub fn reserved_sections(&self) -> Vec<&str> {
        self.merged.keys().map(String::as_str).filter(|k| RESERVED_SECTIONS.contains(k)).collect()
    }

    /// Lê a seção `[settings]` como o tipo de configuração da aplicação.
    pub fn settings<T: DeserializeOwned>(&self) -> Result<T, ConfigError> {
        let table = match self.merged.get(SETTINGS_SECTION) {
            Some(Value::Table(t)) => t.clone(),
            Some(_) => return Err(ConfigError::Settings("`settings` precisa ser uma tabela".into())),
            None => Table::new(),
        };
        T::deserialize(Value::Table(table)).map_err(|e| ConfigError::Settings(e.to_string()))
    }
}

fn flatten(table: &Table, prefix: &str, f: &mut dyn FnMut(String, &Value)) {
    for (key, value) in table {
        let path = join(prefix, key);
        match value {
            Value::Table(t) => flatten(t, &path, f),
            leaf => f(path, leaf),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, content) in files {
            let full = dir.path().join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, content).unwrap();
        }
        dir
    }

    fn loader(dir: &tempfile::TempDir) -> ConfigLoader {
        ConfigLoader::new(dir.path()).env_vars(Vec::<(String, String)>::new())
    }

    #[test]
    fn the_page_budget_is_off_by_default_and_rejects_sizes_it_cannot_read() {
        let budget = |text: &str| FrontendBudget { page_js: text.into(), ..FrontendBudget::default() }.page_js_bytes();
        assert_eq!(budget(""), Ok(None));
        assert_eq!(budget("150KB"), Ok(Some(150_000)));
        assert_eq!(budget(" 200 KiB "), Ok(Some(204_800)));
        assert_eq!(budget("1GiB"), Ok(Some(1 << 30)));
        for bad in ["0", "2GiB", "150kb", "KB", "-1KB", "99999999999999999999"] {
            assert!(budget(bad).is_err(), "`{bad}` deveria ser recusado");
        }
        let dir = project(&[("rors.toml", "[frontend.budget]\npage_js = \"150KB\"\n")]);
        assert_eq!(loader(&dir).load().unwrap().framework().frontend.budget.page_js_bytes(), Ok(Some(150_000)));
        let dir = project(&[("rors.toml", "[frontend.budget]\npage_js = \"muito\"\n")]);
        let err = loader(&dir).load().unwrap_err().to_string();
        assert!(err.contains("frontend.budget.page_js") && err.contains("unidade"), "{err}");
        let css = |text: &str| FrontendBudget { page_css: text.into(), ..FrontendBudget::default() }.page_css_bytes();
        assert_eq!(css(""), Ok(None));
        assert_eq!(css("30KB"), Ok(Some(30_000)));
        let dir = project(&[("rors.toml", "[frontend.budget]\npage_css = \"30kb\"\n")]);
        let err = loader(&dir).load().unwrap_err().to_string();
        assert!(err.contains("frontend.budget.page_css"), "{err}");
        assert_eq!(FrontendBudget::default().measure, BudgetMeasure::Raw);
        let dir = project(&[("rors.toml", "[frontend.budget]\nmeasure = \"gzip\"\n")]);
        assert_eq!(loader(&dir).load().unwrap().framework().frontend.budget.measure, BudgetMeasure::Gzip);
        let dir = project(&[("rors.toml", "[frontend.budget]\nmeasure = \"brotli\"\n")]);
        assert!(loader(&dir).load().is_err(), "uma medida desconhecida é recusada");
    }

    #[test]
    fn cache_has_safe_defaults_and_takes_overrides() {
        let dir = project(&[]);
        let cache = loader(&dir).load().unwrap().framework().cache.clone();
        assert_eq!(cache, CacheSection::default());
        assert_eq!((cache.store.as_str(), cache.max_entries, cache.max_value_bytes), ("memory", 10_000, 1024 * 1024));

        let dir = project(&[("rors.toml", "[cache]\nmax_entries = 50\n")]);
        let vars = vec![
            ("RORS__CACHE__STORE", "null"),
            ("RORS__CACHE__MAX_VALUE_BYTES", "2048"),
            ("RORS__CACHE__SINGLE_FLIGHT", "false"),
            ("RORS__CACHE__SCOPE_BY_TENANT", "false"),
            ("RORS__CACHE__TIMEOUT", "250ms"),
        ];
        let cache = loader(&dir).env_vars(vars).load().unwrap().framework().cache.clone();
        assert_eq!((cache.store.as_str(), cache.max_entries, cache.max_value_bytes), ("null", 50, 2048));
        assert!(!cache.single_flight, "desligável");
        assert!(CacheSection::default().single_flight, "ligado por padrão");
        assert!(!cache.scope_by_tenant, "desligável");
        assert!(CacheSection::default().scope_by_tenant, "as chaves separadas por tenant por padrão");
        assert_eq!(cache.timeout, HumanDuration::from_millis(250));
        assert_eq!(CacheSection::default().timeout, HumanDuration::from_secs(1));
        for key in [
            "cache.store",
            "cache.max_entries",
            "cache.max_value_bytes",
            "cache.single_flight",
            "cache.scope_by_tenant",
            "cache.timeout",
        ] {
            assert!(Config::explain(key).is_some(), "{key}");
            assert!(!Config::is_sensitive(key), "{key}");
        }
        let dir = project(&[("rors.toml", "[cache]\nttl = \"1m\"\n")]);
        let err = loader(&dir).load().unwrap_err().to_string();
        assert!(err.contains("ttl"), "um campo desconhecido é recusado: {err}");
    }

    #[test]
    fn storage_has_safe_defaults_and_takes_overrides() {
        let dir = project(&[]);
        let storage = loader(&dir).load().unwrap().framework().storage.clone();
        assert_eq!(storage, StorageSection::default());
        assert_eq!((storage.service.as_str(), storage.root.as_str()), ("disk", "storage"));
        assert_eq!(storage.max_object_bytes, 25 * 1024 * 1024);

        let dir = project(&[("rors.toml", "[storage]\nroot = \"/var/lib/loja/arquivos\"\n")]);
        let vars = vec![("RORS__STORAGE__SERVICE", "memory"), ("RORS__STORAGE__MAX_OBJECT_BYTES", "1024")];
        let storage = loader(&dir).env("test").env_vars(vars).load().unwrap().framework().storage.clone();
        assert_eq!(storage.service, "memory");
        assert_eq!(storage.root, "/var/lib/loja/arquivos");
        assert_eq!(storage.max_object_bytes, 1024);
        for key in ["storage.service", "storage.root", "storage.max_object_bytes"] {
            assert!(Config::explain(key).is_some(), "{key}");
            assert!(!Config::is_sensitive(key), "{key}");
        }
        let dir = project(&[("rors.toml", "[storage]\nbucket = \"x\"\n")]);
        let err = loader(&dir).load().unwrap_err().to_string();
        assert!(err.contains("bucket"), "um campo desconhecido é recusado: {err}");
    }

    #[test]
    fn storage_s3_has_safe_defaults_takes_credentials_from_the_environment_and_masks_them() {
        let dir = project(&[]);
        let s3 = loader(&dir).load().unwrap().framework().storage.s3.clone();
        assert_eq!(s3, S3Section::default());
        assert_eq!((s3.bucket.as_str(), s3.region.as_str(), s3.endpoint.as_str()), ("", "us-east-1", ""));
        assert!(!s3.path_style);
        assert!(!s3.allow_insecure_http, "HTTP sem TLS só ligado de propósito");
        assert!(s3.public_endpoint.is_empty(), "as URLs assinadas usam o endpoint");
        assert!(s3.ca_file.is_empty(), "as raízes públicas embutidas");
        assert_eq!(s3.timeout, HumanDuration::from_secs(30));
        assert_eq!(s3.part_size, 8 * 1024 * 1024);

        let toml = "[storage]\nservice = \"s3\"\n[storage.s3]\nbucket = \"loja-arquivos\"\nregion = \"auto\"\n\
                    endpoint = \"https://conta.r2.cloudflarestorage.com\"\npath_style = true\ntimeout = \"5s\"\n\
                    part_size = 16777216\nallow_insecure_http = true\n\
                    public_endpoint = \"https://arquivos.loja.com\"\nca_file = \"config/ca.pem\"\n";
        let dir = project(&[("rors.toml", toml)]);
        let vars = vec![
            ("RORS__STORAGE__S3__ACCESS_KEY_ID", "AKIDEXEMPLO"),
            ("RORS__STORAGE__S3__SECRET_ACCESS_KEY", "segredo-ficticio"),
        ];
        let s3 = loader(&dir).env_vars(vars).load().unwrap().framework().storage.s3.clone();
        assert_eq!((s3.bucket.as_str(), s3.region.as_str()), ("loja-arquivos", "auto"));
        assert_eq!(s3.endpoint, "https://conta.r2.cloudflarestorage.com");
        assert!(s3.path_style);
        assert!(s3.allow_insecure_http);
        assert_eq!(s3.public_endpoint, "https://arquivos.loja.com");
        assert_eq!(s3.ca_file, "config/ca.pem");
        assert_eq!(s3.timeout, HumanDuration::from_secs(5));
        assert_eq!(s3.part_size, 16 * 1024 * 1024);
        assert_eq!((s3.access_key_id.as_str(), s3.secret_access_key.as_str()), ("AKIDEXEMPLO", "segredo-ficticio"));
        let debug = format!("{s3:?}");
        assert!(!debug.contains("AKIDEXEMPLO") && !debug.contains("segredo-ficticio"), "{debug}");

        for key in ["storage.s3.access_key_id", "storage.s3.secret_access_key"] {
            assert!(Config::is_sensitive(key), "{key}");
        }
        for key in [
            "storage.s3.bucket",
            "storage.s3.region",
            "storage.s3.endpoint",
            "storage.s3.path_style",
            "storage.s3.allow_insecure_http",
            "storage.s3.public_endpoint",
            "storage.s3.ca_file",
            "storage.s3.timeout",
            "storage.s3.part_size",
        ] {
            assert!(Config::explain(key).is_some() && !Config::is_sensitive(key), "{key}");
        }
    }

    #[test]
    fn outgoing_webhooks_take_url_and_secret_from_the_environment_and_refuse_unsafe_settings() {
        let secret = "s".repeat(MIN_WEBHOOK_SECRET_BYTES);
        let url = "https://parceiro.exemplo.com/hooks/t0k3n";
        let dir = project(&[]);
        assert!(loader(&dir).load().unwrap().framework().outgoing_webhooks.is_empty(), "nenhum destino por padrão");

        let vars = |url: &'static str| {
            vec![("RORS__OUTGOING_WEBHOOKS__PARCEIRO__URL", url), ("RORS__OUTGOING_WEBHOOKS__PARCEIRO__SECRET", "")]
        };
        let dir = project(&[("rors.toml", "[outgoing_webhooks.parceiro]\ntimeout = \"3s\"\n")]);
        let mut with = vars(url);
        with[1].1 = secret.as_str();
        let cfg = loader(&dir).env("production").env_vars(with.clone()).load().unwrap();
        let dest = &cfg.framework().outgoing_webhooks["parceiro"];
        assert_eq!((dest.url.as_str(), dest.secret.as_str()), (url, secret.as_str()));
        assert_eq!(dest.header, "webhook-signature");
        assert_eq!(dest.timeout.as_duration(), std::time::Duration::from_secs(3));
        assert!(!dest.allow_private_networks, "redes privadas recusadas por padrão");
        let debug = format!("{dest:?}");
        assert!(!debug.contains(&secret) && !debug.contains("t0k3n"), "o Debug esconde a URL e o segredo: {debug}");
        for key in ["outgoing_webhooks.parceiro.url", "outgoing_webhooks.parceiro.secret"] {
            assert!(Config::is_sensitive(key), "{key}");
        }
        assert!(!Config::is_sensitive("outgoing_webhooks.parceiro.timeout"));
        assert!(Config::explain("outgoing_webhooks.parceiro.allow_private_networks").is_some());
        // `config show`, o painel e o MCP mostram só a origem: o token do caminho e da query some.
        let shown = Config::display_value("outgoing_webhooks.parceiro.url", &Value::String(format!("{url}?token=abc")));
        assert_eq!(shown, Value::String("https://parceiro.exemplo.com/****".into()));
        let shown = Config::display_value("outgoing_webhooks.parceiro.url", &Value::String("lixo".into()));
        assert_eq!(shown, Value::String("****".into()));
        let defaults = OutgoingWebhookSection::default();
        assert_eq!(defaults.timeout.as_duration(), std::time::Duration::from_secs(10));

        let refused = |env: &str, toml: &str, vars: Vec<(&str, &str)>| {
            let dir = project(&[("rors.toml", toml)]);
            loader(&dir).env(env).env_vars(vars).load().unwrap_err().to_string()
        };
        let base = "[outgoing_webhooks.parceiro]\n";
        let err = refused("production", base, vec![]);
        assert!(err.contains("`url` é obrigatória") && err.contains("RORS__OUTGOING_WEBHOOKS__PARCEIRO__URL"), "{err}");
        let err = refused("production", base, vars(url));
        assert!(err.contains("32 bytes") && err.contains("RORS__OUTGOING_WEBHOOKS__PARCEIRO__SECRET"), "{err}");
        let mut http = vars("http://parceiro.exemplo.com/hooks");
        http[1].1 = secret.as_str();
        let err = refused("production", base, http.clone());
        assert!(err.contains("`http://`") && err.contains("production"), "{err}");
        let dir = project(&[("rors.toml", base)]);
        assert!(loader(&dir).env("test").env_vars(http).load().is_ok(), "o `http://` vale nos testes");
        for bad in ["ftp://x", "https://usuario:senha@x.com/h", "https:///h", "https://x .com"] {
            let mut v = vars("");
            v[0].1 = bad;
            v[1].1 = secret.as_str();
            let err = refused("production", base, v);
            assert!(err.contains("`url`"), "{bad}: {err}");
        }
        let err = refused("production", "[outgoing_webhooks.parceiro]\ntimeout = \"2m\"\n", with.clone());
        assert!(err.contains("timeout"), "{err}");
        let err = refused("production", "[outgoing_webhooks.parceiro]\nheader = \"x y\"\n", with.clone());
        assert!(err.contains("header"), "{err}");
        for reserved in ["Host", "content-length", "transfer-encoding", "webhook-id"] {
            let toml = format!("[outgoing_webhooks.parceiro]\nheader = \"{reserved}\"\n");
            let err = refused("production", &toml, with.clone());
            assert!(err.contains("enquadramento"), "{reserved}: {err}");
        }
        let err = refused("production", "[outgoing_webhooks.parceiro]\nurls = \"x\"\n", with);
        assert!(err.contains("urls"), "um campo desconhecido é recusado: {err}");
    }

    #[test]
    fn webhook_sources_take_their_secret_from_the_environment_and_refuse_weak_settings() {
        let secret = "s".repeat(MIN_WEBHOOK_SECRET_BYTES);
        let dir = project(&[]);
        assert!(loader(&dir).load().unwrap().framework().webhooks.is_empty(), "nenhuma fonte por padrão");

        let dir = project(&[("rors.toml", "[webhooks.payments]\ntolerance = \"2m\"\n")]);
        let cfg = loader(&dir).env_vars([("RORS__WEBHOOKS__PAYMENTS__SECRET", secret.as_str())]).load().unwrap();
        let source = &cfg.framework().webhooks["payments"];
        assert_eq!(source.secret, secret);
        assert_eq!(source.header, "webhook-signature");
        assert_eq!(source.tolerance.as_duration(), std::time::Duration::from_secs(120));
        assert!(!format!("{source:?}").contains(&secret), "o Debug não mostra o segredo");
        assert!(Config::is_sensitive("webhooks.payments.secret"));
        assert!(!Config::is_sensitive("webhooks.payments.header"));
        assert_eq!(
            Config::display_value("webhooks.payments.secret", &Value::String(secret.clone())),
            Value::String("****".into())
        );

        let refused = |toml: &str, vars: Vec<(&str, &str)>| {
            let dir = project(&[("rors.toml", toml)]);
            loader(&dir).env_vars(vars).load().unwrap_err().to_string()
        };
        let err = refused("[webhooks.payments]\n", vec![]);
        assert!(err.contains("webhooks.payments") && err.contains("RORS__WEBHOOKS__PAYMENTS__SECRET"), "{err}");
        let short = "s".repeat(MIN_WEBHOOK_SECRET_BYTES - 1);
        let err = refused("[webhooks.payments]\n", vec![("RORS__WEBHOOKS__PAYMENTS__SECRET", short.as_str())]);
        assert!(err.contains("32 bytes"), "{err}");
        let with_secret = vec![("RORS__WEBHOOKS__PAYMENTS__SECRET", secret.as_str())];
        let err = refused("[webhooks.payments]\ntolerance = \"2h\"\n", with_secret.clone());
        assert!(err.contains("tolerance"), "{err}");
        let err = refused("[webhooks.payments]\ntolerance = \"0s\"\n", with_secret.clone());
        assert!(err.contains("tolerance"), "{err}");
        let err = refused("[webhooks.payments]\nheader = \"x assinatura\"\n", with_secret.clone());
        assert!(err.contains("header"), "{err}");
        assert_eq!(source.remember.as_duration(), std::time::Duration::from_secs(72 * 3600));
        let err = refused("[webhooks.payments]\nremember = \"31d\"\n", with_secret.clone());
        assert!(err.contains("remember"), "{err}");
        let err = refused("[web]\nwebhook_deliveries = \"redis\"\n", vec![]);
        assert!(err.contains("web.webhook_deliveries"), "{err}");
        let err = refused("[webhooks.payments]\nsecrets = \"x\"\n", with_secret);
        assert!(err.contains("secrets"), "um campo desconhecido é recusado: {err}");
        let err = refused("[webhooks.Pagamentos]\n", vec![("RORS__WEBHOOKS__PAGAMENTOS__SECRET", secret.as_str())]);
        assert!(err.contains("minúsculas"), "{err}");
    }

    #[test]
    fn defaults_without_any_file() {
        let dir = project(&[]);
        let cfg = loader(&dir).load().unwrap();
        assert_eq!(cfg.env(), "development");
        assert_eq!(cfg.framework(), &FrameworkConfig::default());
        assert_eq!(cfg.origins("server.port")[0].source, Source::Default);
    }

    #[test]
    fn panel_is_active_only_in_local_environments() {
        let panel = PanelSection::default();
        assert_eq!(panel.path, "/_rors");
        assert_eq!(panel.max_requests, 200);
        assert!(panel.active_in("development"));
        assert!(panel.active_in("test"));
        assert!(!panel.active_in("production"));
        assert!(!panel.active_in("staging"));
        let off = PanelSection { enabled: false, ..PanelSection::default() };
        assert!(!off.active_in("development"));
    }

    #[test]
    fn panel_config_is_validated() {
        let dir = project(&[("rors.toml", "[panel]\npath = \"/painel\"\nmax_requests = 50\n")]);
        let cfg = loader(&dir).load().unwrap();
        assert_eq!(cfg.framework().panel.path, "/painel");
        assert_eq!(cfg.framework().panel.max_requests, 50);

        for (toml, needle) in [
            ("[panel]\npath = \"_rors\"\n", "panel.path"),
            ("[panel]\npath = \"/_rors/\"\n", "panel.path"),
            ("[panel]\npath = \"/{x}\"\n", "panel.path"),
            ("[panel]\npath = \"/metrics\"\n", "conflita"),
            ("[panel]\npath = \"/up\"\n[web]\nhealth_path = \"/up/x\"\n", "conflita"),
            ("[panel]\nmax_requests = 0\n", "panel.max_requests"),
            ("[panel]\nmax_requests = 10001\n", "panel.max_requests"),
            ("[panel]\nextra = 1\n", "extra"),
        ] {
            let dir = project(&[("rors.toml", toml)]);
            let err = loader(&dir).load().expect_err(toml).to_string();
            assert!(err.contains(needle), "{toml}: {err}");
        }
        // Desligado, o caminho não é conferido.
        let dir = project(&[("rors.toml", "[panel]\nenabled = false\npath = \"/metrics\"\n")]);
        assert!(loader(&dir).load().is_ok());
    }

    #[test]
    fn the_locale_comes_from_the_query_and_the_session_unless_turned_off() {
        let i18n = I18nSection::default();
        assert_eq!((i18n.query_param.as_str(), i18n.session_key.as_str()), ("locale", "locale"));
        let dir = project(&[("rors.toml", "[i18n]\nquery_param = \"lang\"\nsession_key = \"\"\n")]);
        let i18n = loader(&dir).load().unwrap().framework().i18n.clone();
        assert_eq!((i18n.query_param.as_str(), i18n.session_key.as_str()), ("lang", ""), "vazio desliga");
    }

    #[test]
    fn openapi_path_defaults_to_api_and_can_be_moved_or_turned_off() {
        assert_eq!(WebSection::default().openapi_path, "/api/openapi.json");
        let dir = project(&[("rors.toml", "[web]\nopenapi_path = \"/v1/openapi.json\"\n")]);
        assert_eq!(loader(&dir).load().unwrap().framework().web.openapi_path, "/v1/openapi.json");
        let dir = project(&[("rors.toml", "[web]\nopenapi_path = \"\"\n")]);
        assert_eq!(loader(&dir).load().unwrap().framework().web.openapi_path, "", "vazio desliga");
        let web = WebSection::default();
        assert!(web.openapi_served_in("development") && web.openapi_served_in("test"));
        assert!(!web.openapi_served_in("production") && !web.openapi_served_in("staging"), "público só com opt-in");
        let public = WebSection { openapi_public: true, ..WebSection::default() };
        assert!(public.openapi_served_in("production"));
        let off = WebSection { openapi_path: String::new(), openapi_public: true, ..WebSection::default() };
        assert!(!off.openapi_served_in("development"));
        for (toml, needle) in [
            ("[web]\nopenapi_path = \"api/openapi.json\"\n", "web.openapi_path"),
            ("[web]\nopenapi_path = \"/api/{x}\"\n", "web.openapi_path"),
            ("[web]\nopenapi_path = \"/ready\"\n", "diferente"),
            ("[web]\nopenapi_path = \"/up\"\n", "diferente"),
            ("[web]\nopenapi_path = \"/_rors/mail\"\n", "conflita"),
        ] {
            let dir = project(&[("rors.toml", toml)]);
            let err = loader(&dir).load().expect_err(toml).to_string();
            assert!(err.contains(needle), "{toml}: {err}");
        }
    }

    #[test]
    fn log_debug_sample_defaults_to_keeping_everything_and_refuses_zero() {
        assert_eq!(LogSection::default().debug_sample, 1);
        let dir = project(&[("rors.toml", "[log]\ndebug_sample = 10\n")]);
        assert_eq!(loader(&dir).load().unwrap().framework().log.debug_sample, 10);
        for toml in ["[log]\ndebug_sample = 0\n", "[log]\ndebug_sample = 1000001\n"] {
            let dir = project(&[("rors.toml", toml)]);
            let err = loader(&dir).load().expect_err(toml).to_string();
            assert!(err.contains("log.debug_sample"), "{toml}: {err}");
        }
    }

    #[test]
    fn log_callsite_limit_defaults_to_200_and_can_be_changed_or_turned_off() {
        assert_eq!(LogSection::default().callsite_limit, 200);
        let dir = project(&[("rors.toml", "[log]\ncallsite_limit = 50\n")]);
        assert_eq!(loader(&dir).load().unwrap().framework().log.callsite_limit, 50);
        let dir = project(&[("rors.toml", "[log]\ncallsite_limit = 0\n")]);
        assert_eq!(loader(&dir).load().unwrap().framework().log.callsite_limit, 0, "0 desliga");
        let dir = project(&[("rors.toml", "[log]\ncallsite_limit = 1000001\n")]);
        let err = loader(&dir).load().expect_err("acima do máximo").to_string();
        assert!(err.contains("log.callsite_limit"), "{err}");
    }

    #[test]
    fn log_filter_fields_default_to_the_sensitive_names_and_can_be_replaced_or_emptied() {
        assert_eq!(LogSection::default().filter_fields, DEFAULT_FILTER_FIELDS);
        let dir = project(&[("rors.toml", "[log]\nfilter_fields = [\"senha\", \"rg\"]\n")]);
        assert_eq!(loader(&dir).load().unwrap().framework().log.filter_fields, ["senha", "rg"]);
        let dir = project(&[("rors.toml", "[log]\nfilter_fields = []\n")]);
        assert!(loader(&dir).load().unwrap().framework().log.filter_fields.is_empty(), "vazio desliga");
        let many = (0..=MAX_FILTER_FIELDS).map(|i| format!("\"f{i}\"")).collect::<Vec<_>>().join(", ");
        for toml in [
            "[log]\nfilter_fields = [\"\"]\n".to_owned(),
            "[log]\nfilter_fields = [\"user.password\"]\n".to_owned(),
            "[log]\nfilter_fields = [\"pass word\"]\n".to_owned(),
            format!("[log]\nfilter_fields = [{many}]\n"),
        ] {
            let dir = project(&[("rors.toml", &toml)]);
            let err = loader(&dir).load().expect_err(&toml).to_string();
            assert!(err.contains("log.filter_fields"), "{toml}: {err}");
        }
    }

    #[test]
    fn openapi_docs_path_defaults_to_api_docs_and_can_be_moved_or_turned_off() {
        assert_eq!(WebSection::default().openapi_docs_path, "/api/docs");
        let dir = project(&[("rors.toml", "[web]\nopenapi_docs_path = \"/v1/docs\"\n")]);
        assert_eq!(loader(&dir).load().unwrap().framework().web.openapi_docs_path, "/v1/docs");
        let dir = project(&[("rors.toml", "[web]\nopenapi_docs_path = \"\"\n")]);
        assert_eq!(loader(&dir).load().unwrap().framework().web.openapi_docs_path, "", "vazio desliga");
        for (toml, needle) in [
            ("[web]\nopenapi_docs_path = \"api/docs\"\n", "web.openapi_docs_path"),
            ("[web]\nopenapi_docs_path = \"/api/{x}\"\n", "web.openapi_docs_path"),
            ("[web]\nopenapi_docs_path = \"/api/openapi.json\"\n", "diferente"),
            ("[web]\nopenapi_docs_path = \"/up\"\n", "diferente"),
            ("[web]\nopenapi_docs_path = \"/_rors/mail\"\n", "conflita"),
        ] {
            let dir = project(&[("rors.toml", toml)]);
            let err = loader(&dir).load().expect_err(toml).to_string();
            assert!(err.contains(needle), "{toml}: {err}");
        }
    }

    #[test]
    fn layers_apply_in_order_and_keep_history() {
        let dir = project(&[
            ("rors.toml", "[server]\nport = 4000\n"),
            ("config/default.toml", "[server]\nport = 5000\n[web]\ntimeout = \"15s\"\n"),
            ("config/production.toml", "[server]\nport = 6000\n"),
        ]);
        let cfg = loader(&dir).env("production").env_vars([("RORS__WEB__TIMEOUT", "10s")]).load().unwrap();

        assert_eq!(cfg.framework().server.port, 6000);
        assert_eq!(cfg.framework().web.timeout, HumanDuration::from_secs(10));

        let history: Vec<_> = cfg.origins("server.port").iter().map(|l| l.source.to_string()).collect();
        assert_eq!(history.len(), 4);
        assert!(history[1].ends_with("rors.toml"));
        assert!(history[3].ends_with("config/production.toml"));
        assert_eq!(cfg.origins("web.timeout").last().unwrap().source, Source::Env("RORS__WEB__TIMEOUT".into()));
    }

    #[test]
    fn env_file_only_for_selected_env() {
        let dir = project(&[("config/production.toml", "[server]\nport = 6000\n")]);
        let cfg = loader(&dir).env("development").load().unwrap();
        assert_eq!(cfg.framework().server.port, 3000);
    }

    #[test]
    fn rors_env_variable_selects_environment() {
        let dir = project(&[("config/staging.toml", "[server]\nport = 7000\n")]);
        let cfg = ConfigLoader::new(dir.path()).env_vars([("RORS_ENV", "staging")]).load().unwrap();
        assert_eq!(cfg.env(), "staging");
        assert_eq!(cfg.framework().server.port, 7000);
    }

    #[test]
    fn overrides_win_over_everything() {
        let dir = project(&[("rors.toml", "[server]\nport = 4000\n")]);
        let cfg = loader(&dir).env_vars([("RORS__SERVER__PORT", "5000")]).set("server.port", 0).load().unwrap();
        assert_eq!(cfg.framework().server.port, 0);
        assert_eq!(cfg.origins("server.port").last().unwrap().source, Source::Override);
    }

    #[test]
    fn unknown_key_suggests_closest() {
        let dir = project(&[("rors.toml", "[web]\ntimout = \"5s\"\n")]);
        let err = loader(&dir).load().unwrap_err();
        match err {
            ConfigError::UnknownKey { key, suggestion, origin, .. } => {
                assert_eq!(key, "web.timout");
                assert_eq!(suggestion.as_deref(), Some("web.timeout"));
                assert_eq!(origin, Source::File("rors.toml".into()));
            }
            other => panic!("erro inesperado: {other}"),
        }
    }

    #[test]
    fn unknown_section_suggests_closest() {
        let dir = project(&[("rors.toml", "[sever]\nport = 1\n")]);
        let err = loader(&dir).load().unwrap_err().to_string();
        assert!(err.contains("`sever`"), "{err}");
        assert!(err.contains("`server`"), "{err}");
    }

    #[test]
    fn unknown_key_from_env_var_reports_variable() {
        let dir = project(&[]);
        let err = loader(&dir).env_vars([("RORS__SERVER__PROT", "1")]).load().unwrap_err();
        assert!(matches!(err, ConfigError::UnknownKey { origin: Source::Env(_), .. }));
    }

    #[test]
    fn invalid_type_is_reported() {
        let dir = project(&[("rors.toml", "[server]\nport = \"muito\"\n")]);
        assert!(matches!(loader(&dir).load().unwrap_err(), ConfigError::Invalid(_)));
    }

    #[test]
    fn reserved_sections_are_accepted_and_listed() {
        let dir = project(&[("rors.toml", "[features]\ncable = false\n[ai]\nenabled = true\n")]);
        let cfg = loader(&dir).load().unwrap();
        assert_eq!(cfg.reserved_sections(), vec!["ai", "features"]);
        assert_eq!(cfg.get("features.cable"), Some(&Value::Boolean(false)));
    }

    #[test]
    fn typed_settings_for_the_application() {
        #[derive(Deserialize, Debug, PartialEq)]
        #[serde(deny_unknown_fields)]
        struct Shop {
            currency: String,
            max_items: u32,
        }

        let dir = project(&[("rors.toml", "[settings]\ncurrency = \"BRL\"\nmax_items = 10\n")]);
        let cfg = loader(&dir).env_vars([("RORS__SETTINGS__MAX_ITEMS", "25")]).load().unwrap();
        let shop: Shop = cfg.settings().unwrap();
        assert_eq!(shop, Shop { currency: "BRL".into(), max_items: 25 });
    }

    #[test]
    fn syntax_error_mentions_file() {
        let dir = project(&[("rors.toml", "[server\nport = 1\n")]);
        let err = loader(&dir).load().unwrap_err().to_string();
        assert!(err.contains("rors.toml"), "{err}");
    }

    #[test]
    fn entries_show_effective_source() {
        let dir = project(&[("rors.toml", "[app]\nname = \"loja\"\n")]);
        let cfg = loader(&dir).load().unwrap();
        let entry = cfg.entries().into_iter().find(|e| e.key == "app.name").unwrap();
        assert_eq!(entry.value, Value::String("loja".into()));
        assert_eq!(entry.source, Source::File("rors.toml".into()));
    }

    #[test]
    fn database_section_defaults_to_no_database() {
        let cfg = Config::defaults();
        let db = &cfg.framework().database;
        assert_eq!(db.url, "");
        assert!(!db.is_configured());
        assert_eq!(db.pool.max_connections, 10);
        assert_eq!(db.pool.acquire_timeout, HumanDuration::from_secs(3));
        assert!(db.dump_schema, "db/schema.rs é regenerado por padrão");
    }

    #[test]
    fn reader_url_is_empty_by_default_and_masked_when_set() {
        assert_eq!(DatabaseSection::default().reader_url, "");
        let toml =
            "[database]\nurl = \"sqlite://db/app.sqlite3\"\nreader_url = \"postgres://app:s3nh4@replica/loja\"\n";
        let dir = project(&[("rors.toml", toml)]);
        let cfg = loader(&dir).load().unwrap();
        let db = &cfg.framework().database;
        assert_eq!(db.reader_url, "postgres://app:s3nh4@replica/loja");
        assert!(!format!("{db:?}").contains("s3nh4"), "{db:?}");
        assert!(Config::is_sensitive("database.reader_url"));
    }

    #[test]
    fn sticky_reads_default_to_five_seconds_and_are_bounded() {
        assert_eq!(DatabaseSection::default().sticky_reads.as_duration(), std::time::Duration::from_secs(5));
        let dir = project(&[("rors.toml", "")]);
        let off = loader(&dir).set("database.sticky_reads", "0s").load().unwrap();
        assert_eq!(off.framework().database.sticky_reads.as_duration(), std::time::Duration::ZERO);
        let err = loader(&dir).set("database.sticky_reads", "6m").load().unwrap_err().to_string();
        assert!(err.contains("database.sticky_reads"), "{err}");
    }

    /// ADR 0473: o SQLite em arquivo usa WAL por padrão, `delete` volta ao journal de reversão e
    /// outro modo é recusado.
    #[test]
    fn sqlite_journal_mode_defaults_to_wal_and_can_be_delete() {
        assert_eq!(DatabaseSection::default().sqlite_journal_mode, SqliteJournalMode::Wal);
        let dir = project(&[("rors.toml", "[database]\nsqlite_journal_mode = \"delete\"\n")]);
        let cfg = loader(&dir).load().unwrap();
        assert_eq!(cfg.framework().database.sqlite_journal_mode, SqliteJournalMode::Delete);
        let wal = loader(&dir).set("database.sqlite_journal_mode", "wal").load().unwrap();
        assert_eq!(wal.framework().database.sqlite_journal_mode.as_pragma(), "WAL");
        let err = loader(&dir).set("database.sqlite_journal_mode", "memory").load().unwrap_err().to_string();
        assert!(err.contains("sqlite_journal_mode"), "{err}");
    }

    /// ADR 0339: a espera por lock das migrations vale 10s por padrão, `0s` desliga e passa de
    /// 10m é recusado.
    #[test]
    fn migration_lock_timeout_defaults_to_ten_seconds_and_is_bounded() {
        assert_eq!(DatabaseSection::default().migration_lock_timeout.as_duration(), std::time::Duration::from_secs(10));
        let dir = project(&[("rors.toml", "[database]\nmigration_lock_timeout = \"3s\"\n")]);
        let cfg = loader(&dir).load().unwrap();
        assert_eq!(cfg.framework().database.migration_lock_timeout.as_duration(), std::time::Duration::from_secs(3));
        let off = loader(&dir).set("database.migration_lock_timeout", "0s").load().unwrap();
        assert_eq!(off.framework().database.migration_lock_timeout.as_duration(), std::time::Duration::ZERO);
        let err = loader(&dir).set("database.migration_lock_timeout", "11m").load().unwrap_err().to_string();
        assert!(err.contains("database.migration_lock_timeout"), "{err}");
    }

    #[test]
    fn n_plus_one_defaults_to_auto_and_resolves_by_environment() {
        let db = DatabaseSection::default();
        assert_eq!((db.n_plus_one, db.n_plus_one_threshold), (NPlusOneMode::Auto, 5));
        assert_eq!(NPlusOneMode::Auto.resolve("development"), NPlusOneMode::Warn);
        assert_eq!(NPlusOneMode::Auto.resolve("test"), NPlusOneMode::Raise);
        assert_eq!(NPlusOneMode::Auto.resolve("production"), NPlusOneMode::Off);
        assert_eq!(NPlusOneMode::Warn.resolve("production"), NPlusOneMode::Warn);
        assert_eq!(NPlusOneMode::Off.resolve("test"), NPlusOneMode::Off);

        let dir = project(&[("rors.toml", "[database]\nn_plus_one = \"warn\"\nn_plus_one_threshold = 3\n")]);
        let cfg = loader(&dir).load().unwrap();
        assert_eq!(cfg.framework().database.n_plus_one, NPlusOneMode::Warn);
        assert_eq!(cfg.framework().database.n_plus_one_threshold, 3);
        for toml in [
            "[database]\nn_plus_one = \"loud\"\n",
            "[database]\nn_plus_one_threshold = 1\n",
            "[database]\nn_plus_one_threshold = 1001\n",
        ] {
            let dir = project(&[("rors.toml", toml)]);
            let err = loader(&dir).load().expect_err(toml).to_string();
            assert!(err.contains("n_plus_one"), "{toml}: {err}");
        }
    }

    #[test]
    fn reads_by_id_only_warn_by_default_and_can_be_denied() {
        assert_eq!(SecuritySection::default().authz.reads_by_id, ReadsById::Warn);
        let dir = project(&[("rors.toml", "[security.authz]\nreads_by_id = \"deny\"\n")]);
        let cfg = loader(&dir).load().unwrap();
        assert_eq!(cfg.framework().security.authz.reads_by_id, ReadsById::Deny);
        assert_eq!(ReadsById::Deny.as_str(), "deny");
        let cfg = loader(&dir).env_vars([("RORS__SECURITY__AUTHZ__READS_BY_ID", "warn")]).load().unwrap();
        assert_eq!(cfg.framework().security.authz.reads_by_id, ReadsById::Warn);
        let dir = project(&[("rors.toml", "[security.authz]\nreads_by_id = \"strict\"\n")]);
        let err = loader(&dir).load().expect_err("valor desconhecido").to_string();
        assert!(err.contains("reads_by_id"), "{err}");
    }

    #[test]
    fn dump_schema_can_be_turned_off() {
        let dir = project(&[("rors.toml", "[database]\ndump_schema = false\n")]);
        assert!(!loader(&dir).load().unwrap().framework().database.dump_schema);
        let cfg = loader(&dir).env_vars([("RORS__DATABASE__DUMP_SCHEMA", "true")]).load().unwrap();
        assert!(cfg.framework().database.dump_schema);
    }

    #[test]
    fn drop_outside_development_is_off_by_default_and_can_be_allowed() {
        let dir = project(&[]);
        assert!(!loader(&dir).load().unwrap().framework().database.allow_drop);
        let cfg = loader(&dir).env_vars([("RORS__DATABASE__ALLOW_DROP", "true")]).load().unwrap();
        assert!(cfg.framework().database.allow_drop);
    }

    #[test]
    fn database_url_comes_from_env_var() {
        let dir = project(&[("rors.toml", "[database.pool]\nmax_connections = 4\n")]);
        let cfg = loader(&dir).env_vars([("RORS__DATABASE__URL", "sqlite://db/dev.sqlite3")]).load().unwrap();
        assert_eq!(cfg.framework().database.url, "sqlite://db/dev.sqlite3");
        assert_eq!(cfg.framework().database.pool.max_connections, 4);
        assert!(cfg.reserved_sections().is_empty());
    }

    #[test]
    fn unknown_database_key_suggests_closest() {
        let dir = project(&[("rors.toml", "[database]\nurll = \"x\"\n")]);
        let err = loader(&dir).load().unwrap_err().to_string();
        assert!(err.contains("database.url"), "{err}");
    }

    #[test]
    fn sensitive_values_are_masked_for_display() {
        let shown = |raw: &str| match Config::display_value("database.url", &Value::String(raw.into())) {
            Value::String(s) => s,
            other => panic!("tipo inesperado: {other}"),
        };
        assert_eq!(shown("postgres://app:s3nh4@db:5432/loja"), "postgres://app:****@db:5432/loja");
        assert_eq!(shown("postgres://db/loja?user=app&password=s3nh4"), "postgres://db/loja?user=app&password=****");
        assert_eq!(shown("sqlite://db/dev.sqlite3"), "sqlite://db/dev.sqlite3");
        assert_eq!(shown("postgres://app:p%40ss@h/x"), "postgres://app:****@h/x");
        assert_eq!(shown("postgres://app:a/b@c:d@h:5432/x"), "postgres://app:****@h:5432/x");
        assert_eq!(shown("postgres://app@h/x"), "postgres://app@h/x");
        assert_eq!(shown("postgres://h/x?sslpassword=k&dbname=x"), "postgres://h/x?sslpassword=****&dbname=x");
        assert_eq!(Config::display_value("database.url", &Value::Integer(1)), Value::String("****".into()));
        // senhas malformadas (sem codificação) nunca vazam
        assert_eq!(shown("postgres://app:pa?ss@db/loja"), "postgres://app:****@db/loja");
        assert_eq!(shown("postgres://app:a#b?c@db/loja"), "postgres://app:****@db/loja");
        assert_eq!(
            shown("postgres://db/loja?user=app&pass%77ord=s3nh4"),
            "postgres://db/loja?user=app&pass%77ord=****"
        );
        assert_eq!(shown("postgres://db/loja?PASSWORD=s3nh4"), "postgres://db/loja?PASSWORD=****");
        assert_eq!(shown("file:x.db?password=s3nh4"), "file:x.db?password=****");
        assert_eq!(shown("sqlite::memory:"), "sqlite::memory:");
        assert_eq!(shown(""), "");
        // chaves não sensíveis aparecem como estão
        assert_eq!(Config::display_value("app.name", &Value::String("a:b@c".into())), Value::String("a:b@c".into()));
        assert!(Config::explain("database.url").unwrap().sensitive);

        let mut section = Table::new();
        section.insert("url".into(), Value::String("postgres://app:s3nh4@db/loja".into()));
        let shown = Config::display_value("database", &Value::Table(section)).to_string();
        assert!(!shown.contains("s3nh4") && shown.contains("app:****@db"), "{shown}");

        // um segredo que não é URL some por inteiro (`mask_url` o devolveria como está)
        let password = |raw: &str| Config::display_value("mailer.smtp.password", &Value::String(raw.into()));
        assert_eq!(password("s3nh4-sem-url"), Value::String("****".into()));
        assert_eq!(password(""), Value::String(String::new()));
        let mut smtp = Table::new();
        smtp.insert("password".into(), Value::String("s3nh4".into()));
        let mut mailer = Table::new();
        mailer.insert("smtp".into(), Value::Table(smtp));
        let shown = Config::display_value("mailer", &Value::Table(mailer)).to_string();
        assert!(!shown.contains("s3nh4"), "{shown}");
    }

    #[test]
    fn smtp_plaintext_on_the_internal_network_is_off_by_default_and_can_be_turned_on() {
        let dir = project(&[]);
        let smtp = loader(&dir).load().unwrap().framework().mailer.smtp.clone();
        assert!(!smtp.allow_insecure_plaintext, "SMTP sem TLS só ligado de propósito");
        let dir = project(&[("rors.toml", "[mailer.smtp]\nallow_insecure_plaintext = true\n")]);
        assert!(loader(&dir).load().unwrap().framework().mailer.smtp.allow_insecure_plaintext);
        let dir = project(&[]);
        let vars = vec![("RORS__MAILER__SMTP__ALLOW_INSECURE_PLAINTEXT", "true")];
        assert!(loader(&dir).env_vars(vars).load().unwrap().framework().mailer.smtp.allow_insecure_plaintext);
        let key = "mailer.smtp.allow_insecure_plaintext";
        assert!(Config::explain(key).is_some() && !Config::is_sensitive(key), "{key}");
    }

    /// ADR 0476: sem `ca_file`, as raízes públicas; com ele, o caminho do arquivo.
    #[test]
    fn smtp_ca_file_is_empty_by_default_and_can_be_set() {
        let dir = project(&[]);
        assert!(loader(&dir).load().unwrap().framework().mailer.smtp.ca_file.is_empty());
        let dir = project(&[("rors.toml", "[mailer.smtp]\nca_file = \"config/smtp-ca.pem\"\n")]);
        assert_eq!(loader(&dir).load().unwrap().framework().mailer.smtp.ca_file, "config/smtp-ca.pem");
        let vars = vec![("RORS__MAILER__SMTP__CA_FILE", "/etc/ca.pem")];
        assert_eq!(loader(&dir).env_vars(vars).load().unwrap().framework().mailer.smtp.ca_file, "/etc/ca.pem");
        let key = "mailer.smtp.ca_file";
        assert!(Config::explain(key).is_some() && !Config::is_sensitive(key), "{key}");
    }

    /// ADR 0482: o compose do Coolify passa a porta com o padrão e o usuário e a senha vazios
    /// (`${VAR:-}`). Vazios, eles valem como ausentes (um SMTP sem autenticação), e a porta é
    /// lida como número.
    #[test]
    fn empty_smtp_credentials_from_the_environment_mean_no_authentication() {
        let dir = project(&[]);
        let vars = vec![
            ("RORS__MAILER__SMTP__PORT", "587"),
            ("RORS__MAILER__SMTP__USERNAME", ""),
            ("RORS__MAILER__SMTP__PASSWORD", ""),
        ];
        let smtp = loader(&dir).env_vars(vars).load().unwrap().framework().mailer.smtp.clone();
        assert_eq!((smtp.port, smtp.username.as_str(), smtp.password.as_str()), (587, "", ""));
    }

    #[test]
    fn smtp_debug_never_shows_the_password() {
        let smtp = SmtpSection { password: "s3nh4".into(), ..SmtpSection::default() };
        let shown = format!("{smtp:?}");
        assert!(!shown.contains("s3nh4") && shown.contains("****"), "{shown}");
    }

    /// Propriedade: para qualquer senha (inclusive com caracteres especiais sem codificação),
    /// a URL mascarada não a contém.
    #[test]
    fn masked_url_never_contains_the_password() {
        let specials = ['?', '#', '@', '/', ':', '&', '=', '%', ' ', 'ç'];
        let mut passwords = Vec::new();
        for (i, a) in specials.iter().enumerate() {
            for b in &specials[i..] {
                passwords.push(format!("Zq{a}9{b}Xw"));
            }
        }
        // A mensagem de falha cita só índices: nem um teste imprime senha (CodeQL rust/cleartext-logging).
        for (n, pw) in passwords.iter().enumerate() {
            let urls = [
                format!("postgres://app:{pw}@db.interno:5432/loja"),
                format!("postgres://app:{pw}@db/loja?sslmode=verify-full"),
                format!("postgres://db/loja?user=app&password={pw}"),
            ];
            for (k, url) in urls.iter().enumerate() {
                let leaked = mask_url(url).contains(pw.as_str());
                assert!(!leaked, "a senha nº {n} vazou na URL de formato nº {k}");
            }
        }
    }

    #[test]
    fn database_debug_output_hides_the_password() {
        let db = DatabaseSection { url: "postgres://app:s3nh4@db/loja".into(), ..Default::default() };
        let debug = format!("{db:?}");
        assert!(!debug.contains("s3nh4"), "{debug}");
        assert!(debug.contains("app:****@db"), "{debug}");
    }

    #[test]
    fn app_url_is_empty_by_default_and_public_url_asks_for_it() {
        let dir = project(&[]);
        let cfg = loader(&dir).env("production").load().unwrap();
        assert_eq!(cfg.framework().app.url, "");
        let err = cfg.framework().app.public_url().unwrap_err().to_string();
        assert!(err.contains("RORS-CFG-002") && err.contains("RORS__APP__URL"), "{err}");
    }

    #[test]
    fn app_url_drops_the_trailing_slash() {
        let dir = project(&[("rors.toml", "[app]\nurl = \"https://loja.exemplo/app/\"\n")]);
        let cfg = loader(&dir).env("production").load().unwrap();
        assert_eq!(cfg.framework().app.public_url().unwrap(), "https://loja.exemplo/app");
    }

    #[test]
    fn app_url_accepts_http_only_in_development_and_test() {
        for env in ["development", "test"] {
            let cfg = ConfigLoader::new(project(&[]).path())
                .env_vars([("RORS__APP__URL".to_owned(), "http://localhost:3000".to_owned())])
                .env(env)
                .load()
                .unwrap();
            assert_eq!(cfg.framework().app.public_url().unwrap(), "http://localhost:3000");
        }
        let dir = project(&[("rors.toml", "[app]\nurl = \"http://loja.exemplo\"\n")]);
        let err = loader(&dir).env("production").load().unwrap_err().to_string();
        assert!(err.contains("RORS-CFG-002") && err.contains("app.url") && err.contains("https"), "{err}");
    }

    #[test]
    fn well_formed_app_urls_are_accepted() {
        for url in [
            "https://loja.exemplo",
            "https://loja.exemplo:8443/app/",
            "https://[::1]:8443",
            "https://192.0.2.10",
            "https://sub-dominio.loja.exemplo/a/b",
        ] {
            let dir = project(&[]);
            assert!(loader(&dir).env("production").set("app.url", url).load().is_ok(), "{url}");
        }
    }

    #[test]
    fn malformed_app_urls_are_rejected() {
        for url in [
            "loja.exemplo",
            "ftp://loja.exemplo",
            "https://",
            "https:///caminho",
            "https://:443",
            "https://loja.exemplo/?x=1",
            "https://loja.exemplo/#frag",
            "https://ana:s3nh4@loja.exemplo",
            "https://loja .exemplo",
            "https://loja.exemplo/\nX",
            "https://evil.exemplo\\.loja.exemplo",
            "https://loja.exemplo:abc",
            "https://loja.exemplo:99999",
            "https://loja.exemplo:0",
            "https://loja.exemplo:",
            "https://[::1",
            "https://[]",
            "https://[::1]x",
            "https://loja_exemplo",
            "https://-loja.exemplo",
            "https://loja.exemplo/<script>",
        ] {
            let dir = project(&[]);
            let err = loader(&dir).env("production").set("app.url", url).load().expect_err(url).to_string();
            assert!(err.contains("RORS-CFG-002") && err.contains("app.url"), "{url}: {err}");
        }
    }

    /// Erro de carga com TLS ligado e as chaves numéricas dadas.
    fn l2(dir: &tempfile::TempDir, numbers: &[(&str, i64)]) -> String {
        let mut l = loader(dir).set("server.tls.cert", "c.pem").set("server.tls.key", "k.pem");
        for (k, v) in numbers {
            l = l.set(*k, *v);
        }
        l.load().expect_err("inválido").to_string()
    }

    #[test]
    fn tls_is_off_by_default_and_validated_when_on() {
        let dir = project(&[]);
        let tls = loader(&dir).load().unwrap().framework().server.tls.clone();
        assert!(!tls.enabled());
        assert_eq!((tls.min_version.as_str(), tls.key_exchange.as_str()), ("1.2", "hybrid"));
        let ok = loader(&dir)
            .set("server.tls.cert", "certs/cert.pem")
            .set("server.tls.key", "certs/key.pem")
            .set("server.tls.min_version", "1.3")
            .set("server.tls.key_exchange", "hybrid_only")
            .load()
            .unwrap();
        assert!(ok.framework().server.tls.enabled());
        let too_many = l2(&dir, &[("server.tls.max_handshakes", 10), ("server.tls.max_handshakes_per_ip", 11)]);
        assert!(too_many.contains("max_handshakes_per_ip"), "{too_many}");
        let cases: [&[(&str, &str)]; 5] = [
            &[("server.tls.cert", "c.pem")],
            &[("server.tls.cert", "c.pem"), ("server.tls.key", "k.pem"), ("server.tls.min_version", "1.1")],
            &[("server.tls.cert", "c.pem"), ("server.tls.key", "k.pem"), ("server.tls.key_exchange", "classic")],
            &[("server.tls.cert", "c.pem"), ("server.tls.key", "k.pem"), ("server.tls.key_exchange", "hybrid_only")],
            &[("server.tls.cert", "c.pem"), ("server.tls.key", "k.pem"), ("server.tls.handshake_timeout", "5m")],
        ];
        for case in cases {
            let mut l = loader(&dir);
            for (k, v) in case {
                l = l.set(*k, *v);
            }
            let err = l.load().expect_err("inválido").to_string();
            assert!(err.contains("RORS-CFG-002") && err.contains("server.tls"), "{case:?}: {err}");
        }
    }

    #[test]
    fn civil_days_counts_from_the_epoch_and_refuses_impossible_dates() {
        assert_eq!(civil_days("1970-01-01"), Some(0));
        assert_eq!(civil_days("2000-03-01"), Some(11_017));
        assert_eq!(civil_days("2027-06-30"), Some(20_999));
        assert_eq!(civil_days("2024-02-29"), Some(19_782), "ano bissexto");
        for bad in [
            "2023-02-29",
            "1900-02-29",
            "2027-13-01",
            "2027-00-10",
            "2027-04-31",
            "1969-12-31",
            "27-06-30",
            "2027-6-30",
            "2027-06-30x",
            "+027-06-30",
            "",
        ] {
            assert_eq!(civil_days(bad), None, "{bad}");
        }
    }

    #[test]
    fn deprecations_are_empty_by_default_and_validated_at_load() {
        let dir = project(&[]);
        assert!(loader(&dir).load().unwrap().framework().web.deprecations.is_empty());
        let ok = project(&[(
            "config/default.toml",
            "[[web.deprecations]]\npath = \"/api/v1\"\nsince = \"2026-12-01\"\nsunset = \"2027-06-30\"\nlink = \"https://exemplo.com/v2\"\n",
        )]);
        let rules = loader(&ok).load().unwrap().framework().web.deprecations.clone();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].sunset_days(), Some(20_999));
        for (rule, expected) in [
            ("path = \"api/v1\"\nsince = \"2026-12-01\"", "prefixo literal"),
            ("path = \"/api?v=1\"\nsince = \"2026-12-01\"", "prefixo literal"),
            ("path = \"/api/{id}\"\nsince = \"2026-12-01\"", "prefixo literal"),
            ("path = \"/api/v1\"\nsince = \"2026-02-30\"", "`since = \"2026-02-30\"`"),
            ("path = \"/api/v1\"\nsince = \"2026-12-01\"\nsunset = \"2026-11-30\"", "vem antes de `since`"),
            ("path = \"/api/v1\"\nsince = \"2026-12-01\"\nlink = \"javascript:alert(1)\"", "`link = "),
            ("path = \"/api/v1\"\nsince = \"2026-12-01\"\nlink = \"https://x.com/a b\"", "`link = "),
            ("path = \"/api/v1\"", "missing field `since`"),
        ] {
            let dir = project(&[("config/default.toml", &format!("[[web.deprecations]]\n{rule}\n"))]);
            let err = loader(&dir).load().unwrap_err().to_string();
            assert!(err.contains(expected), "{rule}: {err}");
        }
    }

    #[test]
    fn forwarded_header_defaults_to_x_forwarded_for() {
        let dir = project(&[]);
        let section = loader(&dir).load().unwrap().framework().security.rate_limit.clone();
        assert_eq!(section.forwarded_header, ForwardedHeader::XForwardedFor);
        let set = loader(&dir).set("security.rate_limit.forwarded_header", "forwarded").load().unwrap();
        assert_eq!(set.framework().security.rate_limit.forwarded_header, ForwardedHeader::Forwarded);
        let err = loader(&dir).set("security.rate_limit.forwarded_header", "x-real-ip").load().unwrap_err().to_string();
        assert!(err.contains("forwarded_header") || err.contains("x-real-ip"), "{err}");
    }

    #[test]
    fn idempotency_defaults_overrides_and_limits() {
        let dir = project(&[]);
        let section = loader(&dir).load().unwrap().framework().web.idempotency.clone();
        assert!(section.enabled);
        assert_eq!(section.ttl, HumanDuration::from_secs(86_400));
        assert_eq!(section.max_keys, 10_000);
        let set = loader(&dir)
            .set("web.idempotency.enabled", false)
            .set("web.idempotency.ttl", "1h")
            .set("web.idempotency.max_keys", 50)
            .load()
            .unwrap();
        let section = &set.framework().web.idempotency;
        assert_eq!((section.enabled, section.ttl, section.max_keys), (false, HumanDuration::from_secs(3600), 50));
        assert_eq!(section.store, "memory");
        assert_eq!(
            loader(&dir).set("web.idempotency.store", "database").load().unwrap().framework().web.idempotency.store,
            "database"
        );
        for (key, value) in [
            ("web.idempotency.ttl", toml::Value::from("8d")),
            ("web.idempotency.max_keys", 0.into()),
            ("web.idempotency.store", "redis".into()),
        ] {
            let err = loader(&dir).set(key, value).load().unwrap_err().to_string();
            assert!(err.contains(key), "{err}");
        }
    }

    #[test]
    fn traceparent_is_read_by_default_and_can_be_turned_off() {
        let dir = project(&[]);
        assert!(loader(&dir).load().unwrap().framework().web.traceparent);
        let off = loader(&dir).set("web.traceparent", false).load().unwrap();
        assert!(!off.framework().web.traceparent);
    }

    #[test]
    fn request_decompression_is_off_by_default_and_can_be_turned_on() {
        let dir = project(&[]);
        assert!(!loader(&dir).load().unwrap().framework().web.request_decompression);
        let on = loader(&dir).set("web.request_decompression", true).load().unwrap();
        assert!(on.framework().web.request_decompression);
    }

    #[test]
    fn compression_is_on_by_default_and_can_be_turned_off() {
        let dir = project(&[]);
        assert!(loader(&dir).load().unwrap().framework().web.compression);
        let off = loader(&dir).set("web.compression", false).load().unwrap();
        assert!(!off.framework().web.compression);
    }

    #[test]
    fn etag_is_on_by_default_and_can_be_turned_off() {
        let dir = project(&[]);
        assert!(loader(&dir).load().unwrap().framework().web.etag);
        let off = loader(&dir).set("web.etag", false).load().unwrap();
        assert!(!off.framework().web.etag);
    }

    #[test]
    fn max_concurrent_requests_defaults_to_1024_and_is_bounded() {
        let dir = project(&[]);
        assert_eq!(loader(&dir).load().unwrap().framework().web.max_concurrent_requests, 1024);
        let off = loader(&dir).set("web.max_concurrent_requests", 0).load().unwrap();
        assert_eq!(off.framework().web.max_concurrent_requests, 0);
        let err = loader(&dir).set("web.max_concurrent_requests", 1_000_001).load().unwrap_err().to_string();
        assert!(err.contains("RORS-CFG-002") && err.contains("web.max_concurrent_requests"), "{err}");
    }

    #[test]
    fn invalid_pool_limits_are_rejected() {
        let dir = project(&[(
            "rors.toml",
            "[database.pool]
min_connections = 5
max_connections = 2
",
        )]);
        let err = loader(&dir).load().unwrap_err().to_string();
        assert!(err.contains("RORS-CFG-002") && err.contains("min_connections"), "{err}");

        let dir = project(&[(
            "rors.toml",
            "[database.pool]
max_connections = 0
",
        )]);
        assert!(matches!(loader(&dir).load().unwrap_err(), ConfigError::Invalid(_)));
    }

    #[test]
    fn every_framework_key_is_documented() {
        let cfg = Config::defaults();
        for entry in cfg.entries() {
            assert!(Config::explain(&entry.key).is_some(), "chave sem documentação: {}", entry.key);
        }
    }
}
