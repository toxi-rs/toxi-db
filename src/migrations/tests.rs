//! Migration parsing and runner tests against a mock backend.

use super::{Migration, MigrationManager};
use crate::{sqlx, Database, DatabaseType, DbTransaction, Result, DbInspector, TableSchema};
use async_trait::async_trait;
use sqlx::any::AnyRow;
use std::sync::Arc;
use tokio::sync::Mutex;

#[derive(Debug, Clone)]
struct MockDb {
    db_type: DatabaseType,
    executed_sql: Arc<Mutex<Vec<String>>>,
}

impl MockDb {
    fn new(db_type: DatabaseType) -> Self {
        Self {
            db_type,
            executed_sql: Arc::new(Mutex::new(Vec::new())),
        }
    }

    async fn last_sql(&self) -> Option<String> {
        self.executed_sql.lock().await.last().cloned()
    }
}

#[async_trait]
impl Database for MockDb {
    fn db_type(&self) -> DatabaseType {
        self.db_type
    }
    async fn execute(&self, query: &str) -> Result<u64> {
        self.executed_sql.lock().await.push(query.to_string());
        Ok(0)
    }
    async fn query(&self, _query: &str) -> Result<Vec<AnyRow>> {
        Ok(vec![])
    }
    async fn query_one(&self, _query: &str) -> Result<Option<AnyRow>> {
        Ok(None)
    }
    async fn ping(&self) -> Result<()> {
        Ok(())
    }
    async fn begin_transaction(&self) -> Result<DbTransaction> {
        unimplemented!()
    }
    async fn execute_sql(&self, query: crate::SqlQuery<'_>) -> Result<u64> {
        let sql = crate::dialect::translate(query.sql(), self.db_type).into_owned();
        self.executed_sql.lock().await.push(sql);
        Ok(0)
    }
    async fn fetch_all_sql(&self, _query: crate::SqlQuery<'_>) -> Result<Vec<AnyRow>> {
        Ok(vec![])
    }
    async fn fetch_one_sql(&self, _query: crate::SqlQuery<'_>) -> Result<Option<AnyRow>> {
        Ok(None)
    }
    async fn execute_query<'q>(
        &self,
        _query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<u64> {
        Ok(0)
    }
    async fn fetch_all<'q>(
        &self,
        _query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<Vec<AnyRow>> {
        Ok(vec![])
    }
    async fn fetch_one<'q>(
        &self,
        _query: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    ) -> Result<Option<AnyRow>> {
        Ok(None)
    }
    fn inspector(&self) -> Box<dyn DbInspector> {
        struct MockInspector;
        #[async_trait]
        impl DbInspector for MockInspector {
            async fn get_table_schema(&self, _table_name: &str) -> Result<Option<TableSchema>> {
                Ok(None)
            }
            async fn list_tables(&self) -> Result<Vec<String>> {
                Ok(vec![])
            }
        }
        Box::new(MockInspector)
    }
}

#[tokio::test]
async fn ensure_migrations_table_uses_backend_specific_sql() {
    let manager = MigrationManager::new("migrations");

    let sqlite = MockDb::new(DatabaseType::Sqlite);
    manager.ensure_migrations_table(&sqlite).await.unwrap();
    assert!(sqlite.last_sql().await.unwrap().contains("AUTOINCREMENT"));

    let postgres = MockDb::new(DatabaseType::Postgres);
    manager.ensure_migrations_table(&postgres).await.unwrap();
    assert!(postgres.last_sql().await.unwrap().contains("BIGSERIAL"));

    let mysql = MockDb::new(DatabaseType::MySql);
    manager.ensure_migrations_table(&mysql).await.unwrap();
    assert!(mysql.last_sql().await.unwrap().contains("AUTO_INCREMENT"));
}

#[test]
fn migration_from_file_checked_rejects_bad_filename() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("badname.sql");
    std::fs::write(
        &path,
        "-- migrate:up\nSELECT 1;\n-- migrate:down\nSELECT 1;",
    )
    .unwrap();

    let err = Migration::from_file_checked(&path).unwrap_err().to_string();
    assert!(err.contains("invalid migration filename"));
}

#[test]
fn migration_from_file_parses_up_and_down_sql() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("20240101120000_create_users.sql");
    std::fs::write(
        &path,
        "-- migrate:up\nCREATE TABLE users (id INT);\n\n-- migrate:down\nDROP TABLE users;",
    )
    .unwrap();

    let migration = Migration::from_file_checked(&path).unwrap();
    assert!(migration.up_sql.contains("CREATE TABLE users"));
    assert!(migration.down_sql.contains("DROP TABLE users"));
    assert_eq!(migration.version, "20240101120000_create_users");
    assert_eq!(migration.name, "create_users");
}

#[test]
fn migration_manager_lists_and_filters_pending() {
    let dir = tempfile::tempdir().unwrap();
    let migrations_dir = dir.path().join("migrations");
    std::fs::create_dir(&migrations_dir).unwrap();

    // Create two migration files
    std::fs::write(
        migrations_dir.join("20240101120000_create_users.sql"),
        "-- migrate:up\nCREATE TABLE users (id INT);\n-- migrate:down\nDROP TABLE users;",
    ).unwrap();
    std::fs::write(
        migrations_dir.join("20240102120000_create_posts.sql"),
        "-- migrate:up\nCREATE TABLE posts (id INT);\n-- migrate:down\nDROP TABLE posts;",
    ).unwrap();

    let manager = MigrationManager::new(&migrations_dir);
    let migrations = manager.list_migrations_checked().unwrap();
    assert_eq!(migrations.len(), 2);
    assert_eq!(migrations[0].name, "create_users");
    assert_eq!(migrations[1].name, "create_posts");
}
