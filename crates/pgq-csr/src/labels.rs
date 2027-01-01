//! Label-setting search over capped product states `(vertex, min(len, cap))`:
//! the `k` cheapest walks per destination with length in `min..=max`.
//!
//! * `cap = max` when `max` is finite (the state carries the exact length),
//!   `cap = min` when unbounded (lengths beyond `min` are interchangeable).
//! * Every state is popped at most `k` times, so the search terminates even
//!   with cycles and zero weights. The k cheapest walks to a vertex are among
//!   the k cheapest walks to each of its destination states.
//! * Order key: `(cost, len, discovery order)`, or `(cost + h(v), ...)` with
//!   an A* heuristic. `h` must be consistent (e.g. exact distances to the
//!   target from [`dist_to`]); hits are then only meaningful for the target.

use crate::{Csr, FxMap, NONE, UNBOUNDED};
use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// One label = one walk, stored as a parent-pointer tree.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Label {
    pub v: u32,
    pub c: u32,
    pub len: u32,
    pub cost: f64,
    pub parent: u32,
    pub slot: usize,
}

#[derive(Clone, Copy)]
struct Key {
    cost: f64,
    len: u32,
    id: u32,
}
impl PartialEq for Key {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Key {}
impl PartialOrd for Key {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Key {
    fn cmp(&self, o: &Self) -> Ordering {
        o.cost
            .total_cmp(&self.cost)
            .then(o.len.cmp(&self.len))
            .then(o.id.cmp(&self.id))
    }
}

pub(crate) struct LabelResult {
    pub labels: Vec<Label>,
    /// label ids of emitted walks, in non-decreasing (cost, len)
    pub hits: Vec<u32>,
    /// popped label per state (only meaningful for k == 1): state -> label id
    pub settled: FxMap<(u32, u32), u32>,
    pub cap: u32,
}

/// `cost(edge_ordinal)` gives the edge cost.
#[allow(clippy::too_many_arguments)]
pub(crate) fn label_setting(
    g: &Csr,
    s: u32,
    k: usize,
    min: u32,
    max: u32,
    cost: &dyn Fn(usize) -> f64,
    target: Option<u32>,
    h: Option<&[f64]>,
) -> LabelResult {
    let cap = if max == UNBOUNDED { min } else { max };
    let mut res = LabelResult {
        labels: Vec::new(),
        hits: Vec::new(),
        settled: FxMap::default(),
        cap,
    };
    if k == 0 || min > max {
        return res;
    }
    let mut pops: FxMap<(u32, u32), u32> = FxMap::default();
    let mut vhits: FxMap<u32, u32> = FxMap::default();
    let mut heap = BinaryHeap::new();
    res.labels.push(Label {
        v: s,
        c: 0,
        len: 0,
        cost: 0.0,
        parent: NONE,
        slot: 0,
    });
    heap.push(Key {
        cost: 0.0,
        len: 0,
        id: 0,
    });
    while let Some(Key { id, .. }) = heap.pop() {
        let l = res.labels[id as usize];
        let p = pops.entry((l.v, l.c)).or_insert(0);
        if *p as usize >= k {
            continue;
        }
        *p += 1;
        if k == 1 {
            res.settled.insert((l.v, l.c), id);
        }
        if l.len >= min {
            let h = vhits.entry(l.v).or_insert(0);
            if (*h as usize) < k {
                *h += 1;
                res.hits.push(id);
                if Some(l.v) == target && *h as usize == k {
                    break;
                }
            }
        }
        if l.len >= max {
            continue;
        }
        let nc = (l.c + 1).min(cap);
        let base = g.offsets[l.v as usize];
        for (i, &w) in g.nbrs(l.v).iter().enumerate() {
            if pops.get(&(w, nc)).is_some_and(|&p| p as usize >= k) {
                continue;
            }
            let hw = h.map_or(0.0, |h| h[w as usize]);
            if hw == f64::INFINITY {
                continue; // cannot reach the target
            }
            let slot = base + i;
            let ncost = l.cost + cost(g.edge_ids[slot] as usize);
            assert!(res.labels.len() < NONE as usize, "pgq-csr: too many labels");
            res.labels.push(Label {
                v: w,
                c: nc,
                len: l.len + 1,
                cost: ncost,
                parent: id,
                slot,
            });
            heap.push(Key {
                cost: ncost + hw,
                len: l.len + 1,
                id: (res.labels.len() - 1) as u32,
            });
        }
    }
    res
}

/// Rebuild `(dense vertices, edge ordinals)` of a label.
pub(crate) fn label_path(g: &Csr, labels: &[Label], id: u32) -> (Vec<u32>, Vec<usize>) {
    let mut verts = Vec::new();
    let mut edges = Vec::new();
    let mut cur = id;
    while cur != NONE {
        let l = labels[cur as usize];
        verts.push(l.v);
        if l.parent != NONE {
            edges.push(g.edge_ids[l.slot] as usize);
        }
        cur = l.parent;
    }
    verts.reverse();
    edges.reverse();
    (verts, edges)
}

/// Exact cheapest cost from every dense vertex to `t` (reverse Dijkstra),
/// `f64::INFINITY` if `t` is unreachable. A consistent A* heuristic.
pub(crate) fn dist_to(g: &Csr, t: u32, cost: &dyn Fn(usize) -> f64) -> Vec<f64> {
    let r = g.reversed();
    let mut d = vec![f64::INFINITY; g.num_nodes()];
    let mut done = vec![false; g.num_nodes()];
    let mut heap = BinaryHeap::new();
    d[t as usize] = 0.0;
    heap.push(Key { cost: 0.0, len: 0, id: t });
    while let Some(Key { cost: c, id: v, .. }) = heap.pop() {
        if done[v as usize] {
            continue;
        }
        done[v as usize] = true;
        for slot in r.offsets[v as usize]..r.offsets[v as usize + 1] {
            let w = r.targets[slot];
            let nc = c + cost(r.edge_ids[slot] as usize);
            if nc < d[w as usize] {
                d[w as usize] = nc;
                heap.push(Key { cost: nc, len: 0, id: w });
            }
        }
    }
    d
}
