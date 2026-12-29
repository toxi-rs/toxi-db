# Bring your own ORM

`toxi-db` has two layers: a portable SQL layer with connection pooling, and
a small ORM on top. You can use the first without the second, or neither,
and the rest of Toxi keeps working.

There are three levels. Pick the one that fits.

## Level 1: keep the pool, write your own SQL

`DbPool` opens a concrete `PgPool`, `MySqlPool` or `SqlitePool` alongside the
generic one and hands it out. Whatever you do with it, you are talking to
the same server over the same configuration.

```rust
use sqlx::FromRow;
use toxi_db::DbPool;

#[derive(FromRow, Debug)]
struct Widget {
    id: i64,
    name: String,
}

async fn widgets(db: &DbPool) -> Result<Vec<Widget>, sqlx::Error> {
    let pool = db.postgres_pool().expect("a postgres url");
    sqlx::query_as::<_, Widget>("SELECT id, name FROM widgets WHERE name = $1")
        .bind("by-hand")
        .fetch_all(pool)
        .await
}
```

The accessor for the backend you are not connected to returns `None`:

| Accessor | Returns |
|---|---|
| `postgres_pool()` | `Option<&PgPool>` |
| `mysql_pool()` | `Option<&MySqlPool>` |
| `sqlite_pool()` | `Option<&SqlitePool>` |
| `pool()`, `inner()`, `as_sqlx_pool()` | `&AnyPool`, the generic one |

On the concrete pool you write that backend's own SQL, with that backend's
own placeholders: `$1` on PostgreSQL, `?` on MySQL and SQLite. Nothing is
translated, so vendor features like arrays, `RETURNING`, window functions
and `ON CONFLICT ... DO UPDATE` work as usual.

`DbPool` also carries three PostgreSQL-only conveniences, `fetch_all_as`,
`fetch_optional_as` and `fetch_one_as`. They take a binder closure and run
`sqlx::query_as` on the PostgreSQL pool, and they return
`sqlx::Error::Configuration` when the pool is not PostgreSQL. On MySQL or
SQLite, go through `mysql_pool()` or `sqlite_pool()` and call sqlx yourself.

## Level 2: keep the pool, bring a real ORM

Anything that is built on an `sqlx` pool can be handed the one `toxi-db`
already opened. SeaORM, for example, adopts a pool rather than opening its
own:

```rust,no_run
use sea_orm::{ConnectionTrait, DatabaseBackend, SqlxPostgresConnector, Statement};
use toxi_db::DbPool;

async fn through_sea_orm(db: &DbPool) -> Result<usize, Box<dyn std::error::Error>> {
    let pg = db.postgres_pool().expect("a postgres url").clone();
    let sea = SqlxPostgresConnector::from_sqlx_postgres_pool(pg);

    let rows = sea
        .query_all(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT name FROM widgets",
        ))
        .await?;
    Ok(rows.len())
}
```

Rows written through `toxi-db` are visible to it immediately, and the
reverse, because it is one pool against one database. The same shape works
for `SqlxMySqlConnector` and `SqlxSqliteConnector`.

SeaORM 1.1 is built on sqlx 0.8, which is what makes this work. SeaORM 2
moves to sqlx 0.9 and cannot share the pool.

### The sqlx version has to line up

Your `sqlx` and toxi-db's must resolve to one semver-compatible version,
currently `0.8`. Cargo unifies them automatically when they do. When they do
not, you get two copies of sqlx and an error like "expected
`sqlx::Pool<Postgres>`, found `sqlx::Pool<Postgres>`".

Two ways to line them up:

```toml
# Depend on sqlx yourself, semver-compatible with toxi-db's.
sqlx = { version = "0.8", features = ["postgres", "runtime-tokio"] }
```

or reach it through the re-export and pin nothing:

```rust
use toxi_db::sqlx;
```

