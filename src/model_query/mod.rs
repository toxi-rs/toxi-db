//! The typed, per-model query builder.

mod build;
mod exec;

use crate::filter::{NestedFilter, QueryBuildError};
use crate::util::is_valid_identifier;
use crate::{Filter, FilterGroup, Model, Pagination, QueryValue, SortDirection};

/// A typed query builder for a specific model type
#[derive(Debug, Clone)]
pub struct ModelQuery<M: Model> {
    pub(crate) select_fields: Vec<String>,
    pub(crate) filters: Vec<NestedFilter>,
    pub(crate) order_by: Vec<(String, SortDirection)>,
    pub(crate) limit: Option<usize>,
    pub(crate) offset: Option<usize>,
    pub(crate) include_soft_deleted: bool,
    pub(crate) build_error: Option<QueryBuildError>,
    pub(crate) _phantom: std::marker::PhantomData<M>,
}

impl<M: Model> Default for ModelQuery<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M: Model> ModelQuery<M> {
    /// Create a new empty query selecting all columns (`*`)
    pub fn new() -> Self {
        Self {
            select_fields: vec!["*".to_string()],
            filters: Vec::new(),
            order_by: Vec::new(),
            limit: None,
            offset: None,
            include_soft_deleted: false,
            build_error: None,
            _phantom: std::marker::PhantomData,
        }
    }

    /// Restrict the selected columns to the given list; validated against SQL injection
    pub fn select(mut self, fields: &[&str]) -> Self {
        if fields.is_empty() {
            self.build_error = Some(QueryBuildError::EmptySelectFields);
            return self;
        }

        let mut projected = Vec::with_capacity(fields.len());
        for field in fields {
            if !is_valid_identifier(field) {
                self.build_error = Some(QueryBuildError::InvalidIdentifier {
                    kind: "column",
                    value: (*field).to_string(),
                });
                return self;
            }
            projected.push((*field).to_string());
        }

        self.select_fields = projected;
        self
    }

    /// Add an equality filter: `column = value`
    pub fn filter_eq(mut self, column: &str, value: impl Into<QueryValue>) -> Self {
        if !is_valid_identifier(column) {
            self.build_error = Some(QueryBuildError::InvalidIdentifier {
                kind: "column",
                value: column.to_string(),
            });
            return self;
        }

        self.filters.push(NestedFilter::Simple(Filter::Eq {
            column: column.to_string(),
            value: value.into(),
        }));
        self
    }

    /// Add a LIKE filter: `column LIKE value`
    pub fn filter_like(mut self, column: &str, value: impl Into<String>) -> Self {
        if !is_valid_identifier(column) {
            self.build_error = Some(QueryBuildError::InvalidIdentifier {
                kind: "column",
                value: column.to_string(),
            });
            return self;
        }

        self.filters.push(NestedFilter::Simple(Filter::Like {
            column: column.to_string(),
            value: value.into(),
        }));
        self
    }

    /// Add an IS NULL filter
    pub fn filter_is_null(mut self, column: &str) -> Self {
        if !is_valid_identifier(column) {
            self.build_error = Some(QueryBuildError::InvalidIdentifier {
                kind: "column",
                value: column.to_string(),
            });
            return self;
        }

        self.filters.push(NestedFilter::Simple(Filter::IsNull {
            column: column.to_string(),
        }));
        self
    }

    /// Add a not-equal filter: `column != value`
    pub fn filter_not_eq(mut self, column: &str, value: impl Into<QueryValue>) -> Self {
        if !is_valid_identifier(column) {
            self.build_error = Some(QueryBuildError::InvalidIdentifier {
                kind: "column",
                value: column.to_string(),
            });
            return self;
        }
        self.filters.push(NestedFilter::Simple(Filter::NotEq {
            column: column.to_string(),
            value: value.into(),
        }));
        self
    }

    /// Add a greater-than filter: `column > value`
    pub fn filter_gt(mut self, column: &str, value: impl Into<QueryValue>) -> Self {
        if !is_valid_identifier(column) {
            self.build_error = Some(QueryBuildError::InvalidIdentifier {
                kind: "column",
                value: column.to_string(),
            });
            return self;
        }
        self.filters.push(NestedFilter::Simple(Filter::Gt {
            column: column.to_string(),
            value: value.into(),
        }));
        self
    }

    /// Add a greater-than-or-equal filter: `column >= value`
    pub fn filter_gte(mut self, column: &str, value: impl Into<QueryValue>) -> Self {
        if !is_valid_identifier(column) {
            self.build_error = Some(QueryBuildError::InvalidIdentifier {
                kind: "column",
                value: column.to_string(),
            });
            return self;
        }
        self.filters.push(NestedFilter::Simple(Filter::Gte {
            column: column.to_string(),
            value: value.into(),
        }));
        self
    }

    /// Add a less-than filter: `column < value`
    pub fn filter_lt(mut self, column: &str, value: impl Into<QueryValue>) -> Self {
        if !is_valid_identifier(column) {
            self.build_error = Some(QueryBuildError::InvalidIdentifier {
                kind: "column",
                value: column.to_string(),
            });
            return self;
        }
        self.filters.push(NestedFilter::Simple(Filter::Lt {
            column: column.to_string(),
            value: value.into(),
        }));
        self
    }

