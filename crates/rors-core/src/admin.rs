//! Porta de administração do banco de dados usada pela linha de comando da aplicação.
//!
//! O `rors-web` executa `db migrate`, `db rollback` e `db status` sem depender da camada de
//! dados: ele busca um `Arc<dyn DatabaseAdmin>` nos serviços, registrado pelo `rors-record`
//! quando a aplicação chama `.database()`.

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};

/// Future devolvido pelos métodos de [`DatabaseAdmin`].
pub type AdminFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AdminError>> + Send + 'a>>;

/// Erro de uma operação administrativa; a mensagem já traz o código `RORS-DB-*`.
pub type AdminError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Operações de banco expostas na linha de comando da aplicação.
pub trait DatabaseAdmin: Send + Sync {
    /// Dialeto e URL mascarada, para mensagens (`postgres · postgres://app:****@db/loja`).
    fn describe(&self) -> String;

    /// Abre uma conexão e executa uma consulta trivial.
    fn check(&self) -> AdminFuture<'_, ()>;

    /// Aplica as migrations pendentes, em ordem; devolve as aplicadas agora.
    fn migrate(&self) -> AdminFuture<'_, Vec<MigrationInfo>>;

    /// Desfaz as `steps` últimas migrations aplicadas; devolve as desfeitas.
    fn rollback(&self, steps: u32) -> AdminFuture<'_, Vec<MigrationInfo>>;

    /// Estado de todas as migrations conhecidas pelo código ou pelo banco.
    fn status(&self) -> AdminFuture<'_, Vec<MigrationInfo>>;

    /// Cria o banco da URL configurada, se ainda não existir (`db create`, ADR 0053).
    ///
    /// Devolve `true` se criou e `false` se o banco já existia. A implementação padrão
    /// responde que a operação não é suportada.
    fn create(&self) -> AdminFuture<'_, bool> {
        Box::pin(async { Err("esta camada de dados não cria o banco".into()) })
    }

    /// Apaga o banco da URL configurada, com todos os dados (`db drop`, ADR 0053).
    ///
    /// Devolve `true` se apagou e `false` se o banco não existia. Quem chama confere o
    /// ambiente antes (`database.allow_drop`). A implementação padrão responde que a operação
    /// não é suportada.
    fn drop_database(&self) -> AdminFuture<'_, bool> {
        Box::pin(async { Err("esta camada de dados não apaga o banco".into()) })
    }

    /// Se o banco está nesta máquina (arquivo SQLite, PostgreSQL por socket ou loopback).
    ///
    /// Sem `database.allow_drop`, `db drop` e `db reset` só apagam banco local. A
    /// implementação padrão responde `false` (falha fechada).
    fn is_local(&self) -> bool {
        false
    }

    /// Conteúdo de `db/schema.rs` lido do banco atual (ADR 0008).
    ///
    /// A implementação padrão responde que a operação não é suportada.
    fn schema(&self) -> AdminFuture<'_, String> {
        Box::pin(async { Err("esta camada de dados não gera `db/schema.rs`".into()) })
    }

    /// Riscos das migrations declaradas (`db lint`, ADR 0043), sem consultar o banco.
    ///
    /// `None` quando a camada de dados não tem lint.
    fn lint(&self) -> Option<Vec<MigrationLint>> {
        None
    }

    /// Os Records declarados com `#[derive(Record)]`, com o SQL no dialeto do banco
    /// (`explain model`, ADR 0054). A implementação padrão não lista nenhum.
    fn records(&self) -> Vec<RecordInfo> {
        Vec::new()
    }

    /// Estado do pool de conexões, se a camada de dados o expõe.
    fn pool_stats(&self) -> Option<PoolStats> {
        None
    }

    /// Roda as migrations de dados pendentes até o fim (`db data`, ADR 0103); devolve as que
    /// rodaram algum lote agora. A implementação padrão responde que a operação não é suportada.
    fn data_migrate(&self) -> AdminFuture<'_, Vec<DataMigrationInfo>> {
        Box::pin(async { Err("esta camada de dados não tem migrations de dados".into()) })
    }

    /// Progresso de cada migration de dados (`db data status`, ADR 0103).
    fn data_status(&self) -> AdminFuture<'_, Vec<DataMigrationInfo>> {
        Box::pin(async { Err("esta camada de dados não tem migrations de dados".into()) })
    }

    /// Prepara no banco, sem executar, cada consulta `sql!` do binário (`check sql`, ADR 0068).
    ///
    /// A implementação padrão responde que a operação não é suportada.
    fn check_sql(&self) -> AdminFuture<'_, Vec<SqlCheck>> {
        Box::pin(async { Err("esta camada de dados não confere as consultas `sql!`".into()) })
    }

    /// Executa uma consulta somente leitura e devolve no máximo `limit` linhas (`db query`, ADR 0144).
    ///
    /// A implementação recusa o que não for uma única consulta `SELECT`/`WITH` e a executa de um
    /// jeito em que o próprio banco barra escritas. A implementação padrão responde que a operação
    /// não é suportada.
    fn query(&self, sql: String, limit: usize) -> AdminFuture<'_, QueryResult> {
        let _ = (sql, limit); // Sem camada de dados, não há o que consultar.
        Box::pin(async { Err("esta camada de dados não executa consultas avulsas".into()) })
    }

    /// O plano de um SQL com marcadores de parâmetro, sem executá-lo (painel `/_rors`, ADR 0171).
    ///
    /// Só um comando de dados (`SELECT`, `WITH`, `INSERT`, `UPDATE`, `DELETE`), sem os valores
    /// dos parâmetros. A implementação padrão responde que a operação não é suportada.
    fn plan(&self, sql: String) -> AdminFuture<'_, String> {
        let _ = sql; // Sem camada de dados, não há plano.
        Box::pin(async { Err("esta camada de dados não mostra planos de consulta".into()) })
    }
}

