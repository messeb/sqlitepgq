//! `GraphCatalogRepository` on SQLite: the `_pgq_graph`, `_pgq_vertex`,
//! `_pgq_edge`, `_pgq_label` and `_pgq_meta` tables in `main`.
//!
//! The persisted format (columns, JSON encodings) is unchanged from earlier
//! versions; `ensure_schema` upgrades old catalogs in place.

use super::storage;
use pgq_catalog::{
    CatalogError, EdgeTable, GraphCatalogRepository, GraphName, GraphSummary, PropertyGraph, VertexTable, VertexTableId,
};
use rusqlite::{params, Connection, OptionalExtension};

type R<T> = Result<T, CatalogError>;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS main._pgq_graph(
  name TEXT PRIMARY KEY COLLATE NOCASE,
  ddl TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE IF NOT EXISTS main._pgq_vertex(
  graph TEXT NOT NULL COLLATE NOCASE,
  ord INTEGER NOT NULL,
  name TEXT NOT NULL,
  table_name TEXT NOT NULL,
  schema_name TEXT,
  label TEXT NOT NULL,
  key_cols TEXT NOT NULL,
  key_is_rowid INTEGER NOT NULL,
  properties TEXT NOT NULL,
  discriminator TEXT,
  PRIMARY KEY(graph, ord)
);
CREATE TABLE IF NOT EXISTS main._pgq_edge(
  graph TEXT NOT NULL COLLATE NOCASE,
  ord INTEGER NOT NULL,
  name TEXT NOT NULL,
  table_name TEXT NOT NULL,
  schema_name TEXT,
  label TEXT NOT NULL,
  src_vertex INTEGER NOT NULL,
  src_key TEXT NOT NULL,
  src_ref TEXT NOT NULL,
  dst_vertex INTEGER NOT NULL,
  dst_key TEXT NOT NULL,
  dst_ref TEXT NOT NULL,
  properties TEXT NOT NULL,
  cost TEXT,
  PRIMARY KEY(graph, ord)
);
CREATE TABLE IF NOT EXISTS main._pgq_meta(
  key TEXT PRIMARY KEY,
  value
);
CREATE TABLE IF NOT EXISTS main._pgq_label(
  graph TEXT NOT NULL COLLATE NOCASE,
  label TEXT NOT NULL COLLATE NOCASE,
  kind TEXT NOT NULL,
  element TEXT NOT NULL,
  PRIMARY KEY(graph, label, kind, element)
);
";

pub struct SqliteGraphCatalogRepository<'c> {
    conn: &'c Connection,
}

fn j<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap()
}

fn pj<T: serde::de::DeserializeOwned>(s: &str) -> rusqlite::Result<T> {
    serde_json::from_str(s)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))
}

impl<'c> SqliteGraphCatalogRepository<'c> {
    pub fn new(conn: &'c Connection) -> Self {
        SqliteGraphCatalogRepository { conn }
    }

