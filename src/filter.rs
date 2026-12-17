//! Filter conditions, sort direction, and the typed values they bind.

use crate::OrmError;

/// Sort direction for ORDER BY clauses
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Asc,
    Desc,
}

impl SortDirection {
    pub(crate) fn as_sql(self) -> &'static str {
        match self {
            SortDirection::Asc => "ASC",
            SortDirection::Desc => "DESC",
        }
    }
}

/// Internal enum wrapping typed values for query parameter binding
#[derive(Debug, Clone)]
#[doc(hidden)]
pub enum QueryValue {
    I64(i64),
    String(String),
    Bool(bool),
    F64(f64),
    Uuid(String),
    DateTimeUtc(i64),
    Json(String),
}

impl From<i64> for QueryValue {
    fn from(value: i64) -> Self {
        Self::I64(value)
    }
}

impl From<i32> for QueryValue {
    fn from(value: i32) -> Self {
        Self::I64(value as i64)
    }
}

impl From<&str> for QueryValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_string())
    }
}

impl From<String> for QueryValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<bool> for QueryValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<f64> for QueryValue {
    fn from(value: f64) -> Self {
        Self::F64(value)
    }
}

impl From<uuid::Uuid> for QueryValue {
    fn from(value: uuid::Uuid) -> Self {
        Self::Uuid(value.to_string())
    }
}

impl From<chrono::DateTime<chrono::Utc>> for QueryValue {
    fn from(value: chrono::DateTime<chrono::Utc>) -> Self {
        Self::DateTimeUtc(value.timestamp())
    }
}

impl From<serde_json::Value> for QueryValue {
    fn from(value: serde_json::Value) -> Self {
        Self::Json(value.to_string())
    }
}

/// A single filter condition for database queries
#[derive(Debug, Clone)]
pub enum Filter {
    Eq { column: String, value: QueryValue },
    NotEq { column: String, value: QueryValue },
    Gt { column: String, value: QueryValue },
    Gte { column: String, value: QueryValue },
    Lt { column: String, value: QueryValue },
    Lte { column: String, value: QueryValue },
    In { column: String, values: Vec<QueryValue> },
    Like { column: String, value: String },
    IsNull { column: String },
    IsNotNull { column: String },
}

/// A group of filters combined with AND or OR logic.
#[derive(Debug, Clone)]
pub enum FilterGroup {
    /// Filters combined with AND (all must match)
    And(Vec<Filter>),
    /// Filters combined with OR (any must match)
    Or(Vec<Filter>),
}

impl FilterGroup {
    /// Create an AND group of filters (all must match)
    pub fn and(filters: Vec<Filter>) -> Self {
        FilterGroup::And(filters)
    }

    /// Create an OR group of filters (any must match)
    pub fn or(filters: Vec<Filter>) -> Self {
        FilterGroup::Or(filters)
    }
}

impl Filter {
    /// The column this filter names.
    pub(crate) fn column(&self) -> &str {
        match self {
            Filter::Eq { column, .. }
            | Filter::NotEq { column, .. }
            | Filter::Gt { column, .. }
            | Filter::Gte { column, .. }
            | Filter::Lt { column, .. }
            | Filter::Lte { column, .. }
            | Filter::In { column, .. }
            | Filter::Like { column, .. }
            | Filter::IsNull { column }
            | Filter::IsNotNull { column } => column,
        }
    }
}

impl FilterGroup {
    /// The filters in this group, whichever way they are combined.
    pub(crate) fn filters(&self) -> &[Filter] {
        match self {
            FilterGroup::And(filters) | FilterGroup::Or(filters) => filters,
        }
    }
}

/// Nested filter support: allows composing AND/OR groups
#[derive(Debug, Clone)]
pub(crate) enum NestedFilter {
    Simple(Filter),
    Group(FilterGroup),
}

#[derive(Debug, Clone)]
pub(crate) enum QueryBuildError {
    InvalidIdentifier { kind: &'static str, value: String },
    EmptySelectFields,
}

impl QueryBuildError {
    pub(crate) fn into_orm_error(self) -> OrmError {
        match self {
            QueryBuildError::InvalidIdentifier { kind, value } => {
                OrmError::InvalidIdentifier { kind, value }
            }
            QueryBuildError::EmptySelectFields => {
                OrmError::InvalidPagination("select fields cannot be empty")
            }
        }
    }
}
