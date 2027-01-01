//! Rendering one table combination into SQL: joins, quantified segments
//! (recursive CTE or `pgq_bfs`/`pgq_paths`), path selectors and modes.

use crate::*;
use pgq_parser::{Direction, PathMode, PathPrefix, Tok};
use std::collections::{BTreeSet, HashMap};

pub(crate) fn prefix_name(p: &PathPrefix, m: &PathMode) -> String {
    let sel = match p {
        PathPrefix::None => String::new(),
        PathPrefix::All => "ALL".into(),
        PathPrefix::Any => "ANY".into(),
        PathPrefix::AnyShortest => "ANY SHORTEST".into(),
        PathPrefix::AllShortest => "ALL SHORTEST".into(),
        PathPrefix::AnyK(k) => format!("ANY {k}"),
        PathPrefix::ShortestK(k) => format!("SHORTEST {k}"),
        PathPrefix::ShortestKGroups(k) => format!("SHORTEST {k} GROUPS"),
        PathPrefix::AnyCheapest => "ANY CHEAPEST".into(),
        PathPrefix::AllCheapest => "ALL CHEAPEST".into(),
        PathPrefix::CheapestK(k) => format!("CHEAPEST {k}"),
    };
    let mode = match m {
        PathMode::Walk => "WALK",
        PathMode::Trail => "TRAIL",
        PathMode::Acyclic => "ACYCLIC",
        PathMode::Simple => "SIMPLE",
    };
    if sel.is_empty() {
        mode.into()
    } else {
        format!("{sel} {mode}")
    }
}

/// Selector name and count passed to `pgq_paths`.
pub(crate) fn sel_spec(p: &PathPrefix, m: &PathMode) -> (&'static str, u32) {
    match p {
        PathPrefix::None if *m == PathMode::Walk => ("any_shortest", 1),
        PathPrefix::None | PathPrefix::All => ("all", 0),
        PathPrefix::Any => ("any", 1),
        PathPrefix::AnyShortest => ("any_shortest", 1),
        PathPrefix::AllShortest => ("all_shortest", 0),
        PathPrefix::AnyK(k) => ("any_k", *k),
        PathPrefix::ShortestK(k) => ("shortest_k", *k),
        PathPrefix::ShortestKGroups(k) => ("shortest_k_groups", *k),
        PathPrefix::AnyCheapest => ("any_cheapest", 1),
        PathPrefix::AllCheapest => ("all_cheapest", 0),
        PathPrefix::CheapestK(k) => ("cheapest_k", *k),
    }
}

/// Window expression and filter selecting paths per (source, destination) in the CTE engine.
pub(crate) fn cte_window(p: &PathPrefix, m: &PathMode, cost: &str) -> (String, String) {
    let w = |f: &str, ord: &str| format!("{f}() OVER (PARTITION BY s, n ORDER BY {})", ord.replace("cost", cost));
    let (name, k) = sel_spec(p, m);
    match name {
        "all" => ("0".into(), "1".into()),
        "any" | "any_shortest" => (w("row_number", "len, ep"), "_rk = 1".into()),
        "all_shortest" => (w("rank", "len"), "_rk = 1".into()),
        "any_k" | "shortest_k" => (w("row_number", "len, ep"), format!("_rk <= {k}")),
        "shortest_k_groups" => (w("dense_rank", "len"), format!("_rk <= {k}")),
        "any_cheapest" => (w("row_number", "cost, len, ep"), "_rk = 1".into()),
        "all_cheapest" => (w("rank", "cost"), "_rk = 1".into()),
        _ => (w("row_number", "cost, len, ep"), format!("_rk <= {k}")),
    }
}

pub(crate) fn is_cheapest(p: &PathPrefix) -> bool {
    matches!(p, PathPrefix::AnyCheapest | PathPrefix::AllCheapest | PathPrefix::CheapestK(_))
}

