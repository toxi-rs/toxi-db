# toxi-db

Write SQLite-flavoured SQL once and run it on SQLite, PostgreSQL or MySQL.
On top of that sits a small ORM: `#[derive(Model)]`, a query builder,
relations and file migrations. Built on sqlx.

```toml
[dependencies]
toxi-db = "4"
sqlx = { version = "0.8", default-features = false, features = ["derive"] }
```

Through the facade it is the `database` feature, which is on by default.

The ORM is optional at every level. If you would rather use sqlx directly,
or SeaORM, or anything else that takes an `sqlx` pool, see
[docs/bring-your-own-orm.md](docs/bring-your-own-orm.md): that path is
supported, tested, and not a second-class one.

## The map

| You want to | Read |
|---|---|
| Know what gets rewritten for which backend | [docs/dialect.md](docs/dialect.md) |
| Define a model and do CRUD | [docs/models.md](docs/models.md) |
| Filter, sort, paginate, count | [docs/queries.md](docs/queries.md) |
| Use your own ORM or raw sqlx | [docs/bring-your-own-orm.md](docs/bring-your-own-orm.md) |
| Pool, transact, migrate, inspect | [docs/operations.md](docs/operations.md) |

## One dialect, three backends

Write `?` placeholders and SQLite syntax. `toxi-db` rewrites each statement
for whatever the pool is connected to, so the same migrations, seeds and
queries run everywhere.

```rust
use toxi_db::{query, Database, DbPool};

async fn admins(db: &DbPool) -> toxi_db::Result<usize> {
    let rows = db
        .fetch_all_sql(query("SELECT id FROM users WHERE role = ?").bind("admin"))
        .await?;
    Ok(rows.len())
}
```

On PostgreSQL that goes out as `... WHERE role = $1`. The translation also
covers `DATETIME`, `BLOB`, `INSERT OR IGNORE`, `CAST(x AS CHAR)` and backtick
identifiers. Placeholders inside string literals and comments are left alone,
and `??` is an escaped question mark. For SQLite it is a borrow and a no-op.

Use `query()` with `execute_sql` / `fetch_all_sql` / `fetch_one_sql`, not
`sqlx::query()` with `execute_query` / `fetch_all` / `fetch_one`:
`sqlx::query()` bakes the SQL into the query object before `toxi-db` can
rewrite it, so those statements reach PostgreSQL untranslated. The three
`sqlx::query`-taking methods are deprecated for that reason.

What is translated, and what is deliberately not, is in
[docs/dialect.md](docs/dialect.md). The short version of the exception:
DDL for an auto-numbered primary key is not portable, because the three
backends spell the column type itself differently.

## The Model derive

The derive expands to `::toxi::db::*`, so the facade crate has to resolve. On
toxi-db alone, alias it. `FromRow` is a sqlx derive, so sqlx has to be a
direct dependency either way.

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

