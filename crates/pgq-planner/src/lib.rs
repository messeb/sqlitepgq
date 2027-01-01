//! # pgq-planner
//!
//! Binds a parsed SQL/PGQ graph-table query ([`pgq_parser::GraphTableQuery`])
//! against a resolved property graph ([`Graph`]) and generates a single
//! SQLite `SELECT` statement:
//!
//! * fixed-length patterns become a chain of joins over the vertex and edge
//!   tables (SQLite's planner and indexes do the work);
//! * quantified edges (`{n,m}`, `*`, `+`) become either a `WITH RECURSIVE`
//!   subquery with a depth bound and a cycle guard, or a call to the
//!   `pgq_bfs(...)` table-valued function (native CSR BFS), chosen by
//!   [`Engine`];
//! * label disjunctions / unlabeled elements that resolve to several tables
//!   become a `UNION ALL` of one branch per table combination.
//!
//! Semantics follow DuckPGQ: a quantified edge yields one row per
//! (source, destination) pair, using the shortest walk whose length lies in
//! the bounds (vertices may repeat).
//!
//! ## Modules
//!
//! - [`catalog`]: the Graph Catalog model (re-exported from `pgq-catalog`);
//! - [`options`], [`plan`], [`error`]: the planner's public value types;
//! - `binder`: variables and label/table resolution;
//! - `scope`: expressions, properties and path functions;
//! - `render`: SQL generation per table combination;
//! - [`sql`]: quoting helpers.

pub mod catalog;
pub mod error;
pub mod options;
pub mod plan;
pub mod sql;

mod binder;
mod render;
mod scope;

pub use catalog::*;
pub use error::PlanError;
pub use options::{Engine, Options};
pub use plan::{ColumnInfo, Plan};
pub use render::TARGETS_MARKER;

pub(crate) use binder::*;
pub(crate) use error::err;
pub(crate) use render::*;
pub(crate) use scope::*;

use pgq_parser::{ColumnItem, Direction, GraphTableQuery, PathMode, PathPrefix, Tok};
use std::collections::{HashMap, HashSet};

/// Parse and plan in one step. Parse errors are rendered with position info.
pub fn plan_text(g: &Graph, query: &str, opts: &Options) -> Result<Plan, PlanError> {
    let q = pgq_parser::parse_query(query).map_err(|e| PlanError(e.to_string()))?;
    if let Some(name) = &q.graph {
        if !name.eq_ignore_ascii_case(&g.name) {
            return err(format!("query names property graph '{name}' but was run against '{}'", g.name));
        }
    }
    plan(g, &q, opts)
}

