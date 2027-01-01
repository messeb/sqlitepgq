//! The `PropertyGraph` aggregate and its entities.
//!
//! A property graph is replaced as a whole; element tables are only reachable
//! through the root. Field names and the serde form match the persisted
//! catalog and the `pgq_describe_graph` JSON.

use crate::names::{ColumnName, ElementName, GraphName, Label, PropertyName, SchemaName, TableName};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::Index;

/// Position of a vertex table inside its graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VertexTableId(pub usize);

/// Position of an edge table inside its graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EdgeTableId(pub usize);

impl VertexTableId {
    pub fn index(self) -> usize {
        self.0
    }
}
impl EdgeTableId {
    pub fn index(self) -> usize {
        self.0
    }
}
impl fmt::Display for VertexTableId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl fmt::Display for EdgeTableId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl PartialEq<usize> for VertexTableId {
    fn eq(&self, o: &usize) -> bool {
        self.0 == *o
    }
}
impl From<usize> for VertexTableId {
    fn from(i: usize) -> Self {
        VertexTableId(i)
    }
}
impl From<VertexTableId> for usize {
    fn from(i: VertexTableId) -> usize {
        i.0
    }
}

impl Index<VertexTableId> for Vec<VertexTable> {
    type Output = VertexTable;
    fn index(&self, i: VertexTableId) -> &VertexTable {
        &self[i.0]
    }
}
impl Index<VertexTableId> for [VertexTable] {
    type Output = VertexTable;
    fn index(&self, i: VertexTableId) -> &VertexTable {
        &self[i.0]
    }
}
impl Index<EdgeTableId> for Vec<EdgeTable> {
    type Output = EdgeTable;
    fn index(&self, i: EdgeTableId) -> &EdgeTable {
        &self[i.0]
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Property {
    /// Name used in queries.
    pub name: PropertyName,
    /// Column in the underlying table.
    pub column: ColumnName,
}

impl Property {
    pub fn new(name: impl Into<PropertyName>, column: impl Into<ColumnName>) -> Self {
        Property { name: name.into(), column: column.into() }
    }
    /// A property exposed under its column name.
    pub fn column(c: impl Into<ColumnName>) -> Self {
        let c = c.into();
        Property { name: PropertyName::new(c.as_str()), column: c }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Discriminator {
    pub column: ColumnName,
    /// Sub-label `i` matches rows where bit `1 << i` is set.
    pub sub_labels: Vec<Label>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VertexTable {
    /// Element-table name inside the graph (alias, or table name).
    pub name: ElementName,
    pub table: TableName,
    pub schema: Option<SchemaName>,
    pub label: Label,
    /// Key columns (used by edges that reference this table without explicit columns).
    pub key: Vec<ColumnName>,
    /// True if `key` is a single `INTEGER PRIMARY KEY` column (rowid alias):
    /// an edge FK value then *is* the vertex rowid and no join is needed.
    pub key_is_rowid: bool,
    pub properties: Vec<Property>,
    pub discriminator: Option<Discriminator>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdgeTable {
    pub name: ElementName,
    pub table: TableName,
    pub schema: Option<SchemaName>,
    pub label: Label,
    /// Source vertex table.
    pub src: VertexTableId,
    /// FK columns in the edge table.
    pub src_key: Vec<ColumnName>,
    /// Referenced columns in the source vertex table.
    pub src_ref: Vec<ColumnName>,
    pub dst: VertexTableId,
    pub dst_key: Vec<ColumnName>,
    pub dst_ref: Vec<ColumnName>,
    pub properties: Vec<Property>,
    /// Column holding the default edge cost (DDL `COST col`), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<ColumnName>,
}

/// Aggregate root: a named property graph over existing tables.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PropertyGraph {
    pub name: GraphName,
    pub vertices: Vec<VertexTable>,
    pub edges: Vec<EdgeTable>,
}

/// Historical name of [`PropertyGraph`] (kept for the planner and tests).
pub type Graph = PropertyGraph;

/// One end of an edge table (borrowed view).
#[derive(Clone, Copy, Debug)]
pub struct Endpoint<'a> {
    /// `"source"` or `"destination"`.
    pub role: &'static str,
    pub vertex: VertexTableId,
    pub key: &'a [ColumnName],
    pub refs: &'a [ColumnName],
}

fn find_prop<'a>(ps: &'a [Property], name: &str) -> Option<&'a Property> {
    ps.iter().find(|p| p.name == name)
}

impl VertexTable {
    pub fn property(&self, name: &str) -> Option<&Property> {
        find_prop(&self.properties, name)
    }
    /// True if the referenced columns are exactly the rowid-alias key.
    pub fn refs_are_rowid<S: AsRef<str>>(&self, cols: &[S]) -> bool {
        self.key_is_rowid && cols.len() == 1 && self.key.len() == 1 && self.key[0] == cols[0].as_ref()
    }
    /// All labels of this table: its label followed by discriminator sub-labels.
    pub fn labels(&self) -> impl Iterator<Item = &Label> {
        std::iter::once(&self.label).chain(self.discriminator.iter().flat_map(|d| d.sub_labels.iter()))
    }
}

impl EdgeTable {
    pub fn property(&self, name: &str) -> Option<&Property> {
        find_prop(&self.properties, name)
    }
    pub fn source(&self) -> Endpoint<'_> {
        Endpoint { role: "source", vertex: self.src, key: &self.src_key, refs: &self.src_ref }
    }
    pub fn destination(&self) -> Endpoint<'_> {
        Endpoint { role: "destination", vertex: self.dst, key: &self.dst_key, refs: &self.dst_ref }
    }
}

impl PropertyGraph {
    pub fn vertex(&self, id: VertexTableId) -> &VertexTable {
        &self.vertices[id.0]
    }
    pub fn edge(&self, id: EdgeTableId) -> &EdgeTable {
        &self.edges[id.0]
    }
    pub fn vertex_ids(&self) -> impl Iterator<Item = VertexTableId> {
        (0..self.vertices.len()).map(VertexTableId)
    }
    pub fn edge_ids(&self) -> impl Iterator<Item = EdgeTableId> {
        (0..self.edges.len()).map(EdgeTableId)
    }
    /// Every label of the graph in catalog order: vertex labels, sub-labels, edge labels.
    pub fn labels(&self) -> Vec<&Label> {
        self.vertices
            .iter()
            .map(|v| &v.label)
            .chain(self.vertices.iter().flat_map(|v| v.discriminator.iter().flat_map(|d| d.sub_labels.iter())))
            .chain(self.edges.iter().map(|e| &e.label))
            .collect()
    }
}
