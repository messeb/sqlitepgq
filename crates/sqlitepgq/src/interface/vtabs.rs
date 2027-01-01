//! Virtual tables: `graph_table_json`, `graph_table`, `pgq_graphs`, `pgq_bfs`.

use super::ffi::guard;
use crate::application::parse_engine;
use crate::catalog;
use crate::infrastructure::conn_state::ConnState;
use crate::infrastructure::csr_cache;
use crate::infrastructure::stream::RawStmt;
use pgq_planner::{qi, Engine};
use rusqlite::ffi;
use rusqlite::types::Value;
use rusqlite::vtab::{
    Context, CreateVTab, Filters, IndexConstraintOp, IndexInfo, Module, VTab, VTabConfig, VTabConnection, VTabCursor,
    VTabKind,
};
use rusqlite::{Connection, Error, Result};
use std::borrow::Cow;
use std::ffi::{c_int, CStr, CString};
use std::sync::Arc;

fn merr(msg: impl Into<String>) -> Error {
    Error::ModuleError(msg.into())
}

/// Borrow the connection behind a vtab (non-owning).
fn conn_of(db: *mut ffi::sqlite3) -> Result<Connection> {
    unsafe { Connection::from_handle(db) }
}

fn decl(sql: String) -> Result<Cow<'static, CStr>> {
    Ok(Cow::Owned(CString::new(sql).map_err(|e| merr(e.to_string()))?))
}

/// Undo SQL quoting of a module argument value (`'..'`, `".."`, `[..]`, `` `..` ``).
fn dequote(s: &str) -> String {
    let s = s.trim();
    let b = s.as_bytes();
    if b.len() >= 2 {
        let (q, close) = match b[0] {
            b'\'' => (b'\'', b'\''),
            b'"' => (b'"', b'"'),
            b'`' => (b'`', b'`'),
            b'[' => (b'[', b']'),
            _ => return s.to_string(),
        };
        if b[b.len() - 1] == close {
            let inner = &s[1..s.len() - 1];
            if q == close {
                let qc = q as char;
                return inner.replace(&format!("{qc}{qc}"), &qc.to_string());
            }
            return inner.to_string();
        }
    }
    s.to_string()
}

// ====================================================================== shared cursor

#[repr(C)]
pub struct RowsCursor {
    base: ffi::sqlite3_vtab_cursor,
    db: *mut ffi::sqlite3,
    state: Arc<ConnState>,
    /// Materialized rows (pgq_graphs, pgq_bfs) ...
    rows: Vec<Vec<Value>>,
    pos: usize,
    /// ... or a streaming statement (graph_table, graph_table_json).
    stmt: Option<RawStmt>,
    stmt_row: bool,
    /// For hidden argument columns: values echoed back.
    args: Vec<Value>,
    nvisible: usize,
    mode: CursorMode,
}

#[derive(Clone)]
enum CursorMode {
    Json,
    Table { graph: String, query: String, engine: Option<Engine>, ncols: usize },
    Graphs,
    Bfs,
    Paths,
}

impl RowsCursor {
    fn new(db: *mut ffi::sqlite3, state: Arc<ConnState>, nvisible: usize, mode: CursorMode) -> Self {
        RowsCursor {
            base: ffi::sqlite3_vtab_cursor::default(),
            db,
            state,
            rows: Vec::new(),
            pos: 0,
            stmt: None,
            stmt_row: false,
            args: Vec::new(),
            nvisible,
            mode,
        }
    }

    fn start_stmt(&mut self, sql: &str, params: &[Value]) -> Result<()> {
        let mut st = RawStmt::prepare(self.db, sql)?;
        for (i, v) in params.iter().enumerate() {
            st.bind(i, v)?;
        }
        self.stmt_row = st.step()?;
        self.stmt = Some(st);
        Ok(())
    }
}

