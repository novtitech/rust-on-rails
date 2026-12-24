//! Conexão com o banco (`Db`) e transações (`Tx`).

use std::fmt;
use std::path::Path;

use rors_core::config::{DatabaseSection, mask_url};

use crate::error::DbError;

/// Dialeto SQL de um banco suportado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Dialect {
    Sqlite,
    Postgres,
}

impl Dialect {
    /// Dialeto indicado pelo esquema da URL (`sqlite:`, `postgres://`, `postgresql://`).
    ///
    /// # Errors
    ///
    /// [`DbError::Url`] se a URL estiver vazia e [`DbError::Dialect`] se o esquema for desconhecido.
    pub fn from_url(url: &str) -> Result<Self, DbError> {
        let url = url.trim();
        if url.is_empty() {
            return Err(DbError::Url(
                "`database.url` não está definida. Defina `RORS__DATABASE__URL` (ex.: `sqlite://db/development.sqlite3` \
                 ou `postgres://usuario:senha@localhost/banco`)"
                    .into(),
            ));
        }
        let scheme = url.split_once(':').map(|(s, _)| s.to_ascii_lowercase()).unwrap_or_default();
        match scheme.as_str() {
            "sqlite" => Ok(Dialect::Sqlite),
            "postgres" | "postgresql" => Ok(Dialect::Postgres),
            other => Err(DbError::Dialect(format!(
                "esquema de URL `{other}` não suportado em `{}`. Suportados nesta versão: `sqlite:` e `postgres://`",
                mask_url(url)
            ))),
        }
    }

    /// Nome curto (`sqlite`, `postgres`), igual à feature do crate.
    pub fn as_str(&self) -> &'static str {
        match self {
            Dialect::Sqlite => "sqlite",
            Dialect::Postgres => "postgres",
        }
    }

    fn compiled(self) -> bool {
        match self {
            Dialect::Sqlite => cfg!(feature = "sqlite"),
            Dialect::Postgres => cfg!(feature = "postgres"),
        }
    }
}

impl fmt::Display for Dialect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone)]
pub(crate) enum Pool {
    #[cfg(feature = "sqlite")]
    Sqlite(sqlx::SqlitePool),
    #[cfg(feature = "postgres")]
    Postgres(sqlx::PgPool),
}

/// Pool de conexões com o banco da aplicação.
///
/// Barato de clonar. Criado de forma preguiçosa: nenhuma conexão é aberta até a primeira
/// consulta, então o boot não depende do banco estar no ar (ADR 0003).
#[derive(Clone)]
pub struct Db {
    pub(crate) pool: Pool,
    dialect: Dialect,
    masked_url: String,
    /// A réplica de leitura de `database.reader_url` (ADR 0157), se configurada.
    reader: Option<std::sync::Arc<Db>>,
}

impl fmt::Debug for Db {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = f.debug_struct("Db");
        out.field("dialect", &self.dialect).field("url", &self.masked_url);
        if let Some(reader) = &self.reader {
            out.field("reader", &reader.masked_url);
        }
        out.finish()
    }
}