/// Resultado de uma consulta somente leitura (`db query`, ADR 0144).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct QueryResult {
    /// Nomes das colunas, na ordem da consulta.
    pub columns: Vec<String>,
    /// Linhas, cada uma com um valor por coluna.
    pub rows: Vec<Vec<QueryValue>>,
    /// `true` se a consulta tinha mais linhas que o limite pedido.
    pub truncated: bool,
}

impl QueryResult {
    /// Resultado com estas colunas e linhas.
    pub fn new(columns: Vec<String>, rows: Vec<Vec<QueryValue>>, truncated: bool) -> Self {
        Self { columns, rows, truncated }
    }
}

/// Valor de uma célula de [`QueryResult`], já convertido para algo que o JSON representa.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum QueryValue {
    /// `NULL`.
    Null,
    /// Booleano.
    Bool(bool),
    /// Inteiro.
    Int(i64),
    /// Número de ponto flutuante.
    Float(f64),
    /// Texto, ou a representação textual de um tipo sem equivalente no JSON (data, hora).
    Text(String),
}

/// Uma consulta `sql!` preparada no banco pelo `check sql` (ADR 0068).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SqlCheck {
    /// Arquivo da chamada, como `file!()` o dá (relativo à raiz do workspace ou do pacote).
    pub file: String,
    /// Linha da chamada.
    pub line: u32,
    /// O SQL no dialeto do banco, com os marcadores de parâmetro.
    pub sql: String,
    /// O erro do banco ao preparar a consulta; `None` se ele a aceitou.
    pub error: Option<String>,
}

impl SqlCheck {
    /// Resultado da consulta de `file:line`.
    pub fn new(file: impl Into<String>, line: u32, sql: impl Into<String>, error: Option<String>) -> Self {
        Self { file: file.into(), line, sql: sql.into(), error }
    }
}

impl fmt::Debug for dyn DatabaseAdmin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatabaseAdmin").field("db", &self.describe()).finish()
    }
}

/// Gravidade de um achado do lint de migrations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum LintSeverity {
    /// Falha o `db lint`, a menos que a migration aceite o risco.
    Error,
    /// Aviso: o deploy pode quebrar a release anterior ou travar a tabela.
    Warning,
}

