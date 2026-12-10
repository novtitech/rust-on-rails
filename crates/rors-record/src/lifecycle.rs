//! `db create` e `db drop`: criar e apagar o banco da URL configurada (ADR 0053).
//!
//! SQLite: o banco é o arquivo da URL (caminho relativo à raiz do projeto); apagar remove
//! também os arquivos `-wal`, `-shm` e `-journal`. PostgreSQL: `CREATE DATABASE` e
//! `DROP DATABASE` por uma conexão ao banco de manutenção (`postgres`, ou `template1` se
//! aquele não aceitar a conexão), com as mesmas credenciais e o mesmo TLS da URL.

use std::path::Path;

use rors_core::config::DatabaseSection;

use crate::DbError;
use crate::db::Dialect;

/// Cria o banco, se não existir. `true` se criou.
#[cfg_attr(not(feature = "sqlite"), expect(unused_variables, reason = "`root` só resolve caminhos SQLite"))]
pub(crate) async fn create(section: &DatabaseSection, root: &Path) -> Result<bool, DbError> {
    match Dialect::from_url(&section.url)? {
        #[cfg(feature = "sqlite")]
        Dialect::Sqlite => sqlite::create(section, root).await,
        #[cfg(feature = "postgres")]
        Dialect::Postgres => postgres::create(section).await,
        #[allow(unreachable_patterns, reason = "o braço só é alcançável com algum dialeto desligado")]
        other => Err(DbError::Dialect(format!("o suporte a `{other}` não foi compilado"))),
    }
}

/// Apaga o banco, se existir. `true` se apagou.
#[cfg_attr(not(feature = "sqlite"), expect(unused_variables, reason = "`root` só resolve caminhos SQLite"))]
pub(crate) async fn drop(section: &DatabaseSection, root: &Path) -> Result<bool, DbError> {
    match Dialect::from_url(&section.url)? {
        #[cfg(feature = "sqlite")]
        Dialect::Sqlite => sqlite::drop(section, root),
        #[cfg(feature = "postgres")]
        Dialect::Postgres => postgres::drop(section).await,
        #[allow(unreachable_patterns, reason = "o braço só é alcançável com algum dialeto desligado")]
        other => Err(DbError::Dialect(format!("o suporte a `{other}` não foi compilado"))),
    }
}

#[cfg(feature = "sqlite")]
mod sqlite {
    use std::path::{Path, PathBuf};
    use std::str::FromStr as _;

    use rors_core::config::DatabaseSection;
    use sqlx::ConnectOptions as _;
    use sqlx::sqlite::SqliteConnectOptions;

    use crate::DbError;

    fn options(section: &DatabaseSection, root: &Path) -> Result<(SqliteConnectOptions, PathBuf), DbError> {
        let masked = section.masked_url();
        let options = SqliteConnectOptions::from_str(&section.url)
            .map_err(|e| DbError::Url(format!("`database.url` inválida (`{masked}`): {e}")))?;
        let file = options.get_filename().to_path_buf();
        let name = file.to_string_lossy();
        if name.starts_with("file:") || name == ":memory:" || name.is_empty() {
            return Err(DbError::Lifecycle(format!(
                "`{masked}` é um banco em memória: ele nasce e morre com a conexão, não há o que criar nem apagar"
            )));
        }
        let file = if file.is_relative() { root.join(file) } else { file };
        Ok((options.filename(&file), file))
    }

    pub(super) async fn create(section: &DatabaseSection, root: &Path) -> Result<bool, DbError> {
        let (options, file) = options(section, root)?;
        if file.exists() {
            return Ok(false);
        }
        if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)
                .map_err(|e| DbError::driver(format!("criação do diretório {}", dir.display()), e))?;
        }
        let conn = options
            .create_if_missing(true)
            .connect()
            .await
            .map_err(|e| DbError::driver(format!("criação de {}", file.display()), e))?;
        // Fechar com erro não desfaz a criação: o arquivo já existe.
        let _ = sqlx::Connection::close(conn).await;
        Ok(true)
    }

    pub(super) fn drop(section: &DatabaseSection, root: &Path) -> Result<bool, DbError> {
        let (_, file) = options(section, root)?;
        let mut removed = false;
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut path = file.clone().into_os_string();
            path.push(suffix);
            match std::fs::remove_file(&path) {
                Ok(()) => removed |= suffix.is_empty(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(DbError::Lifecycle(format!(
                        "não foi possível apagar {}: {e}",
                        Path::new(&path).display()
                    )));
                }
            }
        }
        Ok(removed)
    }
}

