//! A DbPool built from connect options or around an existing pool, and
//! max_connections meaning the whole pool.
//!
//! The PostgreSQL test runs only with `TOXI_TEST_PG_URL` set.

use std::str::FromStr;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::Row;
use toxi_db::{Database, DbPool, PoolOptions};

#[tokio::test]
async fn the_configured_max_is_the_whole_pool() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", dir.path().join("max.db").display());
    let options = PoolOptions { max_connections: 4, ..Default::default() };
    let db = DbPool::connect_with_options(&url, options).await.unwrap();

    assert_eq!(db.sqlite_pool().unwrap().options().get_max_connections(), 4);
    db.execute("CREATE TABLE t (id INTEGER PRIMARY KEY)").await.unwrap();
    db.execute("INSERT INTO t (id) VALUES (1)").await.unwrap();
    // the builder ran on the concrete pool, the AnyPool stayed shut
    assert!(db.sqlite_pool().unwrap().size() >= 1);
    assert_eq!(db.pool().size(), 0);
}

#[tokio::test]
async fn the_builder_and_the_escape_hatch_see_one_in_memory_database() {
    let db = DbPool::connect("sqlite::memory:").await.unwrap();
    db.execute("CREATE TABLE notes (body TEXT)").await.unwrap();
    db.execute_sql(toxi_db::query("INSERT INTO notes (body) VALUES (?)").bind("hello"))
        .await
        .unwrap();
    let row = sqlx::query("SELECT body FROM notes")
        .fetch_one(db.sqlite_pool().unwrap())
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("body"), "hello");
}

#[tokio::test]
async fn from_sqlite_options_keeps_settings_a_url_cannot_hold() {
    let connect = SqliteConnectOptions::from_str("sqlite::memory:")
        .unwrap()
        .pragma("user_version", "42");
    let db = DbPool::from_sqlite_options(connect, PoolOptions::default()).await.unwrap();
    let row = db.query_one("PRAGMA user_version").await.unwrap().unwrap();
    assert_eq!(row.try_get::<i64, _>(0).unwrap(), 42);

    // transactions run on the same pool
    db.execute("CREATE TABLE t (n INTEGER)").await.unwrap();
    let tx = db.begin_transaction().await.unwrap();
    tx.execute("INSERT INTO t (n) VALUES (7)").await.unwrap();
    tx.commit().await.unwrap();
    let n = db.query_one("SELECT n FROM t").await.unwrap().unwrap();
    assert_eq!(n.try_get::<i64, _>(0).unwrap(), 7);
    assert_eq!(db.inspector().list_tables().await.unwrap(), vec!["t"]);
}

#[tokio::test]
async fn from_sqlite_pool_wraps_the_pool_you_have() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::query("CREATE TABLE kept (id INTEGER)").execute(&pool).await.unwrap();

    let db = DbPool::from_sqlite_pool(pool.clone()).unwrap();
    db.execute("INSERT INTO kept (id) VALUES (3)").await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM kept").fetch_one(&pool).await.unwrap();
    assert_eq!(count, 1);
    assert!(db.postgres_pool().is_none());
}

#[tokio::test]
async fn from_pg_options_runs_the_builder_with_those_options() {
    let Ok(url) = std::env::var("TOXI_TEST_PG_URL") else {
        eprintln!("TOXI_TEST_PG_URL not set - skipping");
        return;
    };
    let connect = sqlx::postgres::PgConnectOptions::from_str(&url)
        .unwrap()
        .application_name("toxi-db-options-test")
        .extra_float_digits(None);
    let options = PoolOptions { max_connections: 3, ..Default::default() };
    let db = DbPool::from_pg_options(connect, options).await.unwrap();

    let row = db.query_one("SELECT current_setting('application_name')").await.unwrap().unwrap();
    assert_eq!(row.try_get::<String, _>(0).unwrap(), "toxi-db-options-test");
    assert_eq!(db.postgres_pool().unwrap().options().get_max_connections(), 3);

    let wrapped = DbPool::from_pg_pool(db.postgres_pool().unwrap().clone()).unwrap();
    let row = wrapped
        .fetch_one_sql(toxi_db::query("SELECT ? + 1").bind(41_i64))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<i64, _>(0).unwrap(), 42);
}
