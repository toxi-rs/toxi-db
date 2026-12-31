//! Building a `DbPool` from sqlx connect options, or around a pool you
//! already have, for settings a URL cannot carry.

#[cfg(any(feature = "postgres", feature = "mysql"))]
use sqlx::ConnectOptions;

use super::build::{lazy_any, tuned};
use super::{DbPool, PoolOptions};
use crate::engine::Engine;
use crate::{DatabaseType, Result};

/// Connect with retries, the way `connect_with_options` does.
macro_rules! connect_retrying {
    ($pool_opts:expr, $conn_opts:expr, $options:expr) => {{
        let mut attempt = 0;
        loop {
            match $pool_opts.clone().connect_with($conn_opts.clone()).await {
                Ok(pool) => break pool,
                Err(e) if attempt < $options.connect_retries => {
                    let _ = e;
                    attempt += 1;
                    tokio::time::sleep($options.connect_retry_delay).await;
                }
                Err(e) => return Err(e),
            }
        }
    }};
}

impl DbPool {
    fn around(engine: Engine, db_type: DatabaseType, url: String, max: u32) -> Result<Self> {
        let any = lazy_any(&url, &PoolOptions::default(), max)?;
        Ok(Self { any, engine, db_type })
    }

    /// Connect to PostgreSQL with sqlx's `PgConnectOptions`, for anything a
    /// URL cannot say: per-host TLS settings, an in-memory root
    /// certificate, startup parameters to leave out for PgBouncer.
    ///
    /// ```rust,no_run
    /// use sqlx::postgres::{PgConnectOptions, PgSslMode};
    /// use toxi_db::{DbPool, PoolOptions};
    ///
    /// # async fn example() -> toxi_db::Result<()> {
    /// let connect = PgConnectOptions::new()
    ///     .host("db.internal")
    ///     .username("app")
    ///     .password("secret")
    ///     .database("app")
    ///     .ssl_mode(PgSslMode::VerifyFull)
    ///     .ssl_root_cert("/etc/ssl/db-ca.pem")
    ///     .extra_float_digits(None); // PgBouncer rejects it
    /// let db = DbPool::from_pg_options(connect, PoolOptions::default()).await?;
    /// # let _ = db;
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(feature = "postgres")]
    pub async fn from_pg_options(
        connect: sqlx::postgres::PgConnectOptions,
        options: PoolOptions,
    ) -> Result<Self> {
        let max = options.max_connections.max(1);
        let min = options.min_connections.min(max);
        let pool_opts = tuned!(sqlx::postgres::PgPoolOptions::new(), max, min, options);
        let pool = connect_retrying!(pool_opts, connect, options);
        Self::around(Engine::Pg(pool), DatabaseType::Postgres, connect.to_url_lossy().to_string(), max)
    }

    /// Wrap a `PgPool` you already have. The query builder and models run
    /// on it, and [`postgres_pool`](Self::postgres_pool) returns it.
    #[cfg(feature = "postgres")]
    pub fn from_pg_pool(pool: sqlx::PgPool) -> Result<Self> {
        let url = pool.connect_options().to_url_lossy().to_string();
        let max = pool.options().get_max_connections();
        Self::around(Engine::Pg(pool), DatabaseType::Postgres, url, max)
    }

    /// Connect to MySQL with sqlx's `MySqlConnectOptions`.
    #[cfg(feature = "mysql")]
    pub async fn from_mysql_options(
        connect: sqlx::mysql::MySqlConnectOptions,
        options: PoolOptions,
    ) -> Result<Self> {
        let max = options.max_connections.max(1);
        let min = options.min_connections.min(max);
        let pool_opts = tuned!(sqlx::mysql::MySqlPoolOptions::new(), max, min, options);
        let pool = connect_retrying!(pool_opts, connect, options);
        Self::around(Engine::MySql(pool), DatabaseType::MySql, connect.to_url_lossy().to_string(), max)
    }

    /// Wrap a `MySqlPool` you already have.
    #[cfg(feature = "mysql")]
    pub fn from_mysql_pool(pool: sqlx::MySqlPool) -> Result<Self> {
        let url = pool.connect_options().to_url_lossy().to_string();
        let max = pool.options().get_max_connections();
        Self::around(Engine::MySql(pool), DatabaseType::MySql, url, max)
    }

    /// Open SQLite with sqlx's `SqliteConnectOptions`: journal mode, busy
    /// timeout, foreign keys, extensions.
    ///
    /// ```rust
    /// use std::str::FromStr;
    /// use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
    /// use toxi_db::{Database, DbPool, PoolOptions};
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> toxi_db::Result<()> {
    /// let connect = SqliteConnectOptions::from_str("sqlite::memory:")?
    ///     .journal_mode(SqliteJournalMode::Memory)
    ///     .foreign_keys(true);
    /// let db = DbPool::from_sqlite_options(connect, PoolOptions::default()).await?;
    /// db.execute("CREATE TABLE t (id INTEGER PRIMARY KEY)").await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// An in-memory database gets one connection whatever `max_connections`
    /// says, since each connection would see a database of its own.
    #[cfg(feature = "sqlite")]
    pub async fn from_sqlite_options(
        connect: sqlx::sqlite::SqliteConnectOptions,
        options: PoolOptions,
    ) -> Result<Self> {
        let in_memory = sqlite_url(&connect) == "sqlite::memory:";
        let max = if in_memory { 1 } else { options.max_connections.max(1) };
        let min = options.min_connections.min(max);
        let pool_opts = tuned!(sqlx::sqlite::SqlitePoolOptions::new(), max, min, options);
        let pool = connect_retrying!(pool_opts, connect, options);
        Self::around(Engine::Sqlite(pool), DatabaseType::Sqlite, sqlite_url(&connect), max)
    }

    /// Wrap a `SqlitePool` you already have.
    #[cfg(feature = "sqlite")]
    pub fn from_sqlite_pool(pool: sqlx::SqlitePool) -> Result<Self> {
        let url = sqlite_url(&pool.connect_options());
        let max = pool.options().get_max_connections();
        Self::around(Engine::Sqlite(pool), DatabaseType::Sqlite, url, max)
    }
}

/// A URL for the `AnyPool`. sqlx's own `to_url_lossy` cannot write an
/// in-memory database, so this does it by hand.
#[cfg(feature = "sqlite")]
fn sqlite_url(connect: &sqlx::sqlite::SqliteConnectOptions) -> String {
    let name = connect.get_filename().to_string_lossy();
    if name.is_empty() || name.contains(":memory:") || name.starts_with("file:") {
        "sqlite::memory:".to_string()
    } else {
        format!("sqlite://{name}")
    }
}
