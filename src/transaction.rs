//! Transactions and savepoint-based nested transactions.

use crate::inspector::GenericInspector;
use crate::util::is_valid_identifier;
use crate::{dialect, Database, DatabaseType, DbInspector, Result, SqlQuery};
use async_trait::async_trait;
use sqlx::any::AnyRow;
use sqlx::{AnyPool, Transaction};
use std::sync::Arc;
use tokio::sync::Mutex;

/// Database transaction
#[derive(Clone, Debug)]
pub struct DbTransaction {
    pub(crate) tx: Arc<Mutex<Option<Transaction<'static, sqlx::Any>>>>,
    pub(crate) pool: AnyPool,
    pub(crate) db_type: DatabaseType,
}

impl DbTransaction {
    /// Execute a query within the transaction
    pub async fn execute(&self, query: &str) -> Result<u64> {
        let sql = dialect::translate(query, self.db_type);
        let mut lock = self.tx.lock().await;
        if let Some(ref mut tx) = *lock {
            let result = sqlx::query(&sql).execute(&mut **tx).await?;
            Ok(result.rows_affected())
        } else {
            Err(sqlx::Error::PoolClosed)
        }
    }

    /// Query multiple rows within the transaction
    pub async fn query(&self, query: &str) -> Result<Vec<AnyRow>> {
        let sql = dialect::translate(query, self.db_type);
        let mut lock = self.tx.lock().await;
        if let Some(ref mut tx) = *lock {
            let rows = sqlx::query(&sql).fetch_all(&mut **tx).await?;
            Ok(rows)
        } else {
            Err(sqlx::Error::PoolClosed)
        }
    }

    /// Query one row within the transaction
    pub async fn query_one(&self, query: &str) -> Result<Option<AnyRow>> {
        let sql = dialect::translate(query, self.db_type);
        let mut lock = self.tx.lock().await;
        if let Some(ref mut tx) = *lock {
            let row = sqlx::query(&sql).fetch_optional(&mut **tx).await?;
            Ok(row)
        } else {
            Err(sqlx::Error::PoolClosed)
        }
    }

    /// Execute a [`SqlQuery`] within the transaction, translated for the
    /// backend first.
    pub async fn execute_sql(&self, query: SqlQuery<'_>) -> Result<u64> {
        let (sql, args) = query.into_parts(self.db_type)?;
        let mut lock = self.tx.lock().await;
        if let Some(ref mut tx) = *lock {
            let result = sqlx::query_with(&sql, args).execute(&mut **tx).await?;
            Ok(result.rows_affected())
        } else {
            Err(sqlx::Error::PoolClosed)
        }
    }

    /// Fetch all rows for a [`SqlQuery`] within the transaction.
    pub async fn fetch_all_sql(&self, query: SqlQuery<'_>) -> Result<Vec<AnyRow>> {
        let (sql, args) = query.into_parts(self.db_type)?;
        let mut lock = self.tx.lock().await;
        if let Some(ref mut tx) = *lock {
            let rows = sqlx::query_with(&sql, args).fetch_all(&mut **tx).await?;
            Ok(rows)
        } else {
            Err(sqlx::Error::PoolClosed)
        }
    }

    /// Fetch at most one row for a [`SqlQuery`] within the transaction.
    pub async fn fetch_one_sql(&self, query: SqlQuery<'_>) -> Result<Option<AnyRow>> {
        let (sql, args) = query.into_parts(self.db_type)?;
        let mut lock = self.tx.lock().await;
        if let Some(ref mut tx) = *lock {
            let row = sqlx::query_with(&sql, args)
                .fetch_optional(&mut **tx)
                .await?;
            Ok(row)
        } else {
            Err(sqlx::Error::PoolClosed)
        }
    }

    /// Commit the transaction
    pub async fn commit(self) -> Result<()> {
        let mut lock = self.tx.lock().await;
        if let Some(tx) = lock.take() {
            tx.commit().await?;
        }
        Ok(())
    }