unsafe impl VTabCursor for RowsCursor {
    fn filter(&mut self, idx_num: c_int, idx_str: Option<&CStr>, args: &Filters<'_>) -> Result<()> {
        let state = self.state.clone();
        guard("xFilter", || {
            let _depth = state.enter().map_err(merr)?;
            self.rows.clear();
            self.pos = 0;
            self.stmt = None;
            self.stmt_row = false;
            let vals: Vec<Value> = (0..args.len()).map(|i| args.get::<Value>(i)).collect::<Result<_>>()?;
            let conn = conn_of(self.db)?;
            match self.mode.clone() {
                CursorMode::Json => {
                    self.args = vals.clone();
                    let graph = match vals.first() {
                        Some(Value::Text(s)) => Some(s.clone()),
                        _ => None,
                    };
                    let query = match vals.get(1) {
                        Some(Value::Text(s)) => s.clone(),
                        _ => return Err(merr("graph_table_json(graph, query): query must be text")),
                    };
                    let engine = match vals.get(2) {
                        Some(Value::Text(s)) => Some(parse_engine(s).map_err(merr)?),
                        _ => None,
                    };
                    let cp = self.state.plan(&conn, graph.as_deref(), &query, engine).map_err(merr)?;
                    self.start_stmt(&cp.json_sql, &[])?;
                }
                CursorMode::Table { graph, query, engine, ncols } => {
                    let cp = self.state.plan(&conn, Some(&graph), &query, engine).map_err(merr)?;
                    let plan = &cp.plan;
                    if plan.columns.len() != ncols {
                        return Err(merr(format!(
                            "graph_table: the query now returns {} columns, but the virtual table was declared with {ncols}; recreate it",
                            plan.columns.len()
                        )));
                    }
                    let mut conds = Vec::new();
                    if let Some(s) = idx_str.and_then(|s| s.to_str().ok()) {
                        for (n, part) in s.split(',').filter(|p| !p.is_empty()).enumerate() {
                            let (col, op) = part.split_once(':').ok_or_else(|| merr("bad idx_str"))?;
                            let col: usize = col.parse().map_err(|_| merr("bad idx_str"))?;
                            let cname = qi(&plan.columns[col].name);
                            let p = n + 1;
                            // Unary plus removes the column's affinity, which the outer
                            // comparison does not have; COLLATE BINARY matches the outer
                            // collation (see best_index). `=` and `IS` accept a superset
                            // without them and stay index-friendly.
                            let c = match op {
                                "eq" => format!("{cname} = ?{p}"),
                                "gt" => format!("+{cname} COLLATE BINARY > ?{p}"),
                                "ge" => format!("+{cname} COLLATE BINARY >= ?{p}"),
                                "lt" => format!("+{cname} COLLATE BINARY < ?{p}"),
                                "le" => format!("+{cname} COLLATE BINARY <= ?{p}"),
                                "ne" => format!("+{cname} COLLATE BINARY <> ?{p}"),
                                "is" => format!("{cname} IS ?{p}"),
                                "like" => format!("{cname} LIKE ?{p}"),
                                "glob" => format!("{cname} GLOB ?{p}"),
                                _ => return Err(merr("bad idx_str op")),
                            };
                            conds.push(c);
                        }
                    }
                    let _ = idx_num;
                    let sql = if conds.is_empty() {
                        cp.cols_sql.clone()
                    } else {
                        format!("{} WHERE {}", cp.cols_sql, conds.join(" AND "))
                    };
                    self.start_stmt(&sql, &vals)?;
                }
                CursorMode::Graphs => {
                    let rows = catalog::list_graphs(&conn).map_err(merr)?;
                    self.rows = rows
                        .into_iter()
                        .map(|(a, b, c, d, e, f)| {
                            vec![
                                Value::Text(a),
                                Value::Text(b),
                                Value::Text(c),
                                Value::Text(d),
                                Value::Text(e),
                                Value::Text(f),
                            ]
                        })
                        .collect();
                }
                CursorMode::Bfs => {
                    let nargs = (idx_num & 0xff) as usize;
                    let target = if idx_num & 0x100 != 0 { vals.get(nargs).cloned() } else { None };
                    self.args = vals[..nargs.min(vals.len())].to_vec();
                    self.rows = bfs_rows(&conn, &self.state, &self.args, target)?;
                }
                CursorMode::Paths => {
                    let nargs = (idx_num & 0xff) as usize;
                    let target = if idx_num & 0x100 != 0 { vals.get(nargs).cloned() } else { None };
                    self.args = vals[..nargs.min(vals.len())].to_vec();
                    self.rows = paths_rows(&conn, &self.state, &self.args, target)?;
                }
            }
            Ok(())
        })
    }

    fn next(&mut self) -> Result<()> {
        self.pos += 1;
        if let Some(st) = self.stmt.as_mut() {
            let state = self.state.clone();
            let r = guard("xNext", || {
                let _depth = state.enter().map_err(merr)?;
                st.step()
            });
            self.stmt_row = r?;
        }
        Ok(())
    }

