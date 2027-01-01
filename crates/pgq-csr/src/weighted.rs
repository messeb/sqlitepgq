//! Weighted traversals: Dijkstra cheapest paths, k shortest walks, and Yen's
//! k shortest loopless paths.

use crate::labels::{dist_to, label_path, label_setting};
use crate::{Csr, Searcher, NONE, UNBOUNDED};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashSet};

/// A path with its total cost. `vertices` includes the start; `edges` are
/// input-edge ordinals (`edges.len() == vertices.len() - 1`).
#[derive(Clone, Debug, PartialEq)]
pub struct WeightedPath {
    pub cost: f64,
    pub vertices: Vec<i64>,
    pub edges: Vec<usize>,
}

/// Min-heap entry ordered by (cost, tie).
#[derive(Clone, Copy, Debug)]
struct Item {
    cost: f64,
    tie: u32,
}

impl PartialEq for Item {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Item {}
impl PartialOrd for Item {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Item {
    fn cmp(&self, o: &Self) -> Ordering {
        // reversed: BinaryHeap is a max-heap
        o.cost.total_cmp(&self.cost).then(o.tie.cmp(&self.tie))
    }
}

/// Restrictions used by Yen's spur searches.
struct Bans<'b> {
    /// dense vertices that may not be entered
    vertices: &'b HashSet<u32>,
    /// (dense vertex, edge ordinal) slots that may not be used
    edges: &'b HashSet<(u32, u32)>,
}

impl<'a> Searcher<'a> {
    /// Dijkstra from dense `s`. Tentative vertices have `stamp == gen`, settled
    /// ones also `settled == gen`; costs in `fdist`, parents in
    /// `parent`/`parent_slot`. Returns the settle order. Stops after settling
    /// `target` or when the next cost exceeds `max_cost`.
    fn dijkstra(
        &mut self,
        s: u32,
        target: Option<u32>,
        max_cost: f64,
        weighted: bool,
        bans: Option<&Bans<'_>>,
        h: Option<&[f64]>,
    ) -> Vec<u32> {
        let g = self.g;
        self.next_gen();
        let gen = self.gen;
        if self.settled.len() != g.num_nodes() {
            self.settled = vec![0; g.num_nodes()];
        }
        let mut order = Vec::new();
        let mut heap = BinaryHeap::new();
        self.stamp[s as usize] = gen;
        self.fdist[s as usize] = 0.0;
        self.parent[s as usize] = NONE;
        let hv = |v: u32| h.map_or(0.0, |h| h[v as usize]);
        heap.push(Item { cost: hv(s), tie: s });
        while let Some(Item { cost: f, tie: v }) = heap.pop() {
            let cost = self.fdist[v as usize];
            if self.settled[v as usize] == gen || f > cost + hv(v) {
                continue; // settled or stale
            }
            if cost > max_cost {
                break;
            }
            self.settled[v as usize] = gen;
            order.push(v);
            if Some(v) == target {
                break;
            }
            let base = g.offsets[v as usize];
            for (i, &w) in g.nbrs(v).iter().enumerate() {
                let slot = base + i;
                if self.settled[w as usize] == gen {
                    continue;
                }
                if let Some(b) = bans {
                    if b.vertices.contains(&w) || b.edges.contains(&(v, g.edge_ids[slot])) {
                        continue;
                    }
                }
                let hw = hv(w);
                if hw == f64::INFINITY {
                    continue;
                }
                let nc = cost + g.slot_cost(slot, weighted);
                if self.stamp[w as usize] != gen || nc < self.fdist[w as usize] {
                    self.stamp[w as usize] = gen;
                    self.fdist[w as usize] = nc;
                    self.parent[w as usize] = v;
                    self.parent_slot[w as usize] = slot;
                    heap.push(Item { cost: nc + hw, tie: w });
                }
            }
        }
        order
    }

    fn rebuild(&self, s: u32, t: u32) -> (Vec<u32>, Vec<usize>) {
        let g = self.g;
        let mut verts = vec![t];
        let mut edges = Vec::new();
        let mut cur = t;
        while cur != s {
            edges.push(g.edge_ids[self.parent_slot[cur as usize]] as usize);
            cur = self.parent[cur as usize];
            verts.push(cur);
        }
        verts.reverse();
        edges.reverse();
        (verts, edges)
    }

