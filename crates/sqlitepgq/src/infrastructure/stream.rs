//! A raw prepared statement owned by a virtual-table cursor, stepped lazily
//! from `xNext` so results stream instead of being materialized.

use rusqlite::ffi;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Error, Result};
use std::ffi::{c_int, CStr, CString};
use std::ptr;

pub struct RawStmt {
    db: *mut ffi::sqlite3,
    stmt: *mut ffi::sqlite3_stmt,
    ncols: usize,
}

// The statement is only used from the cursor of the connection that owns it.
unsafe impl Send for RawStmt {}

fn errmsg(db: *mut ffi::sqlite3) -> String {
    unsafe {
        let p = ffi::sqlite3_errmsg(db);
        if p.is_null() {
            "unknown error".into()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

impl RawStmt {
    pub fn prepare(db: *mut ffi::sqlite3, sql: &str) -> Result<RawStmt> {
        let c = CString::new(sql).map_err(|e| Error::ModuleError(e.to_string()))?;
        let mut stmt = ptr::null_mut();
        let rc = unsafe { ffi::sqlite3_prepare_v2(db, c.as_ptr(), -1, &mut stmt, ptr::null_mut()) };
        if rc != ffi::SQLITE_OK {
            return Err(Error::ModuleError(format!(
                "sqlitepgq: generated SQL failed to prepare: {}\n{sql}",
                errmsg(db)
            )));
        }
        let ncols = unsafe { ffi::sqlite3_column_count(stmt) } as usize;
        Ok(RawStmt { db, stmt, ncols })
    }

    pub fn ncols(&self) -> usize {
        self.ncols
    }

    pub fn bind(&mut self, i: usize, v: &Value) -> Result<()> {
        let i = i as c_int + 1;
        let rc = unsafe {
            match v {
                Value::Null => ffi::sqlite3_bind_null(self.stmt, i),
                Value::Integer(n) => ffi::sqlite3_bind_int64(self.stmt, i, *n),
                Value::Real(f) => ffi::sqlite3_bind_double(self.stmt, i, *f),
                Value::Text(s) => ffi::sqlite3_bind_text(
                    self.stmt,
                    i,
                    s.as_ptr() as *const _,
                    s.len() as c_int,
                    ffi::SQLITE_TRANSIENT(),
                ),
                Value::Blob(b) => ffi::sqlite3_bind_blob(
                    self.stmt,
                    i,
                    b.as_ptr() as *const _,
                    b.len() as c_int,
                    ffi::SQLITE_TRANSIENT(),
                ),
            }
        };
        if rc != ffi::SQLITE_OK {
            return Err(Error::ModuleError(errmsg(self.db)));
        }
        Ok(())
    }

    /// Step once; `Ok(true)` = a row is available.
    pub fn step(&mut self) -> Result<bool> {
        match unsafe { ffi::sqlite3_step(self.stmt) } {
            ffi::SQLITE_ROW => Ok(true),
            ffi::SQLITE_DONE => Ok(false),
            _ => Err(Error::ModuleError(errmsg(self.db))),
        }
    }

    /// Borrow column `i` of the current row (valid until the next step).
    pub fn column(&self, i: usize) -> ValueRef<'_> {
        let i = i as c_int;
        unsafe {
            match ffi::sqlite3_column_type(self.stmt, i) {
                ffi::SQLITE_INTEGER => ValueRef::Integer(ffi::sqlite3_column_int64(self.stmt, i)),
                ffi::SQLITE_FLOAT => ValueRef::Real(ffi::sqlite3_column_double(self.stmt, i)),
                ffi::SQLITE_TEXT => {
                    let p = ffi::sqlite3_column_text(self.stmt, i);
                    let n = ffi::sqlite3_column_bytes(self.stmt, i) as usize;
                    if p.is_null() {
                        ValueRef::Text(&[])
                    } else {
                        ValueRef::Text(std::slice::from_raw_parts(p, n))
                    }
                }
                ffi::SQLITE_BLOB => {
                    let p = ffi::sqlite3_column_blob(self.stmt, i) as *const u8;
                    let n = ffi::sqlite3_column_bytes(self.stmt, i) as usize;
                    if p.is_null() {
                        ValueRef::Blob(&[])
                    } else {
                        ValueRef::Blob(std::slice::from_raw_parts(p, n))
                    }
                }
                _ => ValueRef::Null,
            }
        }
    }
}

impl Drop for RawStmt {
    fn drop(&mut self) {
        unsafe {
            ffi::sqlite3_finalize(self.stmt);
        }
    }
}
