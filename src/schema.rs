use serde::{Deserialize, Serialize};
use crate::DatabaseType;

/// Supported database column types in Toxi
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum ColumnType {
    BigInt,
    Int,
    Text,
    Varchar(usize),
    Boolean,
    Float,
    DateTime,
    Json,
    Uuid,
}

impl ColumnType {
    /// Convert the column type to its backend-specific SQL representation
    pub fn to_sql(&self, db_type: DatabaseType) -> String {
        match (self, db_type) {
            (ColumnType::BigInt, _) => "BIGINT".to_string(),
            (ColumnType::Int, _) => "INTEGER".to_string(),
            (ColumnType::Text, _) => "TEXT".to_string(),
            (ColumnType::Varchar(size), _) => format!("VARCHAR({})", size),
            (ColumnType::Boolean, DatabaseType::Sqlite) => "INTEGER".to_string(),
            (ColumnType::Boolean, _) => "BOOLEAN".to_string(),
            (ColumnType::Float, _) => "DOUBLE PRECISION".to_string(),
            (ColumnType::DateTime, DatabaseType::Sqlite) => "INTEGER".to_string(),
            (ColumnType::DateTime, _) => "TIMESTAMP".to_string(),
            (ColumnType::Json, DatabaseType::Sqlite) => "TEXT".to_string(),
            (ColumnType::Json, DatabaseType::Postgres) => "JSONB".to_string(),
            (ColumnType::Json, _) => "JSON".to_string(),
            (ColumnType::Uuid, DatabaseType::Sqlite) => "TEXT".to_string(),
            (ColumnType::Uuid, _) => "UUID".to_string(),
        }
    }
}

/// Metadata for a single database column
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ColumnSchema {
    pub name: String,
    pub ty: ColumnType,
    pub nullable: bool,
    pub primary_key: bool,
    pub default: Option<String>,
}

/// Metadata for a database table
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TableSchema {
    pub name: String,
    pub columns: Vec<ColumnSchema>,
}

impl TableSchema {
    /// Generate a CREATE TABLE SQL statement for this schema
    pub fn to_create_sql(&self, db_type: DatabaseType) -> String {
        let mut sql = format!("CREATE TABLE {} (\n", self.name);
        let mut cols = Vec::new();
        let single_key = self.columns.iter().filter(|c| c.primary_key).count() == 1;

        for col in &self.columns {
            // SQLite takes AUTOINCREMENT only on a column spelled exactly
            // INTEGER PRIMARY KEY, which is 64-bit there anyway
            let sqlite_rowid = db_type == DatabaseType::Sqlite
                && col.primary_key
                && single_key
                && matches!(col.ty, ColumnType::BigInt | ColumnType::Int);
            let ty = if sqlite_rowid { "INTEGER".to_string() } else { col.ty.to_sql(db_type) };
            let mut col_sql = format!("    {} {}", col.name, ty);

            if col.primary_key {
                col_sql.push_str(" PRIMARY KEY");
                if sqlite_rowid {
                    col_sql.push_str(" AUTOINCREMENT");
                }
            } else if !col.nullable {
                col_sql.push_str(" NOT NULL");
            }
            
            if let Some(default) = &col.default {
                col_sql.push_str(&format!(" DEFAULT {}", default));
            }
            
            cols.push(col_sql);
        }
        
        sql.push_str(&cols.join(",\n"));
        sql.push_str("\n);");
        sql
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn users(id_ty: ColumnType) -> TableSchema {
        let col = |name: &str, ty, primary_key| ColumnSchema {
            name: name.into(),
            ty,
            nullable: false,
            primary_key,
            default: None,
        };
        TableSchema {
            name: "users".into(),
            columns: vec![col("id", id_ty, true), col("name", ColumnType::Text, false)],
        }
    }

    #[test]
    fn sqlite_key_is_integer_primary_key_autoincrement() {
        for ty in [ColumnType::BigInt, ColumnType::Int] {
            let sql = users(ty).to_create_sql(DatabaseType::Sqlite);
            assert!(sql.contains("id INTEGER PRIMARY KEY AUTOINCREMENT"), "{sql}");
            assert!(!sql.contains("BIGINT"), "{sql}");
        }
    }

    #[test]
    fn other_backends_keep_bigint() {
        let sql = users(ColumnType::BigInt).to_create_sql(DatabaseType::Postgres);
        assert!(sql.contains("id BIGINT PRIMARY KEY"), "{sql}");
        assert!(!sql.contains("AUTOINCREMENT"));
    }

    #[test]
    fn text_key_on_sqlite_has_no_autoincrement() {
        let sql = users(ColumnType::Uuid).to_create_sql(DatabaseType::Sqlite);
        assert!(sql.contains("id TEXT PRIMARY KEY"), "{sql}");
        assert!(!sql.contains("AUTOINCREMENT"));
    }

    #[tokio::test]
    async fn sqlite_accepts_the_generated_table() {
        use crate::{Database, DbPool};
        let db = DbPool::connect("sqlite::memory:").await.unwrap();
        db.execute(&users(ColumnType::BigInt).to_create_sql(DatabaseType::Sqlite)).await.unwrap();
        db.execute("INSERT INTO users (name) VALUES ('a')").await.unwrap();
    }
}