/// Per-edge cost expression for edge occurrence `ei` bound to edge table `table` under alias `ea`.
pub(crate) fn edge_cost_expr(
    b: &Binder,
    combo: &Combo,
    ei: usize,
    table: usize,
    ea: &str,
    qalias: &HashMap<usize, String>,
) -> Result<String, PlanError> {
    let occ = &b.edges[ei];
    let e = &b.g.edges[table];
    if let Some(c) = &occ.cost {
        let mut sub_combo = combo.clone();
        if matches!(sub_combo.edges[ei], EdgeChoice::Quant { .. }) {
            sub_combo.edges[ei] = EdgeChoice::Quant { tables: vec![table] };
        }
        let none = HashMap::new();
        let esc = Scope { b, combo: &sub_combo, only: Some(&occ.var), paths: false, qalias, keyspace: &none };
        return esc.render(c);
    }
    match &e.cost {
        Some(col) => {
            let _ = ea;
            Ok(format!("{}.{}", b.vars[&occ.var].alias, qi(col)))
        }
        None => err(format!(
            "edge table {} has no COST column: declare one in CREATE PROPERTY GRAPH (... COST col) or write -[{} COST expr]->",
            e.name, b.vars[&occ.var].name
        )),
    }
}

/// Distinctness conditions that a path mode imposes on the fixed elements of a pattern.
pub(crate) fn mode_conditions(
    b: &Binder,
    combo: &Combo,
    nkeys: &[String],
    ekeys: &[usize],
    mode: &PathMode,
) -> Vec<String> {
    let mut out = Vec::new();
    match mode {
        PathMode::Walk => {}
        PathMode::Trail => {
            let fixed: Vec<(usize, usize)> = ekeys
                .iter()
                .filter_map(|&ei| match &combo.edges[ei] {
                    EdgeChoice::Fixed { table, .. } if !b.edges[ei].optional => Some((ei, *table)),
                    _ => None,
                })
                .collect();
            for i in 0..fixed.len() {
                for j in i + 1..fixed.len() {
                    let (ea, ta) = fixed[i];
                    let (eb, tb) = fixed[j];
                    let (va, vb) = (&b.edges[ea].var, &b.edges[eb].var);
                    if va == vb {
                        out.push("0".into());
                    } else if ta == tb {
                        out.push(format!("{}.rowid IS NOT {}.rowid", b.vars[va].alias, b.vars[vb].alias));
                    }
                }
            }
        }
        PathMode::Acyclic | PathMode::Simple => {
            let last = nkeys.len() - 1;
            for i in 0..nkeys.len() {
                for j in i + 1..nkeys.len() {
                    if *mode == PathMode::Simple && i == 0 && j == last {
                        continue;
                    }
                    // a zero-length segment legitimately repeats its endpoint
                    if j == i + 1 && b.edges[ekeys[i]].quant.is_some_and(|q| q.min == 0) {
                        continue;
                    }
                    let (a, c) = (&nkeys[i], &nkeys[j]);
                    if a == c {
                        out.push("0".into());
                    } else if combo.vt[a].table == combo.vt[c].table {
                        out.push(format!("{}.rowid IS NOT {}.rowid", b.vars[a].alias, b.vars[c].alias));
                    }
                }
            }
        }
    }
    out
}

pub(crate) fn join_and(parts: &[String]) -> String {
    if parts.is_empty() {
        "1".into()
    } else {
        parts.iter().map(|p| format!("({p})")).collect::<Vec<_>>().join(" AND ")
    }
}

/// `alias.k1 = valias.r1 AND ...`
pub(crate) fn key_eq<A: AsRef<str>, B: AsRef<str>>(ealias: &str, ekey: &[A], valias: &str, vref: &[B]) -> String {
    ekey.iter()
        .zip(vref)
        .map(|(a, b)| format!("{ealias}.{} = {valias}.{}", qi(a.as_ref()), qi(b.as_ref())))
        .collect::<Vec<_>>()
        .join(" AND ")
}

pub(crate) fn vertex_filters(sc: &Scope, key: &str, extra: &[Vec<Tok>]) -> Result<Vec<String>, PlanError> {
    let b = sc.b;
    let v = &b.vars[key];
    let mut out = Vec::new();
    let only = Scope { b, combo: sc.combo, only: Some(key), paths: false, qalias: sc.qalias, keyspace: sc.keyspace };
    for f in &v.filters {
        // element-local WHERE may only refer to its own element
        let (r, _) = refs(b, f);
        if r.iter().any(|x| x != key) {
            // DuckPGQ accepts references to other elements in an element WHERE; render in full scope
            out.push(Scope { only: None, ..only }.render(f)?);
        } else {
            out.push(only.render(f)?);
        }
    }
    for f in extra {
        out.push(only.render(f)?);
    }
    if v.kind == Kind::Vertex {
        let c = sc.combo.vt[key];
        if let Some(mask) = c.mask {
            let d = b.g.vertices[c.table].discriminator.as_ref().unwrap();
            out.push(format!("({}.{} & {mask}) <> 0", v.alias, qi(&d.column)));
        }
    }
    Ok(out)
}

