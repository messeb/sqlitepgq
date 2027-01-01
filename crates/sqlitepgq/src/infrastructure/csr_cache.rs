//! Per-connection cache of CSR adjacency structures built from edge-list SQL.
//!
//! The edge query returns `(from, to [, edge_id [, cost]])`. An entry is valid
//! while the connection's `total_changes()`, and the `data_version` (changes by
//! other connections) and `schema_version` of `main` and every attached database
//! are unchanged; otherwise it is rebuilt on next use. Graphs built inside an open transaction are not
//! cached (a ROLLBACK would leave them stale with an unchanged version).

use super::conn_state::{ConnState, CSR_CACHE_CAP};
use super::events::host_event_bus;
use pgq_catalog::{DataVersion, DomainEvent, EventPublisher};
use pgq_csr::{Csr, Searcher};
use pgq_planner::qi;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, Statement};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex};

pub struct CsrEntry {
    // NOTE: field order matters: `searcher` borrows `*csr` and must drop first.
    pub searcher: Mutex<Searcher<'static>>,
    pub csr: Box<Csr>,
    /// Edge ordinal -> edge id (third column, or the ordinal).
    pub eids: Vec<i64>,
    /// Edge ordinal -> cost (fourth column), if present.
    pub weights: Option<Vec<f64>>,
    /// Edge ordinal -> dense identity key (same edge id => same key); used for TRAIL.
    pub edge_keys: Vec<u32>,
    pub version: DataVersion,
    /// Key-space traversal: sorted rowids of the destination vertex table.
    /// Result rows whose destination is not in it are dropped, exactly like
    /// the join back to the vertex table that the key-space plan omits.
    pub targets: Option<Vec<i64>>,
}

impl CsrEntry {
    fn new(csr: Csr, eids: Vec<i64>, weights: Option<Vec<f64>>, version: DataVersion) -> CsrEntry {
        let mut dense: HashMap<i64, u32> = HashMap::with_capacity(eids.len());
        let edge_keys = eids
            .iter()
            .map(|e| {
                let n = dense.len() as u32;
                *dense.entry(*e).or_insert(n)
            })
            .collect();
        let csr = Box::new(csr);
        // SAFETY: the Box's heap allocation never moves and outlives `searcher`
        // because `searcher` is declared (and therefore dropped) first.
        let r: &'static Csr = unsafe { &*(csr.as_ref() as *const Csr) };
        CsrEntry { searcher: Mutex::new(r.searcher()), csr, eids, weights, edge_keys, version, targets: None }
    }

    /// Whether `v` may be reported as a destination (see `targets`).
    pub fn is_target(&self, v: i64) -> bool {
        self.targets.as_ref().is_none_or(|ts| ts.binary_search(&v).is_ok())
    }
}

/// Read the version counters of the connection and all of its databases.
pub fn version(conn: &Connection) -> Result<DataVersion, String> {
    let total = conn.total_changes() as i64;
    let dv: i64 = conn.query_row("PRAGMA main.data_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    let sv: i64 = conn.query_row("PRAGMA main.schema_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    let mut h = DefaultHasher::new();
    let mut dbs = conn.prepare_cached("PRAGMA database_list").map_err(|e| e.to_string())?;
    let mut rows = dbs.query([]).map_err(|e| e.to_string())?;
    while let Some(r) = rows.next().map_err(|e| e.to_string())? {
        let name: String = r.get(1).map_err(|e| e.to_string())?;
        if name == "main" {
            continue;
        }
        let file: Option<String> = r.get(2).map_err(|e| e.to_string())?;
        (&name, file).hash(&mut h);
        for pragma in ["data_version", "schema_version"] {
            let v: i64 = conn
                .query_row(&format!("PRAGMA {}.{pragma}", qi(&name)), [], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            v.hash(&mut h);
        }
    }
    Ok(DataVersion { total_changes: total, data_version: dv, schema_version: sv, attached: h.finish() })
}

fn num(v: ValueRef, what: &str) -> Result<Option<f64>, String> {
    match v {
        ValueRef::Null => Ok(None),
        ValueRef::Integer(i) => Ok(Some(i as f64)),
        ValueRef::Real(f) => Ok(Some(f)),
        _ => Err(format!("{what} must be numeric")),
    }
}

/// Publish `DataChanged` on the connection's event bus if the data version
/// moved since the last observation (the first observation is silent).
fn detect_change(state: &Arc<ConnState>, to: DataVersion) {
    if let Some(Some(from)) = state.observe_version(to) {
        host_event_bus(state).publish(&DomainEvent::DataChanged { from: Some(from), to });
    }
}

/// Prepare a query that must not write. `pgq_bfs` and `pgq_paths` accept SQL
/// text, so this keeps them from being used to run DML such as `DELETE ... RETURNING`.
fn prepare_read_only<'c>(conn: &'c Connection, sql: &str, what: &str) -> Result<Statement<'c>, String> {
    let st = conn.prepare(sql).map_err(|e| format!("pgq: cannot prepare {what} query: {e}"))?;
    if !st.readonly() {
        return Err(format!("pgq: the {what} query must be read-only"));
    }
    Ok(st)
}

