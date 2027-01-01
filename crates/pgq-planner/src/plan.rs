//! The planner's output: one SQLite `SELECT` plus its column metadata.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    /// The value is JSON text (whole elements, element ids, path lists).
    pub json: bool,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub sql: String,
    pub columns: Vec<ColumnInfo>,
    /// Engines used by quantified edges, for diagnostics.
    pub uses_csr: bool,
    pub uses_cte: bool,
}