/// How a quantified edge is evaluated: `general` = path selector, mode or
/// cost (pgq_paths / windowed CTE), else plain reachability (pgq_bfs / CTE).
pub(crate) fn quant_plan(b: &Binder, ei: usize, opts: &Options) -> (bool, bool, QuantKind) {
    let occ = &b.edges[ei];
    let q = occ.quant.expect("quantified edge");
    let need_cost =
        is_cheapest(&occ.sel) || b.paths.iter().any(|(k, p)| b.cost_paths.contains(k) && p.edges.contains(&ei));
    let general = need_cost
        || !matches!(occ.sel, PathPrefix::None | PathPrefix::AnyShortest | PathPrefix::Any)
        || occ.mode != PathMode::Walk;
    let kind = match (general, opts.engine) {
        (_, Engine::Cte) => QuantKind::Cte,
        (true, _) | (_, Engine::Csr) => QuantKind::Csr,
        (false, Engine::Auto) => match q.max {
            Some(m) if m <= opts.cte_max_hops => QuantKind::Cte,
            _ => QuantKind::Csr,
        },
    };
    (general, need_cost, kind)
}

/// Destinations of CSR-evaluated quantified edges that can stay in key space:
/// the traversal returns the destination's rowid key directly, so the vertex
/// table need not be joined. Requires one vertex table with an `INTEGER
/// PRIMARY KEY` key referenced by both edge ends, one edge table, a directed
/// step, no label mask, WALK pattern modes, and a destination variable that
/// occurs in no other pattern position. Whether the variable is used only
/// through its key is decided while rendering (see `KEYSPACE_MISS`).
pub(crate) fn keyspace_candidates(
    b: &Binder,
    combo: &Combo,
    opts: &Options,
    qalias: &HashMap<usize, String>,
) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if b.pmodes.iter().any(|m| *m != PathMode::Walk) {
        return out;
    }
    for (nkeys, ekeys) in &b.patterns {
        for (i, &ei) in ekeys.iter().enumerate() {
            let occ = &b.edges[ei];
            let (l, r) = (&nkeys[i], &nkeys[i + 1]);
            let EdgeChoice::Quant { tables } = &combo.edges[ei] else { continue };
            if occ.optional || l == r || tables.len() != 1 || !matches!(occ.dir, Direction::Right | Direction::Left) {
                continue;
            }
            let e = &b.g.edges[tables[0]];
            let (lt, rt) = (combo.vt[l].table, combo.vt[r].table);
            if e.src != e.dst || lt != e.src || rt != e.src || combo.vt[r].mask.is_some() {
                continue;
            }
            let v = &b.g.vertices[e.src];
            if !(v.refs_are_rowid(&e.src_ref) && v.refs_are_rowid(&e.dst_ref)) {
                continue;
            }
            if quant_plan(b, ei, opts).2 != QuantKind::Csr {
                continue;
            }
            let in_edges = b.edges.iter().filter(|o| o.left == *r || o.right == *r).count();
            let in_nodes: usize = b.patterns.iter().map(|(n, _)| n.iter().filter(|k| *k == r).count()).sum();
            if in_edges == 1 && in_nodes == 1 {
                out.insert(r.clone(), format!("{}.d", qalias[&ei]));
            }
        }
    }
    out
}

