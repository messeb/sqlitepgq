//! `Searcher::paths`: one entry point for SQL/PGQ path selectors x path modes.
//!
//! Semantics are per partition = destination vertex. See [`Selector`].
//!
//! Strategy:
//! * WALK: shortest-type selectors use the product-state BFS / length DAG;
//!   cheapest-type selectors use label-setting over capped product states;
//!   `All` enumerates (finite `max` only).
//! * TRAIL / ACYCLIC / SIMPLE with `min <= 1` and a shortest / any-cheapest
//!   selector: the WALK result is already vertex-simple for destinations other
//!   than the start; the start (closed paths) is enumerated separately.
//! * Otherwise: DFS enumeration (iterative deepening on length for
//!   length-ordered selectors). Enumerated candidates count against `limit`.

use crate::dag::ChainIter;
use crate::labels::{label_path, label_setting};
use crate::paths::{PathMode, PathQuery};
use crate::{Csr, FxMap, Searcher, UNBOUNDED};

/// SQL/PGQ path selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selector {
    /// Every qualifying path.
    All,
    /// Any one path per destination (= AnyShortest).
    Any,
    /// Any k paths per destination (= ShortestK).
    AnyK(u32),
    AnyShortest,
    AllShortest,
    ShortestK(u32),
    /// All paths whose length is among the k smallest distinct lengths.
    ShortestKGroups(u32),
    /// By sum of weights (len when no weights), ties by len.
    AnyCheapest,
    AllCheapest,
    CheapestK(u32),
}

/// Input to [`Searcher::paths`].
#[derive(Clone, Debug)]
pub struct PathSpec<'a> {
    pub min: u32,
    /// [`UNBOUNDED`] allowed.
    pub max: u32,
    pub mode: PathMode,
    pub selector: Selector,
    /// Only paths ending here.
    pub target: Option<i64>,
    /// Per edge ordinal, finite and >= 0. `None`: cost = len.
    pub weights: Option<&'a [f64]>,
    /// Per edge ordinal identity for TRAIL. `None`: the ordinal.
    pub edge_keys: Option<&'a [u32]>,
    /// Max rows returned; more -> `PathError::LimitExceeded`.
    pub limit: usize,
}

/// One result path.
#[derive(Clone, Debug, PartialEq)]
pub struct PathRow {
    pub dst: i64,
    pub len: u32,
    pub cost: f64,
    /// Including the start.
    pub verts: Vec<i64>,
    /// Edge ordinals.
    pub edges: Vec<usize>,
}

/// Errors from [`Searcher::paths`].
#[derive(Clone, Debug, PartialEq)]
pub enum PathError {
    LimitExceeded(usize),
    MissingWeights,
    Unsupported(String),
}

impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PathError::LimitExceeded(n) => write!(f, "path result limit of {n} exceeded"),
            PathError::MissingWeights => write!(f, "cheapest path selector needs edge weights"),
            PathError::Unsupported(s) => write!(f, "unsupported path query: {s}"),
        }
    }
}

impl std::error::Error for PathError {}

struct Out<'s> {
    g: &'s Csr,
    rows: Vec<PathRow>,
    limit: usize,
    weights: Option<&'s [f64]>,
}

impl Out<'_> {
    fn cost(&self, edges: &[usize]) -> f64 {
        match self.weights {
            Some(w) => edges.iter().map(|&e| w[e]).sum(),
            None => edges.len() as f64,
        }
    }
    fn push_dense(&mut self, verts: &[u32], edges: Vec<usize>) -> Result<(), PathError> {
        let ids: Vec<i64> = verts.iter().map(|&v| self.g.ids[v as usize]).collect();
        self.push(ids, edges)
    }
    fn push(&mut self, verts: Vec<i64>, edges: Vec<usize>) -> Result<(), PathError> {
        if self.rows.len() >= self.limit {
            return Err(PathError::LimitExceeded(self.limit));
        }
        let cost = self.cost(&edges);
        self.rows.push(PathRow {
            dst: *verts.last().unwrap(),
            len: edges.len() as u32,
            cost,
            verts,
            edges,
        });
        Ok(())
    }
}

fn is_shortest_type(s: Selector) -> bool {
    matches!(s, Selector::Any | Selector::AnyShortest | Selector::AllShortest)
}

