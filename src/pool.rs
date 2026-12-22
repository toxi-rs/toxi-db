//! Connection pool wrapper over sqlx's `Any` pool, with concrete per-backend
//! pools kept alongside it as an escape hatch.

use crate::inspector::GenericInspector;
use crate::util::{parse_database_type, sqlite_path_from_url};
use crate::{dialect, Database, DatabaseType, DbInspector, DbTransaction, Result, SqlQuery};
use async_trait::async_trait;
use sqlx::any::{AnyPoolOptions, AnyRow};
use sqlx::mysql::{MySqlPool, MySqlPoolOptions};
use sqlx::postgres::{PgPool, PgPoolOptions, PgRow};
use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use sqlx::AnyPool;
use std::future::Future;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Connection pool configuration
#[derive(Debug, Clone)]
pub struct PoolOptions {
    pub max_connections: u32,
    pub min_connections: u32,
    pub connect_timeout: std::time::Duration,
    pub idle_timeout: Option<std::time::Duration>,
    /// Number of retries for transient connection failures.
    /// Default: 0 (no retries). Set to 3-5 for production use.
    pub connect_retries: u32,
    /// Delay between connection retries.
    /// Default: 1 second.
    pub connect_retry_delay: std::time::Duration,
}

impl Default for PoolOptions {
    fn default() -> Self {
        Self {
            max_connections: 10,
            min_connections: 0,
            connect_timeout: std::time::Duration::from_secs(30),
            idle_timeout: Some(std::time::Duration::from_secs(600)), // 10 minutes
            connect_retries: 0,
            connect_retry_delay: std::time::Duration::from_secs(1),
        }
    }
}

impl PoolOptions {
    /// Set the number of connection retries.
    pub fn with_retries(mut self, retries: u32, delay: std::time::Duration) -> Self {
        self.connect_retries = retries;
        self.connect_retry_delay = delay;
        self
    }
}


/// Divide the configured ceiling between the generic pool and the
/// concrete one, so the number a caller sets is the number of connections
/// the server sees.
///
/// Returns `(generic, concrete)`. With no concrete pool the generic one
/// gets all of it. A ceiling of 1 gives each pool 1, because a pool of
/// zero cannot connect at all.
fn split_connections(max_conns: u32, has_concrete: bool) -> (u32, u32) {
    if !has_concrete {
        return (max_conns.max(1), 0);
    }
    let concrete = (max_conns / 2).max(1);
    let generic = max_conns.saturating_sub(concrete).max(1);
    (generic, concrete)
}

/// Database connection pool wrapper
#[derive(Clone, Debug)]
pub struct DbPool {
    pool: AnyPool,
    db_type: DatabaseType,
    // Concrete pools for escape hatches (enables query_as with FromRow)
    pg_pool: Option<PgPool>,
    mysql_pool: Option<MySqlPool>,
    sqlite_pool: Option<SqlitePool>,
}

impl DbPool {
    /// Connect to a database using a URL with default options
    pub async fn connect(url: &str) -> Result<Self> {
        Self::connect_with_options(url, PoolOptions::default()).await
    }

