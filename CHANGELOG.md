# Changelog: `toxi-db`

Per-crate history extracted from the monolith changelog
([toxi-rs/toxi-db](https://github.com/toxi-rs/toxi-db/blob/main/CHANGELOG.md)),
which remains the full documentation hub.

## Unreleased

### Fixed

- `TableSchema::to_create_sql`, and so `toxi make-migrations`, writes an integer primary key on SQLite as `INTEGER PRIMARY KEY AUTOINCREMENT`, the only spelling SQLite accepts with `AUTOINCREMENT`.
- Migrations split into statements by reading the SQL, so a `;` inside a string, a comment, a PostgreSQL `$$` function body or a trigger's `BEGIN ... END` body no longer cuts the statement short.

### Added

- `split_statements`, the splitter migrations use, for running a SQL file yourself.
- `toxi_db::FromRow`, a derive for models that needs no sqlx dependency in your crate: `#[derive(Model, FromRow)]` with `use toxi_db::{FromRow, Model}`. Needs toxi-macros 4.0.1.

## 4.0.0 - 2026-12-18

Portable SQL on SQLite, PostgreSQL and MySQL with a lighter sqlx build by default, and a pool you can hand to any ORM built on sqlx.

### Changed

- **Breaking:** `QueryBuilder::build()` returns `Result<String, OrmError>`. A bad identifier is `OrmError::InvalidIdentifier { kind, value }`; an empty select list is `OrmError::Validation`. Add `?` after `.build()`.
- **Breaking:** the default `Model::restore` returns an error. The derive still provides a working one for models with `deleted_at`.
- **Breaking:** sqlx is built without `macros` and `migrate`. Turn on `sqlx-full` for `sqlx::query!`, `query_as!` and `migrate!` through `toxi_db::sqlx`.
- `max_connections` is the total for a `DbPool`, shared by its two internal pools. 3.x opened twice the configured number; if you relied on that, double the setting.
- `filter_in(col, [])` matches nothing on every backend.
- `Pagination::from_page` caps `per_page` at 1000 and errors when the offset would overflow.
- The minimum supported Rust version is now 1.89.

### Added

- The bring-your-own page's SeaORM and Diesel examples are compiled, and it covers migrations without toxi-db.
- `DbPool::connect_lazy` and `connect_lazy_with_options`: a pool that opens no connection until the first query, so a function that starts per request does not wait for the database before answering a page that never uses it.
- `PoolOptions::test_before_acquire`, on by default. Turning it off saves a round trip to the database on every query.
- `sqlx-full` feature.
- Docs pages: models, queries, dialect, operations, and bring your own ORM.

### Fixed

- `HasOne` eager loading returns the matched child for each parent.
- An invalid column inside `or()` fails the query instead of being skipped.
- Backtick identifiers are requoted safely for PostgreSQL.
- The schema inspector works on MySQL; it sent PostgreSQL syntax before.

### Security

- Table and column names in `QueryBuilder`, `where_group`, the `Model` methods and relation loaders must be plain identifiers.
- `QueryBuilder` escapes values for the chosen dialect, including MySQL backslashes, wherever `.dialect()` appears in the chain.
- The SQLite inspector binds the table name.

## 3.2.1 - 2026-12-17

### Changed

- Crate description, so it says what the crate is rather than how it
  compares.

## 3.2.0 - 2026-12-16

- Split into modules; no file is over 500 lines.

## 3.1.1 - 2026-09-28

- **toxi-db** (`3.1.1`): `QueryCache::get` serves hits under a single
  shared read plus the recency write instead of three acquisitions
  with a re-read.