impl<'a> Searcher<'a> {
    /// Evaluate a path pattern from `start`. Rows may come in any order.
    pub fn paths(&mut self, start: i64, spec: &PathSpec<'_>) -> Result<Vec<PathRow>, PathError> {
        let g = self.g;
        let mut out = Out {
            g,
            rows: Vec::new(),
            limit: spec.limit,
            weights: spec.weights,
        };
        if spec.mode == PathMode::Walk && spec.selector == Selector::All && spec.max == UNBOUNDED {
            return Err(PathError::Unsupported(
                "WALK with ALL paths and no upper length bound is infinite".into(),
            ));
        }
        let Some(s) = g.dense(start) else {
            return Ok(out.rows);
        };
        if spec.min > spec.max {
            return Ok(out.rows);
        }
        if let Selector::AnyK(0) | Selector::ShortestK(0) | Selector::ShortestKGroups(0) | Selector::CheapestK(0) =
            spec.selector
        {
            return Ok(out.rows);
        }
        let target = match spec.target {
            Some(t) => match g.dense(t) {
                Some(d) => Some(d),
                None => return Ok(out.rows),
            },
            None => None,
        };
        if let Some(w) = spec.weights {
            if w.len() != g.n_input {
                return Err(PathError::Unsupported(format!(
                    "expected {} weights, got {}",
                    g.n_input,
                    w.len()
                )));
            }
        }
        match spec.mode {
            PathMode::Walk => self.walk_paths(s, target, spec, &mut out)?,
            mode => {
                let fast = spec.min <= 1
                    && (is_shortest_type(spec.selector) || spec.selector == Selector::AnyCheapest);
                if fast {
                    let walk_spec = PathSpec {
                        mode: PathMode::Walk,
                        ..spec.clone()
                    };
                    if target != Some(s) {
                        self.walk_paths(s, target, &walk_spec, &mut out)?;
                        out.rows.retain(|r| r.dst != start || r.len == 0);
                    }
                    let start_wanted = target.is_none_or(|t| t == s);
                    if start_wanted && spec.min == 1 && mode != PathMode::Acyclic {
                        // closed paths back to the start
                        self.enum_select(s, Some(s), spec, &mut out)?;
                    } else if start_wanted && spec.min == 0 && target == Some(s) {
                        out.push_dense(&[s], vec![])?;
                    }
                } else {
                    self.enum_select(s, target, spec, &mut out)?;
                }
            }
        }
        Ok(out.rows)
    }

    fn walk_paths(&mut self, s: u32, target: Option<u32>, spec: &PathSpec<'_>, out: &mut Out<'_>) -> Result<(), PathError> {
        let g = self.g;
        let (min, max) = (spec.min, spec.max);
        let start = g.ids[s as usize];
        match spec.selector {
            Selector::All => {
                if max == UNBOUNDED {
                    return Err(PathError::Unsupported(
                        "WALK with ALL paths and no upper length bound is infinite".into(),
                    ));
                }
                let mut q = PathQuery::new(PathMode::Walk).min_len(min).max_len(max);
                if let Some(t) = target {
                    q = q.end(g.ids[t as usize]);
                }
                let it = g.enumerate_paths(start, &q).map_err(|e| PathError::Unsupported(e.to_string()))?;
                for (v, e) in it {
                    out.push(v, e)?;
                }
            }
            Selector::Any | Selector::AnyShortest => match target {
                Some(t) => {
                    if let Some((v, e)) = self.shortest_walk_path(start, g.ids[t as usize], min, max) {
                        out.push(v, e)?;
                    }
                }
                None => {
                    for (_, _, v, e) in self.shortest_walks_with_paths(start, min, max) {
                        out.push(v, e)?;
                    }
                }
            },
            Selector::AllShortest | Selector::ShortestKGroups(_) | Selector::ShortestK(_) | Selector::AnyK(_) => {
                let (kl, per_dst) = match spec.selector {
                    Selector::AllShortest => (1, usize::MAX),
                    Selector::ShortestKGroups(k) => (k, usize::MAX),
                    Selector::ShortestK(k) | Selector::AnyK(k) => (k, k as usize),
                    _ => unreachable!(),
                };
                if kl == 0 {
                    return Ok(());
                }
                let dag = self.build_len_dag(s, kl, min, max, target);
                let mut taken: FxMap<u32, usize> = FxMap::default();
                for x in dag.dest_triples() {
                    let v = dag.tv[x as usize];
                    if target.is_some_and(|t| t != v) {
                        continue;
                    }
                    let n = taken.entry(v).or_insert(0);
                    let mut it = ChainIter::new(x);
                    while *n < per_dst {
                        let Some((vs, es)) = it.next(g, &dag) else { break };
                        *n += 1;
                        out.push_dense(&vs, es)?;
                    }
                }
            }
            Selector::AnyCheapest
                if min <= 1 && max == UNBOUNDED && target.is_some_and(|t| t != s) =>
            {
                // unconstrained single pair: bidirectional Dijkstra
                let w = spec.weights;
                let cost = move |e: usize| w.map_or(1.0, |w| w[e]);
                if let Some((_, vs, es)) = crate::weighted::bidi_dijkstra(g, s, target.unwrap(), &cost) {
                    out.push_dense(&vs, es)?;
                }
            }
            Selector::AnyCheapest | Selector::CheapestK(_) => {
                let k = match spec.selector {
                    Selector::CheapestK(k) => k as usize,
                    _ => 1,
                };
                let w = spec.weights;
                let cost = move |e: usize| w.map_or(1.0, |w| w[e]);
                // A* towards a single target (exact reverse distances)
                let h = match target {
                    Some(t) if k > 1 => Some(crate::labels::dist_to(g, t, &cost)),
                    _ => None,
                };
                let r = label_setting(g, s, k, min, max, &cost, target, h.as_deref());
                for &id in &r.hits {
                    if target.is_some_and(|t| r.labels[id as usize].v != t) {
                        continue;
                    }
                    let (vs, es) = label_path(g, &r.labels, id);
                    out.push_dense(&vs, es)?;
                }
            }
            Selector::AllCheapest => self.walk_all_cheapest(s, target, spec, out)?,
        }
        Ok(())
    }

