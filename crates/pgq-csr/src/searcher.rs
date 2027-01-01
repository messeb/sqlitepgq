//! Reusable per-search scratch state; resetting between searches is O(1).

use crate::csr::{Csr, NONE, UNBOUNDED};
use std::collections::HashMap;
use std::collections::VecDeque;

/// Reusable traversal state for one [`Csr`]. Resetting between searches is O(1).
pub struct Searcher<'a> {
    pub(crate) g: &'a Csr,
    pub(crate) stamp: Vec<u32>,
    pub(crate) gen: u32,
    pub(crate) dist: Vec<u32>,
    pub(crate) parent: Vec<u32>,
    pub(crate) parent_slot: Vec<usize>,
    pub(crate) queue: VecDeque<u32>,
    pub(crate) fdist: Vec<f64>,
    pub(crate) settled: Vec<u32>,
    // product-state (walk) BFS buffers
    pub(crate) ws_dense: bool,
    pub(crate) ws_stride: usize,
    pub(crate) ws_gen: u32,
    pub(crate) ws_stamp: Vec<u32>,
    pub(crate) ws_par: Vec<(u32, u32, u32)>,
    pub(crate) ws_sparse: HashMap<(u32, u32), (u32, u32, u32)>,
    pub(crate) wqueue: VecDeque<(u32, u32, u32)>,
}

impl<'a> Searcher<'a> {
    pub(crate) fn new(g: &'a Csr) -> Self {
        let n = g.num_nodes();
        Searcher {
            g,
            stamp: vec![0; n],
            gen: 0,
            dist: vec![0; n],
            parent: vec![NONE; n],
            parent_slot: vec![0; n],
            queue: VecDeque::new(),
            fdist: vec![0.0; n],
            settled: vec![0; n],
            ws_dense: true,
            ws_stride: 1,
            ws_gen: 0,
            ws_stamp: Vec::new(),
            ws_par: Vec::new(),
            ws_sparse: HashMap::new(),
            wqueue: VecDeque::new(),
        }
    }

    pub(crate) fn next_gen(&mut self) {
        self.gen = self.gen.wrapping_add(1);
        if self.gen == 0 {
            self.stamp.iter_mut().for_each(|s| *s = 0);
            self.settled.iter_mut().for_each(|s| *s = 0);
            self.gen = 1;
        }
        self.queue.clear();
    }

    #[inline]
    pub(crate) fn visit(&mut self, v: u32) -> bool {
        let s = &mut self.stamp[v as usize];
        if *s == self.gen {
            false
        } else {
            *s = self.gen;
            true
        }
    }

    /// See [`Csr::bfs`].
    pub fn bfs(&mut self, start: i64, min: u32, max: u32) -> Vec<(i64, u32)> {
        let mut out = Vec::new();
        let Some(s) = self.g.dense(start) else {
            return out;
        };
        if min > max {
            return out;
        }
        self.next_gen();
        self.visit(s);
        self.dist[s as usize] = 0;
        self.queue.push_back(s);
        if min == 0 {
            out.push((start, 0));
        }
        let g = self.g;
        while let Some(v) = self.queue.pop_front() {
            let d = self.dist[v as usize];
            if d >= max {
                continue;
            }
            for &w in g.nbrs(v) {
                if self.visit(w) {
                    self.dist[w as usize] = d + 1;
                    if d + 1 >= min {
                        out.push((g.ids[w as usize], d + 1));
                    }
                    self.queue.push_back(w);
                }
            }
        }
        out
    }

    /// See [`Csr::bfs_walk`].
    pub fn bfs_walk(&mut self, start: i64, min: u32, max: u32) -> Vec<(i64, u32)> {
        let mut out = Vec::new();
        let Some(s) = self.g.dense(start) else {
            return out;
        };
        if min > max {
            return out;
        }
        let g = self.g;
        let max = if max == UNBOUNDED { g.num_nodes() as u32 } else { max };
        let mut level = vec![s];
        if min == 0 {
            out.push((start, 0));
        }
        let mut depth = 0u32;
        while !level.is_empty() && depth < max {
            depth += 1;
            self.next_gen();
            let mut next = Vec::new();
            for &v in &level {
                for &w in g.nbrs(v) {
                    if self.visit(w) {
                        next.push(w);
                    }
                }
            }
            if depth >= min {
                out.extend(next.iter().map(|&w| (g.ids[w as usize], depth)));
            }
            level = next;
        }
        out
    }

