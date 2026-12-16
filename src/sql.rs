//! A SQL statement and its binds, translated when the backend is known.

use crate::{dialect, DatabaseType, Result};
use std::fmt::Debug;

/// A SQL statement and its bind values, kept apart until the backend is known.
///
/// `sqlx::query()` bakes the SQL string into the query object, which leaves no
/// chance to rewrite `?` placeholders for PostgreSQL. [`SqlQuery`] holds the
/// text and the binds separately and runs them through [`dialect::translate`]
/// at execution time, so one statement works on every backend.
///
/// ```no_run
/// # async fn demo(db: &dyn toxi_db::Database) -> toxi_db::Result<()> {
/// use toxi_db::Database;
/// let rows = db
///     .fetch_all_sql(toxi_db::query("SELECT id FROM users WHERE role = ?").bind("admin"))
///     .await?;
/// # let _ = rows;
/// # Ok(())
/// # }
/// ```
pub struct SqlQuery<'q> {
    sql: String,
    args: sqlx::any::AnyArguments<'q>,
    /// The first bind that failed to encode, surfaced when the query runs.
    encode_error: Option<sqlx::Error>,
}

impl Debug for SqlQuery<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqlQuery").field("sql", &self.sql).finish()
    }
}

/// Start a [`SqlQuery`] from a statement written in the portable dialect
/// (SQLite spelling, `?` placeholders).
pub fn query<'q>(sql: impl Into<String>) -> SqlQuery<'q> {
    SqlQuery {
        sql: sql.into(),
        args: Default::default(),
        encode_error: None,
    }
}

impl<'q> SqlQuery<'q> {
    /// Bind the next `?` placeholder.
    pub fn bind<T>(mut self, value: T) -> Self
    where
        T: 'q + Send + sqlx::Encode<'q, sqlx::Any> + sqlx::Type<sqlx::Any>,
    {
        use sqlx::Arguments as _;
        if let Err(e) = self.args.add(value) {
            if self.encode_error.is_none() {
                self.encode_error = Some(sqlx::Error::Encode(e));
            }
        }
        self
    }

    /// The statement as written, before translation.
    pub fn sql(&self) -> &str {
        &self.sql
    }

    /// Translate for `db` and hand back the pieces `sqlx::query_with` needs.
    pub(crate) fn into_parts(self, db: DatabaseType) -> Result<(String, sqlx::any::AnyArguments<'q>)> {
        if let Some(e) = self.encode_error {
            return Err(e);
        }
        let sql = dialect::translate(&self.sql, db).into_owned();
        Ok((sql, self.args))
    }
}
