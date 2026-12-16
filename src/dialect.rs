//! SQL dialect translation.
//!
//! Toxi apps write one portable dialect - SQLite-flavoured SQL with `?`
//! placeholders - and run it on SQLite, MySQL or PostgreSQL. sqlx's `Any`
//! driver passes SQL straight through to the backend without touching it, so
//! `?` placeholders and `DATETIME` columns reach PostgreSQL verbatim and fail
//! there. This module rewrites the statement for the target backend before it
//! is executed.
//!
//! SQLite is the source dialect, so translating for SQLite returns the input
//! untouched and costs one borrow.

use crate::DatabaseType;
use std::borrow::Cow;

/// Rewrite `sql` for `db`.
///
/// For PostgreSQL this renumbers `?` placeholders to `$1`, `$2`, ... and maps
/// the type names and idioms that differ. For MySQL it maps the handful of
/// SQLite spellings MySQL rejects. For SQLite it is a no-op.
///
/// ```
/// use toxi_db::{dialect, DatabaseType};
///
/// let sql = "SELECT * FROM users WHERE id = ? AND role = ?";
/// assert_eq!(
///     dialect::translate(sql, DatabaseType::Postgres),
///     "SELECT * FROM users WHERE id = $1 AND role = $2"
/// );
/// assert_eq!(dialect::translate(sql, DatabaseType::Sqlite), sql);
/// ```
pub fn translate(sql: &str, db: DatabaseType) -> Cow<'_, str> {
    match db {
        // SQLite casts to a date type by numeric affinity, which turns
        // '2026-01-02 03:04:05' into 2026. It stores the text as-is instead,
        // so the cast is dropped rather than translated.
        DatabaseType::Sqlite => match strip_timestamp_casts(sql) {
            Some(s) => Cow::Owned(s),
            None => Cow::Borrowed(sql),
        },
        DatabaseType::MySql => {
            let out = rewrite_tokens(sql, db);
            match out {
                Some(s) => Cow::Owned(s),
                None => Cow::Borrowed(sql),
            }
        }
        DatabaseType::Postgres => match rewrite_tokens(sql, db) {
            Some(s) => Cow::Owned(s),
            None => Cow::Borrowed(sql),
        },
    }
}

/// Walk the statement once, copying it over and rewriting only the parts that
/// sit in ordinary SQL text. Anything inside a string literal, a quoted
/// identifier or a comment is copied byte for byte.
///
/// Returns `None` when nothing needed changing, so the caller can keep the
/// borrowed input.
fn rewrite_tokens(sql: &str, db: DatabaseType) -> Option<String> {
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len() + 16);
    let mut i = 0;
    let mut param = 0usize;
    let mut changed = false;
    // Byte offset in `out` where the current statement started, so an
    // `INSERT OR IGNORE` can have its conflict clause appended at the end.
    let mut stmt_start = 0usize;
    let mut pending_on_conflict = false;

    while i < bytes.len() {
        let b = bytes[i];
        match b {
            // ---- literals and quoted identifiers: copied verbatim ----
            b'\'' => {
                let end = scan_quoted(bytes, i, b'\'');
                out.push_str(&sql[i..end]);
                i = end;
            }
            b'"' => {
                let end = scan_quoted(bytes, i, b'"');
                out.push_str(&sql[i..end]);
                i = end;
            }
            b'`' => {
                // MySQL backtick identifiers. PostgreSQL wants double quotes.
                let end = scan_quoted(bytes, i, b'`');
                if db == DatabaseType::Postgres {
                    out.push('"');
                    out.push_str(&sql[i + 1..end - 1]);
                    out.push('"');
                    changed = true;
                } else {
                    out.push_str(&sql[i..end]);
                }
                i = end;
            }
            // ---- comments: copied verbatim ----
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                let end = scan_line_comment(bytes, i);
                out.push_str(&sql[i..end]);
                i = end;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = scan_block_comment(bytes, i);
                out.push_str(&sql[i..end]);
                i = end;
            }
            // ---- placeholders ----
            b'?' => {
                // `??` is the escape for a literal question mark.
                if bytes.get(i + 1) == Some(&b'?') {
                    out.push('?');
                    i += 2;
                    changed = true;
                } else if db == DatabaseType::Postgres {
                    param += 1;
                    out.push('$');
                    out.push_str(itoa(param).as_str());
                    i += 1;
                    changed = true;
                } else {
                    out.push('?');
                    i += 1;
                }
            }
            // ---- statement boundary ----
            b';' => {
                if pending_on_conflict {
                    out.push_str(" ON CONFLICT DO NOTHING");
                    pending_on_conflict = false;
                }
                out.push(';');
                i += 1;
                stmt_start = out.len();
            }
            // ---- words ----
            _ if is_word_byte(b) => {
                let end = scan_word(bytes, i);
                let word = &sql[i..end];
                match rewrite_word(sql, word, i, end, db) {
                    WordRewrite::Keep => out.push_str(word),
                    WordRewrite::Replace(text) => {
                        out.push_str(&text);
                        changed = true;
                    }
                    WordRewrite::InsertOrIgnore { consumed_to } => {
                        // `INSERT OR IGNORE INTO` / `INSERT IGNORE INTO`.
                        match db {
                            DatabaseType::Postgres => {
                                out.push_str("INSERT");
                                pending_on_conflict = true;
                            }
                            DatabaseType::MySql => out.push_str("INSERT IGNORE"),
                            DatabaseType::Sqlite => out.push_str("INSERT OR IGNORE"),
                        }
                        changed = true;
                        i = consumed_to;
                        let _ = stmt_start;
                        continue;
                    }
                }
                i = end;
            }
            _ => {
                out.push(b as char);
                i += 1;
            }
        }
    }

    if pending_on_conflict {
        out.push_str(" ON CONFLICT DO NOTHING");
    }

    if changed {
        Some(out)
    } else {
        None
    }
}

