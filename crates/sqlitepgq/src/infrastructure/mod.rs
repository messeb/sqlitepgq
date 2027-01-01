//! Infrastructure layer: SQLite adapters for the domain ports.
//! The only place that knows the `_pgq_*` catalog tables (arch-tests enforce it).

pub mod conn_state;
pub mod csr_cache;
pub mod events;
pub mod sqlite_catalog_repository;
pub mod sqlite_schema;
pub(crate) mod stream;

pub use conn_state::ConnState;
pub use events::{host_event_bus, ConnStateInvalidator};
pub use sqlite_catalog_repository::SqliteGraphCatalogRepository;
pub use sqlite_schema::SqliteSchemaIntrospector;

use pgq_catalog::CatalogError;

/// Map a SQLite error to an opaque storage error.
pub(crate) fn storage(e: rusqlite::Error) -> CatalogError {
    CatalogError::Storage(e.to_string())
}
