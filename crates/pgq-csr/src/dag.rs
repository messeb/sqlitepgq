//! Layered DAG of shortest walks over product states `(vertex, min(len, min))`,
//! keeping up to `kl` distinct lengths per state.
//!
//! A *triple* is `(vertex, c, len)`. Triples are created level by level (BFS
//! over lengths); every triple stores all predecessor triples at `len - 1`.
//! With `kl = 1` the DAG holds exactly the shortest walks to every state
//! (ALL SHORTEST); with `kl = k` it holds every walk whose length is among the
//! `k` smallest distinct lengths of its end state (SHORTEST k GROUPS).
//! Walks map 1:1 to triple chains, so enumeration has no duplicates, and every
//! chain reaches the root (no dead ends).

use crate::{Csr, Searcher, NONE};

pub(crate) struct LenDag {
    pub tv: Vec<u32>,
    pub tc: Vec<u32>,
    pub tlen: Vec<u32>,
    /// `pred[pred_off[x]..pred_off[x+1]]` = (parent triple, edge ordinal)
    pub pred_off: Vec<usize>,
    pub pred: Vec<(u32, u32)>,
    pub min: u32,
}

impl LenDag {
    pub fn len(&self) -> usize {
        self.tv.len()
    }

    /// Number of walks ending in each triple (saturating).
    pub fn counts(&self) -> Vec<u64> {
        let mut c = vec![0u64; self.len()];
        if !c.is_empty() {
            c[0] = 1;
        }
        for x in 1..self.len() {
            let mut sum = 0u64;
            for &(p, _) in &self.pred[self.pred_off[x]..self.pred_off[x + 1]] {
                sum = sum.saturating_add(c[p as usize]);
            }
            c[x] = sum;
        }
        c
    }

    /// Destination triples (c == min) in creation (= length) order.
    pub fn dest_triples(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.len() as u32).filter(move |&x| self.tc[x as usize] == self.min)
    }
}

impl<'a> Searcher<'a> {
    /// Build the DAG from dense `s`. With `target`, stops as soon as the
    /// target's `kl`-th length level (state `(target, min)`) is complete.
    pub(crate) fn build_len_dag(&mut self, s: u32, kl: u32, min: u32, max: u32, target: Option<u32>) -> LenDag {
        let g = self.g;
        let mut d = LenDag {
            tv: vec![s],
            tc: vec![0],
            tlen: vec![0],
            pred_off: Vec::new(),
            pred: Vec::new(),
            min,
        };
        let mut flat: Vec<(u32, u32, u32)> = Vec::new(); // (child, parent, ordinal)
        // state -> (count, last_level, last_idx)
        self.ws_reset(min);
        self.ws_set(s, 0, (1, 0, 0));
        let target_done = |this: &Self, upto: u32| -> bool {
            match target {
                Some(t) if this.ws_seen(t, min) => {
                    let (cnt, lvl, _) = this.ws_par(t, min);
                    cnt >= kl && lvl <= upto
                }
                _ => false,
            }
        };
        let mut level: Vec<u32> = vec![0];
        let mut l = 0u32;
        if kl > 0 && !target_done(self, 0) {
            while !level.is_empty() && l < max {
                let mut next = Vec::new();
                for &x in &level {
                    let (v, c) = (d.tv[x as usize], d.tc[x as usize]);
                    let nc = (c + 1).min(min);
                    let base = g.offsets[v as usize];
                    for (i, &w) in g.nbrs(v).iter().enumerate() {
                        let ord = g.edge_ids[base + i];
                        if self.ws_seen(w, nc) {
                            let (cnt, lvl, idx) = self.ws_par(w, nc);
                            if lvl == l + 1 {
                                flat.push((idx, x, ord));
                                continue;
                            }
                            if cnt >= kl {
                                continue;
                            }
                            let idx = d.tv.len() as u32;
                            self.ws_set(w, nc, (cnt + 1, l + 1, idx));
                            d.tv.push(w);
                            d.tc.push(nc);
                            d.tlen.push(l + 1);
                            flat.push((idx, x, ord));
                            next.push(idx);
                        } else {
                            let idx = d.tv.len() as u32;
                            assert!(idx < NONE, "pgq-csr: DAG too large");
                            self.ws_set(w, nc, (1, l + 1, idx));
                            d.tv.push(w);
                            d.tc.push(nc);
                            d.tlen.push(l + 1);
                            flat.push((idx, x, ord));
                            next.push(idx);
                        }
                    }
                }
                l += 1;
                level = next;
                if target_done(self, l) {
                    break;
                }
            }
        }
        // counting sort preds by child
        let n = d.tv.len();
        let mut off = vec![0usize; n + 1];
        for &(c, _, _) in &flat {
            off[c as usize + 1] += 1;
        }
        for i in 0..n {
            off[i + 1] += off[i];
        }
        let mut cur = off.clone();
        let mut pred = vec![(0u32, 0u32); flat.len()];
        for &(c, p, o) in &flat {
            pred[cur[c as usize]] = (p, o);
            cur[c as usize] += 1;
        }
        d.pred_off = off;
        d.pred = pred;
        d
    }
}

