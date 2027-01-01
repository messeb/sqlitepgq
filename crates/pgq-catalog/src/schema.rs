//! Port through which graph definitions read the database schema.

use crate::error::CatalogError;
use crate::model::{Endpoint, PropertyGraph};
use crate::names::{ColumnName, SchemaName, TableName};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnSchema {
    pub name: ColumnName,
    /// Declared type as written (may be empty).
    pub decl_type: String,
    /// 1-based position in the primary key, 0 if not part of it.
    pub pk: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableSchema {
    /// Canonical spelling of the table name.
    pub name: TableName,
    pub columns: Vec<ColumnSchema>,
    pub without_rowid: bool,
}

impl TableSchema {
    pub fn column_names(&self) -> Vec<String> {
        self.columns.iter().map(|c| c.name.to_string()).collect()
    }
    /// Primary-key columns in key order.
    pub fn primary_key(&self) -> Vec<&ColumnSchema> {
        let mut pks: Vec<&ColumnSchema> = self.columns.iter().filter(|c| c.pk > 0).collect();
        pks.sort_by_key(|c| c.pk);
        pks
    }
}

/// One column of a declared foreign key (`PRAGMA foreign_key_list` row).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignKeyColumn {
    /// Foreign-key id; columns of a composite key share it.
    pub id: i64,
    pub table: TableName,
    pub from: ColumnName,
    /// `None` = references the primary key of `table`.
    pub to: Option<ColumnName>,
}

pub trait SchemaIntrospector {
    /// Table (or view) with its columns. Fails with `TableNotFound`.
    fn table(&self, schema: Option<&SchemaName>, table: &str) -> Result<TableSchema, CatalogError>;
    fn foreign_keys(
        &self,
        schema: Option<&SchemaName>,
        table: &TableName,
    ) -> Result<Vec<ForeignKeyColumn>, CatalogError>;
    /// The first non-NULL key of `edge`'s endpoint that references no vertex
    /// row, rendered as a JSON array, or `None` if every key resolves.
    fn first_dangling_key(
        &self,
        graph: &PropertyGraph,
        edge: usize,
        endpoint: Endpoint<'_>,
    ) -> Result<Option<String>, CatalogError>;
}