    /// Connect to a database using a URL with custom options
    ///
    /// `max_connections` is the total this pool will ever open against the
    /// server, not a per-pool figure. A `DbPool` holds two sqlx pools, the
    /// generic one the query builder runs on and a concrete one behind
    /// [`pg_pool`](Self::pg_pool) and friends for `query_as` with
    /// `FromRow`, and the budget is split between them. The one exception
    /// is a `max_connections` of 1, where each gets one, because a pool of
    /// zero cannot connect.
    pub async fn connect_with_options(url: &str, options: PoolOptions) -> Result<Self> {
        sqlx::any::install_default_drivers();
        let max_conns = if url.contains(":memory:") {
            1
        } else {
            options.max_connections
        };

        // Every supported backend has a concrete pool alongside the
        // generic one, so the budget is always shared.
        let db_type_for_split = parse_database_type(url)?;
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

        let db_type = db_type_for_split;

        // Create concrete pool for escape hatch (enables query_as with FromRow)
        let pg_pool = if matches!(db_type, DatabaseType::Postgres) {
            let mut opts = PgPoolOptions::new()
                .max_connections(concrete_conns)
                .min_connections(concrete_min)
                .acquire_timeout(options.connect_timeout);
            if let Some(idle_timeout) = options.idle_timeout {
                opts = opts.idle_timeout(idle_timeout);
            }
            Some(opts.connect(url).await?)
        } else {
            None
        };

        let mysql_pool = if matches!(db_type, DatabaseType::MySql) {
            let mut opts = MySqlPoolOptions::new()
                .max_connections(concrete_conns)
                .min_connections(concrete_min)
                .acquire_timeout(options.connect_timeout);
            if let Some(idle_timeout) = options.idle_timeout {
                opts = opts.idle_timeout(idle_timeout);
            }
            Some(opts.connect(url).await?)
        } else {
            None
        };

        let sqlite_pool = if matches!(db_type, DatabaseType::Sqlite) {
            let mut opts = SqlitePoolOptions::new()
                .max_connections(concrete_conns)
                .min_connections(concrete_min)
                .acquire_timeout(options.connect_timeout);
            if let Some(idle_timeout) = options.idle_timeout {
                opts = opts.idle_timeout(idle_timeout);
            }
            Some(opts.connect(url).await?)
        } else {
            None
        };

        let mut pool_options = AnyPoolOptions::new()
            .max_connections(any_conns)
            .min_connections(any_min)
            .acquire_timeout(options.connect_timeout);

        if let Some(idle_timeout) = options.idle_timeout {
            pool_options = pool_options.idle_timeout(idle_timeout);
        }

        // Attempt connection with retries
        let mut last_error = None;
        let max_attempts = options.connect_retries + 1; // +1 for the initial attempt

        for attempt in 0..max_attempts {
            let pool_options = pool_options.clone();
            match pool_options.connect(url).await {
                Ok(any_pool) => {
                    return Ok(Self {
                        pool: any_pool,
                        db_type,
                        pg_pool,
                        mysql_pool,
                        sqlite_pool,
                    });
                }
                Err(e) => {
                    last_error = Some(e);
                    if attempt < options.connect_retries {
                        // Wait before retry
                        tokio::time::sleep(options.connect_retry_delay).await;
                    }
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            sqlx::Error::Configuration("Connection failed after all retries".into())
        }))
    }

    /// Get a reference to the underlying `AnyPool`
    pub fn pool(&self) -> &AnyPool {
        &self.pool
    }

    /// Get a reference to the underlying `AnyPool` (alias for [`pool`](Self::pool))
    pub fn as_sqlx_pool(&self) -> &AnyPool {
        &self.pool
    }

    /// Get a reference to the underlying `AnyPool` (alias for [`pool`](Self::pool))
    pub fn inner(&self) -> &AnyPool {
        &self.pool
    }

    // ==========================================
    // Concrete pool accessors (escape hatches)
    // ==========================================

    /// The concrete PostgreSQL pool, or `None` on MySQL and SQLite.
    ///
    /// This is the escape hatch out of the ORM, and out of the portable
    /// dialect with it. On this pool you write PostgreSQL's own SQL, with
    /// `$1` placeholders and whatever vendor features you want, and hand it
    /// to `sqlx::query_as` or to any ORM that adopts an sqlx pool.
    ///
    /// It is a second pool alongside the generic one, sharing the
    /// `max_connections` budget. A transaction begun through
    /// [`begin_transaction`](Database::begin_transaction) runs on the
    /// generic pool and does not cover work done here.
    ///
    /// ```rust
    /// use sqlx::FromRow;
    /// use toxi_db::DbPool;
    ///
    /// #[derive(FromRow)]
    /// struct User {
    ///     id: i64,
    ///     email: String,
    /// }
    ///
    /// # async fn example(db: &DbPool) -> Result<(), sqlx::Error> {
    /// let pool = db.postgres_pool().expect("a postgres url");
    /// let users: Vec<User> = sqlx::query_as("SELECT id, email FROM users WHERE id > $1")
    ///     .bind(0_i64)
    ///     .fetch_all(pool)
    ///     .await?;
    /// # let _ = users;
    /// # Ok(())
    /// # }
    /// ```
    pub fn postgres_pool(&self) -> Option<&PgPool> {
        self.pg_pool.as_ref()
    }