    /// DuckPGQ quantifier semantics: for every vertex `v`, the length of the
    /// shortest *walk* (vertices may repeat) from `start` to `v` whose length
    /// `k` satisfies `min <= k <= max`. Each vertex is reported at most once,
    /// in non-decreasing `k`. `max` may be [`UNBOUNDED`].
    ///
    /// Implemented as BFS over product states `(vertex, min(depth, min))`, so
    /// the state space is `n * (min + 1)` and always finite. State buffers are
    /// kept in the searcher and reset in O(1) between calls.
    pub fn shortest_walks(&mut self, start: i64, min: u32, max: u32) -> Vec<(i64, u32)> {
        let g = self.g;
        self.walk(start, min, max, None)
            .into_iter()
            .map(|(v, d)| (g.ids[v as usize], d))
            .collect()
    }

    /// Like [`Searcher::shortest_walks`], plus one witness walk per vertex:
    /// `(vertex, len, path vertices, input-edge ordinals)`. One BFS in total,
    /// so the cost is the traversal plus the output size.
    pub fn shortest_walks_with_paths(
        &mut self,
        start: i64,
        min: u32,
        max: u32,
    ) -> Vec<(i64, u32, Vec<i64>, Vec<usize>)> {
        let hits = self.walk(start, min, max, None);
        let g = self.g;
        hits.into_iter()
            .map(|(v, d)| {
                let (pv, pe) = self.walk_reconstruct(v, min);
                (g.ids[v as usize], d, pv, pe)
            })
            .collect()
    }

    /// One shortest walk `start -> end` with length in `min..=max`
    /// (see [`Searcher::shortest_walks`]): vertex list and input-edge ordinals.
    /// Stops as soon as `end` is reached.
    pub fn shortest_walk_path(
        &mut self,
        start: i64,
        end: i64,
        min: u32,
        max: u32,
    ) -> Option<(Vec<i64>, Vec<usize>)> {
        let t = self.g.dense(end)?;
        let hits = self.walk(start, min, max, Some(t));
        if hits.last().map(|h| h.0) != Some(t) {
            return None;
        }
        Some(self.walk_reconstruct(t, min))
    }

    /// Length of the shortest qualifying walk `start -> end`, if any.
    pub fn shortest_walk_len(&mut self, start: i64, end: i64, min: u32, max: u32) -> Option<u32> {
        let t = self.g.dense(end)?;
        let hits = self.walk(start, min, max, Some(t));
        hits.last().filter(|h| h.0 == t).map(|h| h.1)
    }

    // ---- product-state BFS core -------------------------------------------

    /// Prepare state storage for `stride = min + 1`; returns whether dense.
    pub(crate) fn ws_reset(&mut self, min: u32) {
        let n = self.g.num_nodes();
        let stride = min as usize + 1;
        self.ws_stride = stride;
        match n.checked_mul(stride) {
            Some(sz) if sz <= DENSE_STATE_LIMIT => {
                self.ws_dense = true;
                if self.ws_stamp.len() < sz {
                    self.ws_stamp.resize(sz, 0);
                    self.ws_par.resize(sz, (NONE, 0, 0));
                }
                self.ws_gen = self.ws_gen.wrapping_add(1);
                if self.ws_gen == 0 {
                    self.ws_stamp.iter_mut().for_each(|x| *x = 0);
                    self.ws_gen = 1;
                }
            }
            _ => {
                self.ws_dense = false;
                self.ws_sparse.clear();
            }
        }
    }

    #[inline]
    pub(crate) fn ws_seen(&self, v: u32, c: u32) -> bool {
        if self.ws_dense {
            self.ws_stamp[v as usize * self.ws_stride + c as usize] == self.ws_gen
        } else {
            self.ws_sparse.contains_key(&(v, c))
        }
    }

    #[inline]
    pub(crate) fn ws_set(&mut self, v: u32, c: u32, par: (u32, u32, u32)) {
        if self.ws_dense {
            let i = v as usize * self.ws_stride + c as usize;
            self.ws_stamp[i] = self.ws_gen;
            self.ws_par[i] = par;
        } else {
            self.ws_sparse.insert((v, c), par);
        }
    }

