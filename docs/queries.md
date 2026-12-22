# Queries

Two builders, for two different jobs.

`ModelQuery<M>` is typed to a model, binds its values, and returns `M`.
Reach for it first. `QueryBuilder` is untyped, produces a `String`, and
escapes its values into the statement. It exists for the cases where you are
building SQL rather than loading rows.

Both check every identifier they are given against the same rule: a plain
identifier is one or more ASCII alphanumerics and underscores, and nothing
else. That is what makes a sort column taken from a query string safe to
pass straight through.

## ModelQuery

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
    age: i64,
}

async fn search(db: &DbPool) -> toxi_db::OrmResult<Vec<User>> {
    User::query()
        .select(&["id", "status", "email", "age"])
        .filter_eq("status", "active")
        .filter_gte("age", 18_i64)
        .filter_like("email", "%@example.com")
        .order_by("id", SortDirection::Desc)
        .paginate(Pagination::from_page(1, 20)?)
        .fetch_all(db)
        .await
}
```

### Filters

| Method | SQL |
|---|---|
| `filter_eq(col, v)` | `col = ?` |
| `filter_not_eq(col, v)` | `col != ?` |
| `filter_gt(col, v)` | `col > ?` |
| `filter_gte(col, v)` | `col >= ?` |
| `filter_lt(col, v)` | `col < ?` |
| `filter_lte(col, v)` | `col <= ?` |
| `filter_in(col, vs)` | `col IN (?, ?, ...)` |
| `filter_like(col, v)` | `col LIKE ?` |
| `filter_is_null(col)` | `col IS NULL` |
| `filter_is_not_null(col)` | `col IS NOT NULL` |

Filters combine with `AND`. Values go through `QueryValue`, which has
`From` impls for `i64`, `i32`, `&str`, `String`, `bool`, `f64`,
`uuid::Uuid`, `chrono::DateTime<Utc>` and `serde_json::Value`. A `Uuid` is
bound as its string form, a `DateTime<Utc>` as a Unix timestamp in seconds,
and a JSON value as its serialised text.

`filter_in` with an empty list emits `1 = 0`, which matches nothing on all
three backends:

```rust
extern crate toxi_db as toxi;
use sqlx::FromRow;
use toxi_db::{DbPool, Model};

#[derive(Model, FromRow)]
#[model(table = "users")]
struct User {
    id: i64,
}

async fn none_of_them(db: &DbPool) -> toxi_db::OrmResult<Vec<User>> {
    let ids: Vec<i64> = Vec::new();
    User::query().filter_in("id", ids).fetch_all(db).await
}
```

### OR groups

`or` takes a closure, builds its filters in a fresh query, and ANDs the
whole group with everything else.

```rust
extern crate toxi_db as toxi;
use sqlx::FromRow;
use toxi_db::{DbPool, Model};

#[derive(Model, FromRow)]
#[model(table = "users")]
struct User {
    id: i64,
    status: String,
    name: String,
    email: String,
}

// WHERE status = ? AND (name LIKE ? OR email LIKE ?)
async fn either(db: &DbPool) -> toxi_db::OrmResult<Vec<User>> {
    User::query()
        .filter_eq("status", "active")
        .or(|q| q.filter_like("name", "%ada%").filter_like("email", "%ada%"))
        .fetch_all(db)
        .await
}
```

A column the closure rejected is carried out to the outer query rather than
dropped, so a bad column fails the whole query instead of quietly returning
rows that were filtered by less than you asked for.

`where_group(FilterGroup::Or(...))` and `where_group(FilterGroup::And(...))`
take a group you built yourself, for when the shape of the filter is decided
at runtime. The columns in it are checked the same way. An `And` group is
flattened into the surrounding `AND` list; an `Or` group is parenthesised.

### Running it

| Method | Returns |
|---|---|
| `fetch_all(db)` | `Vec<M>` |
| `fetch_one(db)` | `Option<M>`, applying `LIMIT 1` |
| `count(db)` | `i64`, from `COUNT(*)`, ignoring order, limit and offset |
| `fetch_paginated(db)` | `(Vec<M>, i64)`, the page and the unpaginated total |

`fetch_one` adds its own `LIMIT 1` on top of whatever limit you set.
`fetch_paginated` runs the count with the same filters and no limit, so the
total is the number of matching rows rather than the size of the page.

### Soft deletes

If the model has a `deleted_at` field, every query adds `deleted_at IS
NULL`. `with_deleted()` drops that clause and nothing else.

### Errors

Errors are collected as the query is built and surface when it runs. The
first problem wins.

| Cause | Error from `fetch_all` and friends |
|---|---|
| A column that is not a plain identifier | `OrmError::InvalidIdentifier { kind: "column", value }` |
| A table name that is not a plain identifier | `OrmError::InvalidIdentifier { kind: "table name", value }` |
| `select(&[])` | `OrmError::InvalidPagination("select fields cannot be empty")` |

Nothing is executed when the build failed.

## QueryBuilder

`QueryBuilder` builds a statement string. It does not bind: values are
escaped into single quotes, which is why it needs to know the dialect.

```rust
use toxi_db::{DatabaseType, OrmError, QueryBuilder};

