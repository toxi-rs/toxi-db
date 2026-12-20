# toxi-db

Write SQLite-flavoured SQL once and run it on SQLite, PostgreSQL or MySQL.
On top of that sits a small ORM: `#[derive(Model)]`, a query builder,
relations and file migrations. Built on sqlx.

```toml
[dependencies]
toxi-db = "4"
```

Through the facade it is the `database` feature, which is on by default.

## One dialect, three backends

Write `?` placeholders and SQLite syntax. `toxi-db` rewrites each statement
for whatever the pool is connected to, so the same migrations, seeds and
queries run everywhere.

```rust
use toxi_db::{query, Database, DbPool};

let db = DbPool::connect("sqlite::memory:").await?;
let rows = db
    .fetch_all_sql(query("SELECT id FROM users WHERE role = ?").bind("admin"))
    .await?;
```

On PostgreSQL that goes out as `... WHERE role = $1`. The translation also
covers `DATETIME`, `BLOB`, `INSERT OR IGNORE`, `CAST(x AS CHAR)` and backtick
identifiers. Placeholders inside string literals and comments are left alone,
and `??` is an escaped question mark. For SQLite it is a no-op.

Use `query()` with `execute_sql` / `fetch_all_sql` / `fetch_one_sql`, not
`sqlx::query()` with `execute_query` / `fetch_all` / `fetch_one`:
`sqlx::query()` bakes the SQL into the query object before `toxi-db` can
rewrite it, so those statements reach PostgreSQL untranslated.

## The Model derive

The derive expands to `::toxi::db::*`, so the facade crate has to resolve. On
toxi-db alone, alias it. `FromRow` is a sqlx derive, so sqlx has to be a
direct dependency either way.

```toml
[dependencies]
toxi-db = "4"
sqlx = { version = "0.8", default-features = false, features = ["derive"] }
```

```rust
extern crate toxi_db as toxi;

use sqlx::FromRow;
use toxi_db::{Database, DbPool, Model};

#[derive(Model, FromRow)]
#[model(table = "users")]
struct User {
    id: i64,
    name: String,
    email: String,
}

let db = DbPool::connect("sqlite::memory:").await?;
let user = User::find(&db, 1).await?;
```

Through the `toxi` facade the `extern crate` line is not needed; the direct
sqlx dependency still is.

A model needs an `id` field or `#[model(primary_key = "...")]`. The derive
gives you `find`, `find_or_fail`, `find_many`, `all`, `all_paginated`,
`create`, `update`, `save`, `delete`, `query()` and the before/after hooks.

## Changed in 4.0.0

`QueryBuilder::build()` returns `Result<String, OrmError>`. Identifiers are
validated where they are given, so a sort column taken from a query string
is rejected rather than interpolated:

```rust
use toxi_db::{OrmError, QueryBuilder};

fn widgets_sql() -> std::result::Result<String, OrmError> {
    let qb = QueryBuilder::new("widgets");
    qb.select(&["id", "name"]).where_eq("id", "1").build()
}
```

`sqlx::query!`, `query_as!` and `migrate!` through `toxi_db::sqlx` are behind
the `sqlx-full` feature. Compile-time SQL checking is the most expensive part
of sqlx to build, and the framework itself does not use it. Nothing changes
for `query` and the `_sql` methods.

`filter_in(col, [])` now emits `1 = 0` instead of `IN ()`, the default
`Model::restore` returns an error instead of quietly succeeding, and
`Pagination::from_page` clamps `per_page` to 1000.

## What it does not do

It is not a schema-first ORM. There is no lazy loading, no identity map, no
change tracking and no unit of work: a `save` writes every column. Relations
are explicit loads, not transparent proxies. Migrations are SQL files you
write, run in order, with no autogeneration from the models apart from what
`toxi make-migrations` diffs for you in the CLI.

[Docs](https://rust-toxi.dev/docs/toxi-db) ·
[Repo](https://github.com/toxi-rs/toxi-db) ·
[Changelog](https://github.com/toxi-rs/toxi-db/blob/main/CHANGELOG.md)
