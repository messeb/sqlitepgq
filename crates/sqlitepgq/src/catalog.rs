//! Compatibility facade over the Graph Catalog (old free-function API).
//!
//! The logic now lives in:
//! - `pgq_catalog` (domain: model, definition rules, ports, events),
//! - `crate::application::CatalogService` (use cases),
//! - `crate::infrastructure` (SQLite repository and schema introspector).
//!
//! These functions keep their old signatures (`&Connection`, `Result<_, String>`)
//! for existing callers. `*_with` variants take an event publisher so caches
//! are invalidated through domain events.

use crate::application::CatalogService;
use crate::infrastructure::{SqliteGraphCatalogRepository, SqliteSchemaIntrospector};
use pgq_catalog::{EventPublisher, GraphCatalogRepository, GraphName, NoopPublisher, PropertyGraph};
use pgq_parser::CreateGraph;
use rusqlite::Connection;

pub type CResult<T> = Result<T, String>;

fn with_service<T>(conn: &Connection, events: &dyn EventPublisher, f: impl FnOnce(&CatalogService) -> T) -> T {
    let repo = SqliteGraphCatalogRepository::new(conn);
    let schema = SqliteSchemaIntrospector::new(conn);
    f(&CatalogService::new(&repo, &schema, events))
}

/// Load a graph as the domain aggregate.
pub fn load_property_graph(conn: &Connection, name: &str) -> CResult<PropertyGraph> {
    Ok(SqliteGraphCatalogRepository::new(conn).load(&GraphName::new(name))?)
}

/// Validate a `CREATE PROPERTY GRAPH` and resolve it into a [`PropertyGraph`].
pub fn resolve_graph(conn: &Connection, c: &CreateGraph) -> CResult<PropertyGraph> {
    with_service(conn, &NoopPublisher, |s| s.define(c)).map_err(String::from)
}

pub fn graph_exists(conn: &Connection, name: &str) -> CResult<bool> {
    Ok(SqliteGraphCatalogRepository::new(conn).exists(&GraphName::new(name))?)
}

/// Execute `CREATE PROPERTY GRAPH` / `DROP PROPERTY GRAPH` text. Returns a status string.
pub fn execute_ddl(conn: &Connection, ddl: &str) -> CResult<String> {
    execute_ddl_with(conn, ddl, &NoopPublisher)
}

pub fn execute_ddl_with(conn: &Connection, ddl: &str, events: &dyn EventPublisher) -> CResult<String> {
    with_service(conn, events, |s| s.execute_ddl(ddl)).map_err(String::from)
}

pub fn drop_graph(conn: &Connection, name: &str, if_exists: bool) -> CResult<String> {
    drop_graph_with(conn, name, if_exists, &NoopPublisher)
}

pub fn drop_graph_with(conn: &Connection, name: &str, if_exists: bool, events: &dyn EventPublisher) -> CResult<String> {
    with_service(conn, events, |s| s.drop_graph(name, if_exists)).map_err(String::from)
}

/// Load a graph definition from the catalog (same type the planner uses).
pub fn load_graph(conn: &Connection, name: &str) -> CResult<PropertyGraph> {
    load_property_graph(conn, name)
}

/// `(schema_version, catalog rev)`; used to validate cached plans.
pub fn validity(conn: &Connection) -> (i64, i64) {
    SqliteGraphCatalogRepository::new(conn).validity()
}

fn json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap()
}

/// Rows for the `pgq_graphs` table: (name, vertex tables, edge tables, labels, ddl, created_at).
#[allow(clippy::type_complexity)]
pub fn list_graphs(conn: &Connection) -> CResult<Vec<(String, String, String, String, String, String)>> {
    let rows = SqliteGraphCatalogRepository::new(conn).list()?;
    Ok(rows
        .into_iter()
        .map(|s| {
            (s.name.into_string(), json(&s.vertex_tables), json(&s.edge_tables), json(&s.labels), s.ddl, s.created_at)
        })
        .collect())
}
