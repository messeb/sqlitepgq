//! Interface layer (anti-corruption layer over the SQLite C API): SQL
//! functions, virtual tables and extension entry points. Translates between
//! SQLite values/errors and the application layer.

pub mod entry;
pub mod ffi;
pub mod functions;
pub mod vtabs;

pub use ffi::PgqError;
