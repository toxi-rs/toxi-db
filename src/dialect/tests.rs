//! Translation tests, one backend pair at a time.

use super::*;

fn pg(sql: &str) -> String {
    translate(sql, DatabaseType::Postgres).into_owned()
}

fn my(sql: &str) -> String {
    translate(sql, DatabaseType::MySql).into_owned()
}

#[test]
fn sqlite_is_untouched() {
    let sql = "SELECT * FROM users WHERE id = ? AND created_at < ?";
    assert!(matches!(
        translate(sql, DatabaseType::Sqlite),
        Cow::Borrowed(_)
    ));
    assert_eq!(translate(sql, DatabaseType::Sqlite), sql);
}

#[test]
fn placeholders_are_numbered() {
    assert_eq!(
        pg("UPDATE t SET a = ?, b = ? WHERE id = ?"),
        "UPDATE t SET a = $1, b = $2 WHERE id = $3"
    );
}

#[test]
fn placeholders_in_literals_are_left_alone() {
    assert_eq!(
        pg("SELECT * FROM t WHERE note = 'why? really?' AND id = ?"),
        "SELECT * FROM t WHERE note = 'why? really?' AND id = $1"
    );
}

#[test]
fn placeholders_in_comments_are_left_alone() {
    let sql = "-- is it ?\nSELECT ? FROM t";
    assert_eq!(pg(sql), "-- is it ?\nSELECT $1 FROM t");
}

#[test]
fn doubled_question_mark_is_an_escape() {
    assert_eq!(pg("SELECT data ?? 'key' FROM t"), "SELECT data ? 'key' FROM t");
}

#[test]
fn escaped_quote_inside_literal() {
    assert_eq!(
        pg("SELECT 'it''s ? here', ? FROM t"),
        "SELECT 'it''s ? here', $1 FROM t"
    );
}

#[test]
fn datetime_becomes_timestamp() {
    assert_eq!(
        pg("CREATE TABLE t (created_at DATETIME NOT NULL)"),
        "CREATE TABLE t (created_at TIMESTAMP NOT NULL)"
    );
}

#[test]
fn insert_or_ignore_becomes_on_conflict() {
    assert_eq!(
        pg("INSERT OR IGNORE INTO users (id) VALUES (?)"),
        "INSERT INTO users (id) VALUES ($1) ON CONFLICT DO NOTHING"
    );
    assert_eq!(
        my("INSERT OR IGNORE INTO users (id) VALUES (?)"),
        "INSERT IGNORE INTO users (id) VALUES (?)"
    );
}

#[test]
fn insert_or_ignore_with_trailing_semicolon() {
    assert_eq!(
        pg("INSERT OR IGNORE INTO users (id) VALUES ('a');"),
        "INSERT INTO users (id) VALUES ('a') ON CONFLICT DO NOTHING;"
    );
}

#[test]
fn cast_as_char_becomes_text() {
    assert_eq!(
        pg("SELECT CAST(COALESCE(bio,'') AS CHAR) AS bio FROM p"),
        "SELECT CAST(COALESCE(bio,'') AS TEXT) AS bio FROM p"
    );
}

#[test]
fn a_column_named_char_is_not_a_cast() {
    // No CAST in sight, so the word is an identifier and stays put.
    assert_eq!(pg("SELECT char FROM t"), "SELECT char FROM t");
}

#[test]
fn backticks_become_double_quotes_on_postgres() {
    assert_eq!(pg("SELECT `order` FROM `t`"), "SELECT \"order\" FROM \"t\"");
    assert_eq!(my("SELECT `order` FROM `t`"), "SELECT `order` FROM `t`");
}


#[test]
fn timestamp_cast_is_kept_on_postgres() {
    assert_eq!(
        pg("UPDATE t SET updated_at = CAST(? AS TIMESTAMP) WHERE id = ?"),
        "UPDATE t SET updated_at = CAST($1 AS TIMESTAMP) WHERE id = $2"
    );
}

#[test]
fn timestamp_cast_becomes_datetime_on_mysql() {
    assert_eq!(
        my("UPDATE t SET updated_at = CAST(? AS TIMESTAMP)"),
        "UPDATE t SET updated_at = CAST(? AS DATETIME)"
    );
}

#[test]
fn two_timestamp_casts_in_one_statement() {
    let sql = "UPDATE t SET created_at = CAST(? AS TIMESTAMP), last_activity_at = CAST(? AS TIMESTAMP) WHERE id = ?";
    assert_eq!(
        translate(sql, DatabaseType::Sqlite),
        "UPDATE t SET created_at = ?, last_activity_at = ? WHERE id = ?"
    );
    assert_eq!(
        translate(sql, DatabaseType::Postgres),
        "UPDATE t SET created_at = CAST($1 AS TIMESTAMP), last_activity_at = CAST($2 AS TIMESTAMP) WHERE id = $3"
    );
}

#[test]
fn timestamp_cast_is_stripped_on_sqlite() {
    assert_eq!(
        translate(
            "UPDATE t SET updated_at = CAST(? AS TIMESTAMP) WHERE id = ?",
            DatabaseType::Sqlite
        ),
        "UPDATE t SET updated_at = ? WHERE id = ?"
    );
}

#[test]
fn sqlite_keeps_other_casts() {
    let sql = "SELECT CAST(x AS CHAR) FROM t WHERE id = ?";
    assert!(matches!(
        translate(sql, DatabaseType::Sqlite),
        Cow::Borrowed(_)
    ));
}

#[test]
fn timestamp_cast_with_an_expression_inside() {
    assert_eq!(
        translate(
            "INSERT INTO t (a) VALUES (CAST(COALESCE(?, '') AS TIMESTAMP))",
            DatabaseType::Sqlite
        ),
        "INSERT INTO t (a) VALUES (COALESCE(?, ''))"
    );
}

#[test]
fn unchanged_sql_stays_borrowed() {
    let sql = "SELECT 1";
    assert!(matches!(
        translate(sql, DatabaseType::Postgres),
        Cow::Borrowed(_)
    ));
}

#[test]
fn an_unterminated_backtick_does_not_panic() {
    assert_eq!(pg("SELECT `"), "SELECT `");
    assert_eq!(pg("SELECT `caf\u{e9}"), "SELECT `caf\u{e9}");
}

#[test]
fn a_backtick_identifier_is_requoted_for_postgres() {
    assert_eq!(pg("SELECT `id` FROM `users`"), r#"SELECT "id" FROM "users""#);
    // A double quote inside the name has to be doubled, or it ends the
    // identifier early.
    assert_eq!(pg(r#"SELECT `a"b` FROM t"#), r#"SELECT "a""b" FROM t"#);
    assert_eq!(pg("SELECT `a``b` FROM t"), r#"SELECT "a`b" FROM t"#);
}
