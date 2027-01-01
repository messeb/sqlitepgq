//! SQL text helpers used by the renderer (quoting only; no SQLite types).

/// Quote an SQL identifier with double quotes.
pub fn qi(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// Quote an SQL string literal.
pub fn qs(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// `"schema"."table"` or `"table"`.
pub fn qtable<S: AsRef<str>>(schema: &Option<S>, table: &str) -> String {
    match schema {
        Some(s) => format!("{}.{}", qi(s.as_ref()), qi(table)),
        None => qi(table),
    }
}