fn sql() -> Result<String, OrmError> {
    QueryBuilder::new("widgets")
        .dialect(DatabaseType::MySql)
        .select(&["id", "name"])
        .where_eq("status", "active")
        .order_by("created_at", "desc")
        .limit(20)
        .offset(40)
        .build()
}
```

- The default dialect is SQLite, whose escaping rule PostgreSQL shares:
  double the single quote. MySQL also needs the backslash doubled, because
  its default `sql_mode` lets a backslash escape the quote after it. Call
  `.dialect(DatabaseType::MySql)` when the statement runs there.
- `dialect` may be called at any point in the chain, including after the
  values. Escaping is deferred to `build()`, so the last dialect set is the
  one every value is escaped by.
- `order_by` takes a direction string and normalises it: anything matching
  `desc` without regard to case becomes `DESC`, everything else becomes
  `ASC`. The direction cannot carry SQL.
- `select(&["*"])` is fine. `*` is the one entry in the select list that is
  not required to be an identifier.

### What `build()` refuses

```rust
use toxi_db::{OrmError, QueryBuilder};

// An identifier that is not a plain name.
let bad = QueryBuilder::new("users").order_by("id; DROP TABLE users--", "asc").build();
assert!(matches!(bad, Err(OrmError::InvalidIdentifier { .. })));

// An empty select list, which would otherwise be `SELECT  FROM users`.
let empty = QueryBuilder::new("users").select(&[]).build();
assert!(matches!(empty, Err(OrmError::Validation(_))));

// Plain names build.
let good = QueryBuilder::new("users").select(&["id"]).build().unwrap();
assert_eq!(good, "SELECT id FROM users");
```

The table, the select list, the `where_eq` columns and the `order_by`
columns are all checked. `build()` refuses the whole statement rather than
dropping the offending clause: a lost `WHERE` returns the table.

## Pagination

```rust
use toxi_db::Pagination;

// 1-indexed pages.
let p = Pagination::from_page(2, 20)?;
assert_eq!((p.limit, p.offset), (20, 20));

// per_page is clamped to MAX_PER_PAGE.
assert_eq!(Pagination::MAX_PER_PAGE, 1000);
assert_eq!(Pagination::from_page(1, 5_000)?.limit, 1000);

// A page of 0, a per_page of 0, and an offset that would overflow are errors.
assert!(Pagination::from_page(0, 20).is_err());
assert!(Pagination::from_page(1, 0).is_err());
assert!(Pagination::from_page(usize::MAX, 1000).is_err());

// Or set limit and offset directly. A limit of 0 is an error.
let direct = Pagination::new(50, 100)?;
assert_eq!((direct.limit, direct.offset), (50, 100));
assert!(Pagination::new(0, 0).is_err());
# Ok::<(), toxi_db::OrmError>(())
```

Note that the clamp happens inside `from_page`, so the offset is computed
from the clamped `per_page`: page 3 at 5000 per page is offset 2000, not
10000. Read `limit` back rather than assuming you got what you asked for.
