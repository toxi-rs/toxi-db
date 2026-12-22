# The dialect layer

`toxi-db` takes one source dialect, SQLite-flavoured SQL with `?`
placeholders, and rewrites each statement for the backend the pool is
connected to. SQLite is the source, so translating for SQLite is a borrow
and, for everything but one case, a no-op.

sqlx's `Any` driver passes SQL straight through to the backend without
touching it. `?` placeholders and `DATETIME` columns would reach PostgreSQL
verbatim and fail there, which is what this layer exists to prevent.

## Where the translation happens

It happens when the statement meets the backend, not when you write it.
That matters for which API you use.

| Use | Not |
|---|---|
| `query("... ?")` + `execute_sql` / `fetch_all_sql` / `fetch_one_sql` | `sqlx::query("... ?")` + `execute_query` / `fetch_all` / `fetch_one` |
| `Database::execute` / `query` / `query_one` with a `&str` | |

`sqlx::query()` bakes the SQL string into the query object, so by the time
`execute_query` sees it there is nothing left to rewrite. Those three
methods are `#[deprecated]` and say so.

`query()` holds the text and the binds apart until `into_parts` runs them
through `dialect::translate` at execution time. `Database::execute`,
`query` and `query_one` take a `&str` and translate it on the way in.

You can also call it yourself:

```rust
use toxi_db::{dialect, DatabaseType};

let sql = "SELECT * FROM users WHERE id = ? AND role = ?";
assert_eq!(
    dialect::translate(sql, DatabaseType::Postgres),
    "SELECT * FROM users WHERE id = $1 AND role = $2"
);
assert_eq!(dialect::translate(sql, DatabaseType::Sqlite), sql);
```

## Placeholders

`?` is numbered left to right into `$1`, `$2`, ... for PostgreSQL, and left
alone for MySQL and SQLite.

```rust
use toxi_db::{dialect, DatabaseType};

assert_eq!(
    dialect::translate("UPDATE t SET a = ?, b = ? WHERE id = ?", DatabaseType::Postgres),
    "UPDATE t SET a = $1, b = $2 WHERE id = $3"
);
```

`??` is an escaped question mark and becomes a single `?` on every backend.
That is how you reach PostgreSQL's `?` JSON operators:

```rust
use toxi_db::{dialect, DatabaseType};

assert_eq!(
    dialect::translate("SELECT data ?? 'key' FROM t", DatabaseType::Postgres),
    "SELECT data ? 'key' FROM t"
);
```

A `?` inside a string literal, a quoted identifier or a comment is not a
placeholder and is copied through byte for byte:

```rust
use toxi_db::{dialect, DatabaseType};

assert_eq!(
    dialect::translate("SELECT * FROM t WHERE note = 'why? really?' AND id = ?", DatabaseType::Postgres),
    "SELECT * FROM t WHERE note = 'why? really?' AND id = $1"
);
assert_eq!(
    dialect::translate("-- is it ?\nSELECT ? FROM t", DatabaseType::Postgres),
    "-- is it ?\nSELECT $1 FROM t"
);
```

A doubled quote inside a literal (`'it''s'`) is part of the literal, and so
is a backslash-escaped quote, which is how MySQL writes one.

## Type names and idioms, for PostgreSQL

Rewritten only where the word sits in ordinary SQL text, never inside a
literal, a quoted identifier or a comment.

| Written | Sent to PostgreSQL |
|---|---|
| `DATETIME` | `TIMESTAMP` |
| `BLOB` | `BYTEA` |
| `AUTOINCREMENT`, `AUTO_INCREMENT` | removed |
| `UNSIGNED` | removed |
| `DOUBLE` | `DOUBLE PRECISION` |
| `TINYINT` | `SMALLINT` |
| `MEDIUMTEXT`, `LONGTEXT`, `TINYTEXT` | `TEXT` |
| `CAST(x AS CHAR)` | `CAST(x AS TEXT)` |
| `CAST(x AS SIGNED)` | `CAST(x AS INTEGER)` |
| `INSERT OR IGNORE INTO`, `INSERT IGNORE INTO` | `INSERT INTO ... ON CONFLICT DO NOTHING` |
| `` `name` `` | `"name"` |

`CHAR` and `SIGNED` are only touched when they are the target of a cast, so
a column named `char` stays a column:

```rust
use toxi_db::{dialect, DatabaseType};

assert_eq!(
    dialect::translate("SELECT CAST(COALESCE(bio,'') AS CHAR) AS bio FROM p", DatabaseType::Postgres),
    "SELECT CAST(COALESCE(bio,'') AS TEXT) AS bio FROM p"
);
assert_eq!(
    dialect::translate("SELECT char FROM t", DatabaseType::Postgres),
    "SELECT char FROM t"
);
```

`ON CONFLICT DO NOTHING` is appended at the end of the statement, which is
where PostgreSQL wants it, and before a trailing semicolon if there is one:

```rust
use toxi_db::{dialect, DatabaseType};

assert_eq!(
    dialect::translate("INSERT OR IGNORE INTO users (id) VALUES (?);", DatabaseType::Postgres),
    "INSERT INTO users (id) VALUES ($1) ON CONFLICT DO NOTHING;"
);
```

A backtick identifier is requoted with double quotes for PostgreSQL. A
doubled backtick inside the name becomes a single one, and a double quote
inside it is doubled so it cannot close the identifier early. An
unterminated backtick has no name to requote, so it is left as written:

```rust
use toxi_db::{dialect, DatabaseType};

assert_eq!(
    dialect::translate("SELECT `a``b` FROM t", DatabaseType::Postgres),
    r#"SELECT "a`b" FROM t"#
);
assert_eq!(dialect::translate("SELECT `", DatabaseType::Postgres), "SELECT `");
```

## Type names and idioms, for MySQL

| Written | Sent to MySQL |
|---|---|
| `AUTOINCREMENT` | `AUTO_INCREMENT` |
| `CAST(x AS TIMESTAMP)` | `CAST(x AS DATETIME)` |
| `INSERT OR IGNORE INTO` | `INSERT IGNORE INTO` |

Everything else, backticks included, is already MySQL's spelling.

## The one SQLite rewrite

SQLite casts to a date type by numeric affinity, which turns
`'2026-01-02 03:04:05'` into `2026`. A `CAST(x AS TIMESTAMP)` wrapper is
therefore stripped for SQLite, leaving the inner expression, so the text is
stored as written:

```rust
use toxi_db::{dialect, DatabaseType};

assert_eq!(
    dialect::translate("UPDATE t SET updated_at = CAST(? AS TIMESTAMP) WHERE id = ?", DatabaseType::Sqlite),
    "UPDATE t SET updated_at = ? WHERE id = ?"
);
```

Other casts are left alone, and a statement with nothing to strip stays
borrowed.

## What is not translated

The layer rewrites tokens. It does not parse, plan or restructure a
statement, so anything that differs by more than a word is yours to handle.

**DDL for an auto-numbered primary key.** The three backends disagree on the
column type, not just the keyword, so there is no single spelling to
translate from:

```text
SQLite      id INTEGER PRIMARY KEY AUTOINCREMENT
PostgreSQL  id BIGSERIAL PRIMARY KEY
MySQL       id BIGINT AUTO_INCREMENT PRIMARY KEY
```

Branch on `Database::db_type()` in a migration that has to run on all three,
or keep a migration file per backend.

**Upserts with an update clause.** `INSERT OR IGNORE` is translated;
`ON CONFLICT ... DO UPDATE` and `ON DUPLICATE KEY UPDATE` are not.

**`LIMIT` without `OFFSET` quirks, window functions, JSON functions,
full-text search, arrays, returning clauses.** Vendor features reach the
backend as written, which is usually what you want. Run them on the
concrete pool: see [bring-your-own-orm.md](bring-your-own-orm.md).

**Non-ASCII text outside a literal.** Bytes inside literals, quoted
identifiers and comments are copied through untouched. An unquoted
identifier spelled with non-ASCII characters is not copied through a
rewritten statement intact, so quote it.

## Cost

`translate` returns a `Cow`. A statement that needs no change comes back
borrowed and allocates nothing, which is every statement on SQLite that has
no `CAST(... AS TIMESTAMP)` in it, and any statement on the other two that
happens to contain no placeholder or mapped word.

```rust
use std::borrow::Cow;
use toxi_db::{dialect, DatabaseType};

assert!(matches!(dialect::translate("SELECT 1", DatabaseType::Postgres), Cow::Borrowed(_)));
```
