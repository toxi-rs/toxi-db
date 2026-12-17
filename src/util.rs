//! Small shared helpers.

use crate::{DatabaseType, Result};
use std::path::PathBuf;

pub(crate) fn parse_database_type(url: &str) -> Result<DatabaseType> {
    if url.starts_with("postgres://") || url.starts_with("postgresql://") {
        return Ok(DatabaseType::Postgres);
    }
    if url.starts_with("mysql://") {
        return Ok(DatabaseType::MySql);
    }
    if url.starts_with("sqlite://") || url.starts_with("sqlite:") {
        return Ok(DatabaseType::Sqlite);
    }

    Err(sqlx::Error::Configuration(
        format!(
            "unsupported database URL scheme for `{url}`; expected postgres://, postgresql://, mysql://, sqlite://, or sqlite:"
        )
        .into(),
    ))
}

pub(crate) fn sqlite_path_from_url(url: &str) -> Option<PathBuf> {
    if matches!(url, "sqlite::memory:" | "sqlite://:memory:") {
        return None;
    }

    if let Some(path_and_query) = url.strip_prefix("sqlite://") {
        let path = path_and_query.split('?').next().unwrap_or_default();
        if path.is_empty() {
            return None;
        }

        return Some(PathBuf::from(path));
    }

    if let Some(path_and_query) = url.strip_prefix("sqlite:") {
        let path = path_and_query.split('?').next().unwrap_or_default();
        if path.is_empty() {
            return None;
        }

        return Some(PathBuf::from(path));
    }

    None
}

/// Escape a value for a single-quoted SQL literal.
///
/// Doubling the quote is enough for SQLite, and for PostgreSQL while
/// `standard_conforming_strings` is on, which has been the default since 9.1.
/// It is **not** enough for MySQL, whose default `sql_mode` leaves
/// `NO_BACKSLASH_ESCAPES` off: there a backslash escapes the quote that
/// follows it, so `x\' OR 1=1 -- ` escapes the first quote of the doubled
/// pair, the second closes the string, and the rest of the value is read as
/// SQL. MySQL therefore needs the backslash doubled as well, and PostgreSQL
/// must not have that done, because there a backslash is an ordinary
/// character and doubling it would change the value.
pub(crate) fn escape_sql_literal(value: &str, dialect: crate::DatabaseType) -> String {
    let quoted = value.replace('\'', "''");
    match dialect {
        crate::DatabaseType::MySql => quoted.replace('\\', "\\\\"),
        crate::DatabaseType::Postgres | crate::DatabaseType::Sqlite => quoted,
    }
}

pub(crate) fn is_valid_identifier(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}