#[cfg(feature = "postgres")]
mod postgres {
    use std::str::FromStr as _;

    use rors_core::config::DatabaseSection;
    use sqlx::ConnectOptions as _;
    use sqlx::postgres::{PgConnectOptions, PgConnection};

    use crate::DbError;

    /// Bancos que o PostgreSQL usa para si: nunca criados nem apagados por aqui.
    const RESERVED: [&str; 3] = ["postgres", "template0", "template1"];

    /// Opções da URL e o nome do banco que ela aponta.
    fn target(section: &DatabaseSection) -> Result<(PgConnectOptions, String), DbError> {
        let masked = section.masked_url();
        let options = PgConnectOptions::from_str(&section.url)
            .map_err(|e| DbError::Url(format!("`database.url` inválida (`{masked}`): {e}")))?;
        let name = options.get_database().unwrap_or_default().to_owned();
        if name.is_empty() {
            return Err(DbError::Lifecycle(format!(
                "a URL `{masked}` não tem o nome do banco; use `postgres://usuario@host/nome_do_banco`"
            )));
        }
        if name.contains('\0') || name.len() > 63 {
            return Err(DbError::Lifecycle(format!(
                "nome de banco inválido em `{masked}`: até 63 bytes, sem o caractere nulo"
            )));
        }
        if RESERVED.contains(&name.as_str()) {
            return Err(DbError::Lifecycle(format!(
                "`{name}` é um banco do próprio PostgreSQL; aponte `database.url` para o banco da aplicação"
            )));
        }
        Ok((options, name))
    }

    /// Conexão ao banco de manutenção do servidor.
    async fn maintenance(options: &PgConnectOptions) -> Result<PgConnection, DbError> {
        match options.clone().database("postgres").connect().await {
            Ok(conn) => Ok(conn),
            Err(first) => options.clone().database("template1").connect().await.map_err(|_| {
                DbError::driver("conexão ao banco de manutenção `postgres` (para criar ou apagar o banco)", first)
            }),
        }
    }

    async fn exists(conn: &mut PgConnection, name: &str) -> Result<bool, DbError> {
        sqlx::query_scalar::<_, i32>("SELECT 1 FROM pg_database WHERE datname = $1")
            .bind(name)
            .fetch_optional(&mut *conn)
            .await
            .map(|row| row.is_some())
            .map_err(|e| DbError::driver("consulta a pg_database", e))
    }

    /// Identificador entre aspas, com as aspas internas dobradas.
    fn quote(name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }

    fn code(e: &sqlx::Error) -> Option<String> {
        e.as_database_error().and_then(|d| d.code()).map(|c| c.into_owned())
    }

    pub(super) async fn create(section: &DatabaseSection) -> Result<bool, DbError> {
        let (options, name) = target(section)?;
        let mut conn = maintenance(&options).await?;
        if exists(&mut conn, &name).await? {
            return Ok(false);
        }
        let result = // Identificador entre aspas (`quote`), validado em `target`: não há valor do usuário fora delas.
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE DATABASE {}", quote(&name)))).execute(&mut conn).await;
        // O resultado do comando é o que importa; fechar com erro não muda o banco.
        let _ = sqlx::Connection::close(conn).await;
        match result {
            Ok(_) => Ok(true),
            // Outro processo criou entre a consulta e o CREATE.
            Err(e) if code(&e).as_deref() == Some("42P04") => Ok(false),
            Err(e) if code(&e).as_deref() == Some("42501") => Err(DbError::Lifecycle(format!(
                "o usuário da URL não pode criar bancos; conceda `CREATEDB` (`ALTER ROLE <usuário> CREATEDB`) \
                 ou crie `{name}` com um administrador"
            ))),
            Err(e) => Err(DbError::driver(format!("CREATE DATABASE {}", quote(&name)), e)),
        }
    }

