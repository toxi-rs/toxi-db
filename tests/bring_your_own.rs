//! The escape hatches: raw sqlx, and a second ORM, over the same pool.
//!
//! SQLite always runs. The PostgreSQL and MySQL halves run when
//! `TOXI_TEST_PG_URL` and `TOXI_TEST_MYSQL_URL` are set:
//!
//! ```text
//! TOXI_TEST_PG_URL=postgres://user:pw@localhost:5432/db cargo test --test bring_your_own
//! ```

extern crate toxi_db as toxi;

use sqlx::FromRow;
use toxi_db::{query, Database, DbPool, Model};

/// A toxi-db model.
#[derive(Model, FromRow, Debug)]
#[model(table = "byo_widgets")]
struct Widget {
    id: i64,
    name: String,
}

/// The same row, owned by code that has never heard of `Model`.
#[derive(FromRow, Debug, PartialEq)]
struct WidgetRow {
    id: i64,
    name: String,
}

/// DDL for an auto-numbered primary key is the one thing the dialect layer
/// does not paper over, because the three backends spell the column type
/// itself differently.
fn ddl(db: &DbPool) -> &'static str {
    match db.db_type() {
        toxi_db::DatabaseType::Sqlite => {
            "CREATE TABLE IF NOT EXISTS byo_widgets \
             (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL)"
        }
        toxi_db::DatabaseType::Postgres => {
            "CREATE TABLE IF NOT EXISTS byo_widgets \
             (id BIGSERIAL PRIMARY KEY, name TEXT NOT NULL)"
        }
        toxi_db::DatabaseType::MySql => {
            "CREATE TABLE IF NOT EXISTS byo_widgets \
             (id BIGINT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(64) NOT NULL)"
        }
    }
}

async fn reset(db: &DbPool) {
    db.execute("DROP TABLE IF EXISTS byo_widgets").await.expect("drop");
    db.execute(ddl(db)).await.expect("create");
}

/// A row written by the ORM, read back by hand, and the reverse.
async fn both_directions(db: &DbPool) {
    reset(db).await;

    let mut written = Widget { id: 0, name: "from-the-orm".to_string() };
    written.create(db).await.expect("model insert");

    // Hand-written SQL on the same connection pool sees it.
    let rows = db
        .fetch_all_sql(query("SELECT id, name FROM byo_widgets WHERE name = ?").bind("from-the-orm"))
        .await
        .expect("portable select");
    assert_eq!(rows.len(), 1);

    // And the other way: a row nothing in toxi-db wrote.
    db.execute_sql(query("INSERT INTO byo_widgets (name) VALUES (?)").bind("by-hand"))
        .await
        .expect("hand-written insert");

    let all = Widget::all(db).await.expect("model read");
    let mut names: Vec<&str> = all.iter().map(|w| w.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["by-hand", "from-the-orm"]);
}

#[tokio::test]
async fn sqlite_concrete_pool_takes_query_as() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("byo_read.db");
    let url = format!("sqlite://{}", path.display());
    let db = DbPool::connect(&url).await.expect("connect");
    both_directions(&db).await;

    // The concrete pool, handed to code that only knows sqlx.
    let pool = db.sqlite_pool().expect("a sqlite pool on a sqlite url");
    let mut rows: Vec<WidgetRow> = sqlx::query_as("SELECT id, name FROM byo_widgets")
        .fetch_all(pool)
        .await
        .expect("query_as on the concrete pool");
    rows.sort_by(|a, b| a.name.cmp(&b.name));

    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].name, "by-hand");
    assert!(db.postgres_pool().is_none());
    assert!(db.mysql_pool().is_none());
}

/// `sqlite::memory:` gives each pool its own private database, and a
/// `DbPool` holds two. The escape hatch therefore opens on an empty one.
/// Point a SQLite escape hatch at a file.
#[tokio::test]
async fn an_in_memory_sqlite_escape_hatch_is_a_second_database() {
    let db = DbPool::connect("sqlite::memory:").await.expect("connect");
    reset(&db).await;

    let found: std::result::Result<Vec<WidgetRow>, _> =
        sqlx::query_as("SELECT id, name FROM byo_widgets")
            .fetch_all(db.sqlite_pool().expect("sqlite pool"))
            .await;

    assert!(
        found.is_err(),
        "the concrete pool saw the table, so this note can go"
    );
}

