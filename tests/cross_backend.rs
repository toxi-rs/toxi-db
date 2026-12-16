//! Runs the same portable SQL against SQLite and, when a server is available,
//! PostgreSQL - the point of the dialect layer is that one statement works on
//! both, and only a live database proves it.
//!
//! The PostgreSQL half is skipped unless `TOXI_TEST_PG_URL` is set:
//!
//! ```text
//! TOXI_TEST_PG_URL=postgres://user@localhost:5432/db cargo test --test cross_backend
//! ```

use toxi_db::{query, Database, DbPool};

/// The schema the rust-toxi.dev migrations use: SQLite spelling, `DATETIME`
/// columns, `VARCHAR` ids.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS users (
    id VARCHAR(36) PRIMARY KEY,
    email VARCHAR(255) NOT NULL UNIQUE,
    name VARCHAR(255) NOT NULL,
    role VARCHAR(50) NOT NULL DEFAULT 'user',
    bio TEXT,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
)";

async fn exercise(db: &DbPool) {
    db.execute(SCHEMA).await.expect("create table");

    // Seed files are written with SQLite's idempotent insert.
    let seed = "INSERT OR IGNORE INTO users (id, email, name, role) \
                VALUES ('system', 'system@rust-toxi.dev', 'System', 'admin')";
    db.execute(seed).await.expect("seed");
    db.execute(seed).await.expect("seed is repeatable");

    // `?` placeholders, bound in order.
    let rows = db
        .fetch_all_sql(
            query("SELECT id FROM users WHERE role = ? AND email = ?")
                .bind("admin")
                .bind("system@rust-toxi.dev"),
        )
        .await
        .expect("select with placeholders");
    assert_eq!(rows.len(), 1, "expected the seeded row back");

    // An insert, an update and a delete over the same path.
    db.execute_sql(
        query("INSERT INTO users (id, email, name) VALUES (?, ?, ?)")
            .bind("u2")
            .bind("two@example.com")
            .bind("Two"),
    )
    .await
    .expect("insert");

    let updated = db
        .execute_sql(
            query("UPDATE users SET name = ?, bio = ? WHERE id = ?")
                .bind("Two Renamed")
                .bind("hello")
                .bind("u2"),
        )
        .await
        .expect("update");
    assert_eq!(updated, 1);

    // MySQL's CAST(... AS CHAR) has to survive on PostgreSQL too.
    let row = db
        .fetch_one_sql(
            query("SELECT CAST(COALESCE(bio,'') AS CHAR) AS bio FROM users WHERE id = ?")
                .bind("u2"),
        )
        .await
        .expect("cast select")
        .expect("one row");
    use sqlx::Row as _;
    let bio: String = row.try_get(0).expect("bio column");
    assert_eq!(bio, "hello", "CAST(... AS CHAR) must not truncate");

    // A literal question mark must survive unbound.
    let rows = db
        .fetch_all_sql(query("SELECT id FROM users WHERE name <> 'who?' AND id = ?").bind("u2"))
        .await
        .expect("literal question mark");
    assert_eq!(rows.len(), 1);

    let deleted = db
        .execute_sql(query("DELETE FROM users WHERE id = ?").bind("u2"))
        .await
        .expect("delete");
    assert_eq!(deleted, 1);

    // Transactions take the same path.
    let tx = db.begin_transaction().await.expect("begin");
    tx.execute_sql(
        query("INSERT INTO users (id, email, name) VALUES (?, ?, ?)")
            .bind("u3")
            .bind("three@example.com")
            .bind("Three"),
    )
    .await
    .expect("insert in tx");
    let in_tx = tx
        .fetch_all_sql(query("SELECT id FROM users WHERE id = ?").bind("u3"))
        .await
        .expect("select in tx");
    assert_eq!(in_tx.len(), 1);
    tx.commit().await.expect("commit");

    let after = db
        .fetch_all_sql(query("SELECT id FROM users WHERE id = ?").bind("u3"))
        .await
        .expect("select after commit");
    assert_eq!(after.len(), 1, "committed row should be visible");
}

#[tokio::test]
async fn sqlite_runs_the_portable_schema() {
    let db = DbPool::connect("sqlite::memory:")
        .await
        .expect("connect sqlite");
    exercise(&db).await;
}

#[tokio::test]
async fn postgres_runs_the_portable_schema() {
    let Ok(url) = std::env::var("TOXI_TEST_PG_URL") else {
        eprintln!("TOXI_TEST_PG_URL not set - skipping the PostgreSQL run");
        return;
    };
    let db = DbPool::connect(&url).await.expect("connect postgres");
    // Start from a clean slate so repeated runs behave the same.
    db.execute("DROP TABLE IF EXISTS users").await.expect("drop");
    exercise(&db).await;
    db.execute("DROP TABLE IF EXISTS users")
        .await
        .expect("cleanup");
}