pub fn plan(g: &Graph, q: &GraphTableQuery, opts: &Options) -> Result<Plan, PlanError> {
    let mut b = Binder {
        g,
        vars: HashMap::new(),
        order: Vec::new(),
        edges: Vec::new(),
        paths: HashMap::new(),
        full_paths: HashSet::new(),
        cost_paths: HashSet::new(),
        patterns: Vec::new(),
        pmodes: Vec::new(),
        vcands: HashMap::new(),
        ecands: Vec::new(),
    };
    let mut anon = 0usize;
    for p in &q.patterns {
        let pmode = p.mode.clone().unwrap_or(PathMode::Walk);
        let nquant = p.edges.iter().filter(|e| e.quantifier.is_some()).count();
        let special = p.prefix != PathPrefix::None || pmode != PathMode::Walk;
        if special && nquant > 1 {
            return err(format!(
                "a path pattern with a path selector or mode ({}) may contain at most one quantified edge",
                prefix_name(&p.prefix, &pmode)
            ));
        }
        if nquant == 0 {
            match p.prefix {
                PathPrefix::None | PathPrefix::All | PathPrefix::AllShortest | PathPrefix::ShortestKGroups(_) => {}
                ref other => {
                    return err(format!(
                    "path selector {} needs a quantified edge in the pattern (write -[e]->{{1,1}} for a single edge)",
                    prefix_name(other, &pmode)
                ))
                }
            }
        }
        if matches!(
            p.prefix,
            PathPrefix::AnyK(0) | PathPrefix::ShortestK(0) | PathPrefix::ShortestKGroups(0) | PathPrefix::CheapestK(0)
        ) {
            return err("the path count of a selector must be at least 1");
        }
        let mut nkeys = Vec::new();
        let mut ekeys = Vec::new();
        for n in &p.nodes {
            nkeys.push(b.add_var(
                &n.var,
                Kind::Vertex,
                &n.labels,
                n.where_.as_ref().map(|e| e.toks.clone()),
                &mut anon,
            )?);
        }
        for (i, e) in p.edges.iter().enumerate() {
            if e.quantifier.is_some() && e.direction == Direction::Both {
                return err("the both-directions edge <-[]-> cannot be quantified");
            }
            if e.optional && i + 1 != p.edges.len() {
                return err("an optional edge must be the last edge of its path pattern");
            }
            if e.optional && p.var.is_some() {
                return err("an optional edge cannot be part of a path with a path variable");
            }
            let key = b.add_var(&e.var, Kind::Edge, &e.labels, e.where_.as_ref().map(|x| x.toks.clone()), &mut anon)?;
            let idx = b.edges.len();
            b.vars.get_mut(&key).unwrap().edge = Some(idx);
            b.edges.push(EdgeOcc {
                var: key,
                left: nkeys[i].clone(),
                right: nkeys[i + 1].clone(),
                dir: e.direction,
                quant: e.quantifier,
                optional: e.optional,
                cost: e.cost.as_ref().map(|c| c.toks.clone()),
                sel: if e.quantifier.is_some() { p.prefix.clone() } else { PathPrefix::None },
                mode: if e.quantifier.is_some() { pmode.clone() } else { PathMode::Walk },
            });
            ekeys.push(idx);
        }
        if let Some(pv) = &p.var {
            let k = lc(pv);
            if b.vars.contains_key(&k) || b.paths.contains_key(&k) {
                return err(format!("path variable {pv} conflicts with another variable"));
            }
            b.paths.insert(k, PathVar { nodes: nkeys.clone(), edges: ekeys.clone() });
        }
        b.patterns.push((nkeys, ekeys));
        b.pmodes.push(pmode);
    }
    // which path variables need their element lists (not just path_length)
    {
        let mut exprs: Vec<&[Tok]> = Vec::new();
        if let Some(w) = &q.where_ {
            exprs.push(&w.toks);
        }
        if let Some(cols) = &q.columns {
            for c in cols {
                if let ColumnItem::Expr { expr, .. } = c {
                    exprs.push(&expr.toks);
                }
            }
        }
        for toks in exprs {
            for (i, t) in toks.iter().enumerate() {
                if !t.is_ident() || !b.paths.contains_key(&lc(&t.text)) {
                    continue;
                }
                let func_is = |f: &str| {
                    i >= 2
                        && toks[i - 1].is_punct("(")
                        && toks[i - 2].is_ident()
                        && toks[i - 2].text.eq_ignore_ascii_case(f)
                        && toks.get(i + 1).is_some_and(|c| c.is_punct(")"))
                };
                if func_is("path_cost") {
                    b.cost_paths.insert(lc(&t.text));
                } else if !func_is("path_length") {
                    b.full_paths.insert(lc(&t.text));
                }
            }
        }
    }
    // optional-edge variables must be private to it
    for occ in &b.edges {
        if occ.optional {
            let count = b.patterns.iter().flat_map(|(n, _)| n.iter()).filter(|n| **n == occ.right).count();
            if count > 1 {
                return err(format!(
                    "the vertex after an optional edge ({}) cannot occur elsewhere in MATCH",
                    b.vars[&occ.right].name
                ));
            }
        }
    }
    let mut ecands = Vec::new();
    for occ in &b.edges {
        ecands.push(b.edge_label_cands(&b.vars[&occ.var].labels)?);
    }
    b.ecands = ecands;
    if g.edges.is_empty() && !b.edges.is_empty() {
        return err(format!("property graph {} has no edge tables", g.name));
    }
    b.resolve_vertices()?;

    // ---- columns (combo independent)
    let mut specs: Vec<(String, ColSpec, bool)> = Vec::new();
    let star_vars = |b: &Binder, edges_too: bool| -> Vec<String> {
        b.order
            .iter()
            .filter(|k| {
                let v = &b.vars[*k];
                !v.anonymous && (v.kind == Kind::Vertex || (edges_too && b.edges[v.edge.unwrap()].quant.is_none()))
            })
            .cloned()
            .collect()
    };
    let expand = |specs: &mut Vec<(String, ColSpec, bool)>, b: &Binder, key: &str| {
        for n in all_prop_names(b, key) {
            specs.push((n.clone(), ColSpec::Prop(key.to_string(), n), false));
        }
    };
    match &q.columns {
        None => {
            for k in star_vars(&b, false) {
                expand(&mut specs, &b, &k);
            }
        }
        Some(items) => {
            for it in items {
                match it {
                    ColumnItem::Star => {
                        for k in star_vars(&b, true) {
                            expand(&mut specs, &b, &k);
                        }
                    }
                    ColumnItem::Expr { expr, alias } => {
                        let t = &expr.toks;
                        if t.len() == 3 && t[0].is_ident() && t[1].is_punct(".") && t[2].is_punct("*") {
                            let k = lc(&t[0].text);
                            if !b.vars.contains_key(&k) {
                                return err(format!("{}.* refers to an unknown variable", t[0].text));
                            }
                            if alias.is_some() {
                                return err(format!("{}.* cannot have an alias", t[0].text));
                            }
                            expand(&mut specs, &b, &k);
                            continue;
                        }
                        let name = match alias {
                            Some(a) => a.clone(),
                            None => {
                                if t.len() == 3 && t[0].is_ident() && t[1].is_punct(".") && t[2].is_ident() {
                                    t[2].text.clone()
                                } else if t.len() == 1 && t[0].is_ident() {
                                    t[0].text.clone()
                                } else {
                                    expr.text.clone()
                                }
                            }
                        };
                        specs.push((name, ColSpec::Expr(t.clone()), is_json_expr(t, &b)));
                    }
                }
            }
        }
    }
    // dedupe names
    let mut columns: Vec<ColumnInfo> = Vec::new();
    for (name, _, json) in &specs {
        let mut n = name.clone();
        let mut k = 0;
        while columns.iter().any(|c| c.name.eq_ignore_ascii_case(&n)) {
            k += 1;
            n = format!("{name}_{k}");
        }
        columns.push(ColumnInfo { name: n, json: *json });
    }
    if columns.is_empty() {
        return err("the query returns no columns (all elements are anonymous); add a COLUMNS clause");
    }

    // ---- global WHERE conjuncts
    let global: Vec<Vec<Tok>> = q.where_.as_ref().map(|w| split_conjuncts(&w.toks)).unwrap_or_default();

    let combos = b.enumerate(opts.max_combinations)?;
    let mut branches = Vec::new();
    let mut uses_csr = false;
    let mut uses_cte = false;
    for combo in &combos {
        let (sql, csr, cte) = render_combo(&b, combo, &specs, &columns, &global, opts)?;
        uses_csr |= csr;
        uses_cte |= cte;
        branches.push(sql);
    }
    let sql = if branches.is_empty() {
        let cols: Vec<String> = columns.iter().map(|c| format!("NULL AS {}", qi(&c.name))).collect();
        format!("SELECT {} LIMIT 0", cols.join(", "))
    } else {
        branches.join("\nUNION ALL\n")
    };
    Ok(Plan { sql, columns, uses_csr, uses_cte })
}

#[cfg(test)]
mod tests;