async fn first(db: &DbPool) -> toxi_db::Result<Option<User>> {
    User::find(db, 1).await
}
```

Through the `toxi` facade the `extern crate` line is not needed; the direct
sqlx dependency still is.

A model needs an `id` field or `#[model(primary_key = "...")]`. You get
`find`, `find_or_fail`, `find_many`, `all`, `all_paginated`, `create`,
`update`, `save`, `save_checked`, `delete`, `force_delete`, `restore` and
`query()`. Every attribute the derive accepts, and what the generated code
assumes, is documented in
[toxi-macros](https://github.com/toxi-rs/toxi-macros) and summarised in
[docs/models.md](docs/models.md).

## Queries

`Model::query()` returns a `ModelQuery<M>`: filters bind their values, and
every column name is checked against a plain-identifier rule as it is given,
so a sort column taken from a query string is refused rather than
interpolated.

```rust
extern crate toxi_db as toxi;
use sqlx::FromRow;
use toxi_db::{DbPool, Model, Pagination, SortDirection};

#[derive(Model, FromRow)]
#[model(table = "users")]
struct User {
    id: i64,
    status: String,
    email: String,
}

async fn page_one(db: &DbPool) -> toxi_db::OrmResult<(Vec<User>, i64)> {
    User::query()
        .filter_eq("status", "active")
        .filter_like("email", "%@example.com")
        .order_by("id", SortDirection::Asc)
        .paginate(Pagination::from_page(1, 20)?)
        .fetch_paginated(db)
        .await
}
```

`QueryBuilder` is the untyped sibling, for building a statement string
without a model. Its `build()` returns `Result<String, OrmError>`: it refuses
an identifier that is not a plain name, and it refuses an empty select list.

```rust
use toxi_db::{OrmError, QueryBuilder};

fn widgets_sql() -> Result<String, OrmError> {
    QueryBuilder::new("widgets")
        .select(&["id", "name"])
        .where_eq("status", "active")
        .order_by("created_at", "desc")
        .build()
}
```

A rejected identifier comes back as `OrmError::InvalidIdentifier { kind,
value }`; an empty select list comes back as `OrmError::Validation`.
Values in `QueryBuilder` are escaped into the statement rather than bound,
so tell it the dialect with `.dialect(DatabaseType::MySql)` when the query
runs on MySQL. Details, and the full filter list, are in
[docs/queries.md](docs/queries.md).

## Pagination

`Pagination::from_page(page, per_page)` is 1-indexed. It clamps `per_page`
to `Pagination::MAX_PER_PAGE`, which is 1000, errors on a page of 0 and
errors rather than wrapping when `(page - 1) * per_page` would overflow.

```rust
use toxi_db::Pagination;

let p = Pagination::from_page(3, 5_000)?;
assert_eq!(p.limit, 1000);
assert_eq!(p.offset, 2000);
assert!(Pagination::from_page(0, 20).is_err());
# Ok::<(), toxi_db::OrmError>(())
```

## Bring your own ORM

This is a standing commitment, not an escape hatch of last resort. A
`DbPool` holds a concrete `PgPool`, `MySqlPool` or `SqlitePool` alongside the
generic one, and hands it out:

```rust
use sqlx::FromRow;
use toxi_db::DbPool;

#[derive(FromRow)]
struct Widget {
    id: i64,
    name: String,
}

async fn by_hand(db: &DbPool) -> Result<Vec<Widget>, sqlx::Error> {
    let pool = db.postgres_pool().expect("a postgres url");
    sqlx::query_as::<_, Widget>("SELECT id, name FROM widgets WHERE id > $1")
        .bind(0_i64)
        .fetch_all(pool)
        .await
}
```

Anything that takes an `sqlx` pool takes that one. SeaORM's
`SqlxPostgresConnector::from_sqlx_postgres_pool` is a one-liner over it, and
rows written through `toxi-db` are visible to it immediately, because it is
the same pool against the same server.

You can also leave toxi-db out of the build entirely: through the facade,
`default-features = false` without the `database` feature compiles no ORM at
all, and your own stack is the only one in the binary.

The parts worth knowing before you rely on it, each one covered by a test in
`tests/bring_your_own.rs`:

- A transaction opened through `toxi-db` runs on the generic pool. Work you
  do on the concrete pool is not inside it. Pick one or the other per unit of
  work.
- `sqlite::memory:` gives each pool its own private database, and a `DbPool`
  holds two, so the concrete pool opens on an empty one. Point a SQLite
  escape hatch at a file.
- Your `sqlx` must resolve to the same semver-compatible version as the one
  toxi-db builds against, currently `0.8`. Two incompatible copies of sqlx
  means two unrelated `PgPool` types and nothing lines up.

The full treatment, with worked examples for each level of opting out, is in
[docs/bring-your-own-orm.md](docs/bring-your-own-orm.md).

## Features

`toxi-db` has one feature, `sqlx-full`, and it is off:

```toml
toxi-db = { version = "4", features = ["sqlx-full"] }
```

It turns on `sqlx/macros` and `sqlx/migrate`, which is what
`sqlx::query!`, `sqlx::query_as!` and `sqlx::migrate!` need when you reach
them through the `toxi_db::sqlx` re-export. Compile-time SQL checking is the
most expensive part of sqlx to build and the framework does not use it, so
it is not paid for by default. Nothing about `query()` and the `_sql`
methods changes either way.

`toxi_db::sqlx` is a re-export of the same sqlx the crate builds against,
which is what makes the escape hatches type-check without you pinning the
version twice. The cost of reaching for it is that your code is now written
against toxi-db's choice of sqlx version and feature set: the re-export
carries `postgres`, `mysql`, `sqlite`, `any`, `derive`, `chrono`, `uuid`,
`json`, `runtime-tokio` and `tls-rustls-ring-native-roots`, and nothing else
unless you turn on `sqlx-full` or depend on sqlx yourself and let cargo
unify the features.

## What it does not do

It is not a schema-first ORM. There is no lazy loading, no identity map, no
change tracking and no unit of work: a `save` writes every column. Relations
are explicit loads, not transparent proxies. Migrations are SQL files you
write, run in order, with no autogeneration from the models apart from what
`toxi make-migrations` diffs for you in the CLI.

`create` does not read the generated key back, so a model inserted with
`id: 0` still has `id: 0` in memory afterwards. Read the row back if you
need it.

[Docs](https://rust-toxi.dev/docs/toxi-db) ·
[Repo](https://github.com/toxi-rs/toxi-db) ·
[Changelog](https://github.com/toxi-rs/toxi-db/blob/main/CHANGELOG.md)