/// Um risco encontrado numa migration pelo `db lint` (ADR 0043).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct MigrationLint {
    /// `AAAAMMDDhhmmss_nome`.
    pub migration: String,
    /// Arquivo da migration.
    pub file: String,
    /// Regra (`invalid_definition`, `drop_column`, `index_on_existing_table`…).
    pub rule: String,
    pub severity: LintSeverity,
    /// O que pode dar errado.
    pub message: String,
    /// Como corrigir.
    pub fix: String,
    /// Motivo dado em `m.allow(..)`, quando a migration aceitou o risco.
    pub allowed: Option<String>,
}

impl MigrationLint {
    /// Achado ainda não aceito.
    #[must_use]
    pub fn new(
        migration: impl Into<String>,
        file: impl Into<String>,
        rule: impl Into<String>,
        severity: LintSeverity,
        message: String,
        fix: String,
    ) -> Self {
        Self {
            migration: migration.into(),
            file: file.into(),
            rule: rule.into(),
            severity,
            message,
            fix,
            allowed: None,
        }
    }

    /// O mesmo achado, aceito pela migration com este motivo.
    #[must_use]
    pub fn allowed(mut self, reason: &str) -> Self {
        self.allowed = Some(reason.to_owned());
        self
    }

    /// Se o achado ainda conta (não foi aceito).
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.allowed.is_none()
    }
}

/// Uma migration de dados e o seu progresso (`db data`, ADR 0103).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct DataMigrationInfo {
    /// Versão `AAAAMMDDhhmmss`.
    pub version: i64,
    /// Nome em snake_case.
    pub name: String,
    /// Onde o último lote gravado parou; `None` antes do primeiro.
    pub cursor: Option<i64>,
    /// Se já terminou.
    pub done: bool,
    /// Lotes gravados nesta execução (zero em `db data status`).
    pub batches: u64,
}

impl DataMigrationInfo {
    /// Cria a informação de uma migration de dados.
    pub fn new(version: i64, name: impl Into<String>, cursor: Option<i64>, done: bool, batches: u64) -> Self {
        Self { version, name: name.into(), cursor, done, batches }
    }
}

/// Uma migration e seu estado no banco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct MigrationInfo {
    /// Versão `AAAAMMDDhhmmss`.
    pub version: i64,
    pub name: String,
    pub state: MigrationState,
    /// Quando foi aplicada, no formato do banco (ausente se pendente).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_at: Option<String>,
}

impl MigrationInfo {
    /// Cria a informação de uma migration (`applied_at` ausente).
    pub fn new(version: i64, name: impl Into<String>, state: MigrationState) -> Self {
        Self { version, name: name.into(), state, applied_at: None }
    }

    /// Define quando a migration foi aplicada.
    #[must_use]
    pub fn with_applied_at(mut self, applied_at: impl Into<String>) -> Self {
        self.applied_at = Some(applied_at.into());
        self
    }
}

/// Estado de uma migration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum MigrationState {
    /// Registrada no banco e presente no código.
    Applied,
    /// Presente no código e ainda não aplicada.
    Pending,
    /// Registrada no banco, mas ausente do código (binário antigo ou migration apagada).
    MissingFromCode,
}

impl fmt::Display for MigrationState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            MigrationState::Applied => "aplicada",
            MigrationState::Pending => "pendente",
            MigrationState::MissingFromCode => "ausente do código",
        })
    }
}

/// Sinal de parada do worker: termina quando o processo deve encerrar.
pub type Shutdown = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// Operações dos jobs em segundo plano (ADR 0022) expostas na linha de comando da aplicação.
///
/// O `rors-web` roda `worker` e `jobs …` sem depender do `rors-jobs`: ele busca um
/// `Arc<dyn JobsAdmin>` nos serviços, registrado quando a aplicação chama `.jobs()`.
pub trait JobsAdmin: Send + Sync {
    /// Processa jobs das filas configuradas até `shutdown` terminar; espera os que estão
    /// rodando antes de voltar.
    fn work(&self, ctx: crate::Ctx, shutdown: Shutdown) -> AdminFuture<'_, ()>;

    /// Executa agora, um por vez, os jobs vencidos de todas as filas (para testes); repete até
    /// não haver mais nenhum vencido, no máximo `limit` execuções.
    fn run_due(&self, ctx: crate::Ctx, limit: usize) -> AdminFuture<'_, JobsRun>;

