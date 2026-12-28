# Portable SQL

Write SQLite-style SQL with `?` placeholders. `toxi-db` rewrites each
statement for the backend the pool is connected to, so the same queries,
seeds and migrations run on SQLite, PostgreSQL and MySQL. On SQLite almost
nothing changes.

## Which methods translate

The rewrite happens when the statement runs, so use the methods that take
toxi-db's `query()` or a plain `&str`.

| Use | Not |
|---|---|
| `query("... ?")` + `execute_sql` / `fetch_all_sql` / `fetch_one_sql` | `sqlx::query("... ?")` + `execute_query` / `fetch_all` / `fetch_one` |
| `Database::execute` / `query` / `query_one` with a `&str` | |

A statement built with `sqlx::query()` is sent as written, so the methods
that take one are deprecated.

You can also call the translator yourself:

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

The translator rewrites words. It does not restructure a statement, so
anything that differs by more than a word is yours to handle.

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

**Non-ASCII identifiers.** Text inside literals, quoted identifiers and
comments is kept as is. Quote any identifier that uses non-ASCII
characters.