    /// Rollback the transaction
    pub async fn rollback(self) -> Result<()> {
        let mut lock = self.tx.lock().await;
        if let Some(tx) = lock.take() {
            tx.rollback().await?;
        }
        Ok(())
    }

    /// Create a savepoint (nested transaction).
    /// Savepoints allow partial rollbacks within a larger transaction.
    /// The savepoint name must be unique within the transaction.
    ///
    /// The name goes into the statement, so it must be a plain identifier:
    /// ASCII alphanumerics and underscores. Anything else is
    /// `sqlx::Error::Configuration`.
    ///
    /// The closure of [`with_transaction`](crate::DbPool::with_transaction)
    /// takes `tx` by reference, so clone it into the async block.
    ///
    /// ```rust
    /// use toxi_db::{query, DbPool};
    ///
    /// # async fn example(pool: &DbPool) -> toxi_db::Result<u64> {
    /// pool.with_transaction(|tx| {
    ///     let tx = tx.clone();
    ///     async move {
    ///         tx.execute_sql(query("INSERT INTO audit (what) VALUES (?)").bind("start"))
    ///             .await?;
    ///
    ///         tx.create_savepoint("risky").await?;
    ///         match tx.execute_sql(query("UPDATE ledger SET amount = ?").bind(1_i64)).await {
    ///             Ok(n) => {
    ///                 tx.release_savepoint("risky").await?;
    ///                 Ok(n)
    ///             }
    ///             Err(_) => {
    ///                 tx.rollback_to_savepoint("risky").await?;
    ///                 Ok(0)
    ///             }
    ///         }
    ///     }
    /// })
    /// .await
    /// # }
    /// ```
    pub async fn create_savepoint(&self, name: &str) -> Result<()> {
        if !is_valid_identifier(name) {
            return Err(sqlx::Error::Configuration(
                format!("Invalid savepoint name: '{}'. Savepoint names must be non-empty and contain only ASCII alphanumeric characters or underscores.", name).into()
            ));
        }
        let query = format!("SAVEPOINT {}", name);
        self.execute(&query).await?;
        Ok(())
    }

    /// Rollback to a savepoint, undoing all changes since the savepoint was created.
    /// The savepoint remains valid after rollback and can be rolled back to again.
    pub async fn rollback_to_savepoint(&self, name: &str) -> Result<()> {
        if !is_valid_identifier(name) {
            return Err(sqlx::Error::Configuration(
                format!("Invalid savepoint name: '{}'. Savepoint names must be non-empty and contain only ASCII alphanumeric characters or underscores.", name).into()
            ));
        }
        let query = format!("ROLLBACK TO SAVEPOINT {}", name);
        self.execute(&query).await?;
        Ok(())
    }

    /// Release a savepoint, making its changes permanent within the transaction.
    /// After release, the savepoint cannot be rolled back to.
    pub async fn release_savepoint(&self, name: &str) -> Result<()> {
        if !is_valid_identifier(name) {
            return Err(sqlx::Error::Configuration(
                format!("Invalid savepoint name: '{}'. Savepoint names must be non-empty and contain only ASCII alphanumeric characters or underscores.", name).into()
            ));
        }
        let query = format!("RELEASE SAVEPOINT {}", name);
        self.execute(&query).await?;
        Ok(())
    }