    /// Contagem por fila.
    fn status(&self) -> AdminFuture<'_, Vec<QueueStatus>>;

    /// Os jobs que esgotaram as tentativas, do mais recente ao mais antigo.
    fn failed(&self, limit: u32) -> AdminFuture<'_, Vec<FailedJob>>;

    /// A contagem por fila só dos jobs gravados com o tenant (ADR 0400). O padrão recusa, como o
    /// de [`JobsAdmin::failed_for_tenant`].
    fn status_for_tenant(&self, tenant: i64) -> AdminFuture<'_, Vec<QueueStatus>> {
        Box::pin(async move { Err(format!("esta fila não conta jobs por tenant (tenant {tenant})").into()) })
    }

    /// Os jobs falhos gravados com o tenant, do mais recente ao mais antigo (ADR 0398). O padrão
    /// recusa, para que uma implementação sem suporte a tenant não devolva uma lista vazia falsa.
    fn failed_for_tenant(&self, tenant: i64, _limit: u32) -> AdminFuture<'_, Vec<FailedJob>> {
        Box::pin(async move { Err(format!("esta fila não lista jobs por tenant (tenant {tenant})").into()) })
    }

    /// Devolve um job que falhou à fila, com as tentativas zeradas. `false` se não existe.
    fn retry(&self, id: i64) -> AdminFuture<'_, bool>;

    /// Devolve à fila, com as tentativas zeradas, os jobs falhos gravados com o tenant (ADR 0399).
    /// Devolve quantos. O padrão recusa, como o de [`JobsAdmin::discard_tenant`].
    fn retry_tenant(&self, tenant: i64) -> AdminFuture<'_, u64> {
        Box::pin(async move { Err(format!("esta fila não devolve jobs por tenant (tenant {tenant})").into()) })
    }

    /// Apaga um job que falhou. `false` se não existe.
    fn discard(&self, id: i64) -> AdminFuture<'_, bool>;

    /// Apaga todos os jobs gravados com o tenant (ADR 0396 e 0397): pendentes, agendados, falhos
    /// e em execução. Devolve quantos. O padrão recusa, para que uma implementação sem suporte a
    /// tenant não diga que apagou o que não apagou.
    fn discard_tenant(&self, tenant: i64) -> AdminFuture<'_, u64> {
        Box::pin(async move { Err(format!("esta fila não apaga jobs por tenant (tenant {tenant})").into()) })
    }

    /// Roda o agendador dos jobs com `cron` (ADR 0046) até `shutdown` terminar: a cada minuto,
    /// enfileira os jobs cujo horário chegou. Volta na hora se nenhum job tem `cron`.
    fn schedule(&self, shutdown: Shutdown) -> AdminFuture<'_, ()>;

    /// Uma passada do agendador como se o relógio marcasse `now_ms` (milissegundos desde
    /// 1970): enfileira os jobs cujo último horário até `now_ms` ainda não foi enfileirado.
    /// Devolve quantos (para testes).
    fn enqueue_scheduled_at(&self, now_ms: i64) -> AdminFuture<'_, usize>;

    /// Os jobs com `cron`, com o último horário enfileirado e o próximo.
    fn schedules(&self) -> AdminFuture<'_, Vec<JobSchedule>>;
}

/// O `i18n.ts` do frontend (ADR 0047): as mensagens dos `.ftl` compiladas para TypeScript.
/// Registrado pelo `rors-i18n` em `.i18n(..)` e lido pelo `rors contracts`.
pub trait I18nTypeScript: Send + Sync {
    /// O conteúdo do `i18n.ts`.
    ///
    /// # Errors
    ///
    /// Um `.ftl` que não pôde ser lido (o boot já o teria recusado).
    fn i18n_ts(&self) -> Result<String, String>;
}

impl fmt::Debug for dyn I18nTypeScript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("I18nTypeScript")
    }
}