    /// Get the underlying MySQL pool when connected to MySQL.
    /// Returns `None` if the database is PostgreSQL or SQLite.
    pub fn mysql_pool(&self) -> Option<&MySqlPool> {
        self.mysql_pool.as_ref()
    }

    /// Get the underlying SQLite pool when connected to SQLite.
    /// Returns `None` if the database is PostgreSQL or MySQL.
    pub fn sqlite_pool(&self) -> Option<&SqlitePool> {
        self.sqlite_pool.as_ref()
    }

    // ==========================================
    // Convenience methods for typed queries
    // ==========================================

    /// Fetch all rows as a typed struct on the concrete PostgreSQL pool.
    ///
    /// PostgreSQL only: on MySQL or SQLite this is
    /// `sqlx::Error::Configuration`, and you want
    /// [`mysql_pool`](Self::mysql_pool) or
    /// [`sqlite_pool`](Self::sqlite_pool) with `sqlx::query_as` instead.
    /// The SQL is not translated, so write PostgreSQL's placeholders.
    ///
    /// ```rust
    /// use sqlx::FromRow;
    /// use toxi_db::DbPool;
    ///
    /// #[derive(FromRow)]
    /// struct User {
    ///     id: i64,
    ///     email: String,
    /// }
    ///
    /// # async fn example(db: &DbPool) -> Result<(), sqlx::Error> {
    /// let users: Vec<User> = db
    ///     .fetch_all_as("SELECT id, email FROM users WHERE status = $1", |q| q.bind("active"))
    ///     .await?;
    /// # let _ = users;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn fetch_all_as<T, F>(&self, sql: &str, binder: F) -> Result<Vec<T>>
    where
        T: for<'r> sqlx::FromRow<'r, PgRow> + Send + Unpin,
        F: FnOnce(sqlx::query::QueryAs<'_, sqlx::Postgres, T, sqlx::postgres::PgArguments>) -> sqlx::query::QueryAs<'_, sqlx::Postgres, T, sqlx::postgres::PgArguments> + Send,
    {
        let pool = self.postgres_pool()
            .ok_or(sqlx::Error::Configuration("Not connected to PostgreSQL".into()))?;
        
        let query = binder(sqlx::query_as(sql));
        query.fetch_all(pool).await
    }

    /// Fetch one row as a typed struct using the concrete PostgreSQL pool.
    /// Returns `None` if no rows match.
    pub async fn fetch_optional_as<T, F>(&self, sql: &str, binder: F) -> Result<Option<T>>
    where
        T: for<'r> sqlx::FromRow<'r, PgRow> + Send + Unpin,
        F: FnOnce(sqlx::query::QueryAs<'_, sqlx::Postgres, T, sqlx::postgres::PgArguments>) -> sqlx::query::QueryAs<'_, sqlx::Postgres, T, sqlx::postgres::PgArguments> + Send,
    {
        let pool = self.postgres_pool()
            .ok_or(sqlx::Error::Configuration("Not connected to PostgreSQL".into()))?;
        
        let query = binder(sqlx::query_as(sql));
        query.fetch_optional(pool).await
    }

    /// Fetch one row as a typed struct, or return an error if no rows match.
    pub async fn fetch_one_as<T, F>(&self, sql: &str, binder: F) -> Result<T>
    where
        T: for<'r> sqlx::FromRow<'r, PgRow> + Send + Unpin,
        F: FnOnce(sqlx::query::QueryAs<'_, sqlx::Postgres, T, sqlx::postgres::PgArguments>) -> sqlx::query::QueryAs<'_, sqlx::Postgres, T, sqlx::postgres::PgArguments> + Send,
    {
        self.fetch_optional_as(sql, binder).await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    /// Execute a closure within a transaction and automatically commit or rollback.
    pub async fn with_transaction<T, F, Fut>(&self, operation: F) -> Result<T>
    where
        F: FnOnce(&DbTransaction) -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        let tx = self.begin_transaction().await?;
        match operation(&tx).await {
            Ok(value) => {
                tx.commit().await?;
                Ok(value)
            }
            Err(err) => {
                let _ = tx.rollback().await;
                Err(err)
            }
        }
    }
}

#[async_trait]
#[allow(deprecated)]
impl Database for DbPool {
    fn db_type(&self) -> DatabaseType {
        self.db_type
    }

    async fn execute(&self, query: &str) -> Result<u64> {
        let sql = dialect::translate(query, self.db_type);
        let result = sqlx::query(&sql).execute(&self.pool).await?;
        Ok(result.rows_affected())
    }

    async fn query(&self, query: &str) -> Result<Vec<AnyRow>> {
        let sql = dialect::translate(query, self.db_type);
        let rows = sqlx::query(&sql).fetch_all(&self.pool).await?;
        Ok(rows)
    }

    async fn query_one(&self, query: &str) -> Result<Option<AnyRow>> {
        let sql = dialect::translate(query, self.db_type);
        let row = sqlx::query(&sql).fetch_optional(&self.pool).await?;
        Ok(row)
    }

    async fn ping(&self) -> Result<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    async fn begin_transaction(&self) -> Result<DbTransaction> {
        let tx = self.pool.begin().await?;
        Ok(DbTransaction {
            tx: Arc::new(Mutex::new(Some(tx))),
            pool: self.pool.clone(),
            db_type: self.db_type,
        })
    }

    async fn execute_sql(&self, query: SqlQuery<'_>) -> Result<u64> {
        let (sql, args) = query.into_parts(self.db_type)?;
        let result = sqlx::query_with(&sql, args).execute(&self.pool).await?;
        Ok(result.rows_affected())
    }

    async fn fetch_all_sql(&self, query: SqlQuery<'_>) -> Result<Vec<AnyRow>> {
        let (sql, args) = query.into_parts(self.db_type)?;
        let rows = sqlx::query_with(&sql, args).fetch_all(&self.pool).await?;
        Ok(rows)
    }

    async fn fetch_one_sql(&self, query: SqlQuery<'_>) -> Result<Option<AnyRow>> {
        let (sql, args) = query.into_parts(self.db_type)?;
        let row = sqlx::query_with(&sql, args)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row)
    }

    async fn execute_query<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<u64> {
        let result = query.execute(&self.pool).await?;
        Ok(result.rows_affected())
    }

    async fn fetch_all<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<Vec<AnyRow>> {
        let rows = query.fetch_all(&self.pool).await?;
        Ok(rows)
    }

    async fn fetch_one<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<Option<AnyRow>> {
        let row = query.fetch_optional(&self.pool).await?;
        Ok(row)
    }

    fn inspector(&self) -> Box<dyn DbInspector> {
        Box::new(GenericInspector {
            pool: self.pool.clone(),
            db_type: self.db_type,
        })
    }
}

#[cfg(test)]
mod budget_tests {
    use super::split_connections;

    /// A `DbPool` holds two sqlx pools. The number the caller configured
    /// has to be what the database server sees, or a pool of 10 opens 20
    /// and the server's own limit is hit at half the expected load.
    #[test]
    fn the_configured_ceiling_is_the_total() {
        for max in [2u32, 4, 10, 25, 100] {
            let (generic, concrete) = split_connections(max, true);
            assert_eq!(
                generic + concrete,
                max,
                "a ceiling of {max} became {generic} + {concrete}"
            );
            assert!(generic >= 1 && concrete >= 1);
        }
    }

    /// Neither pool can be zero, so one connection means one each. That is
    /// the only case where the total is above what was asked for.
    #[test]
    fn one_connection_gives_each_pool_one() {
        assert_eq!(split_connections(1, true), (1, 1));
    }

    #[test]
    fn without_a_concrete_pool_the_generic_one_gets_it_all() {
        assert_eq!(split_connections(10, false), (10, 0));
    }
}