impl Db {
    /// Conexões abertas, livres e o máximo do pool, para métricas.
    pub fn pool_stats(&self) -> rors_core::PoolStats {
        let (open, idle, max) = match &self.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(p) => (p.size(), p.num_idle(), p.options().get_max_connections()),
            #[cfg(feature = "postgres")]
            Pool::Postgres(p) => (p.size(), p.num_idle(), p.options().get_max_connections()),
        };
        rors_core::PoolStats::new(open, u32::try_from(idle).unwrap_or(u32::MAX), max)
    }

    /// Cria o pool a partir da seção `[database]`. Caminhos SQLite relativos são resolvidos
    /// a partir de `root` (a raiz do projeto), e o arquivo é criado se não existir.
    ///
    /// Precisa ser chamado dentro de um runtime Tokio (o pool agenda tarefas de manutenção).
    ///
    /// # Errors
    ///
    /// URL ausente ou inválida (`RORS-DB-001`), dialeto não compilado (`RORS-DB-002`) ou
    /// chamada fora de um runtime Tokio (`RORS-DB-003`).
    pub fn connect_lazy(section: &DatabaseSection, root: &Path) -> Result<Self, DbError> {
        let dialect = Dialect::from_url(&section.url)?;
        if !dialect.compiled() {
            return Err(DbError::Dialect(format!(
                "o suporte a `{dialect}` não foi compilado. Ative a feature `{dialect}` do crate `rors` \
                 (ex.: `rors = {{ version = \"…\", features = [\"{dialect}\"] }}`)"
            )));
        }
        if tokio::runtime::Handle::try_current().is_err() {
            return Err(DbError::driver(
                "criação do pool",
                "o pool de conexões precisa de um runtime Tokio; crie o `Db` dentro de `#[tokio::main]` ou `#[tokio::test]`",
            ));
        }
        let masked_url = section.masked_url();
        let pool = build_pool(dialect, section, root, &masked_url)?;
        let reader = Self::connect_reader(dialect, section, root)?;
        Ok(Self { pool, dialect, masked_url, reader })
    }

    /// O pool da réplica de `database.reader_url`, com o mesmo `[database.pool]`; `None` sem ela.
    fn connect_reader(
        dialect: Dialect,
        section: &DatabaseSection,
        root: &Path,
    ) -> Result<Option<std::sync::Arc<Db>>, DbError> {
        if section.reader_url.trim().is_empty() {
            return Ok(None);
        }
        let replica = DatabaseSection { url: section.reader_url.clone(), reader_url: String::new(), ..section.clone() };
        let masked_url = replica.masked_url();
        let reader_dialect = Dialect::from_url(&replica.url)?;
        if reader_dialect != dialect {
            return Err(DbError::Url(format!(
                "`database.reader_url` ({masked_url}) é {reader_dialect}, e `database.url` é {dialect}: a réplica \
                 precisa ser do mesmo banco que o primário"
            )));
        }
        let pool = build_pool(dialect, &replica, root, &masked_url)?;
        Ok(Some(std::sync::Arc::new(Self { pool, dialect, masked_url, reader: None })))
    }

    /// O banco para leituras: a réplica de `database.reader_url` (ADR 0157), ou este mesmo banco
    /// quando ela não está configurada.
    ///
    /// A réplica pode estar atrasada em relação ao primário: leia dela o que tolera alguns
    /// segundos de atraso (listas, relatórios), e do primário o que a mesma requisição acabou de
    /// gravar. Escrever nela falha no banco, não aqui.
    ///
    /// Numa requisição de escrita (`POST`, `PUT`, `PATCH`, `DELETE`), e nas do mesmo cliente
    /// por `database.sticky_reads` depois dela, devolve o primário: quem acabou de gravar lê o
    /// que gravou (*sticky reads*, ADR 0207).
    ///
    /// ```ignore
    /// let products = Product::query().order(products::name.asc()).all(ctx.db().reader()).await?;
    /// ```
    pub fn reader(&self) -> &Db {
        // Numa escrita e logo depois dela, o primário: a réplica pode não ter o que foi escrito
        // (ADR 0207).
        if rors_core::read_routing::prefers_primary() {
            return self;
        }
        self.reader.as_deref().unwrap_or(self)
    }

    /// Se há uma réplica de leitura configurada.
    pub fn has_reader(&self) -> bool {
        self.reader.is_some()
    }

    /// Cria o pool a partir da configuração carregada, aplicando a política de transporte:
    /// fora de `development` e `test`, PostgreSQL remoto exige TLS verificado
    /// (`sslmode=verify-full` ou `verify-ca`), a menos que `database.allow_insecure_tls = true`.
    ///
    /// # Errors
    ///
    /// Os de [`Db::connect_lazy`] e `RORS-DB-011` (TLS não verificado).
    pub fn from_config(config: &rors_core::Config) -> Result<Self, DbError> {
        let section = &config.framework().database;
        let relaxed_env = matches!(config.env(), "development" | "test");
        let urls = std::iter::once(&section.url).chain(Some(&section.reader_url).filter(|u| !u.trim().is_empty()));
        for url in urls {
            if Dialect::from_url(url)? == Dialect::Postgres && !relaxed_env && !section.allow_insecure_tls {
                #[cfg(feature = "postgres")]
                if let Some(problem) = pg_transport_problem(url) {
                    return Err(DbError::InsecureTransport(format!(
                        "{problem} em `{}` (ambiente `{}`)",
                        rors_core::config::mask_url(url),
                        config.env()
                    )));
                }
            }
        }
        Self::connect_lazy(section, config.root())
    }

    /// Dialeto deste banco.
    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// URL com a senha mascarada.
    pub fn masked_url(&self) -> &str {
        &self.masked_url
    }

    /// Abre uma conexão e executa `SELECT 1` no primário e, se configurada, na réplica de
    /// leitura.
    ///
    /// # Errors
    ///
    /// `RORS-DB-003` se o banco estiver inacessível.
    pub async fn ping(&self) -> Result<(), DbError> {
        self.ping_one().await?;
        match &self.reader {
            Some(reader) => reader.ping_one().await,
            None => Ok(()),
        }
    }

    async fn ping_one(&self) -> Result<(), DbError> {
        let context = || format!("conexão com {}", self.masked_url);
        match &self.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(p) => sqlx::query("SELECT 1").execute(p).await.map(drop),
            #[cfg(feature = "postgres")]
            Pool::Postgres(p) => sqlx::query("SELECT 1").execute(p).await.map(drop),
        }
        .map_err(|e| DbError::driver(context(), e))
    }

    /// Inicia uma transação. Se o [`Tx`] for descartado sem [`Tx::commit`], tudo é desfeito.
    ///
    /// # Errors
    ///
    /// `RORS-DB-003` se não for possível obter uma conexão.
    pub async fn begin(&self) -> Result<Tx, DbError> {
        let inner = match &self.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(p) => p.begin().await.map(TxInner::Sqlite),
            #[cfg(feature = "postgres")]
            Pool::Postgres(p) => p.begin().await.map(TxInner::Postgres),
        }
        .map_err(|e| DbError::driver("início de transação", e))?;
        Ok(Tx { inner, savepoints: 0 })
    }

    /// Inicia uma transação com o nível de isolamento pedido (ADR 0452). No PostgreSQL, ela
    /// começa com `BEGIN ISOLATION LEVEL …`. No SQLite, toda transação já é serializável, o nível
    /// mais forte, e o pedido é atendido sem mudar nada.
    ///
    /// ```ignore
    /// let mut tx = ctx.db().begin_with(Isolation::Serializable).await?;
    /// ```
    ///
    /// # Errors
    ///
    /// `RORS-DB-003` se não for possível obter uma conexão.
    pub async fn begin_with(&self, isolation: Isolation) -> Result<Tx, DbError> {
        let inner = match &self.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(p) => p.begin().await.map(TxInner::Sqlite),
            #[cfg(feature = "postgres")]
            Pool::Postgres(p) => p.begin_with(isolation.begin_postgres()).await.map(TxInner::Postgres),
        }
        .map_err(|e| DbError::driver("início de transação", e))?;
        #[cfg(not(feature = "postgres"))]
        let _ = isolation; // Só o PostgreSQL escolhe o nível; o SQLite já é serializável.
        Ok(Tx { inner, savepoints: 0 })
    }

    /// Roda `work` numa transação: com `Ok`, confirma; com `Err`, desfaz e espera o rollback
    /// terminar antes de devolver o erro (ADR 0451). Prefira a um `begin` com `?` no meio: a
    /// transação descartada também é desfeita, mas o `sqlx` deixa o rollback para depois, e até
    /// lá ela segura as travas do banco.
    ///
    /// ```ignore
    /// let order = ctx.db().transaction(async |tx| {
    ///     let order = Order::create(form, &mut *tx).await?;
    ///     Stock::update(item_id, StockChange::take(1), &mut *tx).await?;
    ///     Ok::<_, AppError>(order)
    /// }).await?;
    /// ```
    ///
    /// O erro é o de `work`, que só precisa aceitar um [`DbError`] (`AppError` aceita). Se a tarefa
    /// for cancelada no meio (o *future* descartado, como num timeout), a transação é desfeita ao
    /// ser descartada, sem esperar.
    ///
    /// # Errors
    ///
    /// O erro de `work`, ou `RORS-DB-003` se não for possível abrir ou confirmar a transação.
    pub async fn transaction<T, E>(&self, work: impl AsyncFnOnce(&mut Tx) -> Result<T, E>) -> Result<T, E>
    where
        E: From<DbError>,
    {
        finish(self.begin().await?, work).await
    }

    /// O [`Db::transaction`] com o nível de isolamento pedido, como no [`Db::begin_with`]
    /// (ADR 0452). Com `Isolation::Serializable` no PostgreSQL, o `commit` pode falhar com
    /// `RORS-DB-003` (`could not serialize access`) quando outra transação mexeu nas mesmas
    /// linhas: repita a operação.
    ///
    /// # Errors
    ///
    /// Os de [`Db::transaction`].
    pub async fn transaction_with<T, E>(
        &self,
        isolation: Isolation,
        work: impl AsyncFnOnce(&mut Tx) -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<DbError>,
    {
        finish(self.begin_with(isolation).await?, work).await
    }

    /// O [`Db::transaction_with`] que repete `work` numa transação nova quando o banco a desfaz
    /// por conflito com outra simultânea (`RORS-DB-047`, ADR 0455), até `attempts` vezes ao todo
    /// (`0` vale como `1`).
    ///
    /// É o que o banco pede no nível `Serializable`: no PostgreSQL, `could not serialize access`
    /// e *deadlock* só se resolvem repetindo a transação inteira. Entre as tentativas há uma
    /// espera curta e aleatória, que cresce de 10 ms até 160 ms, para as transações em conflito
    /// não colidirem de novo. Qualquer outro erro volta na hora, sem repetir.
    ///
    /// `work` roda de novo do começo: tudo o que ela faz fora do banco (enviar e-mail, chamar
    /// outro serviço) também se repete. Deixe esses efeitos para depois do `Ok`, ou use a fila de
    /// jobs, que grava na mesma transação.
    ///
    /// ```ignore
    /// let order = db.transaction_with_retry(Isolation::Serializable, 3, async |tx| {
    ///     let mut stock = Stock::find(item, &mut *tx).await?;
    ///     stock.update(Reserve { quantity: stock.quantity - 1 }, &mut *tx).await?;
    ///     Order::create(new_order, &mut *tx).await
    /// }).await?;
    /// ```
    ///
    /// # Errors
    ///
    /// Os de [`Db::transaction`]; `RORS-DB-047` se a última tentativa também conflitar.
    pub async fn transaction_with_retry<T, E>(
        &self,
        isolation: Isolation,
        attempts: u32,
        mut work: impl AsyncFnMut(&mut Tx) -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<DbError> + rors_core::ErrorCode,
    {
        let attempts = attempts.max(1);
        let mut attempt = 1;
        loop {
            match finish(self.begin_with(isolation).await?, &mut work).await {
                Err(e) if attempt < attempts && e.error_code() == Some(crate::error::SERIALIZATION_FAILURE) => {
                    tracing::debug!(attempt, attempts, "transação desfeita por conflito com outra; repetindo");
                    tokio::time::sleep(retry_delay(attempt)).await;
                    attempt += 1;
                }
                result => return result,
            }
        }
    }

    /// Fecha o pool, esperando as conexões em uso serem devolvidas.
    pub async fn close(&self) {
        match &self.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(p) => p.close().await,
            #[cfg(feature = "postgres")]
            Pool::Postgres(p) => p.close().await,
        }
        if let Some(reader) = &self.reader {
            Box::pin(reader.close()).await;
        }
    }

    /// Pool SQLite do `sqlx`, para SQL escrito à mão (escape hatch, sem verificação de schema).
    #[cfg(feature = "sqlite")]
    pub fn as_sqlite(&self) -> Option<&sqlx::SqlitePool> {
        match &self.pool {
            Pool::Sqlite(p) => Some(p),
            #[cfg(feature = "postgres")]
            Pool::Postgres(_) => None,
        }
    }

    /// Prepara `sql` no banco, sem executar: o banco confere a sintaxe, as tabelas, as colunas
    /// e os tipos (`check sql`, ADR 0068). `Ok(Some(mensagem))` quando o banco recusa a consulta;
    /// falha de conexão ou do pool é `Err`, para não passar por recusa.
    pub(crate) async fn prepare(&self, sql: &str) -> Result<Option<String>, DbError> {
        use sqlx::{Executor as _, SqlSafeStr as _};
        let sql = sqlx::AssertSqlSafe(sql.to_owned()).into_sql_str();
        let result = match &self.pool {
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(p) => p.prepare(sql).await.map(drop),
            #[cfg(feature = "postgres")]
            Pool::Postgres(p) => p.prepare(sql).await.map(drop),
        };
        match result {
            Ok(()) => Ok(None),
            Err(sqlx::Error::Database(db)) => Ok(Some(db.message().to_owned())),
            Err(e) => Err(DbError::driver("preparação das consultas `sql!` (check sql)", e)),
        }
    }

    /// Pool PostgreSQL do `sqlx`, para SQL escrito à mão (escape hatch, sem verificação de schema).
    #[cfg(feature = "postgres")]
    pub fn as_postgres(&self) -> Option<&sqlx::PgPool> {
        match &self.pool {
            Pool::Postgres(p) => Some(p),
            #[cfg(feature = "sqlite")]
            Pool::Sqlite(_) => None,
        }
    }
}

