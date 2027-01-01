//! Application layer: use cases written against domain ports only.
//! No SQLite types here (arch-tests enforce it).

pub mod catalog_service;
pub mod engine_setting;
pub mod error;
pub mod query_service;

pub use catalog_service::CatalogService;
pub use engine_setting::{default_engine, engine_name, parse_engine};
pub use error::AppError;
pub use query_service::{plan_query, target_graph};
