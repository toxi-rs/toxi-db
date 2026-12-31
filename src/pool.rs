//! The connection pool: one sqlx pool for the backend, which the query
//! builder, the models and the escape hatches all share.

use crate::engine::{Engine, Stmt, Target};
use crate::inspector::GenericInspector;
use crate::{dialect, Database, DatabaseType, DbInspector, DbTransaction, Result, SqlQuery};
use async_trait::async_trait;
use sqlx::any::AnyRow;
#[cfg(feature = "mysql")]
use sqlx::mysql::MySqlPool;
#[cfg(feature = "postgres")]
use sqlx::postgres::{PgPool, PgRow};
#[cfg(feature = "sqlite")]
use sqlx::sqlite::SqlitePool;
use sqlx::AnyPool;
use std::future::Future;
use std::sync::Arc;

mod build;
mod from;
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
    /// Check a pooled connection with a round trip before handing it out.
    /// Default: true. Off saves that round trip on every query, at the
    /// cost of the first query on a connection the server already dropped
    /// failing instead of being retried on a fresh one.
    pub test_before_acquire: bool,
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
            test_before_acquire: true,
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


/// Database connection pool wrapper
///
/// One sqlx pool for the backend: the query builder, the models and
/// [`postgres_pool`](Self::postgres_pool) (or the MySQL and SQLite ones)
/// all draw from it, so `max_connections` is the number of connections
/// the server sees.
#[derive(Clone, Debug)]
pub struct DbPool {
    /// Opened only if someone asks for it through `pool()`.
    any: AnyPool,
    engine: Engine,
    db_type: DatabaseType,
}

impl DbPool {
    /// Connect to a database using a URL with default options
    pub async fn connect(url: &str) -> Result<Self> {
        Self::connect_with_options(url, PoolOptions::default()).await
    }

    /// Connect to a database using a URL with custom options
    ///
    /// `max_connections` is the most connections the pool opens against
    /// the server. The query builder, the models and the concrete pool
    /// behind [`postgres_pool`](Self::postgres_pool) and friends share it.
    pub async fn connect_with_options(url: &str, options: PoolOptions) -> Result<Self> {
        let plan = build::Plan::new(url, &options)?;
        let any = plan.lazy_any(url)?;
        let mut last_error = None;
        for attempt in 0..=options.connect_retries {
            match plan.connect(url).await {
                Ok(engine) => {
                    return Ok(Self { any, engine, db_type: plan.db_type });
                }
                Err(e) => {
                    last_error = Some(e);
                    if attempt < options.connect_retries {
                        tokio::time::sleep(options.connect_retry_delay).await;
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| {
            sqlx::Error::Configuration("Connection failed after all retries".into())
        }))
    }

    /// An sqlx `AnyPool` on the same database, for code written against
    /// `sqlx::Any`.
    ///
    /// It is a separate pool that opens nothing until you run something on
    /// it, and it does not count toward `max_connections` of the main
    /// pool, which the query builder and models use. Prefer
    /// [`postgres_pool`](Self::postgres_pool) (or the MySQL and SQLite
    /// ones). A pool built from connect options or an existing pool gets
    /// its `AnyPool` from the options as a URL, which leaves out settings a
    /// URL cannot hold.
    pub fn pool(&self) -> &AnyPool {
        &self.any
    }

    /// Get a reference to the underlying `AnyPool` (alias for [`pool`](Self::pool))
    pub fn as_sqlx_pool(&self) -> &AnyPool {
        &self.any
    }

    /// Get a reference to the underlying `AnyPool` (alias for [`pool`](Self::pool))
    pub fn inner(&self) -> &AnyPool {
        &self.any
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
    /// It is the same pool the query builder runs on. A transaction begun
    /// through [`begin_transaction`](Database::begin_transaction) holds its
    /// own connection from it, so work done here outside that transaction
    /// is not covered by it.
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
    #[cfg(feature = "postgres")]
    pub fn postgres_pool(&self) -> Option<&PgPool> {
        match &self.engine {
            Engine::Pg(p) => Some(p),
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }

    /// Get the underlying MySQL pool when connected to MySQL.
    /// Returns `None` if the database is PostgreSQL or SQLite.
    #[cfg(feature = "mysql")]
    pub fn mysql_pool(&self) -> Option<&MySqlPool> {
        match &self.engine {
            Engine::MySql(p) => Some(p),
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }

    /// Get the underlying SQLite pool when connected to SQLite.
    /// Returns `None` if the database is PostgreSQL or MySQL.
    #[cfg(feature = "sqlite")]
    pub fn sqlite_pool(&self) -> Option<&SqlitePool> {
        match &self.engine {
            Engine::Sqlite(p) => Some(p),
            #[allow(unreachable_patterns)]
            _ => None,
        }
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
    #[cfg(feature = "postgres")]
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
    #[cfg(feature = "postgres")]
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
    #[cfg(feature = "postgres")]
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
        Target::Pool(&self.engine).execute(Stmt::plain(sql)).await
    }

    async fn query(&self, query: &str) -> Result<Vec<AnyRow>> {
        let sql = dialect::translate(query, self.db_type);
        Target::Pool(&self.engine).fetch_all(Stmt::plain(sql)).await
    }

    async fn query_one(&self, query: &str) -> Result<Option<AnyRow>> {
        let sql = dialect::translate(query, self.db_type);
        Target::Pool(&self.engine).fetch_optional(Stmt::plain(sql)).await
    }

    async fn ping(&self) -> Result<()> {
        Target::Pool(&self.engine).execute(Stmt::plain("SELECT 1")).await?;
        Ok(())
    }

    async fn begin_transaction(&self) -> Result<DbTransaction> {
        let tx = self.engine.begin().await?;
        Ok(DbTransaction {
            tx: Arc::new(Mutex::new(Some(tx))),
            engine: self.engine.clone(),
            db_type: self.db_type,
        })
    }

    async fn execute_sql(&self, query: SqlQuery<'_>) -> Result<u64> {
        let (sql, args) = query.into_parts(self.db_type)?;
        Target::Pool(&self.engine).execute(Stmt::with(sql, args)).await
    }

    async fn fetch_all_sql(&self, query: SqlQuery<'_>) -> Result<Vec<AnyRow>> {
        let (sql, args) = query.into_parts(self.db_type)?;
        Target::Pool(&self.engine).fetch_all(Stmt::with(sql, args)).await
    }

    async fn fetch_one_sql(&self, query: SqlQuery<'_>) -> Result<Option<AnyRow>> {
        let (sql, args) = query.into_parts(self.db_type)?;
        Target::Pool(&self.engine).fetch_optional(Stmt::with(sql, args)).await
    }

    async fn execute_query<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<u64> {
        Target::Pool(&self.engine).execute(Stmt::from_query(query)?).await
    }

    async fn fetch_all<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<Vec<AnyRow>> {
        Target::Pool(&self.engine).fetch_all(Stmt::from_query(query)?).await
    }

    async fn fetch_one<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<Option<AnyRow>> {
        Target::Pool(&self.engine).fetch_optional(Stmt::from_query(query)?).await
    }

    fn inspector(&self) -> Box<dyn DbInspector> {
        Box::new(GenericInspector {
            engine: self.engine.clone(),
            db_type: self.db_type,
        })
    }
}