enum WordRewrite {
    Keep,
    Replace(String),
    /// An `INSERT OR IGNORE` head; `consumed_to` is the byte offset just past
    /// the `IGNORE`.
    InsertOrIgnore { consumed_to: usize },
}

fn rewrite_word(sql: &str, word: &str, start: usize, end: usize, db: DatabaseType) -> WordRewrite {
    let upper = word.to_ascii_uppercase();

    if upper == "INSERT" {
        // Look ahead for `OR IGNORE` (SQLite) or `IGNORE` (MySQL).
        if let Some(after) = match_keywords(sql, end, &["OR", "IGNORE"]) {
            return WordRewrite::InsertOrIgnore { consumed_to: after };
        }
        if let Some(after) = match_keywords(sql, end, &["IGNORE"]) {
            return WordRewrite::InsertOrIgnore { consumed_to: after };
        }
        return WordRewrite::Keep;
    }

    match db {
        DatabaseType::Postgres => match upper.as_str() {
            "DATETIME" => WordRewrite::Replace("TIMESTAMP".into()),
            "BLOB" => WordRewrite::Replace("BYTEA".into()),
            "AUTOINCREMENT" | "AUTO_INCREMENT" => WordRewrite::Replace(String::new()),
            "UNSIGNED" => WordRewrite::Replace("".into()),
            "DOUBLE" => WordRewrite::Replace("DOUBLE PRECISION".into()),
            "TINYINT" => WordRewrite::Replace("SMALLINT".into()),
            "MEDIUMTEXT" | "LONGTEXT" | "TINYTEXT" => WordRewrite::Replace("TEXT".into()),
            // `CAST(x AS CHAR)` is MySQL for "to string"; PostgreSQL reads a
            // bare CHAR as CHAR(1) and silently truncates.
            "CHAR" if preceded_by_cast_as(sql, start) => WordRewrite::Replace("TEXT".into()),
            "SIGNED" if preceded_by_cast_as(sql, start) => WordRewrite::Replace("INTEGER".into()),
            _ => WordRewrite::Keep,
        },
        DatabaseType::MySql => match upper.as_str() {
            "AUTOINCREMENT" => WordRewrite::Replace("AUTO_INCREMENT".into()),
            // MySQL's CAST target for a date-time value is DATETIME.
            "TIMESTAMP" if preceded_by_cast_as(sql, start) => {
                WordRewrite::Replace("DATETIME".into())
            }
            _ => WordRewrite::Keep,
        },
        DatabaseType::Sqlite => WordRewrite::Keep,
    }
}