    fn catalog_exists(&self) -> R<bool> {
        self.conn
            .query_row(
                "SELECT count(*) FROM main.sqlite_master WHERE type = 'table' AND name = '_pgq_graph'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .map_err(storage)
    }

    fn edge_has_cost_col(&self) -> R<bool> {
        self.conn
            .query_row("SELECT count(*) FROM pragma_table_info('_pgq_edge', 'main') WHERE name = 'cost'", [], |r| {
                r.get::<_, i64>(0)
            })
            .map(|n| n > 0)
            .map_err(storage)
    }

    /// Create the catalog tables, upgrading catalogs written by older versions.
    fn ensure_schema(&self) -> R<()> {
        self.conn.execute_batch(SCHEMA).map_err(storage)?;
        if !self.edge_has_cost_col()? {
            self.conn.execute_batch("ALTER TABLE main._pgq_edge ADD COLUMN cost TEXT").map_err(storage)?;
        }
        Ok(())
    }

    /// Bump the catalog revision (seen by every connection's plan cache).
    fn bump_rev(&self) -> R<()> {
        self.conn
            .execute(
                "INSERT INTO main._pgq_meta(key, value) VALUES ('rev', 1) ON CONFLICT(key) DO UPDATE SET value = value + 1",
                [],
            )
            .map(|_| ())
            .map_err(storage)
    }

    /// `(schema_version, catalog rev)`; validates cached plans across connections.
    pub fn validity(&self) -> (i64, i64) {
        let sv = self.conn.query_row("PRAGMA main.schema_version", [], |r| r.get::<_, i64>(0)).unwrap_or(-1);
        let rev = self
            .conn
            .query_row("SELECT value FROM main._pgq_meta WHERE key = 'rev'", [], |r| r.get::<_, i64>(0))
            .unwrap_or(-1);
        (sv, rev)
    }

    fn with_savepoint<T>(&self, f: impl FnOnce() -> R<T>) -> R<T> {
        // The outermost RELEASE commits and can fail (e.g. SQLITE_BUSY). The
        // savepoint then stays open and must be undone like any other failure.
        let owns_transaction = self.conn.is_autocommit();
        self.conn.execute_batch("SAVEPOINT pgq_catalog").map_err(storage)?;
        let result = f().and_then(|v| {
            self.conn.execute_batch("RELEASE pgq_catalog").map_err(storage)?;
            Ok(v)
        });
        if result.is_err() {
            let undo = if owns_transaction { "ROLLBACK" } else { "ROLLBACK TO pgq_catalog; RELEASE pgq_catalog" };
            let _ = self.conn.execute_batch(undo);
        }
        result
    }

    fn delete_rows(&self, name: &str) -> R<()> {
        self.ensure_schema()?;
        self.bump_rev()?;
        for t in ["_pgq_graph", "_pgq_vertex", "_pgq_edge", "_pgq_label"] {
            let col = if t == "_pgq_graph" { "name" } else { "graph" };
            self.conn.execute(&format!("DELETE FROM main.{t} WHERE {col} = ?1"), [name]).map_err(storage)?;
        }
        Ok(())
    }

    fn insert(&self, g: &PropertyGraph, ddl: &str) -> R<()> {
        let c = self.conn;
        let gname = g.name.as_str();
        self.bump_rev()?;
        c.execute("INSERT INTO main._pgq_graph(name, ddl) VALUES (?1, ?2)", params![gname, ddl.trim()])
            .map_err(storage)?;
        for (i, v) in g.vertices.iter().enumerate() {
            c.execute(
                "INSERT INTO main._pgq_vertex(graph, ord, name, table_name, schema_name, label, key_cols, key_is_rowid, properties, discriminator)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    gname,
                    i as i64,
                    v.name.as_str(),
                    v.table.as_str(),
                    v.schema.as_ref().map(|s| s.as_str()),
                    v.label.as_str(),
                    j(&v.key),
                    v.key_is_rowid,
                    j(&v.properties),
                    v.discriminator.as_ref().map(j)
                ],
            )
            .map_err(storage)?;
            c.execute(
                "INSERT OR IGNORE INTO main._pgq_label(graph, label, kind, element) VALUES (?1, ?2, 'vertex', ?3)",
                params![gname, v.label.as_str(), v.name.as_str()],
            )
            .map_err(storage)?;
            for s in v.discriminator.iter().flat_map(|d| d.sub_labels.iter()) {
                c.execute(
                    "INSERT OR IGNORE INTO main._pgq_label(graph, label, kind, element) VALUES (?1, ?2, 'sublabel', ?3)",
                    params![gname, s.as_str(), v.name.as_str()],
                )
                .map_err(storage)?;
            }
        }
        for (i, x) in g.edges.iter().enumerate() {
            c.execute(
                "INSERT INTO main._pgq_edge(graph, ord, name, table_name, schema_name, label, src_vertex, src_key, src_ref, dst_vertex, dst_key, dst_ref, properties, cost)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    gname,
                    i as i64,
                    x.name.as_str(),
                    x.table.as_str(),
                    x.schema.as_ref().map(|s| s.as_str()),
                    x.label.as_str(),
                    x.src.0 as i64,
                    j(&x.src_key),
                    j(&x.src_ref),
                    x.dst.0 as i64,
                    j(&x.dst_key),
                    j(&x.dst_ref),
                    j(&x.properties),
                    x.cost.as_ref().map(|s| s.as_str())
                ],
            )
            .map_err(storage)?;
            c.execute(
                "INSERT OR IGNORE INTO main._pgq_label(graph, label, kind, element) VALUES (?1, ?2, 'edge', ?3)",
                params![gname, x.label.as_str(), x.name.as_str()],
            )
            .map_err(storage)?;
        }
        Ok(())
    }

    fn names(&self) -> Vec<String> {
        self.conn
            .prepare("SELECT name FROM main._pgq_graph ORDER BY name")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .unwrap_or_default()
    }
}

