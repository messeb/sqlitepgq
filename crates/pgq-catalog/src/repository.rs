//! Repository port for property graphs.

use crate::error::CatalogError;
use crate::model::PropertyGraph;
use crate::names::{ElementName, GraphName, Label};

/// Read model of one catalog entry (`pgq_graphs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphSummary {
    pub name: GraphName,
    pub vertex_tables: Vec<ElementName>,
    pub edge_tables: Vec<ElementName>,
    /// Vertex labels, then sub-labels, then edge labels; each group sorted.
    pub labels: Vec<Label>,
    pub ddl: String,
    pub created_at: String,
}

/// Persistent collection of property graphs. Implementations must make
/// `save` and `delete` atomic.
pub trait GraphCatalogRepository {
    fn exists(&self, name: &GraphName) -> Result<bool, CatalogError>;
    /// Fails with `GraphNotFound` (listing existing graphs) or `NoCatalog`.
    fn load(&self, name: &GraphName) -> Result<PropertyGraph, CatalogError>;
    /// Store `graph` with its DDL text. With `replace`, an existing graph of the
    /// same name is removed in the same transaction.
    fn save(&self, graph: &PropertyGraph, ddl: &str, replace: bool) -> Result<(), CatalogError>;
    /// Remove a graph; `Ok(false)` if it did not exist.
    fn delete(&self, name: &GraphName) -> Result<bool, CatalogError>;
    fn list(&self) -> Result<Vec<GraphSummary>, CatalogError>;
}