/// The sorted rowids returned by a key-space target query.
fn rowid_set(conn: &Connection, sql: &str) -> Result<Vec<i64>, String> {
    let mut st = prepare_read_only(conn, sql, "vertex")?;
    let mut ids: Vec<i64> = st
        .query_map([], |r| r.get(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    if !ids.is_sorted() {
        ids.sort_unstable();
    }
    Ok(ids)
}

/// Get (or build) the CSR for an edge-list query. `targets_sql` is the vertex
/// rowid query of a key-space traversal. It is a separate argument and never
/// part of `edge_sql`, which contains user-supplied literals.
pub fn get(
    conn: &Connection,
    state: &Arc<ConnState>,
    edge_sql: &str,
    targets_sql: Option<&str>,
) -> Result<Arc<CsrEntry>, String> {
    let ver = version(conn)?;
    detect_change(state, ver);
    let key = (edge_sql.to_string(), targets_sql.map(str::to_string));
    if let Some(e) = state.csr.lock().unwrap_or_else(|p| p.into_inner()).get(&key) {
        if e.version == ver {
            return Ok(e.clone());
        }
    }
    // key-space traversal: results are restricted to keys with a vertex row
    let targets = targets_sql.map(|t| rowid_set(conn, t)).transpose()?;
    let mut st = prepare_read_only(conn, edge_sql, "edge")?;
    let ncol = st.column_count();
    let mut pairs: Vec<(i64, i64)> = Vec::new();
    let mut eids: Vec<i64> = Vec::new();
    let mut weights: Vec<f64> = Vec::new();
    let mut rows = st.query([]).map_err(|e| e.to_string())?;
    while let Some(r) = rows.next().map_err(|e| e.to_string())? {
        let f: Option<i64> = r.get(0).map_err(|e| e.to_string())?;
        let t: Option<i64> = r.get(1).map_err(|e| e.to_string())?;
        let id: Option<i64> = if ncol > 2 { r.get(2).map_err(|e| e.to_string())? } else { None };
        if let (Some(f), Some(t)) = (f, t) {
            if ncol > 3 {
                let w = num(r.get_ref(3).map_err(|e| e.to_string())?, "edge cost")?
                    .ok_or_else(|| format!("edge cost is NULL for edge {}", id.unwrap_or(eids.len() as i64)))?;
                if !w.is_finite() || w < 0.0 {
                    return Err(format!(
                        "edge cost must be finite and >= 0 (got {w} for edge {})",
                        id.unwrap_or(eids.len() as i64)
                    ));
                }
                weights.push(w);
            }
            pairs.push((f, t));
            eids.push(id.unwrap_or(eids.len() as i64));
        }
    }
    let csr = Csr::from_edges(pairs);
    let weights = if ncol > 3 { Some(weights) } else { None };
    let mut entry = CsrEntry::new(csr, eids, weights, ver);
    entry.targets = targets;
    let entry = Arc::new(entry);
    // total_changes() also counts changes that a later ROLLBACK undoes, so a
    // CSR built inside a transaction could look fresh afterwards: don't cache it.
    if !conn.is_autocommit() {
        return Ok(entry);
    }
    let mut c = state.csr.lock().unwrap_or_else(|p| p.into_inner());
    if c.len() >= CSR_CACHE_CAP {
        // drop stale entries first, then everything
        c.retain(|_, e| e.version == ver);
        if c.len() >= CSR_CACHE_CAP {
            c.clear();
        }
    }
    c.insert(key, entry.clone());
    Ok(entry)
}
