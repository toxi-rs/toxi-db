//! The `Database` trait and the backend it runs against.

use crate::{DbInspector, DbTransaction, Result, SqlQuery};
use async_trait::async_trait;
use sqlx::any::AnyRow;
use std::fmt::Debug;

/// Database backend type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseType {
    Postgres,
    MySql,
    Sqlite,
}

impl DatabaseType {
    /// The cargo feature that builds this backend's driver.
    pub(crate) fn feature_name(&self) -> &'static str {
        match self {
            DatabaseType::Postgres => "postgres",
            DatabaseType::MySql => "mysql",
            DatabaseType::Sqlite => "sqlite",
        }
    }
}

/// Common database trait
#[async_trait]
pub trait Database: Send + Sync + Debug {
    /// Get the database type
    fn db_type(&self) -> DatabaseType;

    /// Execute a query
    async fn execute(&self, query: &str) -> Result<u64>;

    /// Query multiple rows
    async fn query(&self, query: &str) -> Result<Vec<AnyRow>>;

    /// Query one row
    async fn query_one(&self, query: &str) -> Result<Option<AnyRow>>;

    /// Check health
    async fn ping(&self) -> Result<()>;

    /// Begin a transaction
    async fn begin_transaction(&self) -> Result<DbTransaction>;

    /// Execute a [`SqlQuery`], translating it for this backend first.
    ///
    /// The default body translates the statement and hands it to
    /// [`Database::execute_query`]; implementors with a pool of their own
    /// override it.
    async fn execute_sql(&self, query: SqlQuery<'_>) -> Result<u64> {
        let (sql, args) = query.into_parts(self.db_type())?;
        #[allow(deprecated)]
        self.execute_query(sqlx::query_with(&sql, args)).await
    }

    /// Fetch all rows for a [`SqlQuery`], translating it for this backend first.
    async fn fetch_all_sql(&self, query: SqlQuery<'_>) -> Result<Vec<AnyRow>> {
        let (sql, args) = query.into_parts(self.db_type())?;
        #[allow(deprecated)]
        self.fetch_all(sqlx::query_with(&sql, args)).await
    }

    /// Fetch at most one row for a [`SqlQuery`], translating it for this
    /// backend first.
    async fn fetch_one_sql(&self, query: SqlQuery<'_>) -> Result<Option<AnyRow>> {
        let (sql, args) = query.into_parts(self.db_type())?;
        #[allow(deprecated)]
        self.fetch_one(sqlx::query_with(&sql, args)).await
    }

    /// Execute a sqlx Query.
    ///
    /// The SQL is already baked into the query object, so it reaches the
    /// backend untranslated: `?` placeholders fail on PostgreSQL. Use
    /// [`Database::execute_sql`] with [`query()`](crate::query) instead.
    #[deprecated(
        since = "3.2.0",
        note = "SQL cannot be translated for the backend here; use execute_sql with toxi_db::query()"
    )]
    async fn execute_query<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<u64>;

    /// Fetch all from a sqlx Query.
    ///
    /// See [`Database::execute_query`] for why this cannot translate the SQL.
    #[deprecated(
        since = "3.2.0",
        note = "SQL cannot be translated for the backend here; use fetch_all_sql with toxi_db::query()"
    )]
    async fn fetch_all<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<Vec<AnyRow>>;

    /// Fetch one from a sqlx Query.
    ///
    /// See [`Database::execute_query`] for why this cannot translate the SQL.
    #[deprecated(
        since = "3.2.0",
        note = "SQL cannot be translated for the backend here; use fetch_one_sql with toxi_db::query()"
    )]
    async fn fetch_one<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<Option<AnyRow>>;

    /// Get a schema inspector for this database
    fn inspector(&self) -> Box<dyn DbInspector>;
}
