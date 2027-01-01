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

/// Refuse a SQLite older than the bindings. rusqlite detects this too, but then
/// calls an API that it has not initialized yet, which aborts the host process.
/// Uses only `p_api`, because nothing else is available at this point.
///
/// # Safety
/// The pointers must be the ones SQLite passed to the entry point.
#[cfg(feature = "loadable")]
unsafe fn supported_version(
    pz_err_msg: *mut *mut std::os::raw::c_char,
    p_api: *const rusqlite::ffi::sqlite3_api_routines,
) -> bool {
    use rusqlite::ffi::SQLITE_VERSION_NUMBER as REQUIRED;
    let Some(api) = (unsafe { p_api.as_ref() }) else { return false };
    let found = api.libversion_number.map_or(0, |f| unsafe { f() });
    if found >= REQUIRED {
        return true;
    }
    let dotted = |v: i32| format!("{}.{}.{}", v / 1_000_000, v / 1000 % 1000, v % 1000);
    let msg = format!("sqlitepgq needs SQLite {} or newer, this is {}", dotted(REQUIRED), dotted(found));
    if let (false, Some(malloc)) = (pz_err_msg.is_null(), api.malloc) {
        unsafe {
            // SQLite frees the message with sqlite3_free
            let p = malloc(msg.len() as std::os::raw::c_int + 1).cast::<u8>();
            if !p.is_null() {
                p.copy_from_nonoverlapping(msg.as_ptr(), msg.len());
                p.add(msg.len()).write(0);
                *pz_err_msg = p.cast();
            }
        }
    }
    false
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
        if !supported_version(pz_err_msg, p_api) {
            return rusqlite::ffi::SQLITE_ERROR;
        }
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
