//! A string-building SQL builder for raw queries.
//!
//! The untyped sibling of [`ModelQuery`](crate::ModelQuery). It produces a
//! `String` rather than running anything, for the cases where you are
//! building SQL rather than loading rows.
//!
//! Two differences from `ModelQuery` are worth knowing before you pick it:
//! values are escaped into the statement rather than bound, so it has to be
//! told the dialect, and it has no model, so it cannot map rows back.
//! Prefer `ModelQuery` when there is a model.

use crate::error::OrmError;
use crate::util::{escape_sql_literal, is_valid_identifier};

/// A simplified SQL query builder for raw queries.
///
/// Every identifier it is given, the table, the select list, the `where_eq`
/// columns and the `order_by` columns, is checked against the
/// plain-identifier rule as it arrives, and [`build`](Self::build) refuses
/// the statement if any of them failed. A sort column taken from a query
/// string is therefore safe to pass straight in.
///
/// ```rust
/// use toxi_db::{DatabaseType, OrmError, QueryBuilder};
///
/// let sql = QueryBuilder::new("widgets")
///     .dialect(DatabaseType::MySql)
///     .select(&["id", "name"])
///     .where_eq("status", "active")
///     .order_by("created_at", "desc")
///     .limit(20)
///     .build()?;
/// assert_eq!(
///     sql,
///     "SELECT id, name FROM widgets WHERE status = 'active' ORDER BY created_at DESC LIMIT 20"
/// );
///
/// // An identifier that is not a plain name is refused, not interpolated.
/// let attack = QueryBuilder::new("users").order_by("id; DROP TABLE users--", "asc").build();
/// assert!(matches!(attack, Err(OrmError::InvalidIdentifier { .. })));
/// # Ok::<(), OrmError>(())
/// ```
pub struct QueryBuilder {
    /// Which dialect the literals are escaped for. A backslash means
    /// something different on MySQL than on the other two.
    dialect: crate::DatabaseType,
    /// The first identifier that was not a plain name, kept so `build` can
    /// refuse rather than interpolate it.
    rejected: Option<String>,
    table: String,
    select_fields: Vec<String>,
    /// Column and the raw value. Escaping waits for `build`, because
    /// `dialect` is a setter and may still be called after this.
    where_clauses: Vec<(String, String)>,
    order_by: Vec<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

impl QueryBuilder {
    /// Create a new query builder for the given table
    pub fn new(table: &str) -> Self {
        Self {
            dialect: crate::DatabaseType::Sqlite,
            rejected: reject(&[table]),
            table: table.to_string(),
            select_fields: vec!["*".to_string()],
            where_clauses: Vec::new(),
            order_by: Vec::new(),
            limit: None,
            offset: None,
        }
    }

    /// Escape literals for this database. Defaults to SQLite's rules, which
    /// are also PostgreSQL's; set `MySql` when the query runs there, or a
    /// backslash in a value can end the literal early.
    pub fn dialect(mut self, dialect: crate::DatabaseType) -> Self {
        self.dialect = dialect;
        self
    }

    /// Set the columns to select
    pub fn select(mut self, fields: &[&str]) -> Self {
        // "*" is the one non-identifier the select list may carry.
        let named: Vec<&str> = fields.iter().copied().filter(|f| *f != "*").collect();
        self.note(reject(&named));
        self.select_fields = fields.iter().map(|s| s.to_string()).collect();
        self
    }

    /// Add an equality condition: `column = 'value'`
    pub fn where_eq(mut self, column: &str, value: &str) -> Self {
        self.note(reject(&[column]));
        self.where_clauses
            .push((column.to_string(), value.to_string()));
        self
    }

    /// Add an ORDER BY clause with a direction string ("ASC" or "DESC")
    pub fn order_by(mut self, column: &str, direction: &str) -> Self {
        self.note(reject(&[column]));
        let normalized = if direction.eq_ignore_ascii_case("desc") {
            "DESC"
        } else {
            "ASC"
        };
        self.order_by.push(format!("{} {}", column, normalized));
        self
    }

    /// Set a maximum number of rows to return
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Skip the first `offset` rows
    pub fn offset(mut self, offset: usize) -> Self {
        self.offset = Some(offset);
        self
    }

    fn note(&mut self, rejected: Option<String>) {
        if self.rejected.is_none() {
            self.rejected = rejected;
        }
    }

    /// Build the query, or fail if any identifier was not a plain name.
    ///
    /// Identifiers cannot be escaped, so an unchecked one goes in as written.
    /// Dropping the offending clause would be worse than failing: a lost
    /// `WHERE` returns the table.
    ///
    /// # Errors
    ///
    /// - [`OrmError::InvalidIdentifier`] for the first identifier that was
    ///   not a plain name, carrying the value that was rejected.
    /// - [`OrmError::Validation`] for an empty select list, which would
    ///   otherwise produce `SELECT  FROM users`.
    pub fn build(&self) -> Result<String, OrmError> {
        if let Some(bad) = &self.rejected {
            return Err(OrmError::InvalidIdentifier {
                kind: "query builder identifier",
                value: bad.clone(),
            });
        }
        if self.select_fields.is_empty() {
            return Err(OrmError::Validation("select list is empty".to_string()));
        }
        Ok(self.build_checked())
    }

