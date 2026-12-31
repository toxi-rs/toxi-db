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
retries after the first attempt, sleeping `delay` between them.

For a SQLite file URL, the parent directory is created and the file is
touched if it is not there, so a first run does not fail on a missing path.

### Connecting lazily

`DbPool::connect` opens a connection before it returns, so a bad URL fails
at startup. `DbPool::connect_lazy` and `connect_lazy_with_options` return
at once and open nothing until the first query. Use them where startup time
is paid per request, such as a serverless function: a page that does not
touch the database never waits for it. A wrong password or an unreachable
host then shows up as an error on the first query.

```rust
use toxi_db::{DbPool, PoolOptions};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> toxi_db::Result<()> {
let db = DbPool::connect_lazy_with_options(
    "sqlite::memory:",
    PoolOptions { max_connections: 2, ..PoolOptions::default() },
)?;
# let _ = db;
# Ok(())
# }
```

It is not async, but it needs a running Tokio runtime.

`test_before_acquire` is on by default: a pooled connection is checked with
a round trip before it is handed out, so one the server dropped is replaced
instead of failing a query. Turning it off saves that round trip on every
query.

### Connect options and existing pools

A URL cannot say everything: a root certificate held in memory, different
TLS settings per host, a startup parameter PgBouncer rejects. Build the
sqlx connect options yourself and hand them over, or wrap a pool you
already have:

```rust,no_run
use sqlx::postgres::{PgConnectOptions, PgSslMode};
use toxi_db::{DbPool, PoolOptions};

async fn connect() -> toxi_db::Result<DbPool> {
    let connect = PgConnectOptions::new()
        .host("db.internal")
        .username("app")
        .database("app")
        .ssl_mode(PgSslMode::VerifyFull)
        .ssl_root_cert_from_pem(std::fs::read("/etc/ssl/db-ca.pem")?)
        .extra_float_digits(None); // not sent, for PgBouncer
    DbPool::from_pg_options(connect, PoolOptions::default()).await
}

async fn wrap(pool: sqlx::PgPool) -> toxi_db::Result<DbPool> {
    DbPool::from_pg_pool(pool)
}
```

| Backend | From connect options | Around a pool |
|---|---|---|
| PostgreSQL | `from_pg_options(PgConnectOptions, PoolOptions)` | `from_pg_pool(PgPool)` |
| MySQL | `from_mysql_options(MySqlConnectOptions, PoolOptions)` | `from_mysql_pool(MySqlPool)` |
| SQLite | `from_sqlite_options(SqliteConnectOptions, PoolOptions)` | `from_sqlite_pool(SqlitePool)` |

The query builder, models, transactions and `postgres_pool()` (or the
MySQL and SQLite ones) then all use that one pool. Wrapping a pool keeps
its own settings, `max_connections` included.

### The connection budget

`max_connections` is the most connections a `DbPool` opens against the
server. The query builder, the models, transactions and the pool behind
`postgres_pool()` and friends all share one pool, so 20 means 20. A
`:memory:` SQLite database always uses 1, since each connection to it would
be a database of its own.

`pool()`, `inner()` and `as_sqlx_pool()` return an sqlx `AnyPool` for code
written against `sqlx::Any`. It is a separate pool that opens nothing until
you use it; prefer the backend pool.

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

For nesting, use savepoints: `Database::begin_transaction` on a
`DbTransaction` returns an error.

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
and `rollback` to undo. Always call one of the two: dropping it leaves the
savepoint to the parent transaction's commit or rollback.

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
of the API. Rolling back a migration with an empty down section is an
error.

How the SQL is run:

- Each half is split into statements, which run one at a time. A `;`
  inside a string, a quoted name, a comment, a dollar-quoted PostgreSQL
  body (`$$ ... $$`) or the `BEGIN ... END` body of a `CREATE TRIGGER`,
  `PROCEDURE` or `FUNCTION` stays part of its statement, so triggers and
  functions can go in a migration like anything else. MySQL's client-only
  `DELIMITER` command is not understood and not needed.
  [`split_statements`](crate::split_statements) is the same splitter, if
  you want to run a file yourself.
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

Table names with spaces or punctuation work. What you get back differs by
backend:

| | SQLite | PostgreSQL and MySQL |
|---|---|---|
| Source | `pragma_table_info` | `information_schema.columns` |
| `primary_key` | set from the pragma | always `false` |
| `default` | always `None` | always `None` |

Column types are a coarse mapping onto `ColumnType`, not the declared type:
anything containing `INT` on SQLite is `BigInt`, anything with `CHAR`,
`CLOB` or `TEXT` is `Text`, and an unknown type is `Text`.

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
`invalidate_prefix` and `clear` drop entries.

It is per process and in memory. For a cache shared across processes, use
`toxi-cache`.