/// Backward DFS over predecessor lists, enumerating every chain root -> `x`.
pub(crate) struct ChainIter {
    /// (triple, next pred position)
    stack: Vec<(u32, usize)>,
    started: bool,
}

impl ChainIter {
    pub fn new(x: u32) -> Self {
        ChainIter {
            stack: vec![(x, 0)],
            started: false,
        }
    }

    /// Next chain as (dense vertices, edge ordinals), forward order.
    pub fn next(&mut self, g: &Csr, d: &LenDag) -> Option<(Vec<u32>, Vec<usize>)> {
        let _ = g;
        if self.started {
            // backtrack from the previous emitted root
            self.stack.pop();
        }
        self.started = true;
        loop {
            let &mut (x, ref mut pos) = self.stack.last_mut()?;
            if x == 0 {
                // reached root: emit (vertices reversed from stack)
                let verts: Vec<u32> = self.stack.iter().rev().map(|&(t, _)| d.tv[t as usize]).collect();
                let mut edges = Vec::with_capacity(self.stack.len().saturating_sub(1));
                for i in (0..self.stack.len() - 1).rev() {
                    let (t, p) = self.stack[i];
                    let (_, o) = d.pred[d.pred_off[t as usize] + p - 1];
                    edges.push(o as usize);
                }
                return Some((verts, edges));
            }
            let lo = d.pred_off[x as usize];
            let hi = d.pred_off[x as usize + 1];
            if lo + *pos < hi {
                let (p, _) = d.pred[lo + *pos];
                *pos += 1;
                self.stack.push((p, 0));
            } else {
                self.stack.pop();
            }
        }
    }
}

/// All shortest walks `a -> b` with length in `min..=max` (see
/// [`Searcher::all_shortest_walks`]). Iterates `(vertices, edge ordinals)`.
pub struct AllShortest<'a> {
    g: &'a Csr,
    dag: LenDag,
    target: Option<u32>,
    count: u64,
    it: Option<ChainIter>,
}

impl<'a> AllShortest<'a> {
    /// Length of the shortest qualifying walk, `None` if there is none.
    pub fn len(&self) -> Option<u32> {
        self.target.map(|t| self.dag.tlen[t as usize])
    }

    /// Whether there is no qualifying walk.
    pub fn is_empty(&self) -> bool {
        self.target.is_none()
    }

    /// Number of shortest walks (saturating at `u64::MAX`).
    pub fn total(&self) -> u64 {
        self.count
    }
}