    fn to_path(&self, cost: f64, verts: &[u32], edges: Vec<usize>) -> WeightedPath {
        WeightedPath {
            cost,
            vertices: verts.iter().map(|&v| self.g.ids[v as usize]).collect(),
            edges,
        }
    }

    /// Cheapest path `a -> b` by edge weight (1.0 per edge if unweighted).
    pub fn cheapest_path(&mut self, a: i64, b: i64) -> Option<WeightedPath> {
        let s = self.g.dense(a)?;
        let t = self.g.dense(b)?;
        if s == t {
            return Some(self.to_path(0.0, &[s], vec![]));
        }
        let (cost, v, e) = bidi_dijkstra(self.g, s, t, &|e| self.g.edge_weight(e))?;
        Some(self.to_path(cost, &v, e))
    }

    /// Single-source cheapest costs: every vertex with cost `<= max_cost`
    /// (use `f64::INFINITY` for all), in non-decreasing cost. Includes `a` at 0.
    pub fn cheapest_paths_from(&mut self, a: i64, max_cost: f64) -> Vec<(i64, f64)> {
        let Some(s) = self.g.dense(a) else {
            return Vec::new();
        };
        let order = self.dijkstra(s, None, max_cost, true, None, None);
        order
            .into_iter()
            .map(|v| (self.g.ids[v as usize], self.fdist[v as usize]))
            .collect()
    }

    /// Like [`Searcher::cheapest_paths_from`] with one cheapest path per vertex.
    pub fn cheapest_paths_from_with_paths(&mut self, a: i64, max_cost: f64) -> Vec<WeightedPath> {
        let Some(s) = self.g.dense(a) else {
            return Vec::new();
        };
        let order = self.dijkstra(s, None, max_cost, true, None, None);
        order
            .into_iter()
            .map(|v| {
                let (vs, es) = self.rebuild(s, v);
                self.to_path(self.fdist[v as usize], &vs, es)
            })
            .collect()
    }

    /// The `k` cheapest walks `a -> b` (vertices and edges may repeat), in
    /// non-decreasing (cost, len). `weighted = false` uses hop count as cost.
    /// Includes the empty walk when `a == b`.
    pub fn k_shortest_walks(&mut self, a: i64, b: i64, k: usize, weighted: bool) -> Vec<WeightedPath> {
        self.k_shortest_walks_bounded(a, b, k, weighted, 0, UNBOUNDED)
    }

    /// Like [`Searcher::k_shortest_walks`], restricted to walks with
    /// `min <= len <= max` (`max` may be [`UNBOUNDED`]; always terminates).
    pub fn k_shortest_walks_bounded(
        &mut self,
        a: i64,
        b: i64,
        k: usize,
        weighted: bool,
        min: u32,
        max: u32,
    ) -> Vec<WeightedPath> {
        let g = self.g;
        let (Some(s), Some(t)) = (g.dense(a), g.dense(b)) else {
            return Vec::new();
        };
        // unweighted: cost == len, so any shortest walk respects the (cost, len) order
        if k == 1 && !weighted && min == 0 && max == UNBOUNDED {
            if s == t {
                return vec![self.to_path(0.0, &[s], vec![])];
            }
            return bidi_dijkstra(g, s, t, &|e| if weighted { g.edge_weight(e) } else { 1.0 })
                .map(|(c, v, e)| vec![self.to_path(c, &v, e)])
                .unwrap_or_default();
        }
        let cost = |e: usize| if weighted { g.edge_weight(e) } else { 1.0 };
        let h = if k > 1 { Some(dist_to(g, t, &cost)) } else { None };
        let r = label_setting(g, s, k, min, max, &cost, Some(t), h.as_deref());
        r.hits
            .iter()
            .filter(|&&id| r.labels[id as usize].v == t)
            .map(|&id| {
                let (v, e) = label_path(g, &r.labels, id);
                self.to_path(r.labels[id as usize].cost, &v, e)
            })
            .collect()
    }