    fn eof(&self) -> bool {
        if self.stmt.is_some() {
            !self.stmt_row
        } else {
            self.pos >= self.rows.len()
        }
    }

    fn column(&self, ctx: &mut Context, i: c_int) -> Result<()> {
        guard("xColumn", || {
            let i = i as usize;
            if i < self.nvisible {
                if let Some(st) = &self.stmt {
                    return if self.stmt_row && i < st.ncols() {
                        ctx.set_result(st.column(i))
                    } else {
                        ctx.set_result(Value::Null)
                    };
                }
                match self.rows.get(self.pos).and_then(|r| r.get(i)) {
                    Some(v) => ctx.set_result(v),
                    None => ctx.set_result(Value::Null),
                }
            } else {
                match self.args.get(i - self.nvisible) {
                    Some(v) => ctx.set_result(v),
                    None => ctx.set_result(Value::Null),
                }
            }
        })
    }

    fn rowid(&self) -> Result<i64> {
        Ok(self.pos as i64 + 1)
    }
}

/// best_index for table-valued functions: hidden columns `first_hidden..first_hidden+n`
/// must be constrained with `=`; `required` of them are mandatory.
fn tvf_best_index(info: &mut IndexInfo, first_hidden: c_int, nhidden: usize, required: usize) -> Result<Option<c_int>> {
    let mut slots: Vec<Option<usize>> = vec![None; nhidden];
    let mut unusable = vec![false; nhidden];
    for (i, c) in info.constraints().enumerate() {
        let col = c.column();
        if col < first_hidden || (col - first_hidden) as usize >= nhidden {
            continue;
        }
        let h = (col - first_hidden) as usize;
        if c.operator() != IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_EQ {
            continue;
        }
        if c.is_usable() {
            slots[h] = Some(i);
        } else {
            unusable[h] = true;
        }
    }
    // arguments must be a prefix
    let mut n = 0;
    while n < nhidden && slots[n].is_some() {
        n += 1;
    }
    if n < required {
        if (0..required).any(|h| unusable[h]) {
            return Ok(None); // SQLITE_CONSTRAINT: try another join order
        }
        return Err(merr("missing required arguments to table-valued function"));
    }
    for (argv, slot) in slots.iter().take(n).enumerate() {
        let mut u = info.constraint_usage(slot.unwrap());
        u.set_argv_index(argv as c_int + 1);
        u.set_omit(true);
    }
    info.set_idx_num(n as c_int);
    info.set_estimated_cost(1000.0);
    info.set_estimated_rows(1000);
    Ok(Some(n as c_int))
}

// ====================================================================== graph_table_json

#[repr(C)]
pub struct JsonTab {
    base: ffi::sqlite3_vtab,
    db: *mut ffi::sqlite3,
    state: Arc<ConnState>,
}
unsafe impl Send for JsonTab {}

unsafe impl VTab for JsonTab {
    type Aux = Arc<ConnState>;
    type Cursor<'a> = RowsCursor;

    fn connect(
        db: &mut VTabConnection,
        aux: Option<&Arc<ConnState>>,
        _module: &str,
        _database: &str,
        _table: &str,
        _args: &[&str],
    ) -> Result<(Cow<'static, CStr>, Self)> {
        guard("graph_table_json xConnect", || {
            let h = unsafe { db.handle() };
            db.config(VTabConfig::DirectOnly)?;
            Ok((
                Cow::Borrowed(c"CREATE TABLE x(value, graph HIDDEN, query HIDDEN, engine HIDDEN)"),
                JsonTab { base: ffi::sqlite3_vtab::default(), db: h, state: state_of(aux)? },
            ))
        })
    }

    fn best_index(&self, info: &mut IndexInfo) -> Result<bool> {
        guard("graph_table_json xBestIndex", || Ok(tvf_best_index(info, 1, 3, 2)?.is_some()))
    }

    fn open(&self) -> Result<RowsCursor> {
        Ok(RowsCursor::new(self.db, self.state.clone(), 1, CursorMode::Json))
    }
}

impl CreateVTab for JsonTab {
    const KIND: VTabKind = VTabKind::EponymousOnly;
}

// ====================================================================== pgq_graphs

#[repr(C)]
pub struct GraphsTab {
    base: ffi::sqlite3_vtab,
    db: *mut ffi::sqlite3,
    state: Arc<ConnState>,
}
unsafe impl Send for GraphsTab {}

