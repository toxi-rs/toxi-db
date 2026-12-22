# Changelog: `toxi-db`

Per-crate history extracted from the monolith changelog
([toxi-rs/toxi-db](https://github.com/toxi-rs/toxi-db/blob/main/CHANGELOG.md)),
which remains the full documentation hub.

## 4.0.0 - 2026-12-18

### Fixed

- `HasOne::eager_load` returned `None` for every parent, however many rows matched. Each parent was seeded into the map with `None` and the children were then placed with `or_insert`, which does nothing to an entry that is already there, so the seed was never replaced. Eager loading a one to one relation across a page of parents produced a map of the right shape with nothing in it, while the lazy accessor on the same relation worked, so the two disagreed. A matched child now reaches its parent, the first row wins where a one to one relation is handed several, and a parent with no child still appears in the map. `HasMany` was never affected.


- `DbPool::connect` opened the generic `AnyPool` and the concrete backend pool at `max_connections` each, so a pool configured for 10 opened 20 against the server and the real ceiling was double what the application set. On a server with its own connection limit that is hit at half the expected load. `max_connections` is now the total and the two pools share it. A `max_connections` of 1 is the one exception, giving each pool one, because a pool of zero cannot connect; this is documented on `connect_with_options`.

### Security

- `QueryBuilder` put the table, the select list and the columns given to `where_eq` and `order_by` into the statement unchecked, so a sort column taken from a query string was SQL injection. Identifiers are validated where they are given.
- `escape_sql_literal` only doubled the quote, so on MySQL a backslash escaped it, the next quote closed the string and the rest of the value ran as SQL. It takes the dialect now. `where_eq` also escaped as soon as the filter was added, reading whatever dialect was set at that moment, so `.where_eq(..).dialect(MySql)` escaped by the wrong rules and injected while `.dialect(MySql).where_eq(..)` was safe. It keeps the column and value raw and escapes in `build()`, where the dialect is final.
- `where_group` did not validate its columns, so a group built from request data went into the statement unexamined.
- The table name from `Model::table_name()` went straight into `format!` in the provided `Model` methods and in every relation loader, so a model whose table name was crafted or taken from input was SQL injection. `checked_table` refuses anything that is not a plain identifier.
- The SQLite inspector interpolated the table name into a `PRAGMA`, which takes no binds, so a crafted name could run any statement including `DROP TABLE`. It binds through `pragma_table_info`.

### Added

- `sqlx-full` feature, for `sqlx::query!`, `query_as!` and `migrate!`.

### Documentation

- `docs/bring-your-own-orm.md`, with `tests/bring_your_own.rs` behind it. Three behaviours at the boundary between the ORM and the escape hatches had no written statement anywhere, and each is now a test. A transaction from `DbPool::begin_transaction` runs on the generic pool, so work done on the pool from `postgres_pool()` and friends is outside it and survives a rollback. `sqlite::memory:` gives each pool its own database and a `DbPool` holds two, so a SQLite escape hatch opens on an empty one and sees none of your tables; a file URL does. An outside implementation of `Database` compiles, but `DbTransaction` has no public constructor, so `begin_transaction` has to answer with an error.
- `docs/dialect.md`, `docs/models.md`, `docs/queries.md` and `docs/operations.md`, with the README reduced to a map over them. Every example in all five, and in the module docs, compiles; the PostgreSQL and MySQL halves of the new test run against a live server.
- DDL for an auto-numbered primary key is the one statement the dialect layer does not carry across the three backends, since they differ on the column type rather than a keyword. Said so, with the three spellings, rather than leaving it to be discovered.
- Lifecycle hooks are called by the generated `create`, `update` and `delete`, and `#[derive(Model)]` writes the whole `Model` impl, so a derived model takes the default hook bodies and a second `impl Model` block to override one is a conflicting-implementation error. Documented with what to do instead.

### Changed

- **Breaking:** `QueryBuilder::build()` returns `Result<String, OrmError>`.
- **Breaking:** `QueryBuilder::build()` refuses an empty select list. `select(&[])` used to produce `SELECT  FROM users`.
- **Breaking:** the default `Model::restore` returns an error. It used to run SQL that matched nothing and return `Ok`. The derive overrides it.
- **Breaking:** sqlx is built without `macros` and `migrate`, so `sqlx::query!`, `query_as!` and `migrate!` through `toxi_db::sqlx` need `sqlx-full`.
- `filter_in(col, [])` emits `1 = 0`. It was `IN ()`: no match on SQLite, a syntax error on PostgreSQL and MySQL.
- `Pagination::from_page` clamps `per_page` to 1000 and errors on a page that overflows the offset.
- **Breaking:** `QueryBuilder::build()` reports a rejected identifier as `OrmError::InvalidIdentifier { kind, value }`, the variant the rest of the crate already used, rather than `OrmError::Validation(String)`. `Validation` is left for the empty select list, which is not an identifier problem.

### Fixed

- Requoting a backtick identifier for PostgreSQL panicked on an unterminated backtick, and did not double a quote inside the name.
- `or()` discarded its closure's build error, so a rejected column ran the query with fewer filters than it was given.

## 3.2.1 - 2026-12-17

### Changed

- Crate description. It claimed performance the public benchmarks do not
  support, or an ORM where the point is the SQL you write yourself.

## 3.2.0 - 2026-12-16

- Split into modules; no file is over 500 lines.

## 3.1.1 - 2026-09-28

- **toxi-db** (`3.1.1`): `QueryCache::get` serves hits under a single
  shared read plus the recency write instead of three acquisitions
  with a re-read. Adds `cache_get_hit` / `cache_get_miss` divan benches.
