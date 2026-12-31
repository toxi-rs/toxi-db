# toxi-db

The database layer for Toxi. Write SQL once with `?` placeholders and run it
on SQLite, PostgreSQL or MySQL. A small ORM sits on top: `#[derive(Model)]`,
a query builder, relations and SQL file migrations. Built on sqlx.

## Install

```toml
[dependencies]
toxi-db = "4"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Through the `toxi` facade it is the `database` feature, on by default.

## Quick start

```rust,no_run
extern crate toxi_db as toxi;

use toxi_db::{FromRow, Database, DbPool, Model};

#[derive(Model, FromRow)]
#[model(table = "users")]
struct User {
    id: i64,
    name: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db = DbPool::connect("sqlite://app.db").await?;
    db.execute("CREATE TABLE IF NOT EXISTS users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL)")
        .await?;

    let mut ada = User { id: 0, name: "Ada".to_string() };
    ada.create(&db).await?;

    for user in User::all(&db).await? {
        println!("{} {}", user.id, user.name);
    }
    Ok(())
}
```

The `extern crate toxi_db as toxi;` line is only needed when you use toxi-db
without the facade. `toxi_db::FromRow` reads rows through toxi-db's
own sqlx, so you do not add sqlx yourself. sqlx's `FromRow` derive works
too if you do.

## Run portable SQL

Write SQLite-style SQL with `?` placeholders. toxi-db rewrites it for the
backend you are connected to, so on PostgreSQL the query below goes out with
`$1`.

```rust
use toxi_db::{query, Database, DbPool};

async fn admins(db: &DbPool) -> toxi_db::Result<usize> {
    let rows = db
        .fetch_all_sql(query("SELECT id FROM users WHERE role = ?").bind("admin"))
        .await?;
    Ok(rows.len())
}
```

Use `query()` with `execute_sql`, `fetch_all_sql` and `fetch_one_sql`.
Statements built with `sqlx::query()` are not translated. See
[docs/dialect.md](https://github.com/toxi-rs/toxi-db/blob/main/docs/dialect.md) for what gets rewritten.

## Filter, sort and paginate

```rust
extern crate toxi_db as toxi;
use toxi_db::{FromRow, DbPool, Model, Pagination, SortDirection};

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

Values are bound, and column names must be plain identifiers, so a sort
column taken from a query string is safe to pass in. `fetch_paginated`
returns the page and the total match count.

## Use a transaction

```rust
use toxi_db::{query, Database, DbPool};

async fn transfer(db: &DbPool) -> toxi_db::Result<u64> {
    db.with_transaction(|tx| {
        let tx = tx.clone();
        async move {
            tx.execute_sql(query("UPDATE accounts SET cents = cents - ? WHERE id = ?").bind(100_i64).bind(1_i64))
                .await?;
            tx.execute_sql(query("UPDATE accounts SET cents = cents + ? WHERE id = ?").bind(100_i64).bind(2_i64))
                .await
        }
    })
    .await
}
```

It commits on `Ok` and rolls back on `Err`.

## Run migrations

Put `<version>_<name>.sql` files in a folder, with `-- migrate:up` and
`-- migrate:down` sections, then:

```rust
use toxi_db::{DbPool, MigrationManager};

async fn migrate(db: &DbPool) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    Ok(MigrationManager::new("migrations").apply_pending_migrations(db).await?)
}
```

## Use raw sqlx or another ORM

`DbPool` gives you the underlying sqlx pool, so plain sqlx, SeaORM or
anything else built on sqlx can share it.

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

Your sqlx must be a 0.8 release so both sides share one sqlx. See
[docs/bring-your-own-orm.md](https://github.com/toxi-rs/toxi-db/blob/main/docs/bring-your-own-orm.md).

## Good to know

- `create` does not read the generated id back into the struct. Read the
  row again if you need it.
- `save` writes every column. There is no change tracking or lazy loading.
- Auto-increment primary key DDL differs per backend and is not translated.

## Feature flags

| Flag | Default | What it adds |
| --- | --- | --- |
| `postgres` | on | the PostgreSQL driver |
| `mysql` | on | the MySQL driver |
| `sqlite` | on | the SQLite driver (builds the bundled SQLite C library) |
| `sqlx-full` | off | `sqlx::query!`, `sqlx::query_as!` and `sqlx::migrate!` through the `toxi_db::sqlx` re-export |

To build only the driver you use:

```toml
toxi-db = { version = "4", default-features = false, features = ["postgres"] }
```

A URL for a backend that was left out is a `sqlx::Error::Configuration`
saying which feature to turn on, and the accessor for its pool
(`sqlite_pool()` and so on) is not there.

## Docs

| Page | Covers |
| --- | --- |
| [docs/models.md](https://github.com/toxi-rs/toxi-db/blob/main/docs/models.md) | defining models, CRUD, validation, soft deletes, relations |
| [docs/queries.md](https://github.com/toxi-rs/toxi-db/blob/main/docs/queries.md) | filters, OR groups, `QueryBuilder`, pagination |
| [docs/dialect.md](https://github.com/toxi-rs/toxi-db/blob/main/docs/dialect.md) | what is rewritten for each backend |
| [docs/operations.md](https://github.com/toxi-rs/toxi-db/blob/main/docs/operations.md) | pools, transactions, savepoints, migrations, inspection, cache |
| [docs/bring-your-own-orm.md](https://github.com/toxi-rs/toxi-db/blob/main/docs/bring-your-own-orm.md) | raw sqlx, SeaORM, or no ORM at all |

[Docs](https://rust-toxi.dev/docs/toxi-db) ·
[Repo](https://github.com/toxi-rs/toxi-db) ·
[Changelog](https://github.com/toxi-rs/toxi-db/blob/main/CHANGELOG.md)