`toxi_db::sqlx` is the exact sqlx the crate builds against, so it always
lines up. It comes with toxi-db's feature selection:
`postgres`, `mysql`, `sqlite`, `any`, `derive`, `chrono`, `uuid`, `json`,
`runtime-tokio` and `tls-rustls-ring-native-roots`. In particular
`sqlx::query!`, `sqlx::query_as!` and `sqlx::migrate!` are not in it unless
you turn on toxi-db's `sqlx-full` feature:

```toml
toxi-db = { version = "4", features = ["sqlx-full"] }
```

Or declare sqlx yourself with the features you want; cargo merges them.

## Level 3: no toxi-db at all

Through the facade, the ORM is one feature and it is severable:

```toml
# Routing, extractors, middleware, auth. No ORM, no sqlx from us.
toxi = { version = "4", default-features = false, features = ["auth"] }

# Your stack, chosen by you.
diesel = { version = "2", features = ["postgres"] }
```

The facade's `database` feature pulls in `toxi-db`. Without it there is no
`Model`, no `DbPool`, and no sqlx from Toxi. toxi-auth's role guards and
API key middleware still work: they read through its `RoleStore` and
`ApiKeyStore` traits, which you implement over your own tables.

Nothing in the HTTP layer requires a database. Hold your own connection
pool in application state and extract it the way you would anything else.
With Diesel, that is an r2d2 pool, and queries go to the blocking pool:

```rust,no_run
use diesel::prelude::*;
use diesel::r2d2::{ConnectionManager, Pool};

diesel::table! {
    widgets (id) {
        id -> BigInt,
        name -> Text,
    }
}

type DieselPool = Pool<ConnectionManager<SqliteConnection>>;

async fn count(pool: DieselPool) -> Result<i64, Box<dyn std::error::Error + Send + Sync>> {
    let n = tokio::task::spawn_blocking(move || -> Result<i64, Box<dyn std::error::Error + Send + Sync>> {
        let mut conn = pool.get()?;
        Ok(widgets::table.count().get_result(&mut conn)?)
    })
    .await??;
    Ok(n)
}
```

The facade's guide, `docs/guides/bring-your-own.md` in the toxi crate,
has the whole picture for Diesel, diesel-async, SeaORM and sqlx:
extractors, error mapping, transactions and sign-in.

### Migrations without toxi-db

`toxi migrate` runs your ORM's own tool. Set it in `toxi.toml`, or leave it
out and the CLI reads it from `Cargo.toml`:

```toml
[migrations]
tool = "diesel"   # "sea-orm", "sqlx", "refinery", or "toxi-db", the default
```

`run`, `revert`, `status` and `toxi generate migration` then go to
`diesel migration`, SeaORM's migration crate, `sqlx migrate` or
`refinery`, with `DATABASE_URL` set from `[database] url`. See the CLI's
`docs/bring-your-own-orm.md`.

## Mixing, and where the seams are

Three things to know before you use both in one process.

### A toxi-db transaction does not cover the concrete pool

`DbPool::begin_transaction` and `with_transaction` open a transaction on the
generic pool. A statement you run on `postgres_pool()` meanwhile is on a
different connection and is not inside it, so a rollback will not undo it.

Pick one per unit of work. Either stay on `DbTransaction`, which has
`execute_sql`, `fetch_all_sql` and `fetch_one_sql` and translates for you:

```rust
use toxi_db::{query, Database, DbPool};

async fn in_one_transaction(db: &DbPool) -> toxi_db::Result<()> {
    let tx = db.begin_transaction().await?;
    tx.execute_sql(query("INSERT INTO widgets (name) VALUES (?)").bind("a"))
        .await?;
    tx.execute_sql(query("INSERT INTO widgets (name) VALUES (?)").bind("b"))
        .await?;
    tx.commit().await
}
```

or start your own on the pool you are using, and keep the whole unit there:

```rust
use toxi_db::DbPool;

async fn my_own_transaction(db: &DbPool) -> Result<(), sqlx::Error> {
    let pool = db.postgres_pool().expect("a postgres url").clone();
    let mut tx = pool.begin().await?;
    sqlx::query("INSERT INTO widgets (name) VALUES ($1)")
        .bind("kept")
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}
```

### `sqlite::memory:` is two databases

