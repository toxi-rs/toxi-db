//! Pool settings shared by the connecting and the lazy constructors.

use sqlx::any::AnyPoolOptions;
use sqlx::AnyPool;

use super::{DbPool, PoolOptions};
use crate::engine::Engine;
use crate::util::{parse_database_type, sqlite_path_from_url};
use crate::{DatabaseType, Result};

/// Apply the shared settings to any sqlx `PoolOptions`.
macro_rules! tuned {
    ($opts:expr, $max:expr, $min:expr, $o:expr) => {{
        let mut opts = $opts
            .max_connections($max)
            .min_connections($min)
            .acquire_timeout($o.connect_timeout)
            .test_before_acquire($o.test_before_acquire);
        if let Some(idle) = $o.idle_timeout {
            opts = opts.idle_timeout(idle);
        }
        opts
    }};
}
pub(super) use tuned;

pub(super) struct Plan {
    pub db_type: DatabaseType,
    max: u32,
    min: u32,
    options: PoolOptions,
}

/// The error for a backend this build left out.
pub(super) fn not_built(name: &str) -> sqlx::Error {
    sqlx::Error::Configuration(
        format!("toxi-db was built without the `{name}` feature, so it cannot open a {name} database").into(),
    )
}

impl Plan {
    pub fn new(url: &str, options: &PoolOptions) -> Result<Self> {
        sqlx::any::install_default_drivers();
        let db_type = parse_database_type(url)?;
        // each connection to an in-memory SQLite database is a database of
        // its own, so there can be only one
        let max = if url.contains(":memory:") { 1 } else { options.max_connections.max(1) };
        let min = options.min_connections.min(max);

        if let Some(path) = sqlite_path_from_url(url) {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            if !path.exists() {
                std::fs::File::create(&path)?;
            }
        }

        Ok(Self { db_type, max, min, options: options.clone() })
    }

    /// The `AnyPool` behind `DbPool::pool`, which opens nothing until used.
    pub fn lazy_any(&self, url: &str) -> Result<AnyPool> {
        lazy_any(url, &self.options, self.max)
    }

    pub async fn connect(&self, url: &str) -> Result<Engine> {
        let o = &self.options;
        Ok(match self.db_type {
            #[cfg(feature = "postgres")]
            DatabaseType::Postgres => {
                Engine::Pg(tuned!(sqlx::postgres::PgPoolOptions::new(), self.max, self.min, o).connect(url).await?)
            }
            #[cfg(feature = "mysql")]
            DatabaseType::MySql => {
                Engine::MySql(tuned!(sqlx::mysql::MySqlPoolOptions::new(), self.max, self.min, o).connect(url).await?)
            }
            #[cfg(feature = "sqlite")]
            DatabaseType::Sqlite => {
                Engine::Sqlite(tuned!(sqlx::sqlite::SqlitePoolOptions::new(), self.max, self.min, o).connect(url).await?)
            }
            #[allow(unreachable_patterns)]
            other => return Err(not_built(other.feature_name())),
        })
    }

    pub fn connect_lazy(&self, url: &str) -> Result<Engine> {
        let o = &self.options;
        Ok(match self.db_type {
            #[cfg(feature = "postgres")]
            DatabaseType::Postgres => {
                Engine::Pg(tuned!(sqlx::postgres::PgPoolOptions::new(), self.max, self.min, o).connect_lazy(url)?)
            }
            #[cfg(feature = "mysql")]
            DatabaseType::MySql => {
                Engine::MySql(tuned!(sqlx::mysql::MySqlPoolOptions::new(), self.max, self.min, o).connect_lazy(url)?)
            }
            #[cfg(feature = "sqlite")]
            DatabaseType::Sqlite => {
                Engine::Sqlite(tuned!(sqlx::sqlite::SqlitePoolOptions::new(), self.max, self.min, o).connect_lazy(url)?)
            }
            #[allow(unreachable_patterns)]
            other => return Err(not_built(other.feature_name())),
        })
    }
}

/// A lazy `AnyPool` with no floor, so it costs nothing unless used.
pub(super) fn lazy_any(url: &str, options: &PoolOptions, max: u32) -> Result<AnyPool> {
    sqlx::any::install_default_drivers();
    Ok(tuned!(AnyPoolOptions::new(), max, 0, options).connect_lazy(url)?)
}

impl DbPool {
    /// A pool that opens nothing until the first query.
    ///
    /// [`connect`](Self::connect) opens a connection to prove the URL works,
    /// which a process that starts per request pays for before it can
    /// answer anything, including the pages that never touch the database.
    /// This one checks only that the URL parses. A wrong password or an
    /// unreachable host shows up as an error on the first query instead.
    ///
    /// Needs a running Tokio runtime, though it is not async.
    ///
    /// ```rust
    /// use toxi_db::DbPool;
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> toxi_db::Result<()> {
    /// let db = DbPool::connect_lazy("sqlite::memory:")?;
    /// # let _ = db;
    /// # Ok(())
    /// # }
    /// ```
    pub fn connect_lazy(url: &str) -> Result<Self> {
        Self::connect_lazy_with_options(url, PoolOptions::default())
    }

    /// [`connect_lazy`](Self::connect_lazy) with pool settings.
    /// `connect_retries` does not apply: there is no connect to retry.
    pub fn connect_lazy_with_options(url: &str, options: PoolOptions) -> Result<Self> {
        let plan = Plan::new(url, &options)?;
        Ok(Self {
            any: plan.lazy_any(url)?,
            engine: plan.connect_lazy(url)?,
            db_type: plan.db_type,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    #[tokio::test]
    async fn lazy_opens_nothing_until_asked() {
        let db = DbPool::connect_lazy("sqlite::memory:").unwrap();
        let pool = db.sqlite_pool().unwrap();
        assert_eq!(pool.size(), 0);
        db.execute("SELECT 1").await.unwrap();
        assert_eq!(pool.size(), 1);
        // the AnyPool is only for code that asks for it
        assert_eq!(db.pool().size(), 0);
    }

    #[tokio::test]
    async fn lazy_does_not_dial_a_dead_server() {
        // Nothing listens on port 1. Building the pool still succeeds.
        let options = PoolOptions {
            connect_timeout: std::time::Duration::from_secs(1),
            ..Default::default()
        };
        let db = DbPool::connect_lazy_with_options("postgres://u:p@127.0.0.1:1/x", options).unwrap();
        assert!(db.execute("SELECT 1").await.is_err());
    }
}
