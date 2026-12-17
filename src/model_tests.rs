//! Behaviour of the provided `Model` methods and the query layer, against a
//! hand-written `Model` and a real in-memory SQLite.

use crate::{
    sqlx, Database, DbPool, Model, OrmError, Pagination, Result, TableSchema,
};
use async_trait::async_trait;

macro_rules! hand_model {
    ($name:ident, $table:expr, $soft:expr) => {
        #[derive(sqlx::FromRow)]
        #[allow(dead_code)]
        struct $name {
            id: i64,
        }

        #[async_trait]
        impl Model for $name {
            fn table_name() -> &'static str {
                $table
            }
            fn schema() -> TableSchema {
                TableSchema { name: $table.to_string(), columns: vec![] }
            }
            fn fields() -> &'static [&'static str] {
                &["id"]
            }
            fn has_soft_delete() -> bool {
                $soft
            }
            async fn create(&mut self, _db: &impl Database) -> Result<()> {
                Ok(())
            }
            async fn update(&mut self, _db: &impl Database) -> Result<()> {
                Ok(())
            }
            async fn delete(&self, _db: &impl Database) -> Result<()> {
                Ok(())
            }
            async fn force_delete(&self, _db: &impl Database) -> Result<()> {
                Ok(())
            }
        }
    };
}

hand_model!(Doc, "docs", true);
hand_model!(BadName, "docs x", false);

async fn db_with_docs() -> DbPool {
    let db = DbPool::connect("sqlite::memory:").await.unwrap();
    db.execute("CREATE TABLE docs (id INTEGER PRIMARY KEY, deleted_at INTEGER)")
        .await
        .unwrap();
    db.execute("INSERT INTO docs (id, deleted_at) VALUES (1, 5), (2, NULL), (3, NULL)")
        .await
        .unwrap();
    db
}

#[tokio::test]
async fn default_restore_does_not_report_success_without_restoring() {
    let db = db_with_docs().await;
    let err = Doc { id: 1 }.restore(&db).await.expect_err("nothing can have been restored");
    assert!(err.to_string().contains("restore"), "{err}");
}

#[tokio::test]
async fn provided_methods_reject_a_bad_table_name() {
    let db = db_with_docs().await;
    let msg = |r: Result<()>| r.expect_err("must fail").to_string();

    assert!(msg(BadName::find(&db, 1i64).await.map(|_| ())).contains("invalid"));
    assert!(msg(BadName::all(&db).await.map(|_| ())).contains("invalid"));
    assert!(msg(BadName::find_many(&db, &[1i64]).await.map(|_| ())).contains("invalid"));
}

#[tokio::test]
async fn empty_in_list_matches_nothing() {
    let db = db_with_docs().await;
    let rows = Doc::query().filter_in("id", Vec::<i64>::new()).fetch_all(&db).await.unwrap();
    assert!(rows.is_empty());
    let (sql, _) = Doc::query().filter_in("id", Vec::<i64>::new()).build_sql(false).unwrap();
    assert!(!sql.contains("IN ()"), "{sql}");
}

#[test]
fn from_page_does_not_overflow_and_caps_per_page() {
    let err = Pagination::from_page(usize::MAX, 100).expect_err("offset overflows");
    assert!(matches!(err, OrmError::InvalidPagination(_)));

    let p = Pagination::from_page(1, usize::MAX).unwrap();
    assert_eq!(p.limit, Pagination::MAX_PER_PAGE);
    assert_eq!(p.offset, 0);
}

#[tokio::test]
async fn empty_in_list_inside_groups() {
    use crate::{Filter, FilterGroup};
    let db = db_with_docs().await;
    let none = || Filter::In { column: "id".into(), values: vec![] };

    let or = Doc::query().or(|q| q.filter_in("id", Vec::<i64>::new()).filter_eq("id", 2i64));
    let rows = or.fetch_all(&db).await.unwrap();
    assert_eq!(rows.len(), 1);

    let and = Doc::query().where_group(FilterGroup::And(vec![none()]));
    let (sql, _) = and.build_sql(false).unwrap();
    assert!(sql.ends_with("(1 = 0)") || sql.contains("1 = 0"), "{sql}");
    assert!(and.fetch_all(&db).await.unwrap().is_empty());
}
