//! Running a `ModelQuery` against a database.

use super::ModelQuery;
use crate::{Database, Model, OrmError, OrmResult, QueryValue};

impl<M: Model> ModelQuery<M> {
    /// Execute the query and return all matching rows
    pub async fn fetch_all(self, db: &impl Database) -> OrmResult<Vec<M>> {
        let (sql, binds) = self.build_sql(false)?;
        let mut query = crate::query(sql);
        for bind in binds {
            query = match bind {
                QueryValue::I64(value) => query.bind(value),
                QueryValue::String(value) => query.bind(value),
                QueryValue::Bool(value) => query.bind(value),
                QueryValue::F64(value) => query.bind(value),
                QueryValue::Uuid(value) => query.bind(value),
                QueryValue::DateTimeUtc(value) => query.bind(value),
                QueryValue::Json(value) => query.bind(value),
            };
        }

        let rows = db.fetch_all_sql(query).await?;
        let mut models = Vec::with_capacity(rows.len());
        for row in rows {
            models.push(M::from_row(&row)?);
        }
        Ok(models)
    }

    /// Execute the query and return the first matching row, or `None`
    pub async fn fetch_one(self, db: &impl Database) -> OrmResult<Option<M>> {
        let (sql, binds) = self.limit(1).build_sql(false)?;
        let mut query = crate::query(sql);
        for bind in binds {
            query = match bind {
                QueryValue::I64(value) => query.bind(value),
                QueryValue::String(value) => query.bind(value),
                QueryValue::Bool(value) => query.bind(value),
                QueryValue::F64(value) => query.bind(value),
                QueryValue::Uuid(value) => query.bind(value),
                QueryValue::DateTimeUtc(value) => query.bind(value),
                QueryValue::Json(value) => query.bind(value),
            };
        }

        let row = db.fetch_one_sql(query).await?;
        match row {
            Some(row) => Ok(Some(M::from_row(&row)?)),
            None => Ok(None),
        }
    }

    /// Execute a COUNT query and return the total number of matching rows
    pub async fn count(self, db: &impl Database) -> OrmResult<i64> {
        use sqlx::Row;

        let (sql, binds) = self.build_sql(true)?;
        let mut query = crate::query(sql);
        for bind in binds {
            query = match bind {
                QueryValue::I64(value) => query.bind(value),
                QueryValue::String(value) => query.bind(value),
                QueryValue::Bool(value) => query.bind(value),
                QueryValue::F64(value) => query.bind(value),
                QueryValue::Uuid(value) => query.bind(value),
                QueryValue::DateTimeUtc(value) => query.bind(value),
                QueryValue::Json(value) => query.bind(value),
            };
        }

        let row = db.fetch_one_sql(query).await?;
        let row = row.ok_or(OrmError::NotFound {
            model: M::table_name(),
            id: "unknown".to_string(),
        })?;
        Ok(row.try_get::<i64, _>("count")?)
    }

    /// Fetch a page of rows and the total that matched.
    ///
    /// The count runs with the same filters and no limit or offset, so it
    /// is the number of matching rows rather than the size of the page.
    /// Two statements, not one.
    ///
    /// ```rust
    /// extern crate toxi_db as toxi;
    /// use sqlx::FromRow;
    /// use toxi_db::{DbPool, Model, Pagination};
    ///
    /// #[derive(Model, FromRow)]
    /// #[model(table = "users")]
    /// struct User {
    ///     id: i64,
    ///     status: String,
    /// }
    ///
    /// # async fn example(db: &DbPool) -> toxi_db::OrmResult<()> {
    /// let (users, total) = User::query()
    ///     .filter_eq("status", "active")
    ///     .paginate(Pagination::from_page(1, 20)?)
    ///     .fetch_paginated(db)
    ///     .await?;
    /// let total_pages = (total + 19) / 20;
    /// # let _ = (users, total_pages);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn fetch_paginated(
        self,
        db: &impl Database,
    ) -> OrmResult<(Vec<M>, i64)> {
        // Clone the query for count (without limit/offset)
        let count_query = ModelQuery::<M> {
            select_fields: vec!["*".to_string()],
            filters: self.filters.clone(),
            order_by: Vec::new(),
            limit: None,
            offset: None,
            include_soft_deleted: self.include_soft_deleted,
            build_error: self.build_error.clone(),
            _phantom: std::marker::PhantomData,
        };

        let total_count = count_query.count(db).await?;

        // Now fetch the paginated data
        let items = self.fetch_all(db).await?;

        Ok((items, total_count))
    }
}