#[cfg_attr(not(feature = "sqlite"), expect(unused_variables, reason = "`root` só resolve caminhos de arquivos SQLite"))]
fn build_pool(dialect: Dialect, section: &DatabaseSection, root: &Path, masked: &str) -> Result<Pool, DbError> {
    let invalid = |e: sqlx::Error| DbError::Url(format!("`database.url` inválida (`{masked}`): {e}"));
    match dialect {
        #[cfg(feature = "sqlite")]
        Dialect::Sqlite => {
            use std::str::FromStr as _;
            let mut options = sqlx::sqlite::SqliteConnectOptions::from_str(&section.url).map_err(invalid)?;
            let file = options.get_filename().to_path_buf();
            // Bancos em memória usam nomes `file:...`; arquivos relativos partem da raiz do projeto.
            let in_memory = file.to_string_lossy().starts_with("file:");
            if !in_memory {
                let file = if file.is_relative() { root.join(file) } else { file };
                if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(dir)
                        .map_err(|e| DbError::driver(format!("criação do diretório {}", dir.display()), e))?;
                }
                // WAL por padrão (ADR 0473): no journal de reversão, uma conexão com o schema de
                // antes de uma migration não consegue conferi-lo enquanto outra escreve e responde
                // `no such table`.
                options = options
                    .filename(file)
                    .create_if_missing(true)
                    .pragma("journal_mode", section.sqlite_journal_mode.as_pragma());
            }
            Ok(Pool::Sqlite(pool_options(section).connect_lazy_with(options)))
        }
        #[cfg(feature = "postgres")]
        Dialect::Postgres => {
            use std::str::FromStr as _;
            let options = sqlx::postgres::PgConnectOptions::from_str(&section.url).map_err(invalid)?;
            Ok(Pool::Postgres(pool_options(section).connect_lazy_with(options)))
        }
        #[allow(unreachable_patterns, reason = "o braço só é alcançável com algum dialeto desligado")]
        other => Err(DbError::Dialect(format!("o suporte a `{other}` não foi compilado"))),
    }
}