/// True when `start` sits directly after an `AS` that belongs to a `CAST(`.
fn preceded_by_cast_as(sql: &str, start: usize) -> bool {
    let head = &sql[..start];
    let head = head.trim_end();
    if !head.to_ascii_uppercase().ends_with("AS") {
        return false;
    }
    // Walk back to the matching `CAST(` on this nesting level.
    let before_as = &head[..head.len() - 2];
    let mut depth = 0i32;
    for (idx, ch) in before_as.char_indices().rev() {
        match ch {
            ')' => depth += 1,
            '(' => {
                if depth == 0 {
                    let prefix = before_as[..idx].trim_end().to_ascii_uppercase();
                    return prefix.ends_with("CAST");
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    false
}

/// If the words at `from` are `words` (case-insensitive, whitespace-separated),
/// return the offset just past the last one.
fn match_keywords(sql: &str, from: usize, words: &[&str]) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut i = from;
    for want in words {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let end = scan_word(bytes, i);
        if end == i {
            return None;
        }
        if !sql[i..end].eq_ignore_ascii_case(want) {
            return None;
        }
        i = end;
    }
    Some(i)
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn scan_word(bytes: &[u8], from: usize) -> usize {
    let mut i = from;
    while i < bytes.len() && is_word_byte(bytes[i]) {
        i += 1;
    }
    i
}

/// Offset just past the closing quote. A doubled quote inside the literal
/// (`'it''s'`) is part of it, not the end.
fn scan_quoted(bytes: &[u8], from: usize, quote: u8) -> usize {
    let mut i = from + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' && quote == b'\'' && i + 1 < bytes.len() {
            // MySQL-style backslash escape.
            i += 2;
            continue;
        }
        if bytes[i] == quote {
            if bytes.get(i + 1) == Some(&quote) {
                i += 2;
                continue;
            }
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn scan_line_comment(bytes: &[u8], from: usize) -> usize {
    let mut i = from;
    while i < bytes.len() && bytes[i] != b'\n' {
        i += 1;
    }
    if i < bytes.len() {
        i + 1
    } else {
        i
    }
}

fn scan_block_comment(bytes: &[u8], from: usize) -> usize {
    let mut i = from + 2;
    while i + 1 < bytes.len() {
        if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            return i + 2;
        }
        i += 1;
    }
    bytes.len()
}


/// Remove `CAST(<inner> AS TIMESTAMP)` wrappers, leaving `<inner>`.
///
/// Returns `None` when there is nothing to strip.
fn strip_timestamp_casts(sql: &str) -> Option<String> {
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    let mut changed = false;

    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\'' | b'"' | b'`' => {
                let end = scan_quoted(bytes, i, b);
                out.push_str(&sql[i..end]);
                i = end;
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                let end = scan_line_comment(bytes, i);
                out.push_str(&sql[i..end]);
                i = end;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = scan_block_comment(bytes, i);
                out.push_str(&sql[i..end]);
                i = end;
            }
            _ if is_word_byte(b) => {
                let end = scan_word(bytes, i);
                if sql[i..end].eq_ignore_ascii_case("CAST") {
                    if let Some((inner, after)) = timestamp_cast_body(sql, end) {
                        // Recurse so a nested cast is handled too.
                        match strip_timestamp_casts(inner) {
                            Some(s) => out.push_str(&s),
                            None => out.push_str(inner),
                        }
                        changed = true;
                        i = after;
                        continue;
                    }
                }
                out.push_str(&sql[i..end]);
                i = end;
            }
            _ => {
                out.push(b as char);
                i += 1;
            }
        }
    }

    if changed {
        Some(out)
    } else {
        None
    }
}

/// Given the offset just past `CAST`, match `( <inner> AS TIMESTAMP )` and
/// return the inner expression plus the offset after the closing paren.
fn timestamp_cast_body(sql: &str, after_cast: usize) -> Option<(&str, usize)> {
    let bytes = sql.as_bytes();
    let mut i = after_cast;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if bytes.get(i) != Some(&b'(') {
        return None;
    }
    let open = i;
    i += 1;
    let mut depth = 0i32;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' | b'"' | b'`' => {
                i = scan_quoted(bytes, i, bytes[i]);
                continue;
            }
            b'(' => depth += 1,
            b')' => {
                if depth == 0 {
                    // Body is everything between the parens.
                    let body = &sql[open + 1..i];
                    let trimmed = body.trim_end();
                    if !trimmed.to_ascii_uppercase().ends_with("TIMESTAMP") {
                        return None;
                    }
                    let without_type = trimmed[..trimmed.len() - "TIMESTAMP".len()].trim_end();
                    if !without_type.to_ascii_uppercase().ends_with("AS") {
                        return None;
                    }
                    let inner = without_type[..without_type.len() - 2].trim();
                    if inner.is_empty() {
                        return None;
                    }
                    return Some((inner, i + 1));
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Small integer to string without pulling in a formatting dependency.
fn itoa(mut n: usize) -> String {
    if n == 0 {
        return "0".to_string();
    }
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    while n > 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    String::from_utf8_lossy(&buf[i..]).into_owned()
}

#[cfg(test)]
mod tests {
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
}