unsafe impl VTab for GraphsTab {
    type Aux = Arc<ConnState>;
    type Cursor<'a> = RowsCursor;

    fn connect(
        db: &mut VTabConnection,
        aux: Option<&Arc<ConnState>>,
        _module: &str,
        _database: &str,
        _table: &str,
        _args: &[&str],
    ) -> Result<(Cow<'static, CStr>, Self)> {
        guard("pgq_graphs xConnect", || {
            let h = unsafe { db.handle() };
            Ok((
                Cow::Borrowed(c"CREATE TABLE x(name, vertex_tables, edge_tables, labels, ddl, created_at)"),
                GraphsTab { base: ffi::sqlite3_vtab::default(), db: h, state: state_of(aux)? },
            ))
        })
    }

    fn best_index(&self, info: &mut IndexInfo) -> Result<bool> {
        info.set_estimated_cost(10.0);
        Ok(true)
    }

    fn open(&self) -> Result<RowsCursor> {
        Ok(RowsCursor::new(self.db, self.state.clone(), 6, CursorMode::Graphs))
    }
}

impl CreateVTab for GraphsTab {
    const KIND: VTabKind = VTabKind::EponymousOnly;
}

// ====================================================================== graph_table

#[repr(C)]
pub struct GraphTableTab {
    base: ffi::sqlite3_vtab,
    db: *mut ffi::sqlite3,
    state: Arc<ConnState>,
    graph: String,
    query: String,
    engine: Option<Engine>,
    ncols: usize,
}
unsafe impl Send for GraphTableTab {}

unsafe impl VTab for GraphTableTab {
    type Aux = Arc<ConnState>;
    type Cursor<'a> = RowsCursor;

    fn connect(
        db: &mut VTabConnection,
        aux: Option<&Arc<ConnState>>,
        _module: &str,
        _database: &str,
        _table: &str,
        args: &[&str],
    ) -> Result<(Cow<'static, CStr>, Self)> {
        guard("graph_table xConnect", || {
            let h = unsafe { db.handle() };
            // like the other query modules: not from views or triggers of an untrusted schema
            db.config(VTabConfig::DirectOnly)?;
            let mut graph = None;
            let mut query = None;
            let mut engine = None;
            for a in args.iter() {
                let (k, v) = a.split_once('=').ok_or_else(|| {
                    merr(format!("graph_table: expected key = value arguments (graph = ..., query = '...'), got '{a}'"))
                })?;
                let v = dequote(v);
                match k.trim().to_ascii_lowercase().as_str() {
                    "graph" => graph = Some(v),
                    "query" => query = Some(v),
                    "engine" => engine = Some(parse_engine(&v).map_err(merr)?),
                    other => {
                        return Err(merr(format!(
                            "graph_table: unknown argument '{other}' (expected graph, query, engine)"
                        )))
                    }
                }
            }
            let query = query.ok_or_else(|| merr("graph_table: missing argument query = '...'"))?;
            let conn = conn_of(h)?;
            let state = state_of(aux)?;
            let cp = state.plan(&conn, graph.as_deref(), &query, engine).map_err(merr)?;
            let plan = &cp.plan;
            let graph = match graph {
                Some(g) => g,
                None => pgq_parser::parse_query(&query).ok().and_then(|q| q.graph).unwrap_or_default(),
            };
            let cols: Vec<String> = plan.columns.iter().map(|c| qi(&c.name)).collect();
            let sql = format!("CREATE TABLE x({})", cols.join(", "));
            Ok((
                decl(sql)?,
                GraphTableTab {
                    base: ffi::sqlite3_vtab::default(),
                    db: h,
                    state: state_of(aux)?,
                    graph,
                    query,
                    engine,
                    ncols: plan.columns.len(),
                },
            ))
        })
    }