/// Por que a conexão PostgreSQL não tem TLS verificado, ou `None` se tem (ou se é local:
/// socket Unix, `localhost`, `127.0.0.1` ou `::1`). Considera também `PGSSLMODE`.
#[cfg(feature = "postgres")]
fn pg_transport_problem(url: &str) -> Option<String> {
    use sqlx::postgres::{PgConnectOptions, PgSslMode};
    use std::str::FromStr as _;
    // URL inválida: o erro com código certo sai de `connect_lazy` logo depois.
    let options = PgConnectOptions::from_str(url).ok()?;
    let local = pg_is_local(&options);
    match options.get_ssl_mode() {
        _ if local => None,
        PgSslMode::VerifyCa | PgSslMode::VerifyFull => None,
        mode => Some(format!(
            "conexão PostgreSQL remota com `sslmode={mode:?}` (TLS opcional ou sem verificar o certificado)"
        )),
    }
}

/// Conexão por socket Unix ou pelo loopback (`localhost`, `127.0.0.1`, `::1`).
#[cfg(feature = "postgres")]
pub(crate) fn pg_is_local(options: &sqlx::postgres::PgConnectOptions) -> bool {
    let host = options.get_host();
    options.get_socket().is_some()
        || host.starts_with('/')
        || matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]")
}

