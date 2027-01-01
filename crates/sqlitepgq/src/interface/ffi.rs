//! FFI boundary helpers: errors shown to SQLite, the panic guard and
//! argument decoding.

use rusqlite::functions::Context;
use rusqlite::types::ValueRef;
use rusqlite::{Error, Result};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Error type surfaced to SQLite as the function/vtab error message.
#[derive(Debug)]
pub struct PgqError(pub String);
impl std::fmt::Display for PgqError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for PgqError {}

pub(crate) fn user_err(msg: impl Into<String>) -> Error {
    Error::UserFunctionError(Box::new(PgqError(msg.into())))
}

/// Run `f`, converting a panic into an SQLite error instead of unwinding
/// across the FFI boundary.
pub(crate) fn guard<T>(what: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(p) => {
            let msg = p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".into());
            Err(Error::ModuleError(format!("sqlitepgq: internal error in {what}: {msg}")))
        }
    }
}

pub(crate) fn text_arg(ctx: &Context, i: usize, name: &str) -> Result<String> {
    match ctx.get_raw(i) {
        ValueRef::Text(t) => Ok(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Null => Err(user_err(format!("{name} must not be NULL"))),
        _ => Err(user_err(format!("{name} must be text"))),
    }
}