    /// All cheapest walks per destination: Dijkstra over capped product
    /// states, then enumerate tight predecessor chains backwards.
    fn walk_all_cheapest(&mut self, s: u32, target: Option<u32>, spec: &PathSpec<'_>, out: &mut Out<'_>) -> Result<(), PathError> {
        let g = self.g;
        let (min, max) = (spec.min, spec.max);
        let w = spec.weights;
        let cost = move |e: usize| w.map_or(1.0, |w| w[e]);
        let r = label_setting(g, s, 1, min, max, &cost, None, None);
        let cap = r.cap;
        let dist = |v: u32, c: u32| r.settled.get(&(v, c)).map(|&id| r.labels[id as usize].cost);
        let rev = g.reversed();
        // destination states grouped by vertex
        let mut best: FxMap<u32, f64> = FxMap::default();
        let mut dests: Vec<(u32, u32)> = Vec::new();
        for &id in &r.hits {
            let l = r.labels[id as usize];
            if target.is_some_and(|t| t != l.v) {
                continue;
            }
            best.entry(l.v).or_insert(l.cost);
        }
        let mut keys: Vec<(u32, u32)> = r.settled.keys().copied().collect();
        keys.sort_unstable();
        for (v, c) in keys {
            let Some(&b) = best.get(&v) else { continue };
            let ok_len = if max == UNBOUNDED { c == min } else { c >= min };
            if ok_len && dist(v, c) == Some(b) {
                dests.push((v, c));
            }
        }
        let depth_guard = r.settled.len() + 2;
        let preds_of = |v: u32, c: u32| -> Vec<(u32, u32, usize)> {
            let dw = dist(v, c).unwrap();
            let mut p = Vec::new();
            let mut cs = Vec::new();
            if c > 0 {
                cs.push(c - 1);
            }
            // with a finite max the state carries the exact length
            if c == cap && max == UNBOUNDED {
                cs.push(c);
            }
            let base = rev.offsets[v as usize];
            for (i, &u) in rev.nbrs(v).iter().enumerate() {
                let ord = rev.edge_ids[base + i] as usize;
                for &cu in &cs {
                    if let Some(du) = dist(u, cu) {
                        if du + cost(ord) == dw {
                            p.push((u, cu, ord));
                        }
                    }
                }
            }
            p
        };
        for (v, c) in dests {
            // frames: (state, tight preds, next index, ordinal of the edge
            // leading from this state to the frame below)
            type Frame = ((u32, u32), Vec<(u32, u32, usize)>, usize, usize);
            let mut stack: Vec<Frame> = Vec::new();
            let push = |stack: &mut Vec<Frame>, st: (u32, u32), ord: usize, out: &mut Out<'_>| -> Result<(), PathError> {
                if stack.len() > depth_guard {
                    // only possible with zero-cost cycles: infinitely many ties
                    return Err(PathError::LimitExceeded(out.limit));
                }
                stack.push((st, preds_of(st.0, st.1), 0, ord));
                if st == (s, 0) {
                    let verts: Vec<u32> = stack.iter().rev().map(|f| f.0 .0).collect();
                    // edge of frame i leads to frame i-1; forward order = reversed
                    let edges: Vec<usize> = stack.iter().skip(1).rev().map(|f| f.3).collect();
                    out.push_dense(&verts, edges)?;
                }
                Ok(())
            };
            push(&mut stack, (v, c), 0, out)?;
            while let Some(top) = stack.last_mut() {
                if top.2 < top.1.len() {
                    let (u, cu, ord) = top.1[top.2];
                    top.2 += 1;
                    push(&mut stack, (u, cu), ord, out)?;
                } else {
                    stack.pop();
                }
            }
        }
        Ok(())
    }

    /// Generic selection by DFS enumeration (TRAIL / ACYCLIC / SIMPLE).
    fn enum_select(&mut self, s: u32, target: Option<u32>, spec: &PathSpec<'_>, out: &mut Out<'_>) -> Result<(), PathError> {
        let g = self.g;
        let start = g.ids[s as usize];
        let n = g.num_nodes() as u32;
        let cap = match spec.mode {
            PathMode::Walk => spec.max,
            PathMode::Acyclic => n.saturating_sub(1),
            PathMode::Simple => n,
            PathMode::Trail => g.n_input as u32,
        };
        let max_eff = spec.max.min(cap);
        if spec.min > max_eff {
            return Ok(());
        }
        let mut base = PathQuery::new(spec.mode);
        base.edge_keys = spec.edge_keys;
        if let Some(t) = target {
            base.end = Some(g.ids[t as usize]);
        }
        let mut budget = 0usize;
        let limit = out.limit;
        let charge = |budget: &mut usize| -> Result<(), PathError> {
            *budget += 1;
            if *budget > limit {
                Err(PathError::LimitExceeded(limit))
            } else {
                Ok(())
            }
        };
        let sel = spec.selector;
        match sel {
            Selector::All => {
                let q = PathQuery {
                    min_len: spec.min,
                    max_len: max_eff,
                    ..base
                };
                let it = g.enumerate_paths(start, &q).map_err(|e| PathError::Unsupported(e.to_string()))?;
                for (v, e) in it {
                    out.push(v, e)?;
                }
            }
            Selector::AnyCheapest | Selector::AllCheapest | Selector::CheapestK(_) => {
                let q = PathQuery {
                    min_len: spec.min,
                    max_len: max_eff,
                    ..base
                };
                let it = g.enumerate_paths(start, &q).map_err(|e| PathError::Unsupported(e.to_string()))?;
                let mut by_dst: FxMap<i64, Vec<Cand>> = FxMap::default();
                for (v, e) in it {
                    charge(&mut budget)?;
                    let c = out.cost(&e);
                    by_dst
                        .entry(*v.last().unwrap())
                        .or_default()
                        .push((c, e.len() as u32, v, e));
                }
                let mut dsts: Vec<i64> = by_dst.keys().copied().collect();
                dsts.sort_unstable();
                for d in dsts {
                    let mut c = by_dst.remove(&d).unwrap();
                    c.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                    let take = match sel {
                        Selector::AnyCheapest => 1,
                        Selector::CheapestK(k) => k as usize,
                        _ => {
                            let b = c[0].0;
                            c.iter().take_while(|x| x.0 == b).count()
                        }
                    };
                    for (_, _, v, e) in c.into_iter().take(take) {
                        out.push(v, e)?;
                    }
                }
            }
            _ => {
                // length-ordered: iterative deepening
                #[derive(Default)]
                struct St {
                    done: bool,
                    rows: usize,
                    groups: u32,
                    hit_this_level: bool,
                }
                let mut st: FxMap<i64, St> = FxMap::default();
                for len in spec.min..=max_eff {
                    let q = PathQuery {
                        min_len: len,
                        max_len: len,
                        ..base.clone()
                    };
                    let mut it = g.enumerate_paths(start, &q).map_err(|e| PathError::Unsupported(e.to_string()))?;
                    for (v, e) in it.by_ref() {
                        charge(&mut budget)?;
                        let d = *v.last().unwrap();
                        let x = st.entry(d).or_default();
                        if x.done {
                            continue;
                        }
                        x.hit_this_level = true;
                        let take = match sel {
                            Selector::Any | Selector::AnyShortest => {
                                x.done = true;
                                true
                            }
                            Selector::AllShortest | Selector::ShortestKGroups(_) => true,
                            Selector::AnyK(k) | Selector::ShortestK(k) => {
                                x.rows += 1;
                                if x.rows >= k as usize {
                                    x.done = true;
                                }
                                x.rows <= k as usize
                            }
                            _ => unreachable!(),
                        };
                        if take {
                            out.push(v, e)?;
                        }
                    }
                    let reached = it.reached_max;
                    for x in st.values_mut() {
                        if x.hit_this_level {
                            x.hit_this_level = false;
                            match sel {
                                Selector::AllShortest => x.done = true,
                                Selector::ShortestKGroups(k) => {
                                    x.groups += 1;
                                    if x.groups >= k {
                                        x.done = true;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if let Some(t) = target {
                        if st.get(&g.ids[t as usize]).is_some_and(|x| x.done) {
                            break;
                        }
                    } else if !reached {
                        break; // no path of this length at all: none longer either
                    }
                }
            }
        }
        Ok(())
    }
}

impl Csr {
    /// See [`Searcher::paths`].
    pub fn paths(&self, start: i64, spec: &PathSpec<'_>) -> Result<Vec<PathRow>, PathError> {
        self.searcher().paths(start, spec)
    }
}

/// (cost, len, vertices, edges) candidate used by the cheapest selectors.
type Cand = (f64, u32, Vec<i64>, Vec<usize>);
