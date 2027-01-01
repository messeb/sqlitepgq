//! # sqlitepgq
//!
//! SQLite loadable extension bringing SQL/PGQ property-graph queries
//! (DuckPGQ-style `MATCH ... COLUMNS (...)`) to SQLite.
//!
//! Registered SQL objects:
//!
//! | name | kind |
//! |--|--|
//! | `pgq_version()` | scalar |
//! | `pgq_create_graph(ddl)` | scalar, writes the catalog |
//! | `pgq_drop_graph(name_or_ddl)` | scalar, writes the catalog |
//! | `pgq_to_sql(graph, query [, engine])` | scalar, returns the generated SQL |
//! | `pgq_describe_graph(graph)` | scalar, resolved catalog as JSON |
//! | `pgq_engine([engine])` | scalar, get/set the quantifier engine (`auto`/`cte`/`csr`) |
//! | `pgq_config(key [, value])` | scalar, per-connection settings (`engine`, `max_paths`) |
//! | `pgq_cache_stats()`, `pgq_cache_clear()` | scalar, inspect and drop the caches |
//! | `pgq_graphs` | eponymous virtual table listing graphs |
//! | `graph_table_json(graph, query)` | table-valued function, one JSON object per row |
//! | `graph_table` | virtual table module with real columns from `COLUMNS (...)` |
//! | `pgq_bfs(edge_sql, source, min, max, paths, k)` | table-valued function, native CSR BFS |
//! | `pgq_paths(edge_sql, source, ...)` | table-valued function, native path selectors and modes |
//! | `pgq_path(...)`, `pgq_path_tail(..)`, `pgq_interleave(..)` | internal helpers |
//!
//! ## Layers (see `docs/ddd/layering.md`)
//!
//! - [`application`]: use cases over the domain crates (`pgq-catalog`,
//!   `pgq-parser`, `pgq-planner`, `pgq-csr`); no SQLite types.
//! - [`infrastructure`]: SQLite adapters (catalog repository, schema
//!   introspection, per-connection caches, raw statements, event wiring).
//! - [`interface`]: SQL functions, virtual tables, extension entry points.
//! - [`catalog`]: compatibility facade with the old free-function API.

pub mod application;
pub mod catalog;
pub mod infrastructure;
pub mod interface;

/// Compatibility paths (pre-DDD module names).
pub use infrastructure::{conn_state as conn, csr_cache};

pub use application::{default_engine, engine_name, parse_engine};
pub use infrastructure::ConnState;
pub use interface::PgqError;

use infrastructure::SqliteGraphCatalogRepository;
use pgq_planner::Options;
use rusqlite::{Connection, Result};
use std::sync::Arc;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Plan a query against a graph stored in the catalog (uncached).
pub fn plan_query_with(
    conn: &Connection,
    graph: Option<&str>,
    query: &str,
    opts: &Options,
) -> std::result::Result<pgq_planner::Plan, String> {
    application::plan_query(&SqliteGraphCatalogRepository::new(conn), graph, query, opts).map_err(String::from)
}

/// Register all functions and modules on a connection, with fresh per-connection state.
pub fn register(conn: &Connection) -> Result<()> {
    register_with(conn, ConnState::new(default_engine()))
}

/// Register with an explicit state object (shared by all functions and modules of `conn`).
pub fn register_with(conn: &Connection, st: Arc<ConnState>) -> Result<()> {
    interface::functions::register(conn, &st)?;
    interface::vtabs::register(conn, st)
}