/// Se o banco da URL está nesta máquina: SQLite sempre; PostgreSQL por socket ou loopback.
/// URL inválida conta como remota.
pub(crate) fn is_local(url: &str) -> bool {
    match Dialect::from_url(url) {
        Ok(Dialect::Sqlite) => true,
        #[cfg(feature = "postgres")]
        Ok(Dialect::Postgres) => {
            use std::str::FromStr as _;
            sqlx::postgres::PgConnectOptions::from_str(url).is_ok_and(|o| pg_is_local(&o))
        }
        _ => false,
    }
}

fn pool_options<DB: sqlx::Database>(section: &DatabaseSection) -> sqlx::pool::PoolOptions<DB> {
    let pool = &section.pool;
    sqlx::pool::PoolOptions::new()
        .max_connections(pool.max_connections)
        .min_connections(pool.min_connections)
        .acquire_timeout(pool.acquire_timeout.as_duration())
        .idle_timeout(pool.idle_timeout.as_duration())
}

pub(crate) enum TxInner {
    #[cfg(feature = "sqlite")]
    Sqlite(sqlx::Transaction<'static, sqlx::Sqlite>),
    #[cfg(feature = "postgres")]
    Postgres(sqlx::Transaction<'static, sqlx::Postgres>),
}

/// Confirma `tx` se `work` devolve `Ok`; senão, desfaz e espera o rollback terminar (ADR 0451).
async fn finish<T, E>(mut tx: Tx, work: impl AsyncFnOnce(&mut Tx) -> Result<T, E>) -> Result<T, E>
where
    E: From<DbError>,
{
    match work(&mut tx).await {
        Ok(value) => {
            tx.commit().await?;
            Ok(value)
        }
        Err(e) => {
            // Se o rollback falhar, a conexão está com problema e o `sqlx` a fecha; o erro de
            // `work` é o que importa a quem chamou.
            if let Err(rollback) = tx.rollback().await {
                tracing::warn!(error = %rollback, "rollback da transação falhou; a conexão é descartada");
            }
            Err(e)
        }
    }
}

/// A espera antes da tentativa `attempt + 1` do [`Db::transaction_with_retry`]: aleatória entre
/// zero e um teto que dobra a cada tentativa, de 10 ms até 160 ms (*full jitter*). A aleatoriedade
/// só espalha as tentativas; não protege nada, então vem do `RandomState` da biblioteca padrão.
fn retry_delay(attempt: u32) -> std::time::Duration {
    use std::hash::{BuildHasher as _, Hasher as _};
    let ceiling = 10u64 << attempt.saturating_sub(1).min(4);
    let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
    std::time::Duration::from_millis(random % (ceiling + 1))
}

/// Nível de isolamento de uma transação ([`Db::begin_with`], ADR 0452).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Isolation {
    /// Cada comando vê o que já estava confirmado quando ele começou (o padrão do PostgreSQL).
    ReadCommitted,
    /// Todos os comandos veem o que estava confirmado quando a transação começou.
    RepeatableRead,
    /// Como se as transações rodassem uma depois da outra; o `commit` pode falhar com
    /// `could not serialize access`, e a operação precisa ser repetida.
    Serializable,
}

impl Isolation {
    #[cfg(feature = "postgres")]
    fn begin_postgres(self) -> &'static str {
        match self {
            Self::ReadCommitted => "BEGIN ISOLATION LEVEL READ COMMITTED",
            Self::RepeatableRead => "BEGIN ISOLATION LEVEL REPEATABLE READ",
            Self::Serializable => "BEGIN ISOLATION LEVEL SERIALIZABLE",
        }
    }
}

