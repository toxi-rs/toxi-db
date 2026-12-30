//! Splitting a migration file into statements.
//!
//! A `;` ends a statement only in plain SQL text. Inside a string, a quoted
//! name, a comment, a PostgreSQL dollar-quoted body or a trigger's
//! `BEGIN ... END` block it is just a character.

use crate::DatabaseType;

/// Split `sql` into statements, trimmed, with empty ones dropped.
///
/// ```
/// use toxi_db::{split_statements, DatabaseType};
///
/// let sql = "INSERT INTO notes (body) VALUES ('a; b');\nCREATE TABLE t (id INTEGER);";
/// let parts = split_statements(sql, DatabaseType::Sqlite);
/// assert_eq!(parts, ["INSERT INTO notes (body) VALUES ('a; b')", "CREATE TABLE t (id INTEGER)"]);
/// ```
pub fn split_statements(sql: &str, db: DatabaseType) -> Vec<&str> {
    let bytes = sql.as_bytes();
    let mysql = db == DatabaseType::MySql;
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    // words seen in this statement, only the first few matter
    let mut lead: Vec<String> = Vec::new();
    let mut block = false;
    let mut depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\'' => {
                // E'...' in PostgreSQL and every string in MySQL take backslash escapes
                let e_prefix = i > 0 && matches!(bytes[i - 1], b'E' | b'e')
                    && (i < 2 || !is_word(bytes[i - 2]));
                i = skip_quoted(bytes, i, b'\'', mysql || e_prefix);
            }
            b'"' => i = skip_quoted(bytes, i, b'"', mysql),
            b'`' => i = skip_quoted(bytes, i, b'`', false),
            b'-' if bytes.get(i + 1) == Some(&b'-') => i = skip_line(bytes, i),
            b'#' if mysql => i = skip_line(bytes, i),
            b'/' if bytes.get(i + 1) == Some(&b'*') => i = skip_block_comment(bytes, i),
            b'$' if !mysql && (i == 0 || !is_word(bytes[i - 1])) => {
                i = skip_dollar(bytes, i).unwrap_or(i + 1);
            }
            b';' => {
                i += 1;
                if depth == 0 {
                    push(&mut out, &sql[start..i - 1]);
                    start = i;
                    lead.clear();
                    block = false;
                }
            }
            _ if is_word(b) => {
                let end = bytes[i..].iter().position(|&c| !is_word(c)).map_or(bytes.len(), |n| i + n);
                let word = sql[i..end].to_ascii_uppercase();
                if lead.len() < 8 {
                    lead.push(word.clone());
                    block = block || opens_block_statement(&lead);
                }
                if block {
                    match word.as_str() {
                        "BEGIN" | "CASE" if lead.len() > 1 => depth += 1,
                        "END" => {
                            if !matches!(next_word(sql, end).as_deref(), Some("IF" | "LOOP" | "WHILE" | "REPEAT")) {
                                depth = depth.saturating_sub(1);
                            }
                        }
                        _ => {}
                    }
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    push(&mut out, &sql[start..]);
    out
}

fn push<'a>(out: &mut Vec<&'a str>, stmt: &'a str) {
    if has_code(stmt) {
        out.push(stmt.trim());
    }
}

// A trigger, procedure, function or event made with CREATE may carry a
// BEGIN ... END body with semicolons in it.
fn opens_block_statement(lead: &[String]) -> bool {
    lead.first().map(String::as_str) == Some("CREATE")
        && lead.iter().any(|w| matches!(w.as_str(), "TRIGGER" | "PROCEDURE" | "FUNCTION" | "EVENT"))
}

fn next_word(sql: &str, from: usize) -> Option<String> {
    let rest = sql[from..].trim_start();
    let end = rest.bytes().position(|c| !is_word(c)).unwrap_or(rest.len());
    (end > 0).then(|| rest[..end].to_ascii_uppercase())
}

// Only comments and whitespace is not a statement.
fn has_code(stmt: &str) -> bool {
    let bytes = stmt.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'-' if bytes.get(i + 1) == Some(&b'-') => i = skip_line(bytes, i),
            b'/' if bytes.get(i + 1) == Some(&b'*') => i = skip_block_comment(bytes, i),
            c if c.is_ascii_whitespace() => i += 1,
            _ => return true,
        }
    }
    false
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

fn skip_quoted(bytes: &[u8], from: usize, quote: u8, backslash: bool) -> usize {
    let mut i = from + 1;
    while i < bytes.len() {
        let c = bytes[i];
        if backslash && c == b'\\' {
            i += 2;
            continue;
        }
        if c == quote {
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

fn skip_line(bytes: &[u8], from: usize) -> usize {
    bytes[from..].iter().position(|&c| c == b'\n').map_or(bytes.len(), |n| from + n + 1)
}

fn skip_block_comment(bytes: &[u8], from: usize) -> usize {
    // PostgreSQL nests block comments; the others never see `/*` inside one
    let mut depth = 0usize;
    let mut i = from;
    while i + 1 < bytes.len() {
        if bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    bytes.len()
}

/// `$tag$ ... $tag$`. `None` when the `$` does not open one (`$1`).
fn skip_dollar(bytes: &[u8], from: usize) -> Option<usize> {
    let mut j = from + 1;
    if j < bytes.len() && bytes[j].is_ascii_digit() {
        return None;
    }
    while j < bytes.len() && is_word(bytes[j]) {
        j += 1;
    }
    if bytes.get(j) != Some(&b'$') {
        return None;
    }
    let tag = &bytes[from..=j];
    let body = j + 1;
    let close = bytes[body..].windows(tag.len()).position(|w| w == tag);
    Some(close.map_or(bytes.len(), |n| body + n + tag.len()))
}

#[cfg(test)]
#[path = "split_tests.rs"]
mod tests;
