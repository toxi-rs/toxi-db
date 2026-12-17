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
/// MySQL needs the backslash doubled too, since its default sql_mode lets a
/// backslash escape the quote after it. PostgreSQL must not, or the value
/// changes.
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

/// The model's table name, or an error if it is not a plain identifier.
pub(crate) fn checked_table<M: crate::Model>() -> Result<&'static str> {
    let name = M::table_name();
    if is_valid_identifier(name) {
        Ok(name)
    } else {
        Err(sqlx::Error::Protocol(format!("invalid table name `{name}`")))
    }
}
