//! Per-connection state: engine setting, limits, plan cache and CSR cache.
//!
//! One `Arc<ConnState>` is created when the extension is registered on a
//! connection. Every SQL function closure and virtual-table module aux holds a
//! clone, so the state is dropped exactly when SQLite destroys those
//! registrations while closing the connection. There is no global map keyed by
//! the `sqlite3*` pointer, so a reused pointer can never see stale data.

use super::csr_cache::CsrEntry;
use super::SqliteGraphCatalogRepository;
use crate::application::{engine_name, plan_query};
use pgq_catalog::DataVersion;
use pgq_planner::{qi, qs, Engine, Options, Plan};
use rusqlite::Connection;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub const DEFAULT_MAX_PATHS: u64 = 1_000_000;
const PLAN_CACHE_CAP: usize = 256;
pub const CSR_CACHE_CAP: usize = 16;
/// Nested virtual-table calls allowed on one connection. A `graph_table` whose
/// query reads the table itself would otherwise overflow the stack.
const MAX_DEPTH: usize = 16;

/// Leaves the nesting level entered by [`ConnState::enter`] when dropped.
pub struct DepthGuard(Arc<ConnState>);

impl Drop for DepthGuard {
    fn drop(&mut self) {
        self.0.depth.fetch_sub(1, Ordering::Relaxed);
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub fn engine_code(e: Engine) -> u8 {
    match e {
        Engine::Auto => 0,
        Engine::Cte => 1,
        Engine::Csr => 2,
    }
}

pub fn engine_from_code(c: u8) -> Engine {
    match c {
        1 => Engine::Cte,
        2 => Engine::Csr,
        _ => Engine::Auto,
    }
}

/// A planned query plus the derived SQL used by the virtual tables.
pub struct CachedPlan {
    pub plan: Plan,
    /// `SELECT json_object(...) FROM (plan)`.
    pub json_sql: String,
    /// `SELECT "c1", "c2", ... FROM (plan)`; WHERE clauses are appended.
    pub cols_sql: String,
    validity: (i64, i64),
}

type CsrKey = (String, Option<String>);
type PlanKey = (String, String, u8);

#[derive(Default)]
struct PlanCache {
    map: HashMap<PlanKey, Arc<CachedPlan>>,
    order: VecDeque<PlanKey>,
}

pub struct ConnState {
    pub id: u64,
    engine: AtomicU8,
    max_paths: AtomicU64,
    plans: Mutex<PlanCache>,
    hits: AtomicU64,
    misses: AtomicU64,
    /// (edge_sql, targets_sql) -> CSR
    pub csr: Mutex<HashMap<CsrKey, Arc<CsrEntry>>>,
    /// Number of virtual-table callbacks currently on the stack.
    depth: AtomicUsize,
    /// Last data version seen by the CSR cache (source of `DataChanged`).
    last_version: Mutex<Option<DataVersion>>,
}

impl ConnState {
    pub fn new(engine: Engine) -> Arc<ConnState> {
        Arc::new(ConnState {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            engine: AtomicU8::new(engine_code(engine)),
            max_paths: AtomicU64::new(DEFAULT_MAX_PATHS),
            plans: Mutex::new(PlanCache::default()),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            csr: Mutex::new(HashMap::new()),
            depth: AtomicUsize::new(0),
            last_version: Mutex::new(None),
        })
    }

    /// Enter a virtual-table callback that runs SQL; an error if nested too deeply.
    pub fn enter(self: &Arc<Self>) -> Result<DepthGuard, String> {
        let guard = DepthGuard(self.clone());
        if self.depth.fetch_add(1, Ordering::Relaxed) >= MAX_DEPTH {
            return Err(format!(
                "pgq: graph queries are nested more than {MAX_DEPTH} levels deep (does a graph_table read itself?)"
            ));
        }
        Ok(guard)
    }

    pub fn engine(&self) -> Engine {
        engine_from_code(self.engine.load(Ordering::Relaxed))
    }

    pub fn set_engine(&self, e: Engine) {
        self.engine.store(engine_code(e), Ordering::Relaxed);
    }

    pub fn max_paths(&self) -> u64 {
        self.max_paths.load(Ordering::Relaxed)
    }

    pub fn set_max_paths(&self, n: u64) {
        self.max_paths.store(n, Ordering::Relaxed);
    }

    pub fn options(&self, engine: Option<Engine>) -> Options {
        Options { engine: engine.unwrap_or_else(|| self.engine()), ..Options::default() }
    }

    /// Plan `query` (cached). `graph` may be `None` when the query names it.
    pub fn plan(
        &self,
        conn: &Connection,
        graph: Option<&str>,
        query: &str,
        engine: Option<Engine>,
    ) -> Result<Arc<CachedPlan>, String> {
        let e = engine.unwrap_or_else(|| self.engine());
        let key: PlanKey =
            (graph.map(|g| g.to_ascii_lowercase()).unwrap_or_default(), query.to_string(), engine_code(e));
        let repo = SqliteGraphCatalogRepository::new(conn);
        let validity = repo.validity();
        {
            let c = self.plans.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(p) = c.map.get(&key) {
                if p.validity == validity {
                    self.hits.fetch_add(1, Ordering::Relaxed);
                    return Ok(p.clone());
                }
            }
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        let plan = plan_query(&repo, graph, query, &self.options(Some(e)))?;
        let parts: Vec<String> = plan
            .columns
            .iter()
            .map(|c| {
                // Subtypes do not survive materialized subqueries, so JSON
                // columns are re-tagged with json().
                let v = if c.json { format!("json({})", qi(&c.name)) } else { qi(&c.name) };
                format!("{}, {v}", qs(&c.name))
            })
            .collect();
        let json_sql = format!("SELECT json_object({}) FROM (\n{}\n)", parts.join(", "), plan.sql);
        let cols: Vec<String> = plan.columns.iter().map(|c| qi(&c.name)).collect();
        let cols_sql = format!("SELECT {} FROM (\n{}\n)", cols.join(", "), plan.sql);
        let entry = Arc::new(CachedPlan { plan, json_sql, cols_sql, validity });
        // Plans made inside a transaction may see catalog rows that a ROLLBACK
        // later removes while (schema_version, rev) return to earlier values,
        // so they are used once and not cached.
        if !conn.is_autocommit() {
            return Ok(entry);
        }
        let mut c = self.plans.lock().unwrap_or_else(|p| p.into_inner());
        if !c.map.contains_key(&key) {
            c.order.push_back(key.clone());
        }
        c.map.insert(key, entry.clone());
        while c.map.len() > PLAN_CACHE_CAP {
            match c.order.pop_front() {
                Some(k) => {
                    c.map.remove(&k);
                }
                None => break,
            }
        }
        Ok(entry)
    }

    pub fn stats_json(&self) -> String {
        let plans = self.plans.lock().unwrap_or_else(|p| p.into_inner()).map.len();
        let csr = self.csr.lock().unwrap_or_else(|p| p.into_inner());
        let csr_edges: usize = csr.values().map(|e| e.csr.num_edges()).sum();
        serde_json::json!({
            "plans": plans,
            "hits": self.hits.load(Ordering::Relaxed),
            "misses": self.misses.load(Ordering::Relaxed),
            "csr_graphs": csr.len(),
            "csr_edges": csr_edges,
            "engine": engine_name(self.engine()),
            "max_paths": self.max_paths(),
        })
        .to_string()
    }

    /// Drop cached plans for one graph (`None` = all graphs). Correctness does not
    /// depend on this (plans are validated by schema_version + catalog rev);
    /// it frees memory early, e.g. from a GraphDropped event.
    pub fn invalidate(&self, graph: Option<&str>) {
        let mut c = self.plans.lock().unwrap_or_else(|p| p.into_inner());
        match graph {
            None => {
                c.map.clear();
                c.order.clear();
            }
            Some(g) => {
                let g = g.to_ascii_lowercase();
                // plans keyed without a graph name resolve it from the query; drop those too
                c.map.retain(|k, _| !k.0.is_empty() && k.0 != g);
                let keep: std::collections::HashSet<PlanKey> = c.map.keys().cloned().collect();
                c.order.retain(|k| keep.contains(k));
            }
        }
    }

    /// Record the connection's current data version; returns the previous one
    /// if it differs (i.e. the data changed since the last observation).
    pub fn observe_version(&self, v: DataVersion) -> Option<Option<DataVersion>> {
        let mut last = self.last_version.lock().unwrap_or_else(|p| p.into_inner());
        if *last == Some(v) {
            return None;
        }
        Some(last.replace(v))
    }

    pub fn clear(&self) {
        let mut c = self.plans.lock().unwrap_or_else(|p| p.into_inner());
        c.map.clear();
        c.order.clear();
        self.csr.lock().unwrap_or_else(|p| p.into_inner()).clear();
        self.hits.store(0, Ordering::Relaxed);
        self.misses.store(0, Ordering::Relaxed);
    }
}