An in-memory SQLite database belongs to the pool that opened it. A `DbPool`
holds two pools, so `sqlite_pool()` on a `sqlite::memory:` URL opens on an
empty database and will not see your tables. For SQLite, use
a file:

```rust
use toxi_db::DbPool;

async fn file_backed(dir: &std::path::Path) -> toxi_db::Result<DbPool> {
    let url = format!("sqlite://{}", dir.join("app.db").display());
    DbPool::connect(&url).await
}
```

PostgreSQL and MySQL have no such split: both pools reach the same server.

### The connection budget is shared

`PoolOptions::max_connections` is the total the `DbPool` will open against
the server, not a figure per pool. It is divided between the generic pool
and the concrete one, so a `max_connections` of 10 means 10 connections, not
20. The single exception is a `max_connections` of 1, where each pool gets
one, because a pool of zero cannot connect.

If you run a lot of your own queries on the backend pool, raise
`max_connections` to suit.

## Implementing `Database` yourself

`Database` is a public trait, so code written against `&impl Database` can
run on your own type. `DbTransaction` has no public constructor, so your
`begin_transaction` has to return an error.

```rust
use sqlx::any::AnyRow;
use toxi_db::async_trait;
use toxi_db::{Database, DatabaseType, DbInspector, DbTransaction, Result};

#[derive(Debug)]
struct Readonly;

#[async_trait]
impl Database for Readonly {
    fn db_type(&self) -> DatabaseType {
        DatabaseType::Postgres
    }
    async fn execute(&self, _sql: &str) -> Result<u64> {
        Ok(0)
    }
    async fn query(&self, _sql: &str) -> Result<Vec<AnyRow>> {
        Ok(Vec::new())
    }
    async fn query_one(&self, _sql: &str) -> Result<Option<AnyRow>> {
        Ok(None)
    }
    async fn ping(&self) -> Result<()> {
        Ok(())
    }
    async fn begin_transaction(&self) -> Result<DbTransaction> {
        Err(sqlx::Error::Configuration("no transactions here".into()))
    }
    async fn execute_query<'q>(
        &self,
        _q: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<u64> {
        Ok(0)
    }
    async fn fetch_all<'q>(
        &self,
        _q: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<Vec<AnyRow>> {
        Ok(Vec::new())
    }
    async fn fetch_one<'q>(
        &self,
        _q: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<Option<AnyRow>> {
        Ok(None)
    }
    fn inspector(&self) -> Box<dyn DbInspector> {
        unimplemented!("no schema inspection")
    }
}
```

`execute_sql`, `fetch_all_sql` and `fetch_one_sql` have default bodies that
translate and delegate to the three `sqlx::query`-taking methods, so you get
them for free; override them if you have a pool of your own to run them on,
the way `DbPool` and `DbTransaction` do.

## Using both on the same table

Nothing stops a table from being a `Model` in one place and a plain
`FromRow` struct in another. They are two views of the same rows.

```rust
extern crate toxi_db as toxi;

use sqlx::FromRow;
use toxi_db::{query, Database, DbPool, Model};

#[derive(Model, FromRow)]
#[model(table = "widgets")]
struct Widget {
    id: i64,
    name: String,
}

/// The same row, read by code that has never heard of `Model`.
#[derive(FromRow, PartialEq, Debug)]
struct WidgetRow {
    id: i64,
    name: String,
}

async fn both(db: &DbPool) -> Result<(), Box<dyn std::error::Error>> {
    let mut w = Widget { id: 0, name: "from-the-orm".to_string() };
    w.create(db).await?;

    // Portable SQL sees it.
    let rows = db
        .fetch_all_sql(query("SELECT id, name FROM widgets WHERE name = ?").bind("from-the-orm"))
        .await?;
    assert_eq!(rows.len(), 1);

    // A row nothing in toxi-db wrote, read back through the model.
    db.execute_sql(query("INSERT INTO widgets (name) VALUES (?)").bind("by-hand"))
        .await?;
    let all = Widget::all(db).await?;
    assert_eq!(all.len(), 2);
    Ok(())
}
```
