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

/// Pagination parameters for database queries.
///
/// ```rust
/// use toxi_db::Pagination;
///
/// // Pages are 1-indexed.
/// let p = Pagination::from_page(2, 20)?;
/// assert_eq!((p.limit, p.offset), (20, 20));
///
/// // per_page is clamped, and the offset is computed from the clamped value.
/// assert_eq!(Pagination::MAX_PER_PAGE, 1000);
/// let clamped = Pagination::from_page(3, 5_000)?;
/// assert_eq!((clamped.limit, clamped.offset), (1000, 2000));
///
/// // A page of 0, a per_page of 0, and an offset that would overflow are errors.
/// assert!(Pagination::from_page(0, 20).is_err());
/// assert!(Pagination::from_page(1, 0).is_err());
/// assert!(Pagination::from_page(usize::MAX, 1000).is_err());
/// # Ok::<(), toxi_db::OrmError>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pagination {
    pub limit: usize,
    pub offset: usize,
}

impl Pagination {
    /// Largest page size `from_page` will hand out; bigger requests are clamped.
    pub const MAX_PER_PAGE: usize = 1000;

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

        let per_page = per_page.min(Self::MAX_PER_PAGE);
        let offset = (page - 1)
            .checked_mul(per_page)
            .ok_or(OrmError::InvalidPagination("page is too large"))?;

        Ok(Self { limit: per_page, offset })
    }
}
