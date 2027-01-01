//! Domain errors of the Graph Catalog. `Display` texts are user-facing and
//! stable: golden and differential tests compare them.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElementKind {
    Vertex,
    Edge,
}

impl fmt::Display for ElementKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ElementKind::Vertex => "vertex",
            ElementKind::Edge => "edge",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogError {
    /// The graph is not in the catalog; `existing` lists the graphs that are.
    GraphNotFound {
        name: String,
        existing: Vec<String>,
    },
    /// No graph was ever created in this database.
    NoCatalog {
        name: String,
    },
    GraphAlreadyExists {
        name: String,
    },
    DuplicateElementTable {
        kind: ElementKind,
        name: String,
    },
    DuplicateLabel {
        label: String,
    },
    DuplicateProperty {
        property: String,
        table: String,
    },
    /// `table` is already rendered (optionally `schema.table`).
    TableNotFound {
        table: String,
    },
    ColumnNotFound {
        column: String,
        table: String,
        available: Vec<String>,
    },
    VertexTableNotInGraph {
        name: String,
    },
    WithoutRowid {
        table: String,
    },
    TooManySubLabels,
    /// Any other violated definition rule (key inference, key arity, dangling edges).
    Invalid(String),
    /// The repository or schema port failed (opaque infrastructure message).
    Storage(String),
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use CatalogError::*;
        match self {
            GraphNotFound { name, existing } => {
                write!(f, "property graph {name} does not exist")?;
                if !existing.is_empty() {
                    write!(f, " (existing graphs: {})", existing.join(", "))?;
                }
                Ok(())
            }
            NoCatalog { name } => {
                write!(f, "property graph {name} does not exist (no graphs have been created in this database)")
            }
            GraphAlreadyExists { name } => write!(f, "property graph {name} already exists"),
            DuplicateElementTable { kind, name } => {
                write!(f, "{kind} table {name} is listed twice; use AS to give it another name")
            }
            DuplicateLabel { label } => write!(f, "label {label} is used by more than one element table"),
            DuplicateProperty { property, table } => {
                write!(f, "property {property} is defined twice for table {table}")
            }
            TableNotFound { table } => write!(f, "table {table} does not exist"),
            ColumnNotFound { column, table, available } => {
                write!(f, "column {column} does not exist in table {table} (columns: {})", available.join(", "))
            }
            VertexTableNotInGraph { name } => write!(f, "vertex table {name} is not part of the property graph"),
            WithoutRowid { table } => write!(f, "table {table} is a WITHOUT ROWID table; SQLitePGQ needs rowid tables"),
            TooManySubLabels => f.write_str("at most 63 sub-labels are supported"),
            Invalid(m) | Storage(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for CatalogError {}

impl From<CatalogError> for String {
    fn from(e: CatalogError) -> String {
        e.to_string()
    }
}
