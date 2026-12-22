# Pooling, transactions, migrations, inspection, cache

## Connecting

```rust
use std::time::Duration;
use toxi_db::{DbPool, PoolOptions};

async fn connect() -> toxi_db::Result<DbPool> {
    DbPool::connect_with_options(
        "postgres://user:pw@localhost:5432/app",
        PoolOptions {
            max_connections: 20,
            min_connections: 2,
            connect_timeout: Duration::from_secs(30),
            idle_timeout: Some(Duration::from_secs(600)),
            ..PoolOptions::default()
        }
        .with_retries(3, Duration::from_secs(1)),
    )
    .await
}
```

The URL scheme picks the backend: `postgres://`, `postgresql://`,
`mysql://`, `sqlite://` or `sqlite:`. Anything else is
`sqlx::Error::Configuration`.

Defaults are 10 max connections, 0 min, a 30 second connect timeout, a 10
minute idle timeout and no retries. `with_retries(n, delay)` adds `n`
retries after the first attempt, sleeping `delay` between them; it applies
to the generic pool.

For a SQLite file URL, the parent directory is created and the file is
touched if it is not there, so a first run does not fail on a missing path.

### The connection budget

`max_connections` is the total this pool will ever open against the server.
A `DbPool` holds two sqlx pools, the generic one the ORM runs on and a
concrete one behind `postgres_pool()` and friends, and the budget is split
between them. A `max_connections` of 20 is 20 connections, not 40.

The one exception is a `max_connections` of 1, where each pool gets one,
because a pool of zero cannot connect. A URL containing `:memory:` is
forced to 1 regardless of what you configured.

`min_connections` is clamped to each pool's share, so it cannot sit above
the ceiling it now shares.

## Transactions

`with_transaction` commits on `Ok` and rolls back on `Err`:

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

The closure takes `&DbTransaction`, so clone it into the async block.

`begin_transaction` gives you the same handle to drive by hand, with
`commit` and `rollback` taking `self`. `DbTransaction` implements
`Database`, so anything written against `&impl Database`, every `Model`
method and every `ModelQuery` included, runs inside the transaction.

One thing it cannot do: `Database::begin_transaction` on a `DbTransaction`
returns an error directing you to the savepoint methods. Use those for
nesting.

### Savepoints

```rust
use toxi_db::{query, Database, DbPool};

async fn partial(db: &DbPool) -> toxi_db::Result<()> {
    let tx = db.begin_transaction().await?;
    tx.execute_sql(query("INSERT INTO audit (what) VALUES (?)").bind("start")).await?;

    tx.create_savepoint("risky").await?;
    match tx.execute_sql(query("INSERT INTO ledger (amount) VALUES (?)").bind(1_i64)).await {
        Ok(_) => tx.release_savepoint("risky").await?,
        Err(_) => tx.rollback_to_savepoint("risky").await?,
    }

    tx.commit().await
}
```

Savepoint names go into the statement, so they are checked against the
plain-identifier rule and a name that fails it is
`sqlx::Error::Configuration`.

`DbTransaction::begin_transaction` (the inherent one, not the trait method)
returns a `SavepointTransaction` with a generated name, `commit` to release
and `rollback` to undo. Rolling back needs to await and `Drop` cannot, so
close it explicitly. One that goes out of scope without either leaves the
savepoint held, and the parent transaction's own commit or rollback decides
its fate.

## Migrations

Migrations are `.sql` files in a directory, named
`<version>_<name>.sql`, with the forward and reverse halves separated by a
marker:

```sql
-- migrate:up
CREATE TABLE widgets (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL
);

-- migrate:down
DROP TABLE widgets;
```

A filename with no underscore in it is
`MigrationError::InvalidFilename`. Files are ordered by the whole
filename, which is why the timestamp goes first.

```rust
use toxi_db::{DbPool, MigrationManager};

async fn migrate(db: &DbPool) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let manager = MigrationManager::new("migrations");
    let applied = manager.apply_pending_migrations(db).await?;
    Ok(applied)
}
```

