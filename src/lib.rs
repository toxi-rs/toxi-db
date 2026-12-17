//! # Toxi Database
//!
//! A custom ORM built on `sqlx` providing async database access with
//! relationships, migrations, soft deletes, eager loading, and query caching.
//!
//! ## Features
//!
//! - **Multi-database**: PostgreSQL, MySQL, and SQLite via `sqlx::Any`
//! - **`#[derive(Model)]`**: Auto-generate table mapping, CRUD, and query builders
//! - **Relationships**: `HasMany`, `HasOne`, `BelongsTo` with eager loading
//! - **Soft deletes**: Automatic `deleted_at` column management
//! - **Migrations**: Auto-diff migrations by comparing Rust structs to DB schema
//! - **Query builder**: Type-safe filtering, ordering, pagination
//! - **Transactions**: Savepoint-based nested transactions
//!
//! ## Quick Start
//!
//! ```rust,ignore
//! use toxi_db::{Model, DbPool, Database};
//!
//! #[derive(Model)]
//! struct User {
//!     id: i64,
//!     name: String,
//!     email: String,
//! }
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let db = DbPool::connect("sqlite::memory:").await?;
//! let user = User::create(&db, "Alice", "alice@example.com").await?;
//! let users = User::query().filter_eq("name", "Alice").fetch_all(&db).await?;
//! # Ok(())
//! # }
//! ```

#[cfg(test)]
extern crate self as toxi;

/// Re-export of the `sqlx` crate for database access
pub use sqlx;

/// Re-export module mirroring the crate root
pub mod db {
    pub use crate::*;
}

/// Database migration system
pub mod migrations;
pub use migrations::{Migration, MigrationManager};

/// Database relation types (HasMany, HasOne, BelongsTo)
pub mod relations;
pub use relations::{BelongsTo, HasMany, HasOne};

/// Database schema inspection types
pub mod schema;
pub use schema::{TableSchema, ColumnSchema, ColumnType};

/// SQL dialect translation (placeholders, type names, idioms).
pub mod dialect;

/// Optional query result caching
pub mod cache;
pub use cache::QueryCache;

mod database;
mod error;
mod filter;
mod inspector;
mod model;
mod model_query;
mod pool;
mod query_builder;
mod sql;
mod transaction;
mod util;

#[cfg(test)]
mod tests;

pub use database::{Database, DatabaseType};
pub use error::{OrmError, OrmResult, Pagination, Result};
pub use filter::{Filter, FilterGroup, QueryValue, SortDirection};
pub use inspector::DbInspector;
pub use model::Model;
pub use model_query::ModelQuery;
pub use pool::{DbPool, PoolOptions};
pub use query_builder::QueryBuilder;
pub use sql::{query, SqlQuery};
pub use transaction::{DbTransaction, SavepointTransaction};

pub(crate) use util::is_valid_identifier;

/// Re-export of the `async_trait` crate
pub use async_trait::async_trait;
/// Re-export of the `chrono` crate for date/time types
pub use chrono;
/// Re-export of the `once_cell` crate for lazy initialization
pub use once_cell;
/// Re-export of the `toxi_macros::Model` derive macro
pub use toxi_macros::Model;
/// Re-export of the `regex` crate for pattern matching
pub use regex;

#[cfg(test)]
mod model_tests;
