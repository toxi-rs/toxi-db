//! A string-building SQL builder for raw queries.

use crate::error::OrmError;
use crate::util::{escape_sql_literal, is_valid_identifier};

/// A simplified SQL query builder for raw queries
pub struct QueryBuilder {
    /// Which dialect the literals are escaped for. A backslash means
    /// something different on MySQL than on the other two.
    dialect: crate::DatabaseType,
    /// The first identifier that was not a plain name, kept so `build` can
    /// refuse rather than interpolate it.
    rejected: Option<String>,
    table: String,
    select_fields: Vec<String>,
    where_clauses: Vec<String>,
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
            .push(format!("{} = '{}'", column, escape_sql_literal(value, self.dialect)));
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

    /// Build the final SQL query string.
    ///
    /// Values are escaped, but a table or column name cannot be escaped: it
    /// goes into the statement as written. So every identifier is checked
    /// when it is given, and this refuses the whole query if any of them was
    /// not a plain name. Returning the query without the offending clause
    /// would be worse than failing: a dropped `WHERE` returns the table.
    ///
    /// `.order_by(sort_from_the_query_string, "asc")` is the shape that makes
    /// this matter, and it is why `build` reports an error instead of
    /// producing a string.
    pub fn build(&self) -> Result<String, OrmError> {
        if let Some(bad) = &self.rejected {
            return Err(OrmError::Validation(format!(
                "not a valid SQL identifier: {bad:?}"
            )));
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
            query.push_str(&format!(" WHERE {}", self.where_clauses.join(" AND ")));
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
}
