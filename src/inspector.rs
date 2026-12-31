//! Schema inspection for the supported backends.

use crate::{ColumnSchema, ColumnType, DatabaseType, Result, TableSchema};
use async_trait::async_trait;
use crate::engine::{Engine, Stmt, Target};
use sqlx::Arguments;

/// Trait for inspecting database schema
#[async_trait]
pub trait DbInspector: Send + Sync {
    /// Get the schema for a specific table
    async fn get_table_schema(&self, table_name: &str) -> Result<Option<TableSchema>>;
    
    /// List all user tables in the database
    async fn list_tables(&self) -> Result<Vec<String>>;
}

/// A statement with the table name as its one argument.
fn named<'q>(sql: &str, table: &'q str) -> Result<Stmt<'q>> {
    let mut args = sqlx::any::AnyArguments::default();
    args.add(table).map_err(sqlx::Error::Encode)?;
    Ok(Stmt::with(sql, args))
}

pub(crate) struct GenericInspector {
    pub(crate) engine: Engine,
    pub(crate) db_type: DatabaseType,
}

#[async_trait]
impl DbInspector for GenericInspector {
    async fn list_tables(&self) -> Result<Vec<String>> {
        let sql = match self.db_type {
            DatabaseType::Postgres => "SELECT tablename::text FROM pg_catalog.pg_tables WHERE schemaname = 'public' AND tablename != '_migrations'",
            DatabaseType::MySql => "SELECT table_name FROM information_schema.tables WHERE table_schema = DATABASE() AND table_name != '_migrations'",
            DatabaseType::Sqlite => "SELECT name FROM sqlite_master WHERE type='table' AND name != '_migrations' AND name != 'sqlite_sequence'",
        };
        
        let rows = Target::Pool(&self.engine).fetch_all(Stmt::plain(sql)).await?;
        let mut tables = Vec::new();
        for row in rows {
            use sqlx::Row;
            // Use positional indexing for consistency across drivers
            let name: String = row.try_get(0)?;
            tables.push(name);
        }
        Ok(tables)
    }

    async fn get_table_schema(&self, table_name: &str) -> Result<Option<TableSchema>> {
        match self.db_type {
            DatabaseType::Sqlite => {
                // PRAGMA takes no bind parameters, but the table-valued form of
                // it does, so the name never reaches the statement text.
                let sql = r#"SELECT name, type, "notnull", pk FROM pragma_table_info(?)"#;
                let rows = Target::Pool(&self.engine).fetch_all(named(sql, table_name)?).await?;
                if rows.is_empty() { return Ok(None); }
                
                let mut columns = Vec::new();
                for row in rows {
                    use sqlx::Row;
                    let name: String = row.try_get("name")?;
                    let ty_str: String = row.try_get("type")?;
                    let notnull: i32 = row.try_get("notnull")?;
                    let pk: i32 = row.try_get("pk")?;
                    
                    columns.push(ColumnSchema {
                        name,
                        ty: self.parse_sqlite_type(&ty_str),
                        nullable: notnull == 0,
                        primary_key: pk > 0,
                        default: None, // Simplified
                    });
                }
                Ok(Some(TableSchema {
                    name: table_name.to_string(),
                    columns,
                }))
            },
            _ => {
                // information_schema on both, but the placeholder and the
                // casts are not portable: MySQL has no ::text and wants ?.
                let sql = match self.db_type {
                    DatabaseType::MySql => {
                        "SELECT column_name, data_type, is_nullable \
                         FROM information_schema.columns \
                         WHERE table_name = ? AND table_schema = DATABASE()"
                    }
                    _ => {
                        "SELECT column_name::text, data_type::text, is_nullable::text \
                         FROM information_schema.columns \
                         WHERE table_name = $1 AND table_schema = current_schema()"
                    }
                };
                let rows = Target::Pool(&self.engine).fetch_all(named(sql, table_name)?).await?;
                if rows.is_empty() { return Ok(None); }

                let mut columns = Vec::new();
                for row in rows {
                    use sqlx::Row;
                    // Use positional indexing - Any driver doesn't support named columns for all backends
                    let name: String = row.try_get(0)?;
                    let ty_str: String = row.try_get(1)?;
                    let nullable: String = row.try_get(2)?;
                    
                    columns.push(ColumnSchema {
                        name,
                        ty: self.parse_pg_type(&ty_str),
                        nullable: nullable == "YES",
                        primary_key: false, // Would need separate query for PKs in PG
                        default: None,
                    });
                }
                Ok(Some(TableSchema {
                    name: table_name.to_string(),
                    columns,
                }))
            }
        }
    }
}

impl GenericInspector {
    fn parse_sqlite_type(&self, ty: &str) -> ColumnType {
        let ty = ty.to_uppercase();
        if ty.contains("INT") { ColumnType::BigInt }
        // sqlite TEXT affinity: CHAR, CLOB and TEXT all land here
        else if ty.contains("CHAR") || ty.contains("CLOB") || ty.contains("TEXT") { ColumnType::Text }
        else if ty.contains("REAL") || ty.contains("DOUB") { ColumnType::Float }
        else if ty.contains("BOOL") { ColumnType::Boolean }
        else { ColumnType::Text }
    }

    fn parse_pg_type(&self, ty: &str) -> ColumnType {
        let ty = ty.to_lowercase();
        if ty.contains("bigint") { ColumnType::BigInt }
        else if ty.contains("integer") { ColumnType::Int }
        else if ty.contains("boolean") { ColumnType::Boolean }
        else if ty.contains("timestamp") { ColumnType::DateTime }
        else if ty.contains("json") { ColumnType::Json }
        else if ty.contains("uuid") { ColumnType::Uuid }
        else if ty.contains("double") || ty.contains("numeric") { ColumnType::Float }
        else { ColumnType::Text }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Database, DbPool};

    async fn sqlite() -> DbPool {
        DbPool::connect("sqlite::memory:").await.expect("in-memory sqlite")
    }

    #[tokio::test]
    async fn a_table_name_cannot_carry_sql_into_pragma() {
        let db = sqlite().await;
        db.execute("CREATE TABLE users (id INTEGER PRIMARY KEY)").await.unwrap();
        db.execute("CREATE TABLE victim (id INTEGER PRIMARY KEY)").await.unwrap();

        let inspector = db.inspector();
        let schema = inspector
            .get_table_schema("users); DROP TABLE victim; --")
            .await
            .expect("inspection should not fail outright");
        assert!(schema.is_none(), "a bogus table name described a real table");

        let tables = inspector.list_tables().await.unwrap();
        assert!(
            tables.iter().any(|t| t == "victim"),
            "the injected statement ran: {tables:?}"
        );
    }

    #[tokio::test]
    async fn a_table_name_needing_quotes_still_inspects() {
        let db = sqlite().await;
        db.execute(r#"CREATE TABLE "odd name" (id INTEGER PRIMARY KEY, label TEXT NOT NULL)"#)
            .await
            .unwrap();

        let schema = db
            .inspector()
            .get_table_schema("odd name")
            .await
            .unwrap()
            .expect("the table is there");

        let names: Vec<&str> = schema.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "label"]);
        assert!(schema.columns[0].primary_key);
        assert!(!schema.columns[1].nullable);
    }
}
