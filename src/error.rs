//! Result aliases, the ORM error type, and pagination parameters.

use thiserror::Error;

/// A specialized `Result` type wrapping `sqlx::Error`
pub type Result<T> = std::result::Result<T, sqlx::Error>;
/// A specialized `Result` type wrapping [`OrmError`]
pub type OrmResult<T> = std::result::Result<T, OrmError>;

/// Errors that can occur during ORM operations
#[derive(Debug, Error)]
pub enum OrmError {
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error("validation failed: {0}")]
    Validation(String),
    #[error("model `{model}` with id `{id}` was not found")]
    NotFound { model: &'static str, id: String },
    #[error("invalid SQL identifier `{value}` for {kind}")]
    InvalidIdentifier { kind: &'static str, value: String },
    #[error("invalid pagination: {0}")]
    InvalidPagination(&'static str),
}

/// Pagination parameters for database queries
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pagination {
    pub limit: usize,
    pub offset: usize,
}

impl Pagination {
    /// Create a new `Pagination` with the given limit and offset
    pub fn new(limit: usize, offset: usize) -> OrmResult<Self> {
        if limit == 0 {
            return Err(OrmError::InvalidPagination("limit must be greater than 0"));
        }
        Ok(Self { limit, offset })
    }

    /// Create a `Pagination` from a 1-indexed page number and items per page
    pub fn from_page(page: usize, per_page: usize) -> OrmResult<Self> {
        if page == 0 {
            return Err(OrmError::InvalidPagination("page must be 1 or greater"));
        }
        if per_page == 0 {
            return Err(OrmError::InvalidPagination(
                "per_page must be greater than 0",
            ));
        }

        Ok(Self {
            limit: per_page,
            offset: (page - 1) * per_page,
        })
    }
}
