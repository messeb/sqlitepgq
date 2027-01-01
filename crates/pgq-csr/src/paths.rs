//! Path-mode enumeration (SQL/PGQ WALK / TRAIL / ACYCLIC / SIMPLE) as a lazy,
//! iterative depth-first search with length bounds and a result limit.

use crate::{Csr, CsrError, NONE, UNBOUNDED};
use std::collections::VecDeque;

/// SQL/PGQ path mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PathMode {
    /// No restriction (needs a finite `max_len`).
    Walk,
    /// No repeated edge (identity = edge key, see [`PathQuery::edge_keys`]).
    Trail,
    /// No repeated vertex.
    Acyclic,
    /// No repeated vertex, except that the last vertex may equal the first.
    Simple,
}

/// Options for [`Csr::enumerate_paths`].
#[derive(Clone, Debug)]
pub struct PathQuery<'k> {
    pub mode: PathMode,
    pub min_len: u32,
    /// [`UNBOUNDED`] allowed except for [`PathMode::Walk`].
    pub max_len: u32,
    /// Only paths ending here.
    pub end: Option<i64>,
    /// Stop after this many results.
    pub limit: Option<usize>,
    /// Edge identity for TRAIL, indexed by edge ordinal (e.g. an undirected
    /// edge fed as two directed edges with the same key). `None`: the ordinal.
    pub edge_keys: Option<&'k [u32]>,
}

impl<'k> PathQuery<'k> {
    /// `mode`, lengths `0..=UNBOUNDED`, no end, no limit.
    pub fn new(mode: PathMode) -> Self {
        PathQuery {
            mode,
            min_len: 0,
            max_len: UNBOUNDED,
            end: None,
            limit: None,
            edge_keys: None,
        }
    }
    pub fn min_len(mut self, n: u32) -> Self {
        self.min_len = n;
        self
    }
    pub fn max_len(mut self, n: u32) -> Self {
        self.max_len = n;
        self
    }
    pub fn end(mut self, v: i64) -> Self {
        self.end = Some(v);
        self
    }
    pub fn limit(mut self, n: usize) -> Self {
        self.limit = Some(n);
        self
    }
    pub fn edge_keys(mut self, k: &'k [u32]) -> Self {
        self.edge_keys = Some(k);
        self
    }
}

/// Lazy iterator over `(vertices, edge ordinals)`, in DFS order.
pub struct PathIter<'a> {
    g: &'a Csr,
    mode: PathMode,
    min: u32,
    max: u32,
    end: Option<u32>,
    limit: usize,
    keys: Option<&'a [u32]>,
    emitted: usize,
    start: u32,
    /// (vertex, next slot, slot used to enter)
    stack: Vec<(u32, usize, usize)>,
    on_path: Vec<u32>,
    key_used: Vec<u64>,
    /// hop distance to `end` (reverse BFS), for pruning
    to_end: Option<Vec<u32>>,
    started: bool,
    /// whether some path reached length `max` (used by iterative deepening)
    pub(crate) reached_max: bool,
}

impl<'a> PathIter<'a> {
    fn empty(g: &'a Csr) -> Self {
        PathIter {
            g,
            mode: PathMode::Walk,
            min: 0,
            max: 0,
            end: None,
            limit: 0,
            keys: None,
            emitted: 0,
            start: 0,
            stack: vec![],
            on_path: vec![],
            key_used: vec![],
            to_end: None,
            started: true,
            reached_max: false,
        }
    }

    #[inline]
    fn key(&self, slot: usize) -> usize {
        let o = self.g.edge_ids[slot] as usize;
        match self.keys {
            Some(k) => k[o] as usize,
            None => o,
        }
    }

    fn current(&self) -> (Vec<i64>, Vec<usize>) {
        let v = self.stack.iter().map(|f| self.g.ids[f.0 as usize]).collect();
        let e = self.stack[1..]
            .iter()
            .map(|f| self.g.edge_ids[f.2] as usize)
            .collect();
        (v, e)
    }

    fn is_result(&self) -> bool {
        let len = (self.stack.len() - 1) as u32;
        let last = self.stack.last().unwrap().0;
        len >= self.min && len <= self.max && self.end.is_none_or(|e| e == last)
    }

    /// Whether the top of the stack may be extended at all.
    fn extendable(&self) -> bool {
        let len = (self.stack.len() - 1) as u32;
        if len >= self.max {
            return false;
        }
        // a closed SIMPLE path (last == first) cannot continue
        !(self.mode == PathMode::Simple && len > 0 && self.stack.last().unwrap().0 == self.start)
    }

    fn allowed(&self, slot: usize, w: u32) -> bool {
        let len = self.stack.len() as u32; // length after taking this edge
        if let Some(d) = &self.to_end {
            let dw = d[w as usize];
            if dw == NONE || len as u64 + dw as u64 > self.max as u64 {
                return false;
            }
        }
        match self.mode {
            PathMode::Walk => true,
            PathMode::Trail => {
                let k = self.key(slot);
                self.key_used[k / 64] & (1u64 << (k % 64)) == 0
            }
            PathMode::Acyclic => self.on_path[w as usize] == 0,
            PathMode::Simple => self.on_path[w as usize] == 0 || w == self.start,
        }
    }