/// A transaction opened through toxi-db lives on its own pool, so work done
/// on the concrete pool is not inside it. Both halves are checked here so
/// the boundary is a tested fact rather than a warning in prose.
#[tokio::test]
async fn a_toxi_transaction_does_not_cover_the_concrete_pool() {
    // A file, not :memory:, so the two pools share one database.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("byo.db");
    let url = format!("sqlite://{}", path.display());
    let db = DbPool::connect(&url).await.expect("connect");
    reset(&db).await;

    let tx = db.begin_transaction().await.expect("begin");
    tx.execute_sql(query("INSERT INTO byo_widgets (name) VALUES (?)").bind("pending"))
        .await
        .expect("insert in transaction");

    // Inside the transaction, through toxi-db, the row is there.
    let seen = tx
        .fetch_all_sql(query("SELECT id, name FROM byo_widgets"))
        .await
        .expect("read in transaction");
    assert_eq!(seen.len(), 1);

    tx.rollback().await.expect("rollback");

    let after: Vec<WidgetRow> = sqlx::query_as("SELECT id, name FROM byo_widgets")
        .fetch_all(db.sqlite_pool().expect("sqlite pool"))
        .await
        .expect("read after rollback");
    assert!(after.is_empty(), "the rollback did not undo the insert");
}

/// The user's own transaction, on their own pool, with nothing from toxi-db
/// in it.
#[tokio::test]
async fn a_sqlx_transaction_on_the_concrete_pool_works() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("byo_tx.db");
    let url = format!("sqlite://{}", path.display());
    let db = DbPool::connect(&url).await.expect("connect");
    reset(&db).await;

    let pool = db.sqlite_pool().expect("sqlite pool").clone();
    let mut tx = pool.begin().await.expect("begin");
    sqlx::query("INSERT INTO byo_widgets (name) VALUES (?)")
        .bind("kept")
        .execute(&mut *tx)
        .await
        .expect("insert");
    tx.commit().await.expect("commit");

    let kept = Widget::all(&db).await.expect("read through the orm");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].name, "kept");
}

#[tokio::test]
async fn postgres_concrete_pool_takes_query_as() {
    let Ok(url) = std::env::var("TOXI_TEST_PG_URL") else {
        eprintln!("TOXI_TEST_PG_URL is not set; skipping");
        return;
    };
    let db = DbPool::connect(&url).await.expect("connect");
    both_directions(&db).await;

    let pool = db.postgres_pool().expect("a postgres pool on a postgres url");
    let rows: Vec<WidgetRow> = sqlx::query_as("SELECT id, name FROM byo_widgets WHERE name = $1")
        .bind("by-hand")
        .fetch_all(pool)
        .await
        .expect("query_as with postgres placeholders");
    assert_eq!(rows.len(), 1);

    // A statement no portable dialect could express, on the native pool.
    let tags: (Vec<String>,) = sqlx::query_as("SELECT ARRAY['a','b']::text[]")
        .fetch_one(pool)
        .await
        .expect("a postgres array");
    assert_eq!(tags.0, vec!["a".to_string(), "b".to_string()]);

    db.execute("DROP TABLE IF EXISTS byo_widgets").await.expect("clean up");
}

#[tokio::test]
async fn mysql_concrete_pool_takes_query_as() {
    let Ok(url) = std::env::var("TOXI_TEST_MYSQL_URL") else {
        eprintln!("TOXI_TEST_MYSQL_URL is not set; skipping");
        return;
    };
    let db = DbPool::connect(&url).await.expect("connect");
    both_directions(&db).await;

    let pool = db.mysql_pool().expect("a mysql pool on a mysql url");
    let rows: Vec<WidgetRow> = sqlx::query_as("SELECT id, name FROM byo_widgets WHERE name = ?")
        .bind("by-hand")
        .fetch_all(pool)
        .await
        .expect("query_as on the concrete pool");
    assert_eq!(rows.len(), 1);

    db.execute("DROP TABLE IF EXISTS byo_widgets").await.expect("clean up");
}