    #[inline]
    pub(crate) fn ws_par(&self, v: u32, c: u32) -> (u32, u32, u32) {
        if self.ws_dense {
            self.ws_par[v as usize * self.ws_stride + c as usize]
        } else {
            self.ws_sparse[&(v, c)]
        }
    }

    /// Runs the product-state BFS; returns dense `(vertex, len)` hits in order.
    /// With `target`, stops right after the target is reported (it is then last).
    pub(crate) fn walk(&mut self, start: i64, min: u32, max: u32, target: Option<u32>) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        let Some(s) = self.g.dense(start) else {
            return out;
        };
        if min > max {
            return out;
        }
        let g = self.g;
        self.ws_reset(min);
        self.ws_set(s, 0, (NONE, 0, 0));
        self.wqueue.clear();
        self.wqueue.push_back((s, 0, 0));
        if min == 0 {
            out.push((s, 0));
            if target == Some(s) {
                return out;
            }
        }
        while let Some((v, c, d)) = self.wqueue.pop_front() {
            if d >= max {
                continue;
            }
            let nc = (c + 1).min(min);
            let base = g.offsets[v as usize];
            for (i, &w) in g.nbrs(v).iter().enumerate() {
                if !self.ws_seen(w, nc) {
                    self.ws_set(w, nc, (v, c, (base + i) as u32));
                    if nc == min {
                        out.push((w, d + 1));
                        if target == Some(w) {
                            return out;
                        }
                    }
                    self.wqueue.push_back((w, nc, d + 1));
                }
            }
        }
        out
    }

    /// Rebuild the walk ending in state `(t, min)` from the last `walk` run.
    pub(crate) fn walk_reconstruct(&self, t: u32, min: u32) -> (Vec<i64>, Vec<usize>) {
        let g = self.g;
        let mut verts = vec![t];
        let mut edges = Vec::new();
        let (mut v, mut c) = (t, min);
        loop {
            let (pv, pc, slot) = self.ws_par(v, c);
            if pv == NONE {
                break;
            }
            edges.push(g.edge_ids[slot as usize] as usize);
            verts.push(pv);
            v = pv;
            c = pc;
        }
        verts.reverse();
        edges.reverse();
        (verts.into_iter().map(|v| g.ids[v as usize]).collect(), edges)
    }

    /// Shortest path `a -> b`: vertex list and edge ordinals.
    pub fn shortest_path(&mut self, a: i64, b: i64) -> Option<(Vec<i64>, Vec<usize>)> {
        let sa = self.g.dense(a)?;
        let sb = self.g.dense(b)?;
        if sa == sb {
            return Some((vec![a], vec![]));
        }
        let g = self.g;
        self.next_gen();
        self.visit(sa);
        self.parent[sa as usize] = NONE;
        self.queue.push_back(sa);
        'outer: while let Some(v) = self.queue.pop_front() {
            let base = g.offsets[v as usize];
            for (i, &w) in g.nbrs(v).iter().enumerate() {
                if self.visit(w) {
                    self.parent[w as usize] = v;
                    self.parent_slot[w as usize] = base + i;
                    if w == sb {
                        break 'outer;
                    }
                    self.queue.push_back(w);
                }
            }
        }
        if self.stamp[sb as usize] != self.gen {
            return None;
        }
        let mut verts = vec![sb];
        let mut edges = Vec::new();
        let mut cur = sb;
        while cur != sa {
            edges.push(g.edge_ids[self.parent_slot[cur as usize]] as usize);
            cur = self.parent[cur as usize];
            verts.push(cur);
        }
        verts.reverse();
        edges.reverse();
        Some((verts.into_iter().map(|v| g.ids[v as usize]).collect(), edges))
    }
}

#[cfg(not(test))]
pub(crate) const DENSE_STATE_LIMIT: usize = 1 << 24;
// Product-state storage is dense up to this many states.
// unit tests exercise the sparse map on tiny graphs; integration tests use dense
#[cfg(test)]
pub(crate) const DENSE_STATE_LIMIT: usize = 8;
