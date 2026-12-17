//! Unit tests for the crate root pieces.

use crate::util::{parse_database_type, sqlite_path_from_url};
use crate::{DatabaseType, Model, Pagination, QueryBuilder, QueryValue, SortDirection};
use crate::sqlx;
use std::path::PathBuf;

#[allow(dead_code)]
#[derive(Model, sqlx::FromRow)]
struct TestModel {
    id: i64,
    name: String,
    deleted_at: Option<i64>,
}

#[test]
fn query_builder_escapes_single_quotes() {
    let query = QueryBuilder::new("users")
        .where_eq("name", "O'Reilly")
        .build().unwrap();
    assert_eq!(query, "SELECT * FROM users WHERE name = 'O''Reilly'");
}

#[test]
fn query_builder_normalizes_order_direction() {
    let asc_query = QueryBuilder::new("users")
        .order_by("id", "something")
        .build().unwrap();
    assert_eq!(asc_query, "SELECT * FROM users ORDER BY id ASC");

    let desc_query = QueryBuilder::new("users").order_by("id", "DESC").build().unwrap();
    assert_eq!(desc_query, "SELECT * FROM users ORDER BY id DESC");
}

#[test]
fn parse_database_type_rejects_unknown_scheme() {
    let err = parse_database_type("unknown://localhost").expect_err("expected failure");
    let msg = err.to_string();
    assert!(msg.contains("unsupported database URL scheme"));
}

#[test]
fn parse_database_type_accepts_supported_schemes() {
    assert_eq!(
        parse_database_type("postgres://localhost/db").unwrap(),
        DatabaseType::Postgres
    );
    assert_eq!(
        parse_database_type("mysql://localhost/db").unwrap(),
        DatabaseType::MySql
    );
    assert_eq!(
        parse_database_type("sqlite://db.sqlite").unwrap(),
        DatabaseType::Sqlite
    );
    assert_eq!(
        parse_database_type("sqlite:db.sqlite").unwrap(),
        DatabaseType::Sqlite
    );
}

#[test]
fn extracts_sqlite_file_paths() {
    assert_eq!(
        sqlite_path_from_url("sqlite://./data.db"),
        Some(PathBuf::from("./data.db"))
    );
    assert_eq!(
        sqlite_path_from_url("sqlite:///tmp/data.db?mode=rwc"),
        Some(PathBuf::from("/tmp/data.db"))
    );
    assert_eq!(
        sqlite_path_from_url("sqlite:data.db"),
        Some(PathBuf::from("data.db"))
    );
    assert_eq!(sqlite_path_from_url("sqlite::memory:"), None);
}

#[test]
fn pagination_validation() {
    assert!(Pagination::new(0, 0).is_err());
    assert!(Pagination::from_page(0, 10).is_err());
    assert!(Pagination::from_page(1, 0).is_err());

    let pagination = Pagination::from_page(2, 10).unwrap();
    assert_eq!(pagination.limit, 10);
    assert_eq!(pagination.offset, 10);
}

#[test]
fn model_query_builds_safe_sql_with_soft_delete_and_pagination() {
    let pagination = Pagination::from_page(2, 25).unwrap();
    let (sql, _binds) = TestModel::query()
        .filter_eq("name", "alice")
        .order_by("id", SortDirection::Desc)
        .paginate(pagination)
        .build_sql(false)
        .unwrap();

    assert_eq!(
        sql,
        "SELECT * FROM testmodels WHERE deleted_at IS NULL AND name = ? ORDER BY id DESC LIMIT 25 OFFSET 25"
    );
}

#[test]
fn model_query_rejects_invalid_identifier() {
    let result = TestModel::query()
        .filter_eq("name;drop_table", "alice")
        .build_sql(false);
    assert!(result.is_err());
}

#[test]
fn query_value_supports_uuid_datetime_and_json() {
    let uuid = uuid::Uuid::new_v4();
    let now = chrono::Utc::now();
    let json = serde_json::json!({"k":"v"});

    assert!(matches!(QueryValue::from(uuid), QueryValue::Uuid(_)));
    assert!(matches!(QueryValue::from(now), QueryValue::DateTimeUtc(_)));
    assert!(matches!(QueryValue::from(json), QueryValue::Json(_)));
}

#[test]
fn derived_model_persisted_state_uses_id() {
    let persisted = TestModel {
        id: 1,
        name: "alice".to_string(),
        deleted_at: None,
    };
    let new_model = TestModel {
        id: 0,
        name: "bob".to_string(),
        deleted_at: None,
    };

    assert!(persisted.is_persisted());
    assert!(!new_model.is_persisted());
}

#[test]
fn where_group_rejects_an_injected_column() {
    use crate::{Filter, FilterGroup};

    let group = FilterGroup::or(vec![Filter::Eq {
        column: "1=1 OR x".to_string(),
        value: crate::QueryValue::from(1i64),
    }]);

    let sql = TestModel::query().where_group(group).build_sql(false);

    assert!(
        sql.is_err(),
        "an unchecked column reached the statement: {sql:?}"
    );
}

#[test]
fn an_or_group_cannot_drop_a_rejected_column() {
    let sql = TestModel::query()
        .or(|q| q.filter_eq("1=1 OR x", 1i64))
        .build_sql(false);

    assert!(sql.is_err(), "the group vanished instead of failing: {sql:?}");
}

#[test]
fn an_or_group_of_plain_columns_still_builds() {
    let (sql, binds) = TestModel::query()
        .or(|q| q.filter_eq("name", "alice").filter_eq("id", 1i64))
        .build_sql(false)
        .unwrap();

    assert_eq!(
        sql,
        "SELECT * FROM testmodels WHERE deleted_at IS NULL AND (name = ? OR id = ?)"
    );
    assert_eq!(binds.len(), 2);
}
