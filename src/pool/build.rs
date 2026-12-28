//! Pool settings shared by the connecting and the lazy constructors.

use sqlx::any::AnyPoolOptions;
use sqlx::mysql::MySqlPoolOptions;
use sqlx::postgres::PgPoolOptions;
use sqlx::sqlite::SqlitePoolOptions;

use super::{split_connections, DbPool, PoolOptions};
use crate::util::{parse_database_type, sqlite_path_from_url};
use crate::{DatabaseType, Result};

pub(super) struct Plan {
    pub db_type: DatabaseType,
    pub any: AnyPoolOptions,
    pub pg: Option<PgPoolOptions>,
    pub mysql: Option<MySqlPoolOptions>,
    pub sqlite: Option<SqlitePoolOptions>,
}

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

impl Plan {
    pub fn new(url: &str, options: &PoolOptions) -> Result<Self> {
        sqlx::any::install_default_drivers();
        let max_conns = if url.contains(":memory:") { 1 } else { options.max_connections };

        // Every supported backend has a concrete pool alongside the
        // generic one, so the budget is always shared.
        let db_type = parse_database_type(url)?;
        let (any_conns, concrete_conns) = split_connections(max_conns, true);
        // min_connections is a floor, so it cannot be left above the
        // ceiling it is now sharing.
        let any_min = options.min_connections.min(any_conns);
        let concrete_min = options.min_connections.min(concrete_conns);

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

        let concrete = |want: DatabaseType| db_type == want;
        Ok(Self {
            db_type,
            any: tuned!(AnyPoolOptions::new(), any_conns, any_min, options),
            pg: concrete(DatabaseType::Postgres)
                .then(|| tuned!(PgPoolOptions::new(), concrete_conns, concrete_min, options)),
            mysql: concrete(DatabaseType::MySql)
                .then(|| tuned!(MySqlPoolOptions::new(), concrete_conns, concrete_min, options)),
            sqlite: concrete(DatabaseType::Sqlite)
                .then(|| tuned!(SqlitePoolOptions::new(), concrete_conns, concrete_min, options)),
        })
    }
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
            pool: plan.any.connect_lazy(url)?,
            db_type: plan.db_type,
            pg_pool: plan.pg.map(|o| o.connect_lazy(url)).transpose()?,
            mysql_pool: plan.mysql.map(|o| o.connect_lazy(url)).transpose()?,
            sqlite_pool: plan.sqlite.map(|o| o.connect_lazy(url)).transpose()?,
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
        assert_eq!(db.pool().size(), 0);
        db.execute("SELECT 1").await.unwrap();
        assert_eq!(db.pool().size(), 1);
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