pub(crate) fn render_combo(
    b: &Binder,
    combo: &Combo,
    specs: &[(String, ColSpec, bool)],
    columns: &[ColumnInfo],
    global: &[Vec<Tok>],
    opts: &Options,
) -> Result<(String, bool, bool), PlanError> {
    let mut qalias: HashMap<usize, String> = HashMap::new();
    let mut qn = 0;
    for (i, occ) in b.edges.iter().enumerate() {
        if occ.quant.is_some() {
            qn += 1;
            qalias.insert(i, qi(&format!("_q{qn}")));
        }
    }
    let ks = if opts.keyspace { keyspace_candidates(b, combo, opts, &qalias) } else { HashMap::new() };
    if !ks.is_empty() {
        match render_combo_with(b, combo, specs, columns, global, opts, &qalias, &ks) {
            Err(e) if e.0 == KEYSPACE_MISS => {}
            r => return r,
        }
    }
    render_combo_with(b, combo, specs, columns, global, opts, &qalias, &HashMap::new())
}

#[allow(clippy::too_many_arguments)]
fn render_combo_with(
    b: &Binder,
    combo: &Combo,
    specs: &[(String, ColSpec, bool)],
    columns: &[ColumnInfo],
    global: &[Vec<Tok>],
    opts: &Options,
    qalias: &HashMap<usize, String>,
    keyspace: &HashMap<String, String>,
) -> Result<(String, bool, bool), PlanError> {
    let g = b.g;
    let qalias = qalias.clone();
    let sc = Scope { b, combo, only: None, paths: true, qalias: &qalias, keyspace };

    // global conjuncts that only touch one vertex variable can seed recursive searches
    let mut single: HashMap<String, Vec<Vec<Tok>>> = HashMap::new();
    for c in global {
        let (r, has_path) = sc.refs(c);
        if !has_path && r.len() == 1 {
            let k = r.into_iter().next().unwrap();
            if b.vars[&k].kind == Kind::Vertex {
                single.entry(k).or_default().push(c.clone());
            }
        }
    }

    let mut from: Vec<String> = Vec::new();
    let mut left_joins: Vec<String> = Vec::new();
    let mut wh: Vec<String> = Vec::new();
    let mut bound: BTreeSet<String> = BTreeSet::new();
    let mut uses_csr = false;
    let mut uses_cte = false;

    let vt = |k: &str| &g.vertices[combo.vt[k].table];

    // vertices that are only reachable through an optional edge are joined there
    let optional_right: BTreeSet<String> = b.edges.iter().filter(|o| o.optional).map(|o| o.right.clone()).collect();

    let bind_vertex = |k: &str,
                       from: &mut Vec<String>,
                       wh: &mut Vec<String>,
                       bound: &mut BTreeSet<String>|
     -> Result<(), PlanError> {
        if bound.contains(k) {
            return Ok(());
        }
        let t = vt(k);
        from.push(format!("{} AS {}", qtable(&t.schema, &t.table), b.vars[k].alias));
        wh.extend(vertex_filters(&sc, k, &[])?);
        bound.insert(k.to_string());
        Ok(())
    };

    for (nkeys, ekeys) in &b.patterns {
        if !optional_right.contains(&nkeys[0]) {
            bind_vertex(&nkeys[0], &mut from, &mut wh, &mut bound)?;
        }
        for (i, &ei) in ekeys.iter().enumerate() {
            let occ = &b.edges[ei];
            let ev = &b.vars[&occ.var];
            let l = &nkeys[i];
            let r = &nkeys[i + 1];
            let la = &b.vars[l].alias;
            let ra = &b.vars[r].alias;
            match &combo.edges[ei] {
                EdgeChoice::Fixed { table, orient } => {
                    let e = &g.edges[*table];
                    let ea = &ev.alias;
                    let fwd = || {
                        format!(
                            "{} AND {}",
                            key_eq(ea, &e.src_key, la, &e.src_ref),
                            key_eq(ea, &e.dst_key, ra, &e.dst_ref)
                        )
                    };
                    let bwd = || {
                        format!(
                            "{} AND {}",
                            key_eq(ea, &e.src_key, ra, &e.src_ref),
                            key_eq(ea, &e.dst_key, la, &e.dst_ref)
                        )
                    };
                    let cond = match orient {
                        Orient::Fwd => fwd(),
                        Orient::Bwd => bwd(),
                        Orient::Either => format!("({}) OR ({})", fwd(), bwd()),
                        Orient::Both => {
                            let rr = qi("_rev");
                            format!(
                                "{} AND EXISTS (SELECT 1 FROM {} AS {rr} WHERE {} AND {})",
                                fwd(),
                                qtable(&e.schema, &e.table),
                                key_eq(&rr, &e.src_key, ra, &e.src_ref),
                                key_eq(&rr, &e.dst_key, la, &e.dst_ref)
                            )
                        }
                    };
                    let efilters = vertex_filters(&sc, &occ.var, &[])?;
                    if occ.optional {
                        if bound.contains(r) {
                            return err("the vertex after an optional edge cannot occur elsewhere in MATCH");
                        }
                        let t = vt(r);
                        let mut inner = vertex_filters(&sc, r, &[])?;
                        let mut outer = vec![cond];
                        outer.extend(efilters);
                        if inner.is_empty() {
                            inner.push("1".into());
                        }
                        left_joins.push(format!(
                            "LEFT JOIN ({} AS {ea} JOIN {} AS {ra} ON {}) ON {}",
                            qtable(&e.schema, &e.table),
                            qtable(&t.schema, &t.table),
                            join_and(&inner),
                            join_and(&outer)
                        ));
                        bound.insert(r.clone());
                    } else {
                        from.push(format!("{} AS {ea}", qtable(&e.schema, &e.table)));
                        bind_vertex(r, &mut from, &mut wh, &mut bound)?;
                        wh.push(cond);
                        wh.extend(efilters);
                    }
                }
                EdgeChoice::Quant { tables } => {
                    let q = occ.quant.unwrap();
                    let qa = qalias[&ei].clone();
                    // node-id encoding when the traversal touches more than one vertex table
                    let mut touch = BTreeSet::new();
                    for &e in tables {
                        touch.insert(g.edges[e].src);
                        touch.insert(g.edges[e].dst);
                    }
                    touch.insert(combo.vt[l].table);
                    touch.insert(combo.vt[r].table);
                    let k = if touch.len() > 1 { g.vertices.len() as i64 } else { 1 };
                    let enc = |t: VertexTableId, expr: String| -> String {
                        if k > 1 {
                            format!("(({expr}) * {k} + {t})")
                        } else {
                            expr
                        }
                    };
                    let (general, need_cost, quant_kind) = quant_plan(b, ei, opts);
                    // destination kept in key space (no join back to its vertex table)
                    let key_only = keyspace.contains_key(r.as_str());
                    // edge ids are encoded as rowid * ke + j when several edge tables take part
                    let ke = if general && tables.len() > 1 { tables.len() } else { 1 };
                    // ---- edge list (f, t, eid [, w]) in traversal direction
                    let mut branches = Vec::new();
                    for (j, &ei2) in tables.iter().enumerate() {
                        let e = &g.edges[ei2];
                        let ea = &ev.alias;
                        let sv = &g.vertices[e.src];
                        let dv = &g.vertices[e.dst];
                        let mut joins = String::new();
                        let src_id = if sv.refs_are_rowid(&e.src_ref) {
                            format!("{ea}.{}", qi(&e.src_key[0]))
                        } else {
                            let a = qi("_src");
                            joins.push_str(&format!(
                                " JOIN {} AS {a} ON {}",
                                qtable(&sv.schema, &sv.table),
                                key_eq(ea, &e.src_key, &a, &e.src_ref)
                            ));
                            format!("{a}.rowid")
                        };
                        let dst_id = if dv.refs_are_rowid(&e.dst_ref) {
                            format!("{ea}.{}", qi(&e.dst_key[0]))
                        } else {
                            let a = qi("_dst");
                            joins.push_str(&format!(
                                " JOIN {} AS {a} ON {}",
                                qtable(&dv.schema, &dv.table),
                                key_eq(ea, &e.dst_key, &a, &e.dst_ref)
                            ));
                            format!("{a}.rowid")
                        };
                        let s_enc = enc(e.src, src_id.clone());
                        let d_enc = enc(e.dst, dst_id.clone());
                        // edge filter rendered against this edge table
                        let sub_combo = {
                            let mut c = combo.clone();
                            c.edges[ei] = EdgeChoice::Quant { tables: vec![ei2] };
                            c
                        };
                        let esc = Scope {
                            b,
                            combo: &sub_combo,
                            only: Some(&occ.var),
                            paths: false,
                            qalias: &qalias,
                            keyspace,
                        };
                        let mut conds = vec![format!("{src_id} IS NOT NULL"), format!("{dst_id} IS NOT NULL")];
                        for f in &ev.filters {
                            conds.push(esc.render(f)?);
                        }
                        let base =
                            format!("FROM {} AS {ea}{joins} WHERE {}", qtable(&e.schema, &e.table), join_and(&conds));
                        let eid = if ke > 1 { format!("({ea}.rowid * {ke} + {j})") } else { format!("{ea}.rowid") };
                        let wcol = if need_cost {
                            format!(", pgq_check_cost({}) AS w", edge_cost_expr(b, combo, ei, ei2, ea, &qalias)?)
                        } else {
                            String::new()
                        };
                        let fwd = format!("SELECT {s_enc} AS f, {d_enc} AS t, {eid} AS eid{wcol} {base}");
                        // an undirected step traverses a self-loop once, not once per direction
                        let bwd = if matches!(occ.dir, Direction::Any) && e.src == e.dst {
                            format!("SELECT {d_enc} AS f, {s_enc} AS t, {eid} AS eid{wcol} {base} AND {src_id} IS NOT {dst_id}")
                        } else {
                            format!("SELECT {d_enc} AS f, {s_enc} AS t, {eid} AS eid{wcol} {base}")
                        };
                        match occ.dir {
                            Direction::Right => branches.push(fwd),
                            Direction::Left => branches.push(bwd),
                            _ => {
                                branches.push(fwd);
                                branches.push(bwd);
                            }
                        }
                    }
                    let edge_sql = branches.join(" UNION ALL ");
                    // Key space: the join to the destination used to drop arriving keys
                    // without a vertex row; the CSR builder does that against this rowid
                    // set. It is a separate argument, because `edge_sql` contains literals
                    // from the query and could imitate any in-band separator.
                    let targets = if key_only {
                        let tv = &g.vertices[combo.vt[r].table];
                        format!(", {}", qs(&format!("SELECT rowid FROM {}", qtable(&tv.schema, &tv.table))))
                    } else {
                        String::new()
                    };
                    let lt = combo.vt[l].table;
                    let rt = combo.vt[r].table;
                    let left_id = enc(lt, format!("{la}.rowid"));
                    if general {
                        let need_paths = b.paths.iter().any(|(k, p)| b.full_paths.contains(k) && p.edges.contains(&ei));
                        let (sel_name, sel_k) = sel_spec(&occ.sel, &occ.mode);
                        let mode_name = match occ.mode {
                            PathMode::Walk => "walk",
                            PathMode::Trail => "trail",
                            PathMode::Acyclic => "acyclic",
                            PathMode::Simple => "simple",
                        };
                        match quant_kind {
                            QuantKind::Csr => {
                                uses_csr = true;
                                from.push(format!(
                                    "pgq_paths({}, {left_id}, {}, {}, {}, {}, {sel_k}, {}, {k}, {ke}{targets}) AS {qa}",
                                    qs(&edge_sql),
                                    q.min,
                                    q.max.map(|m| m as i64).unwrap_or(-1),
                                    qs(mode_name),
                                    qs(sel_name),
                                    need_paths as i32
                                ));
                            }
                            QuantKind::Cte => {
                                if occ.mode == PathMode::Walk && q.max.is_none() {
                                    return err(format!(
                                        "{} over an unbounded WALK needs the CSR engine (pgq_engine('csr') or 'auto'); \
                                         bound the quantifier or use TRAIL/ACYCLIC/SIMPLE for the CTE engine",
                                        prefix_name(&occ.sel, &occ.mode).trim_end_matches(" WALK")
                                    ));
                                }
                                uses_cte = true;
                                let lv = &b.vars[l];
                                let ltab = vt(l);
                                let seed_extra: Vec<Vec<Tok>> = single.get(l).cloned().unwrap_or_default();
                                let seed_where = vertex_filters(&sc, l, &seed_extra)?;
                                let (c0, c1, ccol, en_w) =
                                    if need_cost { (", 0.0", ", r.c + e.w", ", c", ", w") } else { ("", "", "", "") };
                                let seed = format!(
                                    "SELECT {left_id} AS s, {left_id} AS n, 0 AS len, json_array({left_id}) AS vp, '[]' AS ep{c0} \
                                     FROM {} AS {} WHERE {}",
                                    qtable(&ltab.schema, &ltab.table),
                                    lv.alias,
                                    join_and(&seed_where)
                                );
                                let n = &qa[3..qa.len() - 1];
                                let en = qi(&format!("_q{n}_e"));
                                let rn = qi(&format!("_q{n}_r"));
                                let sn = qi(&format!("_q{n}_s"));
                                let mut conds = Vec::new();
                                if let Some(h) = q.max {
                                    conds.push(format!("r.len < {h}"));
                                }
                                match occ.mode {
                                    PathMode::Walk => {}
                                    PathMode::Trail => conds.push(
                                        "NOT EXISTS (SELECT 1 FROM json_each(r.ep) AS j WHERE j.value = e.eid)".into(),
                                    ),
                                    PathMode::Acyclic => conds.push(
                                        "NOT EXISTS (SELECT 1 FROM json_each(r.vp) AS j WHERE j.value = e.t)".into(),
                                    ),
                                    PathMode::Simple => {
                                        conds.push("(r.len = 0 OR r.n <> r.s)".into());
                                        conds.push(
                                            "NOT EXISTS (SELECT 1 FROM json_each(r.vp) AS j WHERE j.key > 0 AND j.value = e.t)"
                                                .into(),
                                        );
                                    }
                                }
                                let cost_out = if need_cost { "c" } else { "len" };
                                let (rank, keep) = cte_window(&occ.sel, &occ.mode, cost_out);
                                let vert = if need_paths { format!("pgq_path_tail(vp, {k})") } else { "NULL".into() };
                                let edg = if !need_paths {
                                    "NULL".to_string()
                                } else if ke > 1 {
                                    format!("pgq_ids_div(ep, {ke})")
                                } else {
                                    "ep".to_string()
                                };
                                let sub = format!(
                                    "(WITH RECURSIVE {en}(f, t, eid{en_w}) AS ({edge_sql}), \
                                     {rn}(s, n, len, vp, ep{ccol}) AS ({seed} \
                                     UNION ALL SELECT r.s, e.t, r.len + 1, json_insert(r.vp, '$[#]', e.t), json_insert(r.ep, '$[#]', e.eid){c1} \
                                     FROM {rn} AS r JOIN {en} AS e ON e.f = r.n WHERE {}), \
                                     {sn} AS (SELECT s, n, len, {cost_out} AS cost, vp, ep, {rank} AS _rk FROM {rn} WHERE len >= {}) \
                                     SELECT s, n AS d, len, cost, {vert} AS vertices, {edg} AS edges FROM {sn} WHERE {keep}) AS {qa}",
                                    if conds.is_empty() { "1".to_string() } else { conds.join(" AND ") },
                                    q.min
                                );
                                from.push(sub);
                                wh.push(format!("{qa}.s = {left_id}"));
                            }
                        }
                    } else {
                        let need_paths = b.paths.iter().any(|(k, p)| b.full_paths.contains(k) && p.edges.contains(&ei));
                        match quant_kind {
                            QuantKind::Csr => {
                                uses_csr = true;
                                from.push(format!(
                                    "pgq_bfs({}, {left_id}, {}, {}, {}, {k}{targets}) AS {qa}",
                                    qs(&edge_sql),
                                    q.min,
                                    q.max.map(|m| m as i64).unwrap_or(-1),
                                    need_paths as i32
                                ));
                            }
                            QuantKind::Cte => {
                                uses_cte = true;
                                let lv = &b.vars[l];
                                let ltab = vt(l);
                                let seed_extra: Vec<Vec<Tok>> = single.get(l).cloned().unwrap_or_default();
                                let seed_where = vertex_filters(&sc, l, &seed_extra)?;
                                let seed = format!(
                                    "SELECT {left_id} AS s, {left_id} AS n, 0 AS len{} FROM {} AS {} WHERE {}",
                                    if need_paths {
                                        format!(", json_array({left_id}) AS vp, '[]' AS ep")
                                    } else {
                                        String::new()
                                    },
                                    qtable(&ltab.schema, &ltab.table),
                                    lv.alias,
                                    join_and(&seed_where)
                                );
                                let en = qi(&format!("_q{}_e", &qa[3..qa.len() - 1]));
                                let rn = qi(&format!("_q{}_r", &qa[3..qa.len() - 1]));
                                let sub = if !need_paths {
                                    // Walk semantics without paths: dedupe on (s, n, len). Unbounded
                                    // searches are capped at lo + |nodes touched by edges|, which
                                    // bounds every shortest walk of length >= lo.
                                    let hi = match q.max {
                                        Some(h) => h.to_string(),
                                        None => format!(
                                            "{} + (SELECT count(*) FROM (SELECT f FROM {en} UNION SELECT t FROM {en}))",
                                            q.min
                                        ),
                                    };
                                    format!(
                                    "(WITH RECURSIVE {en}(f, t, eid) AS ({edge_sql}), \
                                     {rn}(s, n, len) AS ({seed} \
                                     UNION SELECT r.s, e.t, r.len + 1 FROM {rn} AS r JOIN {en} AS e ON e.f = r.n WHERE r.len < {hi}) \
                                     SELECT s, n AS d, MIN(len) AS len, NULL AS vertices, NULL AS edges FROM {rn} WHERE len >= {lo} GROUP BY s, n) AS {qa}",
                                    lo = q.min
                                )
                                } else {
                                    let lo = q.min;
                                    let hi_cond = match q.max {
                                        Some(h) => format!("r.len < {h} AND "),
                                        None => String::new(),
                                    };
                                    format!(
                                    "(WITH RECURSIVE {en}(f, t, eid) AS ({edge_sql}), \
                                     {rn}(s, n, len, vp, ep) AS ({seed} \
                                     UNION ALL SELECT r.s, e.t, r.len + 1, json_insert(r.vp, '$[#]', e.t), json_insert(r.ep, '$[#]', e.eid) \
                                     FROM {rn} AS r JOIN {en} AS e ON e.f = r.n \
                                     WHERE {hi_cond}(r.len + 1 <= {lo} OR NOT EXISTS (SELECT 1 FROM json_each(r.vp) AS j WHERE j.key >= {lo} AND j.value = e.t))) \
                                     SELECT s, n AS d, MIN(len) AS len, pgq_path_tail(vp, {k}) AS vertices, ep AS edges FROM {rn} WHERE len >= {lo} GROUP BY s, n) AS {qa}"
                                )
                                };
                                from.push(sub);
                                wh.push(format!("{qa}.s = {left_id}"));
                            }
                        }
                    }
                    // join the right endpoint (unless it stays in key space)
                    if key_only {
                        // element filters must render through the key alone (else KEYSPACE_MISS)
                        wh.extend(vertex_filters(&sc, r, &[])?);
                        bound.insert(r.to_string());
                        continue;
                    }
                    let right_match = if k > 1 {
                        // exact division: `/` and `%` truncate towards zero, rowids may be negative
                        format!("{ra}.rowid = ({qa}.d - {rt}) / {k} AND ({qa}.d - {rt}) % {k} = 0")
                    } else {
                        format!("{ra}.rowid = {qa}.d")
                    };
                    if bound.contains(r) {
                        wh.push(right_match);
                    } else {
                        bind_vertex(r, &mut from, &mut wh, &mut bound)?;
                        wh.push(right_match);
                    }
                }
            }
        }
    }
    for ((nkeys, ekeys), mode) in b.patterns.iter().zip(&b.pmodes) {
        wh.extend(mode_conditions(b, combo, nkeys, ekeys, mode));
    }
    for c in global {
        wh.push(sc.render(c)?);
    }
    let mut sel = Vec::new();
    for ((_, spec, _), col) in specs.iter().zip(columns) {
        let e = match spec {
            ColSpec::Prop(k, p) => sc.prop(k, p)?,
            ColSpec::Expr(t) => sc.render(t)?,
        };
        sel.push(format!("{e} AS {}", qi(&col.name)));
    }
    let mut sql = format!("SELECT {}\nFROM {}", sel.join(", "), from.join(",\n     "));
    for lj in left_joins {
        sql.push('\n');
        sql.push_str(&lj);
    }
    if !wh.is_empty() {
        sql.push_str("\nWHERE ");
        sql.push_str(&join_and(&wh));
    }
    Ok((sql, uses_csr, uses_cte))
}
