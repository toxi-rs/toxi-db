use super::split_statements;
use crate::DatabaseType::{MySql, Postgres, Sqlite};

#[test]
fn plain_statements() {
    let sql = "CREATE TABLE a (id INTEGER);\n\nCREATE TABLE b (id INTEGER);\n";
    assert_eq!(split_statements(sql, Sqlite), ["CREATE TABLE a (id INTEGER)", "CREATE TABLE b (id INTEGER)"]);
}

#[test]
fn last_statement_without_semicolon() {
    assert_eq!(split_statements("SELECT 1; SELECT 2", Sqlite), ["SELECT 1", "SELECT 2"]);
}

#[test]
fn semicolons_in_strings_and_names() {
    let sql = "INSERT INTO t (a) VALUES ('x;y''z;');\nCREATE TABLE \"we;ird\" (`c;d` TEXT);";
    let got = split_statements(sql, Sqlite);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[0].ends_with("'x;y''z;')"));
}

#[test]
fn comments_are_skipped_and_comment_only_parts_dropped() {
    let sql = "-- first; not a split\nSELECT 1; /* a; b */ SELECT 2;\n-- trailing;\n";
    let got = split_statements(sql, Sqlite);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[1].ends_with("SELECT 2"));
}

#[test]
fn nested_block_comment() {
    let got = split_statements("/* a /* b; */ c; */ SELECT 1; SELECT 2", Postgres);
    assert_eq!(got.len(), 2, "{got:?}");
}

#[test]
fn sqlite_trigger_body() {
    let sql = "CREATE TABLE log (msg TEXT);
CREATE TRIGGER t_ins AFTER INSERT ON items
BEGIN
  INSERT INTO log (msg) VALUES ('added; ' || NEW.name);
  UPDATE counts SET n = CASE WHEN n IS NULL THEN 1 ELSE n + 1 END;
END;
CREATE INDEX i ON log (msg);";
    let got = split_statements(sql, Sqlite);
    assert_eq!(got.len(), 3, "{got:?}");
    assert!(got[1].starts_with("CREATE TRIGGER") && got[1].ends_with("END"));
}

#[test]
fn postgres_dollar_quoted_function() {
    let sql = "CREATE FUNCTION touch() RETURNS trigger AS $body$
BEGIN
  NEW.updated_at := now();
  RETURN NEW;
END;
$body$ LANGUAGE plpgsql;
CREATE TRIGGER t BEFORE UPDATE ON items FOR EACH ROW EXECUTE FUNCTION touch();
SELECT $$a;b$$, $1;";
    let got = split_statements(sql, Postgres);
    assert_eq!(got.len(), 3, "{got:?}");
    assert!(got[0].ends_with("LANGUAGE plpgsql"));
    assert!(got[2].contains("$$a;b$$"));
}

#[test]
fn postgres_e_string_backslash() {
    let got = split_statements(r"SELECT E'it\'s; fine'; SELECT 'C:\'; SELECT 3", Postgres);
    assert_eq!(got.len(), 3, "{got:?}");
}

#[test]
fn mysql_procedure_with_if() {
    let sql = "CREATE PROCEDURE bump(IN x INT)
BEGIN
  IF x > 0 THEN
    UPDATE c SET n = n + x;
  END IF;
  INSERT INTO log VALUES ('it\\'s; done');
END;
# hash comment; here
SELECT 1;";
    let got = split_statements(sql, MySql);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[0].ends_with("END"));
}

#[test]
fn begin_transaction_and_column_names_do_not_open_blocks() {
    let sql = "BEGIN; CREATE TABLE ev (begin_at TEXT, \"end\" TEXT); COMMIT;";
    assert_eq!(split_statements(sql, Sqlite).len(), 3);
}