    /// Add a less-than-or-equal filter: `column <= value`
    pub fn filter_lte(mut self, column: &str, value: impl Into<QueryValue>) -> Self {
        if !is_valid_identifier(column) {
            self.build_error = Some(QueryBuildError::InvalidIdentifier {
                kind: "column",
                value: column.to_string(),
            });
            return self;
        }
        self.filters.push(NestedFilter::Simple(Filter::Lte {
            column: column.to_string(),
            value: value.into(),
        }));
        self
    }

    /// Add an IN filter: `column IN (values...)`
    pub fn filter_in(mut self, column: &str, values: Vec<impl Into<QueryValue>>) -> Self {
        if !is_valid_identifier(column) {
            self.build_error = Some(QueryBuildError::InvalidIdentifier {
                kind: "column",
                value: column.to_string(),
            });
            return self;
        }
        self.filters.push(NestedFilter::Simple(Filter::In {
            column: column.to_string(),
            values: values.into_iter().map(|v| v.into()).collect(),
        }));
        self
    }

    /// Add an IS NOT NULL filter
    pub fn filter_is_not_null(mut self, column: &str) -> Self {
        if !is_valid_identifier(column) {
            self.build_error = Some(QueryBuildError::InvalidIdentifier {
                kind: "column",
                value: column.to_string(),
            });
            return self;
        }

        self.filters.push(NestedFilter::Simple(Filter::IsNotNull {
            column: column.to_string(),
        }));
        self
    }

    /// Add an OR group of filters. All filters in the group are combined with OR,
    /// and the group is ANDed with other filters.
    ///
    /// A column the closure rejects is carried out to the outer query, so a
    /// bad column fails the query rather than quietly dropping out of the
    /// group and returning rows filtered by less than was asked for.
    ///
    /// ```rust
    /// extern crate toxi_db as toxi;
    /// use sqlx::FromRow;
    /// use toxi_db::{DbPool, Model};
    ///
    /// #[derive(Model, FromRow)]
    /// #[model(table = "users")]
    /// struct User {
    ///     id: i64,
    ///     status: String,
    ///     name: String,
    ///     email: String,
    /// }
    ///
    /// # async fn example(db: &DbPool) -> toxi_db::OrmResult<()> {
    /// // WHERE status = ? AND (name LIKE ? OR email LIKE ?)
    /// let found = User::query()
    ///     .filter_eq("status", "active")
    ///     .or(|q| q.filter_like("name", "%John%").filter_like("email", "%@example.com"))
    ///     .fetch_all(db)
    ///     .await?;
    /// # let _ = found;
    /// # Ok(())
    /// # }
    /// ```
    pub fn or<F>(mut self, build_fn: F) -> Self
    where
        F: FnOnce(ModelQuery<M>) -> ModelQuery<M>,
    {
        // Build a temporary query to collect the OR filters
        let temp_query = ModelQuery::<M>::new();
        let built_query = build_fn(temp_query);

        // A column the closure rejected would otherwise just drop out of the
        // group, leaving a query that filters less than it was asked to.
        if let Some(err) = built_query.build_error {
            if self.build_error.is_none() {
                self.build_error = Some(err);
            }
            return self;
        }

        // Convert the built query's filters into an OR group
        if !built_query.filters.is_empty() {
            let mut or_filters: Vec<Filter> = Vec::new();
            for nf in built_query.filters {
                match nf {
                    NestedFilter::Simple(f) => or_filters.push(f),
                    NestedFilter::Group(FilterGroup::Or(filters)) => {
                        // Flatten nested OR groups
                        or_filters.extend(filters);
                    }
                    NestedFilter::Group(FilterGroup::And(filters)) => {
                        // If it's an AND group inside OR, add all filters
                        or_filters.extend(filters);
                    }
                }
            }

            if !or_filters.is_empty() {
                self.filters
                    .push(NestedFilter::Group(FilterGroup::Or(or_filters)));
            }
        }

        self
    }

    /// Add a custom filter group (AND or OR).
    /// Useful for building filter groups programmatically.
    pub fn where_group(mut self, group: FilterGroup) -> Self {
        // Every other filter method checks its column. A group arrives with
        // its columns already chosen, so they are checked here instead of
        // going into the statement unexamined.
        if let Some(bad) = group
            .filters()
            .iter()
            .map(Filter::column)
            .find(|c| !is_valid_identifier(c))
        {
            self.build_error = Some(QueryBuildError::InvalidIdentifier {
                kind: "column",
                value: bad.to_string(),
            });
            return self;
        }
        self.filters.push(NestedFilter::Group(group));
        self
    }

    /// Add an ORDER BY clause for the given column and direction
    pub fn order_by(mut self, column: &str, direction: SortDirection) -> Self {
        if !is_valid_identifier(column) {
            self.build_error = Some(QueryBuildError::InvalidIdentifier {
                kind: "column",
                value: column.to_string(),
            });
            return self;
        }
        self.order_by.push((column.to_string(), direction));
        self
    }

    /// Set a maximum number of rows to return
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Skip the first `offset` rows in the result set
    pub fn offset(mut self, offset: usize) -> Self {
        self.offset = Some(offset);
        self
    }

    /// Apply pagination parameters (limit + offset)
    pub fn paginate(mut self, pagination: Pagination) -> Self {
        self.limit = Some(pagination.limit);
        self.offset = Some(pagination.offset);
        self
    }

    /// Include soft-deleted records in the query results
    pub fn with_deleted(mut self) -> Self {
        self.include_soft_deleted = true;
        self
    }
}