    /// Yen's algorithm: the `k` cheapest loopless paths `a -> b` (no repeated
    /// vertex), in non-decreasing cost. `weighted = false` uses hop count.
    /// Parallel edges yield distinct paths.
    pub fn k_shortest_paths(&mut self, a: i64, b: i64, k: usize, weighted: bool) -> Vec<WeightedPath> {
        let g = self.g;
        let (Some(s), Some(t)) = (g.dense(a), g.dense(b)) else {
            return Vec::new();
        };
        if k == 0 {
            return Vec::new();
        }
        if s == t {
            return vec![self.to_path(0.0, &[s], vec![])];
        }
        if k == 1 {
            return bidi_dijkstra(g, s, t, &|e| if weighted { g.edge_weight(e) } else { 1.0 })
                .map(|(c, v, e)| vec![self.to_path(c, &v, e)])
                .unwrap_or_default();
        }
        // A* heuristic for every spur search: bans only remove edges, so the
        // unrestricted distances to t stay consistent
        let h = dist_to(g, t, &|e| if weighted { g.edge_weight(e) } else { 1.0 });
        if h[s as usize] == f64::INFINITY {
            return Vec::new();
        }
        let none_v = HashSet::new();
        let none_e = HashSet::new();
        let first = {
            let bans = Bans { vertices: &none_v, edges: &none_e };
            let order = self.dijkstra(s, Some(t), f64::INFINITY, weighted, Some(&bans), Some(&h));
            if order.last() != Some(&t) {
                return Vec::new();
            }
            let (v, e) = self.rebuild(s, t);
            (self.fdist[t as usize], v, e)
        };
        // accepted: (cost, dense verts, edge ordinals)
        let mut accepted: Vec<(f64, Vec<u32>, Vec<usize>)> = vec![first];
        let mut seen: HashSet<Vec<usize>> = HashSet::new();
        seen.insert(accepted[0].2.clone());
        // candidates: min-heap by (cost, seq)
        let mut cand: Vec<(f64, Vec<u32>, Vec<usize>)> = Vec::new();
        let mut cand_heap = BinaryHeap::new();
        while accepted.len() < k {
            let (_, pv, pe) = accepted.last().unwrap().clone();
            for i in 0..pe.len() {
                let spur = pv[i];
                let root_v = &pv[..=i];
                let root_e = &pe[..i];
                let root_cost: f64 = root_e
                    .iter()
                    .map(|&e| if weighted { g.edge_weight(e) } else { 1.0 })
                    .sum();
                let mut ban_e: HashSet<(u32, u32)> = HashSet::new();
                for (_, av, ae) in &accepted {
                    if ae.len() > i && av[..=i] == *root_v && ae[..i] == *root_e {
                        ban_e.insert((spur, ae[i] as u32));
                    }
                }
                let ban_v: HashSet<u32> = root_v[..i].iter().copied().collect();
                let bans = Bans { vertices: &ban_v, edges: &ban_e };
                let order = self.dijkstra(spur, Some(t), f64::INFINITY, weighted, Some(&bans), Some(&h));
                if order.last() != Some(&t) {
                    continue;
                }
                let (sv, se) = self.rebuild(spur, t);
                let mut tv = root_v.to_vec();
                tv.extend_from_slice(&sv[1..]);
                let mut te = root_e.to_vec();
                te.extend_from_slice(&se);
                if seen.insert(te.clone()) {
                    let cost = root_cost + self.fdist[t as usize];
                    cand.push((cost, tv, te));
                    cand_heap.push(Item {
                        cost,
                        tie: (cand.len() - 1) as u32,
                    });
                }
            }
            let Some(Item { tie, .. }) = cand_heap.pop() else {
                break;
            };
            accepted.push(std::mem::take(&mut cand[tie as usize]));
        }
        accepted
            .into_iter()
            .map(|(c, v, e)| self.to_path(c, &v, e))
            .collect()
    }
}

impl Csr {
    /// See [`Searcher::cheapest_path`].
    pub fn cheapest_path(&self, a: i64, b: i64) -> Option<WeightedPath> {
        self.searcher().cheapest_path(a, b)
    }

    /// See [`Searcher::cheapest_paths_from`].
    pub fn cheapest_paths_from(&self, a: i64, max_cost: f64) -> Vec<(i64, f64)> {
        self.searcher().cheapest_paths_from(a, max_cost)
    }

