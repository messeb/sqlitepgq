//! `SchemaIntrospector` on SQLite: `sqlite_master`, `pragma_table_info`,
//! `pragma_foreign_key_list`, and the dangling-edge check.

use super::storage;
use pgq_catalog::{
    CatalogError, ColumnSchema, Endpoint, ForeignKeyColumn, PropertyGraph, SchemaIntrospector, SchemaName, TableName,
    TableSchema,
};
use pgq_planner::{qi, qtable};
use rusqlite::{params, Connection, OptionalExtension};

pub struct SqliteSchemaIntrospector<'c> {
    conn: &'c Connection,
}

impl<'c> SqliteSchemaIntrospector<'c> {
    pub fn new(conn: &'c Connection) -> Self {
        SqliteSchemaIntrospector { conn }
    }
}

fn schema_str(s: Option<&SchemaName>) -> String {
    s.map(|s| s.to_string()).unwrap_or_else(|| "main".into())
}

fn opt(s: &Option<SchemaName>) -> Option<String> {
    s.as_ref().map(|s| s.to_string())
}

impl SchemaIntrospector for SqliteSchemaIntrospector<'_> {
    fn table(&self, schema: Option<&SchemaName>, table: &str) -> Result<TableSchema, CatalogError> {
        let schema_s = schema_str(schema);
        let sql = format!(
            "SELECT name FROM {}.sqlite_master WHERE type IN ('table','view') AND name = ?1 COLLATE NOCASE",
            qi(&schema_s)
        );
        let name: String = self
            .conn
            .query_row(&sql, [table], |r| r.get::<_, String>(0))
            .optional()
            .map_err(storage)?
            .ok_or_else(|| CatalogError::TableNotFound { table: table.to_string() })?;
        let mut st =
            self.conn.prepare("SELECT name, type, pk FROM pragma_table_info(?1, ?2) ORDER BY cid").map_err(storage)?;
        let columns = st
            .query_map(params![name, schema_s], |r| {
                Ok(ColumnSchema {
                    name: r.get::<_, String>(0)?.into(),
                    decl_type: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    pk: r.get::<_, i64>(2)?.max(0) as u32,
                })
            })
            .map_err(storage)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(storage)?;
        if columns.is_empty() {
            return Err(CatalogError::TableNotFound {
                table: format!("{}{}", schema.map(|s| format!("{s}.")).unwrap_or_default(), name),
            });
        }
        let ddl: Option<String> = self
            .conn
            .query_row(
                &format!("SELECT sql FROM {}.sqlite_master WHERE type = 'table' AND name = ?1", qi(&schema_s)),
                [&name],
                |r| r.get(0),
            )
            .optional()
            .map_err(storage)?
            .flatten();
        let without_rowid =
            ddl.map(|s| s.to_uppercase().replace(char::is_whitespace, "").contains("WITHOUTROWID")).unwrap_or(false);
        Ok(TableSchema { name: name.into(), columns, without_rowid })
    }

    fn foreign_keys(
        &self,
        schema: Option<&SchemaName>,
        table: &TableName,
    ) -> Result<Vec<ForeignKeyColumn>, CatalogError> {
        let mut st = self
            .conn
            .prepare("SELECT id, \"table\", \"from\", \"to\" FROM pragma_foreign_key_list(?1, ?2) ORDER BY id, seq")
            .map_err(storage)?;
        let v = st
            .query_map(params![table.as_str(), schema_str(schema)], |r| {
                Ok(ForeignKeyColumn {
                    id: r.get(0)?,
                    table: r.get::<_, String>(1)?.into(),
                    from: r.get::<_, String>(2)?.into(),
                    to: r.get::<_, Option<String>>(3)?.map(Into::into),
                })
            })
            .map_err(storage)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(storage)?;
        Ok(v)
    }

    fn first_dangling_key(
        &self,
        g: &PropertyGraph,
        edge: usize,
        ep: Endpoint<'_>,
    ) -> Result<Option<String>, CatalogError> {
        let e = &g.edges[edge];
        let v = g.vertex(ep.vertex);
        let ea = qi("_e");
        let va = qi("_v");
        let cond: Vec<String> =
            ep.key.iter().zip(ep.refs).map(|(k, r)| format!("{va}.{} = {ea}.{}", qi(r), qi(k))).collect();
        let notnull: Vec<String> = ep.key.iter().map(|k| format!("{ea}.{} IS NOT NULL", qi(k))).collect();
        let sel: Vec<String> = ep.key.iter().map(|k| format!("{ea}.{}", qi(k))).collect();
        let sql = format!(
            "SELECT json_array({}) FROM {} AS {ea} WHERE {} AND NOT EXISTS (SELECT 1 FROM {} AS {va} WHERE {}) LIMIT 1",
            sel.join(", "),
            qtable(&opt(&e.schema), &e.table),
            notnull.join(" AND "),
            qtable(&opt(&v.schema), &v.table),
            cond.join(" AND ")
        );
        self.conn.query_row(&sql, [], |r| r.get(0)).optional().map_err(storage)
    }
}
