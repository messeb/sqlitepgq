//! AST types for SQL/PGQ statements.

use crate::lexer::Tok;

/// An SQL expression kept as a balanced token sequence. The planner rewrites
/// element-variable references (`a.name`) and passes everything else through
/// to SQLite unchanged, so the full SQLite expression language is available.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub toks: Vec<Tok>,
    /// Original source text of the expression.
    pub text: String,
    pub start: usize,
    pub end: usize,
}

// ---------------------------------------------------------------- DDL

#[derive(Clone, Debug, PartialEq)]
pub enum Statement {
    CreateGraph(CreateGraph),
    DropGraph { name: String, if_exists: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct CreateGraph {
    pub name: String,
    pub or_replace: bool,
    pub if_not_exists: bool,
    pub vertex_tables: Vec<VertexTableDef>,
    pub edge_tables: Vec<EdgeTableDef>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PropertiesDef {
    /// `ALL PROPERTIES`, `PROPERTIES [ARE] ALL COLUMNS` or nothing specified.
    All,
    /// `PROPERTIES [ARE] ALL COLUMNS EXCEPT (a, b)`
    AllExcept(Vec<String>),
    /// `PROPERTIES (col [AS name], ...)` as `(column, property name)`.
    List(Vec<(String, String)>),
    /// `NO PROPERTIES`
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VertexTableDef {
    /// Table name, optionally `schema.table`.
    pub table: String,
    pub schema: Option<String>,
    pub alias: Option<String>,
    pub key: Option<Vec<String>>,
    pub properties: PropertiesDef,
    pub label: Option<String>,
    /// `LABEL x IN col (sub1, sub2)` single-table inheritance.
    pub discriminator: Option<(String, Vec<String>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EndpointDef {
    /// FK columns in the edge table. `None` for `SOURCE vtable` (inferred from FKs).
    pub key: Option<Vec<String>>,
    /// Referenced vertex table (name or alias).
    pub table: String,
    /// Referenced key columns in the vertex table. `None` = vertex table key.
    pub ref_cols: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EdgeTableDef {
    pub table: String,
    pub schema: Option<String>,
    pub alias: Option<String>,
    pub key: Option<Vec<String>>,
    pub source: EndpointDef,
    pub destination: EndpointDef,
    pub properties: PropertiesDef,
    pub label: Option<String>,
    /// `COST column`: default edge cost for weighted (CHEAPEST) path search.
    pub cost: Option<String>,
}

// ---------------------------------------------------------------- MATCH

#[derive(Clone, Debug, PartialEq)]
pub struct GraphTableQuery {
    /// Graph name if the query was written as `GRAPH_TABLE (g MATCH ...)`.
    pub graph: Option<String>,
    pub patterns: Vec<PathPattern>,
    pub where_: Option<Expr>,
    /// `None` when `COLUMNS` is omitted.
    pub columns: Option<Vec<ColumnItem>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ColumnItem {
    /// `*`
    Star,
    /// `expr [AS alias]` (also covers `a.*`, detected by the planner).
    Expr { expr: Expr, alias: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathPrefix {
    None,
    /// `ALL` (all paths; requires a bounded quantifier or a non-WALK mode)
    All,
    Any,
    AnyShortest,
    AllShortest,
    AnyK(u32),
    ShortestK(u32),
    ShortestKGroups(u32),
    /// `ANY CHEAPEST` (needs edge costs)
    AnyCheapest,
    /// `ALL CHEAPEST`
    AllCheapest,
    /// `CHEAPEST k`
    CheapestK(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathMode {
    Walk,
    Trail,
    Simple,
    Acyclic,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PathPattern {
    pub var: Option<String>,
    pub prefix: PathPrefix,
    pub mode: Option<PathMode>,
    /// `nodes.len() == edges.len() + 1`; `edges[i]` connects `nodes[i]` and `nodes[i+1]`.
    pub nodes: Vec<NodePattern>,
    pub edges: Vec<EdgePattern>,
    pub start: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NodePattern {
    pub var: Option<String>,
    /// Label disjunction (`:A|B`); `None` = no label given.
    pub labels: Option<Vec<String>>,
    pub where_: Option<Expr>,
    pub start: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// `-[]->`
    Right,
    /// `<-[]-`
    Left,
    /// `-[]-` (either direction)
    Any,
    /// `<-[]->` (edges in both directions must exist)
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quantifier {
    pub min: u32,
    /// `None` = unbounded.
    pub max: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EdgePattern {
    pub var: Option<String>,
    pub labels: Option<Vec<String>>,
    pub where_: Option<Expr>,
    /// `COST expr` inside the edge brackets (overrides the DDL cost column).
    pub cost: Option<Expr>,
    pub direction: Direction,
    pub quantifier: Option<Quantifier>,
    /// `->?` optional edge (LEFT JOIN).
    pub optional: bool,
    pub start: usize,
}