/// Transação em andamento. Descartada sem [`Tx::commit`], é desfeita (rollback).
pub struct Tx {
    pub(crate) inner: TxInner,
    /// Quantos savepoints de [`Tx::savepoint`] estão abertos: dá nome ao próximo.
    pub(crate) savepoints: u32,
}

impl fmt::Debug for Tx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let dialect = match &self.inner {
            #[cfg(feature = "sqlite")]
            TxInner::Sqlite(_) => Dialect::Sqlite,
            #[cfg(feature = "postgres")]
            TxInner::Postgres(_) => Dialect::Postgres,
        };
        f.debug_struct("Tx").field("dialect", &dialect).finish()
    }
}

impl Tx {
    /// Confirma a transação.
    ///
    /// # Errors
    ///
    /// `RORS-DB-003` se o banco recusar o commit.
    pub async fn commit(self) -> Result<(), DbError> {
        match self.inner {
            #[cfg(feature = "sqlite")]
            TxInner::Sqlite(tx) => tx.commit().await,
            #[cfg(feature = "postgres")]
            TxInner::Postgres(tx) => tx.commit().await,
        }
        .map_err(|e| DbError::driver("commit", e))
    }

    /// Roda `work` num savepoint desta transação (ADR 0452): com `Ok`, mantém o que ele gravou;
    /// com `Err`, desfaz só isso (`ROLLBACK TO SAVEPOINT`) e devolve o erro, com a transação
    /// ainda utilizável. No PostgreSQL, é o jeito de seguir depois de um comando que falhou,
    /// como uma inclusão recusada pela unicidade. Savepoints podem ser aninhados.
    ///
    /// ```ignore
    /// db.transaction(async |tx| {
    ///     let order = Order::create(form, &mut *tx).await?;
    ///     // Um cupom repetido não derruba o pedido.
    ///     let applied = tx.savepoint(async |tx| Coupon::create(coupon, &mut *tx).await).await.is_ok();
    ///     Ok::<_, AppError>((order, applied))
    /// }).await?;
    /// ```
    ///
    /// # Errors
    ///
    /// O erro de `work`, ou `RORS-DB-003` se o banco recusar o `SAVEPOINT` ou o `RELEASE`.
    pub async fn savepoint<T, E>(&mut self, work: impl AsyncFnOnce(&mut Tx) -> Result<T, E>) -> Result<T, E>
    where
        E: From<DbError>,
    {
        // O nome é gerado aqui, nunca vem de fora: `rors_sp_<profundidade>`.
        let name = format!("rors_sp_{}", self.savepoints.saturating_add(1));
        self.command(&format!("SAVEPOINT {name}")).await?;
        self.savepoints = self.savepoints.saturating_add(1);
        let result = work(self).await;
        self.savepoints = self.savepoints.saturating_sub(1);
        match result {
            Ok(value) => {
                self.command(&format!("RELEASE SAVEPOINT {name}")).await?;
                Ok(value)
            }
            Err(e) => {
                // O `ROLLBACK TO` desfaz e mantém o savepoint; o `RELEASE` o tira da pilha. Se
                // falharem, a transação inteira está perdida, e o `commit` dela vai dizer.
                for command in [format!("ROLLBACK TO SAVEPOINT {name}"), format!("RELEASE SAVEPOINT {name}")] {
                    if let Err(failure) = self.command(&command).await {
                        tracing::warn!(error = %failure, "desfazer o savepoint falhou");
                        break;
                    }
                }
                Err(e)
            }
        }
    }