    fn best_index(&self, info: &mut IndexInfo) -> Result<bool> {
        guard("graph_table xBestIndex", || {
            let mut parts = Vec::new();
            let mut used = Vec::new();
            for (i, c) in info.constraints().enumerate() {
                if !c.is_usable() || c.column() < 0 {
                    continue;
                }
                // The inner query compares with BINARY; under another collation it
                // would drop rows that SQLite's own re-check can no longer restore.
                if !info.collation(i)?.eq_ignore_ascii_case("BINARY") {
                    continue;
                }
                let op = match c.operator() {
                    IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_EQ => "eq",
                    IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_GT => "gt",
                    IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_GE => "ge",
                    IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_LT => "lt",
                    IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_LE => "le",
                    IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_NE => "ne",
                    IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_IS => "is",
                    IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_LIKE => "like",
                    IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_GLOB => "glob",
                    _ => continue,
                };
                parts.push(format!("{}:{op}", c.column()));
                used.push((i, op == "eq"));
            }
            let neq = used.iter().filter(|u| u.1).count();
            for (n, (i, _)) in used.iter().enumerate() {
                let mut u = info.constraint_usage(*i);
                u.set_argv_index(n as c_int + 1);
                // SQLite re-checks the constraint; pushdown is an optimisation only.
                u.set_omit(false);
            }
            info.set_idx_str(&parts.join(","))?;
            info.set_idx_num(used.len() as c_int);
            let cost = 1_000_000.0 / (1.0 + 10.0 * neq as f64 + (used.len() - neq) as f64);
            info.set_estimated_cost(cost);
            info.set_estimated_rows((cost / 10.0) as i64 + 1);
            Ok(true)
        })
    }

    fn open(&self) -> Result<RowsCursor> {
        Ok(RowsCursor::new(
            self.db,
            self.state.clone(),
            self.ncols,
            CursorMode::Table {
                graph: self.graph.clone(),
                query: self.query.clone(),
                engine: self.engine,
                ncols: self.ncols,
            },
        ))
    }
}

impl CreateVTab for GraphTableTab {
    const KIND: VTabKind = VTabKind::Default;
}

// ====================================================================== pgq_bfs

#[repr(C)]
pub struct BfsTab {
    base: ffi::sqlite3_vtab,
    db: *mut ffi::sqlite3,
    state: Arc<ConnState>,
}
unsafe impl Send for BfsTab {}

unsafe impl VTab for BfsTab {
    type Aux = Arc<ConnState>;
    type Cursor<'a> = RowsCursor;

    fn connect(
        db: &mut VTabConnection,
        aux: Option<&Arc<ConnState>>,
        _module: &str,
        _database: &str,
        _table: &str,
        _args: &[&str],
    ) -> Result<(Cow<'static, CStr>, Self)> {
        guard("pgq_bfs xConnect", || {
            let h = unsafe { db.handle() };
            db.config(VTabConfig::DirectOnly)?;
            Ok((
                Cow::Borrowed(c"CREATE TABLE x(d, len, vertices, edges, edge_sql HIDDEN, source HIDDEN, min_len HIDDEN, max_len HIDDEN, want_paths HIDDEN, id_div HIDDEN, targets_sql HIDDEN)"),
                BfsTab { base: ffi::sqlite3_vtab::default(), db: h, state: state_of(aux)? },
            ))
        })
    }

    fn best_index(&self, info: &mut IndexInfo) -> Result<bool> {
        guard("pgq_bfs xBestIndex", || {
            let Some(n) = tvf_best_index(info, 4, 7, 2)? else {
                return Ok(false);
            };
            // Optional pushdown of `d = ?` (single target: early-exit search).
            let mut d_slot = None;
            for (i, c) in info.constraints().enumerate() {
                if c.column() == 0
                    && c.is_usable()
                    && c.operator() == IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_EQ
                    && d_slot.is_none()
                {
                    d_slot = Some(i);
                }
            }
            if let Some(i) = d_slot {
                let mut u = info.constraint_usage(i);
                u.set_argv_index(n + 1);
                u.set_omit(true);
                info.set_idx_num(n | 0x100);
                info.set_estimated_cost(10.0);
                info.set_estimated_rows(1);
            }
            Ok(true)
        })
    }

    fn open(&self) -> Result<RowsCursor> {
        Ok(RowsCursor::new(self.db, self.state.clone(), 4, CursorMode::Bfs))
    }
}

impl CreateVTab for BfsTab {
    const KIND: VTabKind = VTabKind::EponymousOnly;
}

fn int_arg(vals: &[Value], i: usize, default: i64) -> Result<i64> {
    match vals.get(i) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Integer(n)) => Ok(*n),
        Some(Value::Real(f)) => Ok(*f as i64),
        Some(_) => Err(merr(format!("pgq_bfs: argument {} must be an integer", i + 1))),
    }
}