    fn build_checked(&self) -> String {
        let mut query = format!(
            "SELECT {} FROM {}",
            self.select_fields.join(", "),
            self.table
        );

        if !self.where_clauses.is_empty() {
            let clauses: Vec<String> = self
                .where_clauses
                .iter()
                .map(|(col, val)| format!("{} = '{}'", col, escape_sql_literal(val, self.dialect)))
                .collect();
            query.push_str(&format!(" WHERE {}", clauses.join(" AND ")));
        }

        if !self.order_by.is_empty() {
            query.push_str(&format!(" ORDER BY {}", self.order_by.join(", ")));
        }

        if let Some(limit) = self.limit {
            query.push_str(&format!(" LIMIT {}", limit));
        }

        if let Some(offset) = self.offset {
            query.push_str(&format!(" OFFSET {}", offset));
        }

        query
    }
}

/// The first value that is not a plain identifier, if any.
fn reject(values: &[&str]) -> Option<String> {
    values
        .iter()
        .find(|v| !is_valid_identifier(v))
        .map(|v| (*v).to_string())
}

#[cfg(test)]
mod injection {
    use super::*;

    #[test]
    fn an_order_by_column_cannot_carry_sql() {
        let attack = "id; DROP TABLE users--";
        let built = QueryBuilder::new("users").order_by(attack, "asc").build();
        assert!(built.is_err(), "injection reached the query: {built:?}");
    }

    #[test]
    fn a_table_name_cannot_carry_sql() {
        assert!(QueryBuilder::new("users WHERE 1=1 UNION SELECT password FROM admins")
            .build()
            .is_err());
    }

    #[test]
    fn a_where_column_cannot_carry_sql() {
        assert!(QueryBuilder::new("users")
            .where_eq("1=1 OR x", "y")
            .build()
            .is_err());
    }

    #[test]
    fn ordinary_names_still_build() {
        let q = QueryBuilder::new("users")
            .select(&["id", "email"])
            .where_eq("status", "active")
            .order_by("created_at", "desc")
            .build()
            .expect("plain identifiers are fine");
        assert!(q.contains("SELECT id, email FROM users"));
        assert!(q.contains("ORDER BY created_at DESC"));
    }

    #[test]
    fn a_star_select_is_not_an_identifier_error() {
        assert!(QueryBuilder::new("users").select(&["*"]).build().is_ok());
    }

    // dialect() used to be read when where_eq ran, so setting it afterwards
    // escaped the value by SQLite's rules and left MySQL injectable.
    #[test]
    fn the_dialect_still_applies_when_it_is_set_last() {
        let evil = r#"x\' OR 1=1 -- "#;
        let first = QueryBuilder::new("t")
            .dialect(crate::DatabaseType::MySql)
            .where_eq("n", evil)
            .build()
            .unwrap();
        let last = QueryBuilder::new("t")
            .where_eq("n", evil)
            .dialect(crate::DatabaseType::MySql)
            .build()
            .unwrap();
        assert_eq!(first, last, "escaping depended on call order");
        assert!(last.contains(r"\\"), "backslash not doubled for MySQL: {last}");
    }

    /// The value set before dialect() and the one set after it must be
    /// escaped the same way. Deferring to build() is what makes that true;
    /// escaping as each where_eq ran left the earlier value on SQLite rules.
    #[test]
    fn every_value_is_escaped_by_the_dialect_whenever_it_was_set() {
        let evil = r"a\' OR 1=1 -- ";
        let built = QueryBuilder::new("t")
            .where_eq("before", evil)
            .dialect(crate::DatabaseType::MySql)
            .where_eq("after", evil)
            .build()
            .unwrap();
        let doubled = built.matches(r"\\").count();
        assert_eq!(
            doubled, 2,
            "both values should have their backslash doubled for MySQL: {built}"
        );
        assert_eq!(
            built.matches("''").count(),
            2,
            "both values should have their quote doubled: {built}"
        );
    }

    /// Last call wins, and it applies to everything.
    #[test]
    fn the_last_dialect_set_is_the_one_used() {
        let evil = r"a\b";
        let mysql = QueryBuilder::new("t")
            .dialect(crate::DatabaseType::Sqlite)
            .where_eq("n", evil)
            .dialect(crate::DatabaseType::MySql)
            .build()
            .unwrap();
        let sqlite = QueryBuilder::new("t")
            .dialect(crate::DatabaseType::MySql)
            .where_eq("n", evil)
            .dialect(crate::DatabaseType::Sqlite)
            .build()
            .unwrap();
        assert!(mysql.contains(r"\\"), "MySQL should double the backslash: {mysql}");
        assert!(!sqlite.contains(r"\\"), "SQLite should leave it alone: {sqlite}");
    }

    #[test]
    fn an_empty_select_list_is_refused() {
        assert!(QueryBuilder::new("users").select(&[]).build().is_err());
    }
}