/// Um job com `cron`, para `jobs schedules`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct JobSchedule {
    /// Nome do job.
    pub name: String,
    pub queue: String,
    /// A expressão, em UTC.
    pub cron: String,
    /// O último horário enfileirado (ms desde 1970); `None` antes da primeira passada do
    /// agendador.
    pub last_run_at_ms: Option<i64>,
    /// O próximo horário depois de agora (ms desde 1970).
    pub next_run_at_ms: Option<i64>,
}

impl JobSchedule {
    /// Um job agendado.
    pub fn new(
        name: impl Into<String>,
        queue: impl Into<String>,
        cron: impl Into<String>,
        last_run_at_ms: Option<i64>,
        next_run_at_ms: Option<i64>,
    ) -> Self {
        Self { name: name.into(), queue: queue.into(), cron: cron.into(), last_run_at_ms, next_run_at_ms }
    }
}

impl fmt::Debug for dyn JobsAdmin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JobsAdmin")
    }
}

/// Resultado de [`JobsAdmin::run_due`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct JobsRun {
    /// Jobs que terminaram com sucesso.
    pub performed: usize,
    /// Jobs que falharam (voltaram à fila para outra tentativa ou esgotaram as tentativas).
    pub failed: usize,
}

impl JobsRun {
    /// Resultado com as contagens dadas.
    pub const fn new(performed: usize, failed: usize) -> Self {
        Self { performed, failed }
    }
}

/// Jobs de uma fila, por estado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct QueueStatus {
    pub queue: String,
    /// Prontos para rodar agora.
    pub ready: u64,
    /// Agendados para depois (inclui os que esperam outra tentativa).
    pub scheduled: u64,
    /// Em execução por algum worker.
    pub running: u64,
    /// Esgotaram as tentativas.
    pub failed: u64,
    /// Quando o job pronto mais antigo deveria ter rodado (ms desde a época Unix); `None` sem
    /// jobs prontos. A diferença para agora é o tempo de espera na fila.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oldest_ready_at_ms: Option<i64>,
}

impl QueueStatus {
    /// Contagem de uma fila.
    pub fn new(queue: impl Into<String>, ready: u64, scheduled: u64, running: u64, failed: u64) -> Self {
        Self { queue: queue.into(), ready, scheduled, running, failed, oldest_ready_at_ms: None }
    }

    /// Com o horário do job pronto mais antigo.
    #[must_use]
    pub fn with_oldest_ready_at_ms(mut self, at_ms: Option<i64>) -> Self {
        self.oldest_ready_at_ms = at_ms;
        self
    }
}

/// Conexões do pool do banco, para as métricas (`db_client_connection_count`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PoolStats {
    /// Conexões abertas.
    pub open: u32,
    /// Abertas e livres.
    pub idle: u32,
    /// Máximo do pool (`database.pool.max_connections`).
    pub max: u32,
}

impl PoolStats {
    /// Estado do pool.
    pub const fn new(open: u32, idle: u32, max: u32) -> Self {
        Self { open, idle, max }
    }

    /// Conexões em uso (abertas e não livres).
    pub const fn used(&self) -> u32 {
        self.open.saturating_sub(self.idle)
    }
}

/// Um job que esgotou as tentativas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct FailedJob {
    pub id: i64,
    pub queue: String,
    /// Nome do job (`#[job(name = …)]` ou o nome do tipo).
    pub name: String,
    pub attempts: i64,
    /// A última mensagem de erro (truncada).
    pub error: String,
    /// Quando falhou pela última vez, em segundos desde 1970.
    pub failed_at: i64,
    /// O tenant gravado com o job (ADR 0390); fora do JSON quando não há (ADR 0392).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant: Option<i64>,
}

impl FailedJob {
    /// Um job que falhou.
    pub fn new(
        id: i64,
        queue: impl Into<String>,
        name: impl Into<String>,
        attempts: i64,
        error: impl Into<String>,
        failed_at: i64,
    ) -> Self {
        Self { id, queue: queue.into(), name: name.into(), attempts, error: error.into(), failed_at, tenant: None }
    }

    /// O mesmo job com o tenant gravado com ele (ADR 0392).
    #[must_use]
    pub const fn with_tenant(mut self, tenant: Option<i64>) -> Self {
        self.tenant = tenant;
        self
    }
}