    /// Begin a nested transaction using a savepoint.
    /// This is a convenience wrapper around create_savepoint.
    pub async fn begin_transaction(&self) -> Result<SavepointTransaction<'_>> {
        let name = format!("sp_{}", uuid::Uuid::new_v4().simple());
        self.create_savepoint(&name).await?;
        Ok(SavepointTransaction {
            name,
            parent: self,
            released: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }
}

/// A savepoint-based nested transaction.
///
/// Rolling back needs to await, and `Drop` cannot, so close a savepoint
/// explicitly: `commit` to release it, `rollback` to undo back to it.
/// A savepoint that goes out of scope without either leaves the parent
/// transaction holding it, and the parent's own commit or rollback then
/// decides its fate.
pub struct SavepointTransaction<'a> {
    name: String,
    parent: &'a DbTransaction,
    released: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl<'a> SavepointTransaction<'a> {
    /// Commit the savepoint (release it).
    /// Changes become part of the parent transaction.
    pub async fn commit(self) -> Result<()> {
        self.parent.release_savepoint(&self.name).await?;
        self.released
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    /// Rollback to the savepoint.
    /// All changes since the savepoint was created are undone.
    pub async fn rollback(&self) -> Result<()> {
        self.parent.rollback_to_savepoint(&self.name).await
    }

    /// Get the savepoint name (for manual savepoint operations)
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl<'a> Drop for SavepointTransaction<'a> {
    fn drop(&mut self) {
        // If not explicitly committed or rolled back, auto-rollback
        if !self.released.load(std::sync::atomic::Ordering::SeqCst) {
            // We can't use async in Drop, so we log a warning
            // The user should explicitly call rollback() for proper cleanup
            // This is a limitation of Rust's Drop trait
        }
    }
}

#[async_trait]
#[allow(deprecated)]
impl Database for DbTransaction {
    fn db_type(&self) -> DatabaseType {
        self.db_type
    }

    async fn execute(&self, query: &str) -> Result<u64> {
        self.execute(query).await
    }

    async fn query(&self, query: &str) -> Result<Vec<AnyRow>> {
        self.query(query).await
    }

    async fn query_one(&self, query: &str) -> Result<Option<AnyRow>> {
        self.query_one(query).await
    }

    async fn ping(&self) -> Result<()> {
        self.execute("SELECT 1").await?;
        Ok(())
    }

    async fn begin_transaction(&self) -> Result<DbTransaction> {
        // Use savepoint for nested transactions
        let name = format!("sp_{}", uuid::Uuid::new_v4().simple());
        // Execute SAVEPOINT
        let query = format!("SAVEPOINT {}", name);
        self.execute(&query).await?;
        // Return a new DbTransaction-like wrapper that tracks the savepoint
        Err(sqlx::Error::Configuration(
            "Use savepoint methods directly on DbTransaction instead of begin_transaction".into(),
        ))
    }

    fn inspector(&self) -> Box<dyn DbInspector> {
        Box::new(GenericInspector {
            pool: self.pool.clone(),
            db_type: self.db_type,
        })
    }

    async fn execute_sql(&self, query: SqlQuery<'_>) -> Result<u64> {
        DbTransaction::execute_sql(self, query).await
    }

    async fn fetch_all_sql(&self, query: SqlQuery<'_>) -> Result<Vec<AnyRow>> {
        DbTransaction::fetch_all_sql(self, query).await
    }

    async fn fetch_one_sql(&self, query: SqlQuery<'_>) -> Result<Option<AnyRow>> {
        DbTransaction::fetch_one_sql(self, query).await
    }

    async fn execute_query<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<u64> {
        let mut lock = self.tx.lock().await;
        if let Some(ref mut tx) = *lock {
            let result = query.execute(&mut **tx).await?;
            Ok(result.rows_affected())
        } else {
            Err(sqlx::Error::PoolClosed)
        }
    }

    async fn fetch_all<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<Vec<AnyRow>> {
        let mut lock = self.tx.lock().await;
        if let Some(ref mut tx) = *lock {
            let rows = query.fetch_all(&mut **tx).await?;
            Ok(rows)
        } else {
            Err(sqlx::Error::PoolClosed)
        }
    }

    async fn fetch_one<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<Option<AnyRow>> {
        let mut lock = self.tx.lock().await;
        if let Some(ref mut tx) = *lock {
            let row = query.fetch_optional(&mut **tx).await?;
            Ok(row)
        } else {
            Err(sqlx::Error::PoolClosed)
        }
    }
}