/// `min_len` (argument 3, default 1) and `max_len` (argument 4, negative = unbounded).
fn length_bounds(vals: &[Value]) -> Result<(u32, u32)> {
    let bound = |name: &str, n: i64| {
        u32::try_from(n)
            .ok()
            .filter(|n| *n < pgq_csr::UNBOUNDED)
            .ok_or_else(|| merr(format!("pgq: {name} {n} is too large")))
    };
    let min = bound("min_len", int_arg(vals, 2, 1)?.max(0))?;
    let max = match int_arg(vals, 3, -1)? {
        n if n < 0 => pgq_csr::UNBOUNDED,
        n => bound("max_len", n)?,
    };
    Ok((min, max))
}

/// The optional `targets_sql` argument.
fn targets_arg(vals: &[Value], i: usize) -> Result<Option<&str>> {
    match vals.get(i) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Text(s)) => Ok(Some(s)),
        Some(_) => Err(merr("pgq: targets_sql must be text")),
    }
}

fn bfs_rows(
    conn: &Connection,
    state: &Arc<ConnState>,
    vals: &[Value],
    target: Option<Value>,
) -> Result<Vec<Vec<Value>>> {
    let edge_sql = match vals.first() {
        Some(Value::Text(s)) => s.clone(),
        _ => return Err(merr("pgq_bfs(edge_sql, source, ...): edge_sql must be text")),
    };
    let source = match vals.get(1) {
        Some(Value::Integer(n)) => *n,
        Some(Value::Null) | None => return Ok(Vec::new()),
        Some(_) => return Err(merr("pgq_bfs: source must be an integer node id")),
    };
    let target = match target {
        None => None,
        Some(Value::Integer(t)) => Some(t),
        Some(Value::Real(f)) if f.fract() == 0.0 => Some(f as i64),
        Some(_) => return Ok(Vec::new()), // NULL / non-integer target matches nothing
    };
    let (min, max) = length_bounds(vals)?;
    let want_paths = int_arg(vals, 4, 0)? != 0;
    let div = int_arg(vals, 5, 1)?.max(1);
    if min > max {
        return Ok(Vec::new());
    }
    let entry = csr_cache::get(conn, state, &edge_sql, targets_arg(vals, 6)?).map_err(merr)?;
    let mut out = Vec::new();
    if !entry.csr.contains(source) {
        if min == 0 && target.is_none_or(|t| t == source) {
            let p = if want_paths { Value::Text("[]".into()) } else { Value::Null };
            out.push(vec![Value::Integer(source), Value::Integer(0), p.clone(), p]);
        }
        return Ok(out);
    }
    let fmt = |verts: &[i64], edges: &[usize]| -> (Value, Value) {
        let vs: Vec<String> = verts.iter().skip(1).map(|x| x.div_euclid(div).to_string()).collect();
        let es: Vec<String> = edges.iter().map(|e| entry.eids[*e].to_string()).collect();
        (Value::Text(format!("[{}]", vs.join(","))), Value::Text(format!("[{}]", es.join(","))))
    };
    let mut s = entry.searcher.lock().unwrap_or_else(|p| p.into_inner());
    match (target, want_paths) {
        (Some(t), true) => {
            if let Some((verts, edges)) = s.shortest_walk_path(source, t, min, max) {
                let (vj, ej) = fmt(&verts, &edges);
                out.push(vec![Value::Integer(t), Value::Integer(edges.len() as i64), vj, ej]);
            }
        }
        (Some(t), false) => {
            if let Some(len) = s.shortest_walk_len(source, t, min, max) {
                out.push(vec![Value::Integer(t), Value::Integer(len as i64), Value::Null, Value::Null]);
            }
        }
        (None, true) => {
            for (v, len, verts, edges) in s.shortest_walks_with_paths(source, min, max) {
                let (vj, ej) = fmt(&verts, &edges);
                out.push(vec![Value::Integer(v), Value::Integer(len as i64), vj, ej]);
            }
        }
        (None, false) => {
            for (v, len) in s.shortest_walks(source, min, max) {
                out.push(vec![Value::Integer(v), Value::Integer(len as i64), Value::Null, Value::Null]);
            }
        }
    }
    drop(s);
    if entry.targets.is_some() {
        out.retain(|row| matches!(row[0], Value::Integer(v) if entry.is_target(v)));
    }
    Ok(out)
}

// ====================================================================== pgq_paths

/// `pgq_paths(edge_sql, source, min_len, max_len, mode, selector, k, want_paths, id_div, edge_div, targets_sql)`:
/// path selectors (ALL / ANY / SHORTEST / CHEAPEST variants) x path modes over the CSR.
#[repr(C)]
pub struct PathsTab {
    base: ffi::sqlite3_vtab,
    db: *mut ffi::sqlite3,
    state: Arc<ConnState>,
}
unsafe impl Send for PathsTab {}