/// E-mails capturados pela entrega local (`file` ou `memory`), para o painel `/_rors/mail`
/// (ADR 0037). Registrado pelo `rors-mailer` em `.mailer()`.
pub trait MailOutbox: Send + Sync {
    /// O transporte em uso: `file`, `memory` ou `smtp`.
    fn transport(&self) -> &'static str;

    /// Os capturados, do mais novo ao mais antigo, no máximo `limit`. Vazio com `smtp`.
    fn captured(&self, limit: usize) -> AdminFuture<'_, Vec<CapturedMail>>;

    /// Um capturado pelo `id`; `None` se não existe ou se o id não tem o formato esperado.
    fn captured_mail<'a>(&'a self, id: &'a str) -> AdminFuture<'a, Option<CapturedMail>>;

    /// Os previews declarados com `#[mail_preview]`, em ordem de nome (ADR 0145).
    fn previews(&self) -> Vec<MailPreview> {
        Vec::new()
    }

    /// Renderiza o preview `name` sem enviar nada: `None` se ele não existe, `Some(Err(..))` se a
    /// função do preview falhou (ADR 0145).
    fn preview(&self, name: &str) -> Option<Result<CapturedMail, String>> {
        let _ = name; // Sem previews registrados, nenhum nome existe.
        None
    }
}

/// Um preview de e-mail declarado com `#[mail_preview]` (ADR 0145).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct MailPreview {
    /// Caminho da função (`loja::features::accounts::mailers::preview_boas_vindas`): é o nome do preview.
    pub name: String,
    /// Arquivo da função, como `file!()` o dá.
    pub file: String,
    /// Linha da função.
    pub line: u32,
}

impl MailPreview {
    /// O preview `name`, declarado em `file:line`.
    pub fn new(name: impl Into<String>, file: impl Into<String>, line: u32) -> Self {
        Self { name: name.into(), file: file.into(), line }
    }

    /// Se `name` pode ser o nome de um preview: caminho Rust (letras, dígitos, `_` e `::`), até 256 bytes.
    pub fn is_valid_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 256
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b':')
    }
}

impl fmt::Debug for dyn MailOutbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MailOutbox")
    }
}

/// Um e-mail capturado pela entrega local.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CapturedMail {
    /// UUID v7 em hexadecimal (32 caracteres): ordena pela data.
    pub id: String,
    /// Quando foi entregue, em ms desde a época Unix.
    pub at_ms: i64,
    pub from: String,
    pub to: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    pub subject: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
}

impl CapturedMail {
    /// Um e-mail capturado.
    #[expect(clippy::too_many_arguments, reason = "struct de dados com campos públicos; construtor por campo")]
    pub fn new(
        id: impl Into<String>,
        at_ms: i64,
        from: impl Into<String>,
        to: Vec<String>,
        reply_to: Option<String>,
        subject: impl Into<String>,
        text: impl Into<String>,
        html: Option<String>,
    ) -> Self {
        Self { id: id.into(), at_ms, from: from.into(), to, reply_to, subject: subject.into(), text: text.into(), html }
    }

    /// `true` se `id` tem o formato de um id de e-mail capturado (32 dígitos hexadecimais
    /// minúsculos); vale como nome de arquivo sem risco de sair da pasta.
    pub fn is_valid_id(id: &str) -> bool {
        id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
}

/// Um Record declarado com `#[derive(Record)]`, para `explain model` (ADR 0054).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct RecordInfo {
    /// Nome do struct (`Category`).
    pub name: String,
    pub table: String,
    /// Arquivo e linha do `#[derive(Record)]`.
    pub file: String,
    pub line: u32,
    /// `#[record(timestamps)]`: `created_at` e `updated_at` preenchidos pelo framework.
    pub timestamps: bool,
    /// `#[record(tenant = "coluna")]`: a coluna do tenant (ADR 0387), se o Record tem uma.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    pub columns: Vec<RecordColumn>,
    pub associations: Vec<RecordAssociation>,
    /// SQL que o Record executa, no dialeto do banco configurado.
    pub queries: Vec<RecordQuery>,
}