    fn push(&mut self, w: u32, slot: usize) {
        self.on_path[w as usize] += 1;
        if self.mode == PathMode::Trail {
            let k = self.key(slot);
            self.key_used[k / 64] |= 1u64 << (k % 64);
        }
        let next = self.g.offsets[w as usize];
        self.stack.push((w, next, slot));
        if self.extendable() {
            // keep next as the first slot
        } else {
            let end = self.g.offsets[w as usize + 1];
            self.stack.last_mut().unwrap().1 = end;
        }
        if (self.stack.len() - 1) as u32 == self.max {
            self.reached_max = true;
        }
    }

    fn pop(&mut self) {
        let (v, _, slot) = self.stack.pop().unwrap();
        self.on_path[v as usize] -= 1;
        if self.mode == PathMode::Trail && !self.stack.is_empty() {
            let k = self.key(slot);
            self.key_used[k / 64] &= !(1u64 << (k % 64));
        }
    }
}

impl Iterator for PathIter<'_> {
    type Item = (Vec<i64>, Vec<usize>);

    fn next(&mut self) -> Option<Self::Item> {
        if self.emitted >= self.limit {
            return None;
        }
        if !self.started {
            self.started = true;
            let s = self.start;
            self.on_path[s as usize] += 1;
            let first = self.g.offsets[s as usize];
            self.stack.push((s, first, 0));
            if !self.extendable() {
                self.stack[0].1 = self.g.offsets[s as usize + 1];
            }
            if self.max == 0 {
                self.reached_max = true;
            }
            if self.is_result() {
                self.emitted += 1;
                return Some(self.current());
            }
        }
        loop {
            let &(v, pos, _) = self.stack.last()?;
            let hi = self.g.offsets[v as usize + 1];
            let mut p = pos;
            let mut found = None;
            while p < hi {
                let w = self.g.targets[p];
                if self.allowed(p, w) {
                    found = Some((w, p));
                    p += 1;
                    break;
                }
                p += 1;
            }
            self.stack.last_mut().unwrap().1 = p;
            match found {
                Some((w, slot)) => {
                    self.push(w, slot);
                    if self.is_result() {
                        self.emitted += 1;
                        return Some(self.current());
                    }
                }
                None => {
                    self.pop();
                    if self.stack.is_empty() {
                        return None;
                    }
                }
            }
        }
    }
}

impl Csr {
    /// Enumerate paths from `start` under `q` (see [`PathMode`]). Lazy, DFS
    /// order. Unknown `start`/`end` yield nothing. Errors for an unbounded
    /// WALK.
    pub fn enumerate_paths<'a>(&'a self, start: i64, q: &PathQuery<'a>) -> Result<PathIter<'a>, CsrError> {
        if q.mode == PathMode::Walk && q.max_len == UNBOUNDED {
            return Err(CsrError::UnboundedWalk);
        }
        let Some(s) = self.dense(start) else {
            return Ok(PathIter::empty(self));
        };
        if q.min_len > q.max_len {
            return Ok(PathIter::empty(self));
        }
        let end = match q.end {
            Some(e) => match self.dense(e) {
                Some(d) => Some(d),
                None => return Ok(PathIter::empty(self)),
            },
            None => None,
        };
        // structural caps keep UNBOUNDED finite
        let n = self.num_nodes() as u32;
        let cap = match q.mode {
            PathMode::Walk => q.max_len,
            PathMode::Acyclic => n.saturating_sub(1),
            PathMode::Simple => n,
            PathMode::Trail => self.n_input as u32,
        };
        let max = q.max_len.min(cap);
        let to_end = end.map(|e| reverse_bfs(self.reversed(), e, max));
        let nkeys = match q.edge_keys {
            Some(k) => k.iter().map(|&x| x as usize + 1).max().unwrap_or(0),
            None => self.n_input,
        };
        Ok(PathIter {
            g: self,
            mode: q.mode,
            min: q.min_len,
            max,
            end,
            limit: q.limit.unwrap_or(usize::MAX),
            keys: q.edge_keys,
            emitted: 0,
            start: s,
            stack: Vec::new(),
            on_path: vec![0; self.num_nodes()],
            key_used: if q.mode == PathMode::Trail {
                vec![0; nkeys.div_ceil(64)]
            } else {
                vec![]
            },
            to_end,
            started: false,
            reached_max: false,
        })
    }
}

/// Hop distances to `t` in the original graph = BFS from `t` in the transpose.
fn reverse_bfs(rev: &Csr, t: u32, max: u32) -> Vec<u32> {
    let mut d = vec![NONE; rev.num_nodes()];
    d[t as usize] = 0;
    let mut q = VecDeque::from([t]);
    while let Some(v) = q.pop_front() {
        let dv = d[v as usize];
        if dv >= max {
            continue;
        }
        for &w in rev.nbrs(v) {
            if d[w as usize] == NONE {
                d[w as usize] = dv + 1;
                q.push_back(w);
            }
        }
    }
    d
}