`Migration::new(name)` builds one with a `%Y%m%d%H%M%S` version prefix, and
`save(dir)` writes the file with the markers and a comment header.
`MigrationManager::create_migration(name)` does both.

Applied versions are tracked in a `_migrations` table, created on demand
with a backend-appropriate shape. `get_applied_migrations`,
`get_pending_migrations`, `apply_migration(version)`,
`rollback_migration(version)` and `rollback_migrations(steps)` are the rest
of the surface. A rollback of a migration with an empty down half is
refused rather than silently doing nothing.

Two things to know about how the SQL is run:

- Each half is split on `;` and the statements are executed one at a time.
  A semicolon inside a string literal, a `CREATE TRIGGER` body or a
  dollar-quoted PostgreSQL function body will be split in the middle. Keep
  those out of migration files, or put one such statement in a file of its
  own with no trailing semicolon.
- Each statement goes through `Database::execute`, so it is translated for
  the backend. That is what lets one file run on all three, with the
  exception noted in [dialect.md](dialect.md): DDL for an auto-numbered
  primary key has no portable spelling.
- Migrations are not wrapped in a transaction. A failure part-way through a
  file leaves the statements before it applied and the version unrecorded.
  Wrap the call in `with_transaction` yourself if your backend supports
  transactional DDL and you want that.

The `_checked` variants, `list_migrations_checked`,
`apply_pending_migrations_checked`, `from_file_checked` and so on, are the
same operations with a typed error instead of `std::io::Error` or
`Box<dyn Error>`.

## Schema inspection

`Database::inspector()` hands back a `DbInspector` for the live database.

```rust
use toxi_db::{Database, DbPool};

async fn describe(db: &DbPool) -> toxi_db::Result<()> {
    let inspector = db.inspector();

    for table in inspector.list_tables().await? {
        if let Some(schema) = inspector.get_table_schema(&table).await? {
            for column in schema.columns {
                println!("{}.{} {:?} nullable={}", table, column.name, column.ty, column.nullable);
            }
        }
    }
    Ok(())
}
```

`list_tables` excludes `_migrations`, and on SQLite also `sqlite_sequence`.
`get_table_schema` returns `None` for a table that is not there.

The table name is always bound, never interpolated. On SQLite that means
the table-valued `pragma_table_info(?)` rather than a `PRAGMA` statement,
which takes no binds. A name containing spaces or punctuation inspects
correctly for the same reason.

What you get back differs by backend, because the catalogues do:

| | SQLite | PostgreSQL and MySQL |
|---|---|---|
| Source | `pragma_table_info` | `information_schema.columns` |
| `primary_key` | set from the pragma | always `false` |
| `default` | always `None` | always `None` |

Column types are mapped onto `ColumnType` by substring, so they are a
coarse classification rather than the declared type: anything containing
`INT` on SQLite is `BigInt`, anything with `CHAR`, `CLOB` or `TEXT` is
`Text`, and an unrecognised type is `Text`.

## Query cache

`QueryCache` is opt-in, stores bytes, and is not wired into any query path.
You serialise on the way in and deserialise on the way out, and you decide
what the key is.

```rust
use std::time::Duration;
use toxi_db::QueryCache;

async fn cached(cache: &QueryCache) -> Vec<u8> {
    if let Some(bytes) = cache.get("active_users").await {
        return bytes;
    }
    let bytes = b"...".to_vec(); // run the query, serialise the rows
    cache
        .insert("active_users".to_string(), Duration::from_secs(60), bytes.clone())
        .await;
    bytes
}
```

Entries carry a TTL and an expired one is not served. Capacity defaults to
1000 entries, with LRU eviction once it is full. `remove`,
`invalidate_prefix` and `clear` drop entries. A hit takes one shared read
lock plus the write that records recency.

It is per process and in memory. For a cache shared across processes, use
`toxi-cache`.
