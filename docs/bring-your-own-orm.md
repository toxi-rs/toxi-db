# Bring your own ORM

`toxi-db` is two things stacked: a portable SQL layer with connection
pooling, and a small ORM on top of it. You can take the first without the
second, or neither, and the framework around it keeps working. This page is
the contract for that, and every claim on it is covered by a test in
`tests/bring_your_own.rs`.

There are three levels of opting out. Pick the shallowest one that gets you
what you want.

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
translated, which is the point. Vendor features that the portable dialect
cannot express, arrays, `RETURNING`, window functions, `ON CONFLICT ... DO
UPDATE`, all work here as themselves.

`DbPool` also carries three PostgreSQL-only conveniences, `fetch_all_as`,
`fetch_optional_as` and `fetch_one_as`. They take a binder closure and run
`sqlx::query_as` on the PostgreSQL pool, and they return
`sqlx::Error::Configuration` when the pool is not PostgreSQL. On MySQL or
SQLite, go through `mysql_pool()` or `sqlite_pool()` and call sqlx yourself.

## Level 2: keep the pool, bring a real ORM

Anything that is built on an `sqlx` pool can be handed the one `toxi-db`
already opened. SeaORM, for example, adopts a pool rather than opening its
own:

```rust,ignore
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

This example is marked `ignore` because `toxi-db` does not depend on SeaORM
and will not pull it into your build to prove a point. It was compiled and
run against the PostgreSQL the other examples here were tested on.

### The sqlx version has to line up

Your `sqlx` and toxi-db's must resolve to one semver-compatible version,
currently `0.8`. Cargo unifies them automatically when they do. When they do
not, you get two unrelated copies of sqlx in the graph, two unrelated
`PgPool` types, and an error about expected `sqlx::Pool<Postgres>` found
`sqlx::Pool<Postgres>` that is not as unhelpful as it looks: it is telling
you there are two of them.

Two ways out:

```toml
# Depend on sqlx yourself, semver-compatible with toxi-db's.
sqlx = { version = "0.8", features = ["postgres", "runtime-tokio"] }
```

or reach it through the re-export and pin nothing:

```rust
use toxi_db::sqlx;
```

`toxi_db::sqlx` is the exact sqlx the crate builds against, so it always
lines up. The cost is that you inherit toxi-db's feature selection:
`postgres`, `mysql`, `sqlite`, `any`, `derive`, `chrono`, `uuid`, `json`,
`runtime-tokio` and `tls-rustls-ring-native-roots`. In particular
`sqlx::query!`, `sqlx::query_as!` and `sqlx::migrate!` are not in it unless
you turn on toxi-db's `sqlx-full` feature, because `sqlx/macros` and
`sqlx/migrate` are the most expensive part of sqlx to compile and the
framework does not use them:

```toml
toxi-db = { version = "4", features = ["sqlx-full"] }
```

Declaring sqlx yourself with the features you want is the other way, and
cargo's feature unification means both of you get the union.

## Level 3: no toxi-db at all

Through the facade, the ORM is one feature and it is severable:

```toml
# Routing, extractors, middleware, auth. No ORM, no sqlx from us.
toxi = { version = "4", default-features = false, features = ["auth"] }

# Your stack, chosen by you.
diesel = { version = "2", features = ["postgres"] }
```

`default-features = false` is what actually drops the crates;
the facade's `database` feature is what pulls in `toxi-db` and
`toxi-macros`. Without it there is no `Model`, no `DbPool`, and no sqlx
coming from Toxi. `toxi-auth` notices too: its own `database` feature is
what compiles the parts that read a database, and the facade only turns
that on when `database` is on.

Nothing in the HTTP layer requires a database. Hold your own connection
pool in application state and extract it the way you would anything else.

## Mixing, and where the seams are

These are the three things worth knowing before you run both halves in one
process. Each is a test, not a caution.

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
empty database and will not see your tables. Point a SQLite escape hatch at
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

If you are running your own queries over the concrete pool at volume, that
half of the budget is what you are working with. Raise
`max_connections` accordingly rather than assuming the escape hatch has a
pool to itself.

## Implementing `Database` yourself

`Database` is a public trait and you can implement it for your own type, so
code written against `&impl Database` works with something that is not a
`DbPool`. One method constrains you: `begin_transaction` returns
`toxi_db::DbTransaction`, whose fields are crate-private and which has no
public constructor, so an outside implementation has to answer it with an
error.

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

## Running the tests behind this page

SQLite runs on its own. The other two need a server:

```text
TOXI_TEST_PG_URL=postgres://user:pw@localhost:5432/db \
TOXI_TEST_MYSQL_URL=mysql://user:pw@localhost:3306/db \
  cargo test --test bring_your_own
```

The PostgreSQL and MySQL cases print a skip line and pass when the variable
is not set.