    /// See [`Searcher::cheapest_paths_from_with_paths`].
    pub fn cheapest_paths_from_with_paths(&self, a: i64, max_cost: f64) -> Vec<WeightedPath> {
        self.searcher().cheapest_paths_from_with_paths(a, max_cost)
    }

    /// See [`Searcher::k_shortest_walks`].
    pub fn k_shortest_walks(&self, a: i64, b: i64, k: usize, weighted: bool) -> Vec<WeightedPath> {
        self.searcher().k_shortest_walks(a, b, k, weighted)
    }

    /// See [`Searcher::k_shortest_walks_bounded`].
    pub fn k_shortest_walks_bounded(
        &self,
        a: i64,
        b: i64,
        k: usize,
        weighted: bool,
        min: u32,
        max: u32,
    ) -> Vec<WeightedPath> {
        self.searcher().k_shortest_walks_bounded(a, b, k, weighted, min, max)
    }

    /// See [`Searcher::k_shortest_paths`].
    pub fn k_shortest_paths(&self, a: i64, b: i64, k: usize, weighted: bool) -> Vec<WeightedPath> {
        self.searcher().k_shortest_paths(a, b, k, weighted)
    }
}

/// Bidirectional Dijkstra `s -> t` (`s != t`) over the graph and its cached
/// transpose. Returns (cost, dense vertices, edge ordinals).
pub(crate) fn bidi_dijkstra(g: &Csr, s: u32, t: u32, cost: &dyn Fn(usize) -> f64) -> Option<(f64, Vec<u32>, Vec<usize>)> {
    use crate::FxMap;
    let edge_cost = cost;
    let r = g.reversed();
    // per side: dist, (parent, slot), settled
    let mut dist: [FxMap<u32, f64>; 2] = [FxMap::default(), FxMap::default()];
    let mut par: [FxMap<u32, (u32, usize)>; 2] = [FxMap::default(), FxMap::default()];
    let mut done: [FxMap<u32, ()>; 2] = [FxMap::default(), FxMap::default()];
    let mut heap: [BinaryHeap<Item>; 2] = [BinaryHeap::new(), BinaryHeap::new()];
    let graphs = [g, r];
    dist[0].insert(s, 0.0);
    dist[1].insert(t, 0.0);
    heap[0].push(Item { cost: 0.0, tie: s });
    heap[1].push(Item { cost: 0.0, tie: t });
    let mut best = f64::INFINITY;
    let mut meet = NONE;
    loop {
        // drop stale tops
        for d in 0..2 {
            while let Some(top) = heap[d].peek() {
                if done[d].contains_key(&top.tie) {
                    heap[d].pop();
                } else {
                    break;
                }
            }
        }
        let tf = heap[0].peek().map_or(f64::INFINITY, |i| i.cost);
        let tb = heap[1].peek().map_or(f64::INFINITY, |i| i.cost);
        if tf + tb >= best || (tf.is_infinite() && tb.is_infinite()) {
            break;
        }
        let d = if tf <= tb { 0 } else { 1 };
        let Item { cost, tie: u } = heap[d].pop().unwrap();
        done[d].insert(u, ());
        let gr = graphs[d];
        for slot in gr.offsets[u as usize]..gr.offsets[u as usize + 1] {
            let w = gr.targets[slot];
            let nc = cost + edge_cost(gr.edge_ids[slot] as usize);
            if dist[d].get(&w).is_none_or(|&c| nc < c) {
                dist[d].insert(w, nc);
                par[d].insert(w, (u, gr.edge_ids[slot] as usize));
                heap[d].push(Item { cost: nc, tie: w });
            }
            if let Some(&o) = dist[1 - d].get(&w) {
                let c = dist[d][&w] + o;
                if c < best {
                    best = c;
                    meet = w;
                }
            }
        }
    }
    if meet == NONE {
        return None;
    }
    let mut verts = vec![meet];
    let mut edges = vec![];
    let mut v = meet;
    while v != s {
        let (p, e) = par[0][&v];
        verts.push(p);
        edges.push(e);
        v = p;
    }
    verts.reverse();
    edges.reverse();
    let mut v = meet;
    while v != t {
        let (p, e) = par[1][&v];
        verts.push(p);
        edges.push(e);
        v = p;
    }
    Some((best, verts, edges))
}
