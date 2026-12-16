# toxi-db

Small ORM and file migrations on `sqlx`, with `#[derive(Model)]`.

```toml
[dependencies]
toxi-db = "3"
```

```rust
use toxi_db::{DbPool, Model};

#[derive(Model)]
#[model(table = "users")]
struct User {
    id: i64,
    name: String,
    email: String,
}

let db = DbPool::connect("sqlite::memory:").await?;
let user = User::find_by_id(&db, 1).await?;
```

## One dialect, three backends

Write SQLite-flavoured SQL with `?` placeholders. `toxi-db` rewrites each
statement for whichever backend the pool is connected to, so the same
migrations, seeds and queries run on SQLite, MySQL and PostgreSQL.

```rust
use toxi_db::{query, Database};

let rows = db
    .fetch_all_sql(query("SELECT id FROM users WHERE role = ?").bind("admin"))
    .await?;
```

On PostgreSQL that statement is sent as `... WHERE role = $1`. The translation
also covers `DATETIME`, `BLOB`, `INSERT OR IGNORE`, `CAST(x AS CHAR)` and
backtick identifiers. Placeholders inside string literals and comments are left
alone, and `??` is an escaped question mark. Translating for SQLite is a no-op.

Use `query()` with `execute_sql` / `fetch_all_sql` / `fetch_one_sql` rather than
`sqlx::query()` with `execute_query` / `fetch_all` / `fetch_one`: `sqlx::query()`
bakes the SQL into the query object before `toxi-db` can rewrite it, so those
statements reach PostgreSQL untranslated.
