//! Loadable-extension entry points (raw FFI; panics never unwind into SQLite).

#[cfg(feature = "loadable")]
use rusqlite::{Connection, Result};
#[cfg(feature = "loadable")]
use std::panic::{catch_unwind, AssertUnwindSafe};

#[cfg(feature = "loadable")]
fn extension_init(db: Connection) -> Result<bool> {
    crate::register(&db)?;
    Ok(false)
}

/// Entry point used by `.load libsqlitepgq` / `load_extension('libsqlitepgq')`.
///
/// # Safety
/// Called by SQLite with valid pointers.
#[cfg(feature = "loadable")]
#[no_mangle]
pub unsafe extern "C" fn sqlite3_sqlitepgq_init(
    db: *mut rusqlite::ffi::sqlite3,
    pz_err_msg: *mut *mut std::os::raw::c_char,
    p_api: *mut rusqlite::ffi::sqlite3_api_routines,
) -> std::os::raw::c_int {
    match catch_unwind(AssertUnwindSafe(|| unsafe {
        Connection::extension_init2(db, pz_err_msg, p_api, extension_init)
    })) {
        Ok(rc) => rc,
        Err(_) => rusqlite::ffi::SQLITE_ERROR,
    }
}

/// Alternate entry point name (`load_extension(path, 'sqlite3_extension_init')`).
///
/// # Safety
/// Called by SQLite with valid pointers.
#[cfg(feature = "loadable")]
#[no_mangle]
pub unsafe extern "C" fn sqlite3_extension_init(
    db: *mut rusqlite::ffi::sqlite3,
    pz_err_msg: *mut *mut std::os::raw::c_char,
    p_api: *mut rusqlite::ffi::sqlite3_api_routines,
) -> std::os::raw::c_int {
    unsafe { sqlite3_sqlitepgq_init(db, pz_err_msg, p_api) }
}