impl RecordInfo {
    /// Cria a descrição de um Record, sem colunas, associações nem consultas.
    pub fn new(name: impl Into<String>, table: impl Into<String>, file: impl Into<String>, line: u32) -> Self {
        Self {
            name: name.into(),
            table: table.into(),
            file: file.into(),
            line,
            timestamps: false,
            tenant: None,
            columns: Vec::new(),
            associations: Vec::new(),
            queries: Vec::new(),
        }
    }
}

/// Uma coluna de um Record e o tipo Rust do campo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct RecordColumn {
    pub name: String,
    pub rust_type: String,
}

impl RecordColumn {
    /// Cria a descrição de uma coluna.
    pub fn new(name: impl Into<String>, rust_type: impl Into<String>) -> Self {
        Self { name: name.into(), rust_type: rust_type.into() }
    }
}

/// Uma associação declarada em `#[record(...)]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct RecordAssociation {
    /// `belongs_to`, `has_many`, `has_one`, `has_many_through` (com `foreign_key` no Record de
    /// junção) ou `many_to_many` (com `foreign_key` na tabela de junção).
    pub kind: String,
    pub name: String,
    /// Record do outro lado.
    pub target: String,
    pub foreign_key: String,
}

impl RecordAssociation {
    /// Cria a descrição de uma associação.
    pub fn new(
        kind: impl Into<String>,
        name: impl Into<String>,
        target: impl Into<String>,
        foreign_key: impl Into<String>,
    ) -> Self {
        Self { kind: kind.into(), name: name.into(), target: target.into(), foreign_key: foreign_key.into() }
    }
}

/// Uma operação do Record e o SQL dela.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct RecordQuery {
    /// `find`, `all`, `count`, `create`, `update` ou `delete`.
    pub operation: String,
    pub sql: String,
}

impl RecordQuery {
    /// Cria a descrição de uma operação.
    pub fn new(operation: impl Into<String>, sql: impl Into<String>) -> Self {
        Self { operation: operation.into(), sql: sql.into() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uma fila sem suporte a tenant: só o que o teste usa.
    struct NoTenants;

    impl JobsAdmin for NoTenants {
        fn work(&self, _: crate::Ctx, _: Shutdown) -> AdminFuture<'_, ()> {
            Box::pin(async { Ok(()) })
        }
        fn run_due(&self, _: crate::Ctx, _: usize) -> AdminFuture<'_, JobsRun> {
            Box::pin(async { Ok(JobsRun::new(0, 0)) })
        }
        fn status(&self) -> AdminFuture<'_, Vec<QueueStatus>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn failed(&self, _: u32) -> AdminFuture<'_, Vec<FailedJob>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn retry(&self, _: i64) -> AdminFuture<'_, bool> {
            Box::pin(async { Ok(false) })
        }
        fn discard(&self, _: i64) -> AdminFuture<'_, bool> {
            Box::pin(async { Ok(false) })
        }
        fn schedule(&self, _: Shutdown) -> AdminFuture<'_, ()> {
            Box::pin(async { Ok(()) })
        }
        fn enqueue_scheduled_at(&self, _: i64) -> AdminFuture<'_, usize> {
            Box::pin(async { Ok(0) })
        }
        fn schedules(&self) -> AdminFuture<'_, Vec<JobSchedule>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    #[tokio::test]
    async fn a_queue_without_tenant_support_refuses_to_act_by_tenant() {
        let err = NoTenants.discard_tenant(4).await.expect_err("não diz que apagou o que não apagou");
        assert!(err.to_string().contains("não apaga jobs por tenant (tenant 4)"), "{err}");
        let err = NoTenants.status_for_tenant(4).await.expect_err("não devolve uma contagem vazia falsa");
        assert!(err.to_string().contains("não conta jobs por tenant (tenant 4)"), "{err}");
        let err = NoTenants.retry_tenant(4).await.expect_err("não diz que devolveu o que não devolveu");
        assert!(err.to_string().contains("não devolve jobs por tenant (tenant 4)"), "{err}");
        let err = NoTenants.failed_for_tenant(4, 10).await.expect_err("não devolve uma lista vazia falsa");
        assert!(err.to_string().contains("não lista jobs por tenant (tenant 4)"), "{err}");
    }
}