impl GraphCatalogRepository for SqliteGraphCatalogRepository<'_> {
    fn exists(&self, name: &GraphName) -> R<bool> {
        if !self.catalog_exists()? {
            return Ok(false);
        }
        self.conn
            .query_row("SELECT count(*) FROM main._pgq_graph WHERE name = ?1", [name.as_str()], |r| r.get::<_, i64>(0))
            .map(|n| n > 0)
            .map_err(storage)
    }

    fn load(&self, name: &GraphName) -> R<PropertyGraph> {
        if !self.catalog_exists()? {
            return Err(CatalogError::NoCatalog { name: name.to_string() });
        }
        let gname: Option<String> = self
            .conn
            .query_row("SELECT name FROM main._pgq_graph WHERE name = ?1", [name.as_str()], |r| r.get(0))
            .optional()
            .map_err(storage)?;
        let Some(gname) = gname else {
            return Err(CatalogError::GraphNotFound { name: name.to_string(), existing: self.names() });
        };
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT name, table_name, schema_name, label, key_cols, key_is_rowid, properties, discriminator
                 FROM main._pgq_vertex WHERE graph = ?1 ORDER BY ord",
            )
            .map_err(storage)?;
        let vertices = st
            .query_map([&gname], |r| {
                Ok(VertexTable {
                    name: r.get::<_, String>(0)?.into(),
                    table: r.get::<_, String>(1)?.into(),
                    schema: r.get::<_, Option<String>>(2)?.map(Into::into),
                    label: r.get::<_, String>(3)?.into(),
                    key: pj(&r.get::<_, String>(4)?)?,
                    key_is_rowid: r.get(5)?,
                    properties: pj(&r.get::<_, String>(6)?)?,
                    discriminator: match r.get::<_, Option<String>>(7)? {
                        Some(s) => Some(pj(&s)?),
                        None => None,
                    },
                })
            })
            .map_err(storage)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(storage)?;
        let cost_col = if self.edge_has_cost_col()? { "cost" } else { "NULL" };
        let mut st = self
            .conn
            .prepare(&format!(
                "SELECT name, table_name, schema_name, label, src_vertex, src_key, src_ref, dst_vertex, dst_key, dst_ref, properties, {cost_col}
                 FROM main._pgq_edge WHERE graph = ?1 ORDER BY ord"
            ))
            .map_err(storage)?;
        let edges = st
            .query_map([&gname], |r| {
                Ok(EdgeTable {
                    name: r.get::<_, String>(0)?.into(),
                    table: r.get::<_, String>(1)?.into(),
                    schema: r.get::<_, Option<String>>(2)?.map(Into::into),
                    label: r.get::<_, String>(3)?.into(),
                    src: VertexTableId(r.get::<_, i64>(4)? as usize),
                    src_key: pj(&r.get::<_, String>(5)?)?,
                    src_ref: pj(&r.get::<_, String>(6)?)?,
                    dst: VertexTableId(r.get::<_, i64>(7)? as usize),
                    dst_key: pj(&r.get::<_, String>(8)?)?,
                    dst_ref: pj(&r.get::<_, String>(9)?)?,
                    properties: pj(&r.get::<_, String>(10)?)?,
                    cost: r.get::<_, Option<String>>(11)?.map(Into::into),
                })
            })
            .map_err(storage)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(storage)?;
        Ok(PropertyGraph { name: gname.into(), vertices, edges })
    }

    fn save(&self, graph: &PropertyGraph, ddl: &str, replace: bool) -> R<()> {
        self.with_savepoint(|| {
            self.ensure_schema()?;
            if replace {
                self.delete_rows(&graph.name)?;
            }
            self.insert(graph, ddl)
        })
    }

    fn delete(&self, name: &GraphName) -> R<bool> {
        if !self.exists(name)? {
            return Ok(false);
        }
        self.with_savepoint(|| self.delete_rows(name))?;
        Ok(true)
    }

    fn list(&self) -> R<Vec<GraphSummary>> {
        if !self.catalog_exists()? {
            return Ok(Vec::new());
        }
        let mut st = self
            .conn
            .prepare(
                "SELECT g.name,
                        (SELECT json_group_array(v.name) FROM (SELECT name FROM main._pgq_vertex WHERE graph = g.name ORDER BY ord) v),
                        (SELECT json_group_array(e.name) FROM (SELECT name FROM main._pgq_edge WHERE graph = g.name ORDER BY ord) e),
                        (SELECT json_group_array(l.label) FROM (SELECT label FROM main._pgq_label WHERE graph = g.name ORDER BY kind DESC, label) l),
                        g.ddl, g.created_at
                 FROM main._pgq_graph g ORDER BY g.name",
            )
            .map_err(storage)?;
        let rows = st
            .query_map([], |r| {
                Ok(GraphSummary {
                    name: r.get::<_, String>(0)?.into(),
                    vertex_tables: pj(&r.get::<_, String>(1)?)?,
                    edge_tables: pj(&r.get::<_, String>(2)?)?,
                    labels: pj(&r.get::<_, String>(3)?)?,
                    ddl: r.get(4)?,
                    created_at: r.get(5)?,
                })
            })
            .map_err(storage)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(storage)?;
        Ok(rows)
    }
}