    pub(super) async fn drop(section: &DatabaseSection) -> Result<bool, DbError> {
        let (options, name) = target(section)?;
        let mut conn = maintenance(&options).await?;
        if !exists(&mut conn, &name).await? {
            return Ok(false);
        }
        let result = // Identificador entre aspas (`quote`), validado em `target`.
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP DATABASE IF EXISTS {}", quote(&name)))).execute(&mut conn).await;
        // O resultado do comando é o que importa; fechar com erro não muda o banco.
        let _ = sqlx::Connection::close(conn).await;
        match result {
            Ok(_) => Ok(true),
            Err(e) if code(&e).as_deref() == Some("55006") => Err(DbError::Lifecycle(format!(
                "o banco `{name}` tem conexões abertas; pare o `rors server`, o worker e os consoles e tente de novo"
            ))),
            Err(e) if code(&e).as_deref() == Some("42501") => Err(DbError::Lifecycle(format!(
                "o usuário da URL não pode apagar `{name}`: só o dono do banco ou um superusuário pode"
            ))),
            Err(e) => Err(DbError::driver(format!("DROP DATABASE {}", quote(&name)), e)),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn section(url: &str) -> DatabaseSection {
            DatabaseSection { url: url.to_owned(), ..DatabaseSection::default() }
        }

        #[test]
        fn quotes_identifiers_doubling_inner_quotes() {
            assert_eq!(quote("loja"), "\"loja\"");
            assert_eq!(quote("a\"; DROP DATABASE x; --"), "\"a\"\"; DROP DATABASE x; --\"");
        }

        #[test]
        fn refuses_urls_without_a_name_and_the_server_own_databases() {
            let err = |url: &str| target(&section(url)).unwrap_err().to_string();
            assert!(err("postgres://app:s3nh4@localhost").contains("não tem o nome do banco"));
            assert!(err("postgres://app:s3nh4@localhost/postgres").contains("do próprio PostgreSQL"));
            assert!(err("postgres://app:s3nh4@localhost/template1").contains("RORS-DB-023"));
            assert!(!err("postgres://app:s3nh4@localhost").contains("s3nh4"), "a senha nunca aparece");
            let (_, name) = target(&section("postgres://app@localhost/loja_dev")).unwrap();
            assert_eq!(name, "loja_dev");
        }
    }
}

#[cfg(all(test, feature = "sqlite"))]
mod tests {
    use super::*;

    fn section(url: &str) -> DatabaseSection {
        DatabaseSection { url: url.to_owned(), ..DatabaseSection::default() }
    }

    #[tokio::test]
    async fn sqlite_create_and_drop_are_idempotent_and_relative_to_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let section = section("sqlite://db/nested/dev.sqlite3");
        let file = dir.path().join("db/nested/dev.sqlite3");

        assert!(create(&section, dir.path()).await.unwrap(), "cria a pasta e o arquivo");
        assert!(file.is_file());
        assert!(!create(&section, dir.path()).await.unwrap(), "já existe");

        std::fs::write(dir.path().join("db/nested/dev.sqlite3-wal"), b"").unwrap();
        assert!(drop(&section, dir.path()).await.unwrap());
        assert!(!file.exists());
        assert!(!dir.path().join("db/nested/dev.sqlite3-wal").exists(), "apaga os arquivos auxiliares");
        assert!(!drop(&section, dir.path()).await.unwrap(), "não existia");
    }

    #[tokio::test]
    async fn sqlite_in_memory_databases_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let err = create(&section("sqlite::memory:"), dir.path()).await.unwrap_err().to_string();
        assert!(err.contains("RORS-DB-023") && err.contains("em memória"), "{err}");
        assert!(drop(&section("sqlite::memory:"), dir.path()).await.is_err());
    }
}