unsafe impl VTab for PathsTab {
    type Aux = Arc<ConnState>;
    type Cursor<'a> = RowsCursor;

    fn connect(
        db: &mut VTabConnection,
        aux: Option<&Arc<ConnState>>,
        _module: &str,
        _database: &str,
        _table: &str,
        _args: &[&str],
    ) -> Result<(Cow<'static, CStr>, Self)> {
        guard("pgq_paths xConnect", || {
            let h = unsafe { db.handle() };
            db.config(VTabConfig::DirectOnly)?;
            Ok((
                Cow::Borrowed(c"CREATE TABLE x(d, len, cost, vertices, edges, edge_sql HIDDEN, source HIDDEN, min_len HIDDEN, max_len HIDDEN, mode HIDDEN, selector HIDDEN, k HIDDEN, want_paths HIDDEN, id_div HIDDEN, edge_div HIDDEN, targets_sql HIDDEN)"),
                PathsTab { base: ffi::sqlite3_vtab::default(), db: h, state: state_of(aux)? },
            ))
        })
    }

    fn best_index(&self, info: &mut IndexInfo) -> Result<bool> {
        guard("pgq_paths xBestIndex", || {
            let Some(n) = tvf_best_index(info, 5, 11, 2)? else {
                return Ok(false);
            };
            let mut d_slot = None;
            for (i, c) in info.constraints().enumerate() {
                if c.column() == 0
                    && c.is_usable()
                    && c.operator() == IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_EQ
                    && d_slot.is_none()
                {
                    d_slot = Some(i);
                }
            }
            if let Some(i) = d_slot {
                let mut u = info.constraint_usage(i);
                u.set_argv_index(n + 1);
                u.set_omit(true);
                info.set_idx_num(n | 0x100);
                info.set_estimated_cost(10.0);
                info.set_estimated_rows(1);
            }
            Ok(true)
        })
    }

    fn open(&self) -> Result<RowsCursor> {
        Ok(RowsCursor::new(self.db, self.state.clone(), 5, CursorMode::Paths))
    }
}

impl CreateVTab for PathsTab {
    const KIND: VTabKind = VTabKind::EponymousOnly;
}

fn parse_selector(name: &str, k: u32) -> Result<pgq_csr::Selector> {
    use pgq_csr::Selector as S;
    Ok(match name.to_ascii_lowercase().as_str() {
        "all" => S::All,
        "any" => S::Any,
        "any_k" => S::AnyK(k),
        "any_shortest" => S::AnyShortest,
        "all_shortest" => S::AllShortest,
        "shortest_k" => S::ShortestK(k),
        "shortest_k_groups" => S::ShortestKGroups(k),
        "any_cheapest" => S::AnyCheapest,
        "all_cheapest" => S::AllCheapest,
        "cheapest_k" => S::CheapestK(k),
        other => return Err(merr(format!("pgq_paths: unknown selector {other:?}"))),
    })
}

fn parse_mode(name: &str) -> Result<pgq_csr::PathMode> {
    use pgq_csr::PathMode as M;
    Ok(match name.to_ascii_lowercase().as_str() {
        "walk" => M::Walk,
        "trail" => M::Trail,
        "acyclic" => M::Acyclic,
        "simple" => M::Simple,
        other => return Err(merr(format!("pgq_paths: unknown path mode {other:?}"))),
    })
}

fn text_arg(vals: &[Value], i: usize, default: &str) -> Result<String> {
    match vals.get(i) {
        None | Some(Value::Null) => Ok(default.to_string()),
        Some(Value::Text(s)) => Ok(s.clone()),
        Some(_) => Err(merr(format!("pgq_paths: argument {} must be text", i + 1))),
    }
}

