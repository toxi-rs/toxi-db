//! # Toxi Database
//!
//! Write SQL once and run it on SQLite, PostgreSQL and MySQL, with a small
//! ORM on top. Built on `sqlx`.
//!
//! - Portable SQL: write SQLite-style SQL with `?` placeholders and it is
//!   rewritten for the backend you are connected to. See [`dialect`].
//! - An ORM: [`Model`] and its derive, [`ModelQuery`], relations, soft
//!   deletes, SQL file migrations.
//!
//! The ORM is optional. [`DbPool`] hands out the underlying `PgPool`,
//! `MySqlPool` or `SqlitePool`, so plain sqlx or any ORM built on sqlx can
//! share the connection. See `docs/bring-your-own-orm.md` in the
//! repository.
//!
//! ## Portable SQL
//!
//! ```rust
//! use toxi_db::{query, Database, DbPool};
//!
//! # async fn example() -> toxi_db::Result<()> {
//! let db = DbPool::connect("sqlite::memory:").await?;
//! db.execute("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
//!     .await?;
//!
//! // `?` here, `$1` on PostgreSQL.
//! db.execute_sql(query("INSERT INTO users (name) VALUES (?)").bind("Ada"))
//!     .await?;
//! let rows = db
//!     .fetch_all_sql(query("SELECT id FROM users WHERE name = ?").bind("Ada"))
//!     .await?;
//! assert_eq!(rows.len(), 1);
//! # Ok(())
//! # }
//! ```
//!
//! Use [`query`] with `execute_sql` / `fetch_all_sql` / `fetch_one_sql`.
//! Statements built with `sqlx::query()` are sent as written.
//!
//! ## The ORM
//!
//! ```rust
//! extern crate toxi_db as toxi;
//!
//! use toxi_db::{Database, DbPool, FromRow, Model, SortDirection};
//!
//! #[derive(Model, FromRow)]
//! #[model(table = "users")]
//! struct User {
//!     id: i64,
//!     name: String,
//! }
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let db = DbPool::connect("sqlite::memory:").await?;
//! db.execute("CREATE TABLE users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL)")
//!     .await?;
//!
//! let mut user = User { id: 0, name: "Ada".to_string() };
//! user.create(&db).await?;
//!
//! let found = User::query()
//!     .filter_eq("name", "Ada")
//!     .order_by("id", SortDirection::Asc)
//!     .fetch_all(&db)
//!     .await?;
//! assert_eq!(found.len(), 1);
//! # Ok(())
//! # }
//! ```
//!
//! When you use toxi-db without the `toxi` facade, add
//! `extern crate toxi_db as toxi;` once per crate. `toxi_db::FromRow`
//! reaches sqlx through toxi-db, so sqlx need not be in your `Cargo.toml`.
//! sqlx's own `FromRow` derive works too if you add sqlx yourself.
//!
//! ## Features
//!
//! `sqlx-full` turns on `sqlx/macros` and `sqlx/migrate`, which is what
//! `sqlx::query!`, `sqlx::query_as!` and `sqlx::migrate!` need when reached
//! through the [`sqlx`] re-export. It is off by default.
//!
//! ## Further reading
//!
//! In the repository: `docs/dialect.md`, `docs/models.md`,
//! `docs/queries.md`, `docs/bring-your-own-orm.md` and
//! `docs/operations.md`.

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
pub use migrations::{split_statements, Migration, MigrationManager};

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
mod engine;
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
/// `#[derive(FromRow)]` that needs no sqlx dependency in your crate.
pub use toxi_macros::FromRow;
/// Re-export of the `regex` crate for pattern matching
pub use regex;

#[cfg(test)]
mod model_tests;

// The README and the pages under docs/ are compiled as doctests, so an
// example that stops matching the code fails the build instead of sitting
// there misleading someone.
#[cfg(doctest)]
mod prose {
    #[doc = include_str!("../README.md")]
    pub struct Readme;

    #[doc = include_str!("../docs/dialect.md")]
    pub struct Dialect;

    #[doc = include_str!("../docs/models.md")]
    pub struct Models;

    #[doc = include_str!("../docs/queries.md")]
    pub struct Queries;

    #[doc = include_str!("../docs/operations.md")]
    pub struct Operations;

    #[doc = include_str!("../docs/bring-your-own-orm.md")]
    pub struct BringYourOwnOrm;
}