impl Iterator for AllShortest<'_> {
    type Item = (Vec<i64>, Vec<usize>);
    fn next(&mut self) -> Option<Self::Item> {
        let it = self.it.as_mut()?;
        let (v, e) = it.next(self.g, &self.dag)?;
        Some((v.into_iter().map(|x| self.g.ids[x as usize]).collect(), e))
    }
}

/// Single-source ALL SHORTEST: `(destination, vertices, edge ordinals)` for
/// every shortest qualifying walk to every destination, grouped by
/// destination in non-decreasing length.
pub struct AllShortestFrom<'a> {
    g: &'a Csr,
    dag: LenDag,
    dests: Vec<u32>,
    pos: usize,
    it: Option<ChainIter>,
}

impl Iterator for AllShortestFrom<'_> {
    type Item = (i64, Vec<i64>, Vec<usize>);
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.it.is_none() {
                let &x = self.dests.get(self.pos)?;
                self.pos += 1;
                self.it = Some(ChainIter::new(x));
            }
            match self.it.as_mut().unwrap().next(self.g, &self.dag) {
                Some((v, e)) => {
                    let ids: Vec<i64> = v.into_iter().map(|x| self.g.ids[x as usize]).collect();
                    return Some((*ids.last().unwrap(), ids, e));
                }
                None => self.it = None,
            }
        }
    }
}

impl<'a> Searcher<'a> {
    /// ALL SHORTEST walks `a -> b` with length in `min..=max` (`max` may be
    /// [`crate::UNBOUNDED`]). Lazy; use `.take(n)` to limit, `.total()` for the count without enumerating.
    pub fn all_shortest_walks(&mut self, a: i64, b: i64, min: u32, max: u32) -> AllShortest<'a> {
        let g = self.g;
        let empty = |dag| AllShortest {
            g,
            dag,
            target: None,
            count: 0,
            it: None,
        };
        let (Some(s), Some(t)) = (g.dense(a), g.dense(b)) else {
            return empty(LenDag::empty());
        };
        if min > max {
            return empty(LenDag::empty());
        }
        let dag = self.build_len_dag(s, 1, min, max, Some(t));
        let x = (0..dag.len() as u32).find(|&x| dag.tv[x as usize] == t && dag.tc[x as usize] == min);
        match x {
            None => empty(dag),
            Some(x) => {
                let count = dag.counts()[x as usize];
                AllShortest {
                    g,
                    dag,
                    target: Some(x),
                    count,
                    it: Some(ChainIter::new(x)),
                }
            }
        }
    }

    /// Single-source ALL SHORTEST (see [`AllShortestFrom`]). One BFS total.
    pub fn all_shortest_walks_from(&mut self, a: i64, min: u32, max: u32) -> AllShortestFrom<'a> {
        let g = self.g;
        let Some(s) = g.dense(a).filter(|_| min <= max) else {
            return AllShortestFrom {
                g,
                dag: LenDag::empty(),
                dests: vec![],
                pos: 0,
                it: None,
            };
        };
        let dag = self.build_len_dag(s, 1, min, max, None);
        let dests = dag.dest_triples().collect();
        AllShortestFrom {
            g,
            dag,
            dests,
            pos: 0,
            it: None,
        }
    }
}

impl LenDag {
    pub(crate) fn empty() -> LenDag {
        LenDag {
            tv: vec![],
            tc: vec![],
            tlen: vec![],
            pred_off: vec![0],
            pred: vec![],
            min: 0,
        }
    }
}

impl Csr {
    /// See [`Searcher::all_shortest_walks`].
    pub fn all_shortest_walks(&self, a: i64, b: i64, min: u32, max: u32) -> AllShortest<'_> {
        self.searcher().all_shortest_walks(a, b, min, max)
    }

    /// See [`Searcher::all_shortest_walks_from`].
    pub fn all_shortest_walks_from(&self, a: i64, min: u32, max: u32) -> AllShortestFrom<'_> {
        self.searcher().all_shortest_walks_from(a, min, max)
    }
}
