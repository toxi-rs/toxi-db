//! `toxi_db::FromRow`: a model that derives it reads rows back without
//! sqlx's own derive.

extern crate toxi_db as toxi;

mod note {
    use toxi_db::{FromRow, Model};

    #[derive(Debug, Model, FromRow)]
    #[model(table = "notes")]
    pub struct Note {
        pub id: i64,
        pub title: String,
        #[sqlx(rename = "body_text")]
        pub body: Option<String>,
        #[sqlx(default)]
        pub stars: i64,
        #[sqlx(skip)]
        pub cached: Vec<u8>,
    }
}

use note::Note;
use toxi_db::{query, sqlx, Database, DbPool, Model};

#[tokio::test]
async fn reads_rows_with_toxi_derive() {
    let db = DbPool::connect("sqlite::memory:").await.expect("connect");
    db.execute("CREATE TABLE notes (id INTEGER PRIMARY KEY, title TEXT NOT NULL, body_text TEXT)")
        .await
        .unwrap();
    db.execute("INSERT INTO notes (id, title, body_text) VALUES (1, 'a', 'hello'), (2, 'b', NULL)")
        .await
        .unwrap();

    let rows = db.fetch_all_sql(query("SELECT id, title, body_text FROM notes ORDER BY id")).await.unwrap();
    let notes: Vec<Note> = rows
        .iter()
        .map(|r| <Note as sqlx::FromRow<'_, sqlx::any::AnyRow>>::from_row(r))
        .collect::<Result<_, _>>()
        .expect("decode");
    assert_eq!(notes[0].title, "a");
    assert_eq!(notes[0].body.as_deref(), Some("hello"));
    assert_eq!(notes[1].body, None);
    // missing column with `default`, and `skip`
    assert_eq!(notes[0].stars, 0);
    assert!(notes[0].cached.is_empty());

    let found = Note::query().filter_eq("title", "b").fetch_all(&db).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, 2);
}

#[tokio::test]
async fn missing_column_without_default_is_an_error() {
    let db = DbPool::connect("sqlite::memory:").await.expect("connect");
    let rows = db.fetch_all_sql(query("SELECT 1 AS id")).await.unwrap();
    let err = <Note as sqlx::FromRow<'_, sqlx::any::AnyRow>>::from_row(&rows[0]).unwrap_err();
    assert!(matches!(err, sqlx::Error::ColumnNotFound(_)), "{err}");
}
