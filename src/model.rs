//! The `Model` trait implemented by `#[derive(Model)]`.

use crate::{dialect, Database, ModelQuery, OrmError, OrmResult, Pagination, Result, TableSchema};
use async_trait::async_trait;
use sqlx::any::AnyRow;

/// Model trait for database entities
#[async_trait]
pub trait Model: Sized + Send + Sync + Unpin + for<'r> sqlx::FromRow<'r, AnyRow> {
    /// Get the table name
    fn table_name() -> &'static str;

    /// Get the full schema metadata for this model
    fn schema() -> TableSchema;

    /// Get the list of fields (columns)
    fn fields() -> &'static [&'static str];

    /// Check if the model supports soft deletes
    fn has_soft_delete() -> bool {
        false
    }

    /// Start a typed query for this model.
    fn query() -> ModelQuery<Self> {
        ModelQuery::new()
    }

    /// Find a record by ID
    async fn find<I>(db: &impl Database, id: I) -> Result<Option<Self>>
    where
        I: Send + for<'q> sqlx::Encode<'q, sqlx::Any> + sqlx::Type<sqlx::Any>,
    {
        let mut query_str = format!("SELECT * FROM {} WHERE id = ?", Self::table_name());
        if Self::has_soft_delete() {
            query_str.push_str(" AND deleted_at IS NULL");
        }
        let query_str = dialect::translate(&query_str, db.db_type()).into_owned();
        #[allow(deprecated)]
        let row = db.fetch_one(sqlx::query(&query_str).bind(id)).await?;

        match row {
            Some(row) => Ok(Some(Self::from_row(&row)?)),
            None => Ok(None),
        }
    }

    /// Find all records
    async fn all(db: &impl Database) -> Result<Vec<Self>> {
        let mut query_str = format!("SELECT * FROM {}", Self::table_name());
        if Self::has_soft_delete() {
            query_str.push_str(" WHERE deleted_at IS NULL");
        }
        let query_str = dialect::translate(&query_str, db.db_type()).into_owned();
        #[allow(deprecated)]
        let rows = db.fetch_all(sqlx::query(&query_str)).await?;

        let mut models = Vec::new();
        for row in rows {
            models.push(Self::from_row(&row)?);
        }
        Ok(models)
    }

    /// Find a record by ID and return a typed not-found error when missing.
    async fn find_or_fail<I>(db: &impl Database, id: I) -> OrmResult<Self>
    where
        I: Send + for<'q> sqlx::Encode<'q, sqlx::Any> + sqlx::Type<sqlx::Any> + std::fmt::Display,
    {
        let id_str = id.to_string();
        Self::find(db, id).await?.ok_or(OrmError::NotFound {
            model: Self::table_name(),
            id: id_str,
        })
    }

    /// Fetch a page of records with optional soft-delete filtering.
    async fn all_paginated(db: &impl Database, pagination: Pagination) -> OrmResult<Vec<Self>> {
        Self::query().paginate(pagination).fetch_all(db).await
    }

    /// Find multiple rows by id.
    async fn find_many<I>(db: &impl Database, ids: &[I]) -> Result<Vec<Self>>
    where
        I: Send + Sync + for<'q> sqlx::Encode<'q, sqlx::Any> + sqlx::Type<sqlx::Any>,
    {
        if ids.is_empty() {
            return Ok(Vec::new());
        }

        let placeholders = std::iter::repeat("?")
            .take(ids.len())
            .collect::<Vec<_>>()
            .join(", ");
        let mut query_str = format!(
            "SELECT * FROM {} WHERE id IN ({})",
            Self::table_name(),
            placeholders
        );

        if Self::has_soft_delete() {
            query_str.push_str(" AND deleted_at IS NULL");
        }

        let query_str = dialect::translate(&query_str, db.db_type()).into_owned();
        let mut sql_query = sqlx::query(&query_str);
        for id in ids {
            sql_query = sql_query.bind(id);
        }

        #[allow(deprecated)]
        let rows = db.fetch_all(sql_query).await?;
        let mut models = Vec::with_capacity(rows.len());
        for row in rows {
            models.push(Self::from_row(&row)?);
        }
        Ok(models)
    }

    /// Create a new record
    async fn create(&mut self, db: &impl Database) -> Result<()>;

    /// Update an existing record
    async fn update(&mut self, db: &impl Database) -> Result<()>;

    /// Delete the record (soft delete if supported, otherwise hard delete)
    async fn delete(&self, db: &impl Database) -> Result<()>;

    /// Force delete the record (hard delete)
    async fn force_delete(&self, db: &impl Database) -> Result<()>;

    /// Restore a soft-deleted record by setting deleted_at back to NULL.
    /// Returns an error if the model doesn't support soft deletes.
    /// The derive macro generates a proper implementation that handles
    /// the deleted_at field correctly.
    async fn restore(&mut self, db: &impl Database) -> Result<()> {
        if !Self::has_soft_delete() {
            return Err(sqlx::Error::Protocol(
                format!("Model {} does not support soft deletes", Self::table_name()).into(),
            ));
        }

        // The derive macro generates the actual implementation that sets
        // the deleted_at field to NULL and updates the struct.
        // This default implementation just executes the SQL.
        let query_str = format!(
            "UPDATE {} SET deleted_at = NULL WHERE id = $1",
            Self::table_name()
        );
        db.execute(&query_str).await?;
        Ok(())
    }

    /// Validate the model fields
    async fn validate(&self, db: &impl Database) -> std::result::Result<(), String> {
        let _ = db; // allow unused in default impl
        Ok(())
    }

    /// Whether this model represents an already-persisted row.
    /// Override for custom primary-key strategies.
    fn is_persisted(&self) -> bool {
        false
    }

    /// Save (create or update)
    async fn save(&mut self, db: &impl Database) -> Result<()> {
        if let Err(e) = self.validate(db).await {
            return Err(sqlx::Error::Protocol(e.into()));
        }

        if self.is_persisted() {
            self.update(db).await
        } else {
            self.create(db).await
        }
    }

    /// Validate and save using a typed ORM error surface.
    async fn save_checked(&mut self, db: &impl Database) -> OrmResult<()> {
        if let Err(err) = self.validate(db).await {
            return Err(OrmError::Validation(err));
        }
        self.save(db).await?;
        Ok(())
    }

    // === Lifecycle Hooks ===
    // Override these methods in your model impl to add custom behavior.
    // The derive macro generates default no-op implementations.

    /// Called before a record is created (INSERT).
    /// Return Err to abort the operation.
    async fn before_create(&mut self, db: &impl Database) -> Result<()> {
        let _ = db;
        Ok(())
    }

    /// Called after a record is created (INSERT).
    async fn after_create(&self, db: &impl Database) -> Result<()> {
        let _ = db;
        Ok(())
    }

    /// Called before a record is updated (UPDATE).
    /// Return Err to abort the operation.
    async fn before_update(&mut self, db: &impl Database) -> Result<()> {
        let _ = db;
        Ok(())
    }

    /// Called after a record is updated (UPDATE).
    async fn after_update(&self, db: &impl Database) -> Result<()> {
        let _ = db;
        Ok(())
    }

    /// Called before a record is deleted.
    /// Return Err to abort the operation.
    async fn before_delete(&self, db: &impl Database) -> Result<()> {
        let _ = db;
        Ok(())
    }

    /// Called after a record is deleted.
    async fn after_delete(&self, db: &impl Database) -> Result<()> {
        let _ = db;
        Ok(())
    }

    /// Called before save (both create and update).
    /// Return Err to abort the operation.
    async fn before_save(&mut self, db: &impl Database) -> Result<()> {
        let _ = db;
        Ok(())
    }

    /// Called after save (both create and update).
    async fn after_save(&self, db: &impl Database) -> Result<()> {
        let _ = db;
        Ok(())
    }

    /// Insert many models using a single bulk INSERT statement.
    /// The derive macro generates an optimized implementation using VALUES (...), (...).
    /// The default implementation falls back to sequential inserts.
    async fn insert_many(db: &impl Database, models: &mut [Self]) -> Result<()> {
        for model in models {
            model.create(db).await?;
        }
        Ok(())
    }

    /// Update many models in sequence.
    async fn update_many(db: &impl Database, models: &mut [Self]) -> Result<()> {
        for model in models {
            model.update(db).await?;
        }
        Ok(())
    }
}