    /// Um comando sem parâmetros nesta transação.
    async fn command(&mut self, sql: &str) -> Result<(), DbError> {
        use crate::record::Executor as _;
        (&mut *self)
            .conn()
            .execute(sql.to_owned(), Vec::new())
            .await
            .map(drop)
            .map_err(|e| DbError::driver("savepoint", e))
    }

    /// Desfaz a transação explicitamente (o mesmo que descartá-la, mas aguardando o banco).
    ///
    /// # Errors
    ///
    /// `RORS-DB-003` se o banco recusar o rollback.
    pub async fn rollback(self) -> Result<(), DbError> {
        match self.inner {
            #[cfg(feature = "sqlite")]
            TxInner::Sqlite(tx) => tx.rollback().await,
            #[cfg(feature = "postgres")]
            TxInner::Postgres(tx) => tx.rollback().await,
        }
        .map_err(|e| DbError::driver("rollback", e))
    }

    /// Transação SQLite do `sqlx`, para SQL escrito à mão.
    #[cfg(feature = "sqlite")]
    pub fn as_sqlite(&mut self) -> Option<&mut sqlx::Transaction<'static, sqlx::Sqlite>> {
        match &mut self.inner {
            TxInner::Sqlite(tx) => Some(tx),
            #[cfg(feature = "postgres")]
            TxInner::Postgres(_) => None,
        }
    }

    /// Transação PostgreSQL do `sqlx`, para SQL escrito à mão.
    #[cfg(feature = "postgres")]
    pub fn as_postgres(&mut self) -> Option<&mut sqlx::Transaction<'static, sqlx::Postgres>> {
        match &mut self.inner {
            TxInner::Postgres(tx) => Some(tx),
            #[cfg(feature = "sqlite")]
            TxInner::Sqlite(_) => None,
        }
    }

    /// Executa SQL sem parâmetros (uma ou mais instruções). Uso interno das migrations.
    pub(crate) async fn execute_script(&mut self, sql: &str) -> Result<(), sqlx::Error> {
        let sql = sqlx::AssertSqlSafe(sql.to_owned());
        match &mut self.inner {
            #[cfg(feature = "sqlite")]
            TxInner::Sqlite(tx) => sqlx::raw_sql(sql).execute(&mut **tx).await.map(drop),
            #[cfg(feature = "postgres")]
            TxInner::Postgres(tx) => sqlx::raw_sql(sql).execute(&mut **tx).await.map(drop),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A espera entre tentativas fica entre zero e o teto, que dobra de 10 ms até 160 ms (ADR 0455).
    #[test]
    fn the_retry_delay_stays_under_a_ceiling_that_doubles_up_to_160ms() {
        for (attempt, ceiling) in [(1, 10), (2, 20), (3, 40), (4, 80), (5, 160), (6, 160), (u32::MAX, 160)] {
            let delays: Vec<u128> = (0..200).map(|_| retry_delay(attempt).as_millis()).collect();
            assert!(delays.iter().all(|&d| d <= ceiling), "tentativa {attempt}: {delays:?}");
            assert!(delays.iter().any(|&d| d != delays[0]), "aleatória: {delays:?}");
        }
    }

    #[test]
    fn dialect_comes_from_the_url_scheme() {
        assert_eq!(Dialect::from_url("sqlite://db/dev.sqlite3").unwrap(), Dialect::Sqlite);
        assert_eq!(Dialect::from_url("sqlite::memory:").unwrap(), Dialect::Sqlite);
        assert_eq!(Dialect::from_url("postgres://u:p@h/db").unwrap(), Dialect::Postgres);
        assert_eq!(Dialect::from_url("PostgreSQL://h/db").unwrap(), Dialect::Postgres);
    }

    #[test]
    fn empty_url_explains_how_to_configure() {
        let err = Dialect::from_url("  ").unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-001]") && err.contains("RORS__DATABASE__URL"), "{err}");
    }

    #[test]
    fn unknown_scheme_is_rejected_without_leaking_the_password() {
        let err = Dialect::from_url("mysql://app:s3nh4@h/db").unwrap_err().to_string();
        assert!(err.starts_with("[RORS-DB-002]"), "{err}");
        assert!(!err.contains("s3nh4"), "{err}");
    }

    #[cfg(feature = "postgres")]
    #[test]
    fn remote_postgres_requires_verified_tls() {
        assert!(pg_transport_problem("postgres://app:s@db.interno/loja").is_some());
        assert!(pg_transport_problem("postgres://app:s@db.interno/loja?sslmode=require").is_some());
        assert!(pg_transport_problem("postgres://app:s@db.interno/loja?sslmode=verify-full").is_none());
        assert!(pg_transport_problem("postgres://app:s@db.interno/loja?sslmode=verify-ca").is_none());
        assert!(pg_transport_problem("postgres://app:s@localhost/loja").is_none());
        assert!(pg_transport_problem("postgres://app:s@127.0.0.1:5432/loja").is_none());
        assert!(pg_transport_problem("postgres:///loja?host=/var/run/postgresql").is_none());
    }

    #[test]
    fn connecting_outside_a_runtime_is_an_error_not_a_panic() {
        let section = DatabaseSection { url: "sqlite::memory:".into(), ..Default::default() };
        let err = Db::connect_lazy(&section, Path::new(".")).unwrap_err().to_string();
        assert!(err.contains("runtime Tokio"), "{err}");
    }
}