fn paths_rows(
    conn: &Connection,
    state: &Arc<ConnState>,
    vals: &[Value],
    target: Option<Value>,
) -> Result<Vec<Vec<Value>>> {
    use std::fmt::Write;
    let edge_sql = match vals.first() {
        Some(Value::Text(s)) => s.clone(),
        _ => return Err(merr("pgq_paths(edge_sql, source, ...): edge_sql must be text")),
    };
    let source = match vals.get(1) {
        Some(Value::Integer(n)) => *n,
        Some(Value::Null) | None => return Ok(Vec::new()),
        Some(_) => return Err(merr("pgq_paths: source must be an integer node id")),
    };
    let target = match target {
        None => None,
        Some(Value::Integer(t)) => Some(t),
        Some(Value::Real(f)) if f.fract() == 0.0 => Some(f as i64),
        Some(_) => return Ok(Vec::new()),
    };
    let (min, max) = length_bounds(vals)?;
    let mode = parse_mode(&text_arg(vals, 4, "walk")?)?;
    let k = int_arg(vals, 6, 1)?.clamp(0, u32::MAX as i64) as u32;
    let selector = parse_selector(&text_arg(vals, 5, "any_shortest")?, k)?;
    let want_paths = int_arg(vals, 7, 0)? != 0;
    let div = int_arg(vals, 8, 1)?.max(1);
    let ediv = int_arg(vals, 9, 1)?.max(1);
    if min > max {
        return Ok(Vec::new());
    }
    let entry = csr_cache::get(conn, state, &edge_sql, targets_arg(vals, 10)?).map_err(merr)?;
    let mut out = Vec::new();
    if !entry.csr.contains(source) {
        // an isolated start vertex only has the empty path
        if min == 0 && target.is_none_or(|t| t == source) {
            let p = if want_paths { Value::Text("[]".into()) } else { Value::Null };
            out.push(vec![Value::Integer(source), Value::Integer(0), Value::Real(0.0), p.clone(), p]);
        }
        return Ok(out);
    }
    let spec = pgq_csr::PathSpec {
        min,
        max,
        mode,
        selector,
        target,
        weights: entry.weights.as_deref(),
        edge_keys: Some(&entry.edge_keys),
        limit: state.max_paths() as usize,
    };
    let rows = {
        let mut s = entry.searcher.lock().unwrap_or_else(|p| p.into_inner());
        s.paths(source, &spec).map_err(|e| match e {
            pgq_csr::PathError::LimitExceeded(n) => merr(format!(
                "pgq: path result limit of {n} paths per source exceeded; raise it with pgq_config('max_paths', n) or bound the query"
            )),
            pgq_csr::PathError::MissingWeights => merr("pgq: a CHEAPEST selector needs edge costs (COST in the DDL or the edge pattern)"),
            other => merr(format!("pgq: {other}")),
        })?
    };
    let mut buf = String::new();
    for r in rows.into_iter().filter(|r| entry.is_target(r.dst)) {
        let (vj, ej) = if want_paths {
            buf.clear();
            buf.push('[');
            for (i, v) in r.verts.iter().skip(1).enumerate() {
                if i > 0 {
                    buf.push(',');
                }
                let _ = write!(buf, "{}", v.div_euclid(div));
            }
            buf.push(']');
            let vj = Value::Text(buf.clone());
            buf.clear();
            buf.push('[');
            for (i, e) in r.edges.iter().enumerate() {
                if i > 0 {
                    buf.push(',');
                }
                let _ = write!(buf, "{}", entry.eids[*e].div_euclid(ediv));
            }
            buf.push(']');
            (vj, Value::Text(buf.clone()))
        } else {
            (Value::Null, Value::Null)
        };
        let cost = if entry.weights.is_some() { Value::Real(r.cost) } else { Value::Integer(r.len as i64) };
        out.push(vec![Value::Integer(r.dst), Value::Integer(r.len as i64), cost, vj, ej]);
    }
    Ok(out)
}

fn state_of(aux: Option<&Arc<ConnState>>) -> Result<Arc<ConnState>> {
    aux.cloned().ok_or_else(|| merr("sqlitepgq: module registered without connection state"))
}

pub fn register(conn: &Connection, st: Arc<ConnState>) -> Result<()> {
    {
        const M: Module<JsonTab> = Module::eponymous_only_module();
        conn.create_module(c"graph_table_json", &M, Some(st.clone()))?;
    }
    {
        const M: Module<GraphsTab> = Module::eponymous_only_module();
        conn.create_module(c"pgq_graphs", &M, Some(st.clone()))?;
    }
    {
        const M: Module<GraphTableTab> = Module::read_only_module();
        conn.create_module(c"graph_table", &M, Some(st.clone()))?;
    }
    {
        const M: Module<BfsTab> = Module::eponymous_only_module();
        conn.create_module(c"pgq_bfs", &M, Some(st.clone()))?;
    }
    {
        const M: Module<PathsTab> = Module::eponymous_only_module();
        conn.create_module(c"pgq_paths", &M, Some(st))?;
    }
    Ok(())
}
