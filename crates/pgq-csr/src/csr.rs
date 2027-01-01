//! The CSR adjacency: construction, id remapping and whole-graph traversals.

use crate::error::CsrError;
use crate::searcher::Searcher;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Depth value meaning "unbounded".
pub const UNBOUNDED: u32 = u32::MAX;

pub(crate) const NONE: u32 = u32::MAX;

/// Compressed sparse row adjacency over `i64` vertex ids.
#[derive(Clone, Debug)]
pub struct Csr {
    /// dense index -> external id (sorted ascending)
    pub(crate) ids: Vec<i64>,
    /// external id -> dense index
    pub(crate) index: HashMap<i64, u32>,
    /// `offsets[v]..offsets[v+1]` is the neighbor range of `v` (len n+1)
    pub(crate) offsets: Vec<usize>,
    /// neighbor dense indices
    pub(crate) targets: Vec<u32>,
    /// ordinal of the input edge that produced each slot in `targets`
    pub(crate) edge_ids: Vec<u32>,
    /// number of input edges (ordinals are `0..n_input`)
    pub(crate) n_input: usize,
    /// optional weight per slot (parallel to `targets`)
    pub(crate) weights: Option<Vec<f64>>,
    /// optional weight per input edge ordinal
    pub(crate) input_weights: Option<Vec<f64>>,
    /// lazily built transpose (used for target-directed pruning)
    pub(crate) rev: OnceLock<Box<Csr>>,
}

impl Csr {
    /// Build a directed CSR from `(src, dst)` pairs. Vertex set = all endpoints.
    pub fn from_edges<I: IntoIterator<Item = (i64, i64)>>(edges: I) -> Csr {
        Self::build(std::iter::empty(), edges, false)
    }

    /// Build a directed CSR with an explicit vertex list (so isolated vertices
    /// are known and can be BFS start points). Edge endpoints not in `nodes`
    /// are added as well.
    pub fn from_nodes_and_edges<N, I>(nodes: N, edges: I) -> Csr
    where
        N: IntoIterator<Item = i64>,
        I: IntoIterator<Item = (i64, i64)>,
    {
        Self::build(nodes, edges, false)
    }

    /// Build an undirected CSR: every edge is traversable in both directions
    /// (self-loops are stored once). Both slots carry the same edge ordinal.
    pub fn from_edges_undirected<I: IntoIterator<Item = (i64, i64)>>(edges: I) -> Csr {
        Self::build(std::iter::empty(), edges, true)
    }

    /// Undirected variant of [`Csr::from_nodes_and_edges`].
    pub fn from_nodes_and_edges_undirected<N, I>(nodes: N, edges: I) -> Csr
    where
        N: IntoIterator<Item = i64>,
        I: IntoIterator<Item = (i64, i64)>,
    {
        Self::build(nodes, edges, true)
    }

    pub(crate) fn build<N, I>(nodes: N, edges: I, undirected: bool) -> Csr
    where
        N: IntoIterator<Item = i64>,
        I: IntoIterator<Item = (i64, i64)>,
    {
        let edges: Vec<(i64, i64)> = edges.into_iter().collect();
        assert!(
            edges.len() < u32::MAX as usize,
            "pgq-csr: too many edges for u32 edge ordinals"
        );
        let mut ids: Vec<i64> = nodes.into_iter().collect();
        ids.reserve(edges.len() * 2);
        for &(s, d) in &edges {
            ids.push(s);
            ids.push(d);
        }
        ids.sort_unstable();
        ids.dedup();
        assert!(ids.len() < u32::MAX as usize, "pgq-csr: too many vertices");
        let mut index = HashMap::with_capacity(ids.len());
        for (i, &id) in ids.iter().enumerate() {
            index.insert(id, i as u32);
        }
        let n = ids.len();
        let dense: Vec<(u32, u32)> = edges
            .iter()
            .map(|&(s, d)| (index[&s], index[&d]))
            .collect();

        // counting sort by source
        let mut deg = vec![0usize; n + 1];
        for &(s, d) in &dense {
            deg[s as usize] += 1;
            if undirected && s != d {
                deg[d as usize] += 1;
            }
        }
        let mut offsets = vec![0usize; n + 1];
        for v in 0..n {
            offsets[v + 1] = offsets[v] + deg[v];
        }
        let m = offsets[n];
        let mut targets = vec![0u32; m];
        let mut edge_ids = vec![0u32; m];
        let mut cursor: Vec<usize> = offsets[..n].to_vec();
        for (e, &(s, d)) in dense.iter().enumerate() {
            let c = &mut cursor[s as usize];
            targets[*c] = d;
            edge_ids[*c] = e as u32;
            *c += 1;
            if undirected && s != d {
                let c = &mut cursor[d as usize];
                targets[*c] = s;
                edge_ids[*c] = e as u32;
                *c += 1;
            }
        }
        Csr {
            ids,
            index,
            offsets,
            targets,
            edge_ids,
            n_input: edges.len(),
            weights: None,
            input_weights: None,
            rev: OnceLock::new(),
        }
    }

    /// Attach edge weights. `weights[i]` is the weight of input edge ordinal `i`
    /// (the position in the iterator given to the constructor). Weights must be
    /// finite and `>= 0`. Undirected graphs use the same weight both ways.
    pub fn with_weights(mut self, weights: Vec<f64>) -> Result<Csr, CsrError> {
        if weights.len() != self.n_input {
            return Err(CsrError::WeightCount {
                expected: self.n_input,
                got: weights.len(),
            });
        }
        if let Some((edge, &value)) = weights
            .iter()
            .enumerate()
            .find(|(_, w)| !w.is_finite() || **w < 0.0)
        {
            return Err(CsrError::InvalidWeight { edge, value });
        }
        self.weights = Some(self.edge_ids.iter().map(|&e| weights[e as usize]).collect());
        self.input_weights = Some(weights);
        self.rev = OnceLock::new();
        Ok(self)
    }

    /// Whether edge weights are attached.
    pub fn has_weights(&self) -> bool {
        self.weights.is_some()
    }

    /// Weight of input edge `ordinal` (1.0 if the graph is unweighted).
    pub fn edge_weight(&self, ordinal: usize) -> f64 {
        match &self.input_weights {
            Some(w) => w[ordinal],
            None => 1.0,
        }
    }

    /// Number of input edges (edge ordinals are `0..num_input_edges()`).
    pub fn num_input_edges(&self) -> usize {
        self.n_input
    }

    #[inline]
    pub(crate) fn slot_cost(&self, slot: usize, weighted: bool) -> f64 {
        match (&self.weights, weighted) {
            (Some(w), true) => w[slot],
            _ => 1.0,
        }
    }

    /// Cached transpose (built on first use).
    pub(crate) fn reversed(&self) -> &Csr {
        self.rev.get_or_init(|| Box::new(self.reverse()))
    }

    /// The transposed graph (all edges reversed), same vertex set and edge ordinals.
    pub fn reverse(&self) -> Csr {
        let n = self.num_nodes();
        let mut deg = vec![0usize; n];
        for &t in &self.targets {
            deg[t as usize] += 1;
        }
        let mut offsets = vec![0usize; n + 1];
        for v in 0..n {
            offsets[v + 1] = offsets[v] + deg[v];
        }
        let m = self.targets.len();
        let mut targets = vec![0u32; m];
        let mut edge_ids = vec![0u32; m];
        let mut weights = self.weights.as_ref().map(|_| vec![0f64; m]);
        let mut cursor: Vec<usize> = offsets[..n].to_vec();
        for v in 0..n {
            for slot in self.offsets[v]..self.offsets[v + 1] {
                let t = self.targets[slot] as usize;
                targets[cursor[t]] = v as u32;
                edge_ids[cursor[t]] = self.edge_ids[slot];
                if let (Some(w), Some(sw)) = (weights.as_mut(), self.weights.as_ref()) {
                    w[cursor[t]] = sw[slot];
                }
                cursor[t] += 1;
            }
        }
        Csr {
            ids: self.ids.clone(),
            index: self.index.clone(),
            offsets,
            targets,
            edge_ids,
            n_input: self.n_input,
            weights,
            input_weights: self.input_weights.clone(),
            rev: OnceLock::new(),
        }
    }

    /// Number of distinct vertices.
    pub fn num_nodes(&self) -> usize {
        self.ids.len()
    }

    /// Number of adjacency slots (= input edges for directed graphs; for
    /// undirected graphs each non-loop edge counts twice).
    pub fn num_edges(&self) -> usize {
        self.targets.len()
    }

    /// Whether `id` is a known vertex.
    pub fn contains(&self, id: i64) -> bool {
        self.index.contains_key(&id)
    }

    /// Out-degree of `id` (0 for unknown ids).
    pub fn out_degree(&self, id: i64) -> usize {
        self.dense(id)
            .map(|v| self.offsets[v as usize + 1] - self.offsets[v as usize])
            .unwrap_or(0)
    }

    /// Out-neighbors of `id` as external ids (empty for unknown ids).
    pub fn neighbors(&self, id: i64) -> impl Iterator<Item = i64> + '_ {
        let range = match self.dense(id) {
            Some(v) => self.offsets[v as usize]..self.offsets[v as usize + 1],
            None => 0..0,
        };
        self.targets[range].iter().map(move |&t| self.ids[t as usize])
    }

    /// All vertex ids in ascending order.
    pub fn node_ids(&self) -> &[i64] {
        &self.ids
    }

    /// Approximate heap memory used, in bytes.
    pub fn memory_bytes(&self) -> usize {
        self.ids.len() * 8
            + self.index.capacity() * (8 + 4 + 8)
            + self.offsets.len() * std::mem::size_of::<usize>()
            + self.targets.len() * 4
            + self.edge_ids.len() * 4
            + self.weights.as_ref().map_or(0, |w| w.len() * 8)
            + self.input_weights.as_ref().map_or(0, |w| w.len() * 8)
    }

    #[inline]
    pub(crate) fn dense(&self, id: i64) -> Option<u32> {
        self.index.get(&id).copied()
    }

    #[inline]
    pub(crate) fn nbrs(&self, v: u32) -> &[u32] {
        &self.targets[self.offsets[v as usize]..self.offsets[v as usize + 1]]
    }

    /// Create a reusable searcher (scratch buffers sized to this graph).
    pub fn searcher(&self) -> Searcher<'_> {
        Searcher::new(self)
    }

    /// Single-source BFS. Returns `(vertex, depth)` for every vertex whose
    /// shortest distance from `start` lies in `min..=max`, in BFS order.
    /// `start` itself is included (depth 0) iff `min == 0`.
    /// Use [`UNBOUNDED`] for `max` to explore everything reachable.
    pub fn bfs(&self, start: i64, min: u32, max: u32) -> Vec<(i64, u32)> {
        self.searcher().bfs(start, min, max)
    }

    /// Multi-source BFS. For every distinct known source `s` in `starts`,
    /// returns `(s, vertex, depth)` for each vertex whose shortest distance
    /// from `s` lies in `min..=max`. Duplicate and unknown sources are
    /// ignored. Bit-parallel: 64 sources share one traversal.
    pub fn bfs_multi(&self, starts: &[i64], min: u32, max: u32) -> Vec<(i64, i64, u32)> {
        let mut seen_src = std::collections::HashSet::new();
        let srcs: Vec<u32> = starts
            .iter()
            .filter_map(|&s| self.dense(s))
            .filter(|&s| seen_src.insert(s))
            .collect();
        let n = self.num_nodes();
        let mut out = Vec::new();
        if srcs.is_empty() || min > max {
            return out;
        }
        let mut seen = vec![0u64; n];
        let mut frontier = vec![0u64; n];
        let mut next = vec![0u64; n];
        let mut active: Vec<u32> = Vec::new();
        let mut next_active: Vec<u32> = Vec::new();
        for batch in srcs.chunks(64) {
            // reset only what we touched in the previous batch is complex; a
            // full fill is cheap relative to the traversal.
            seen.iter_mut().for_each(|x| *x = 0);
            frontier.iter_mut().for_each(|x| *x = 0);
            active.clear();
            for (bit, &s) in batch.iter().enumerate() {
                let b = 1u64 << bit;
                if frontier[s as usize] == 0 {
                    active.push(s);
                }
                frontier[s as usize] |= b;
                seen[s as usize] |= b;
            }
            let emit = |out: &mut Vec<(i64, i64, u32)>, v: u32, mut bits: u64, depth: u32| {
                while bits != 0 {
                    let bit = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    out.push((
                        self.ids[batch[bit] as usize],
                        self.ids[v as usize],
                        depth,
                    ));
                }
            };
            if min == 0 {
                for &v in &active {
                    emit(&mut out, v, frontier[v as usize], 0);
                }
            }
            let mut depth = 0u32;
            while !active.is_empty() && depth < max {
                depth += 1;
                next_active.clear();
                for &v in &active {
                    let f = frontier[v as usize];
                    for &w in self.nbrs(v) {
                        let w = w as usize;
                        let add = f & !seen[w] & !next[w];
                        if add != 0 {
                            if next[w] == 0 {
                                next_active.push(w as u32);
                            }
                            next[w] |= add;
                        }
                    }
                }
                for &v in &active {
                    frontier[v as usize] = 0;
                }
                for &w in &next_active {
                    let bits = next[w as usize];
                    next[w as usize] = 0;
                    seen[w as usize] |= bits;
                    frontier[w as usize] = bits;
                    if depth >= min {
                        emit(&mut out, w, bits, depth);
                    }
                }
                std::mem::swap(&mut active, &mut next_active);
            }
        }
        out
    }

    /// Walk-semantics level expansion: every `(vertex, k)` with `min <= k <= max`
    /// such that some walk of exactly `k` edges leads from `start` to `vertex`.
    /// A vertex may appear at several depths. Equivalent to
    /// `WITH RECURSIVE r(node, depth) AS (... UNION ...)`.
    /// `max` should be finite: on cyclic graphs walks never end, so
    /// [`UNBOUNDED`] is clamped to `num_nodes()`.
    pub fn bfs_walk(&self, start: i64, min: u32, max: u32) -> Vec<(i64, u32)> {
        self.searcher().bfs_walk(start, min, max)
    }

    /// See [`Searcher::shortest_walks`] (DuckPGQ quantifier semantics).
    pub fn shortest_walks(&self, start: i64, min: u32, max: u32) -> Vec<(i64, u32)> {
        self.searcher().shortest_walks(start, min, max)
    }

    /// See [`Searcher::shortest_walks_with_paths`].
    pub fn shortest_walks_with_paths(
        &self,
        start: i64,
        min: u32,
        max: u32,
    ) -> Vec<(i64, u32, Vec<i64>, Vec<usize>)> {
        self.searcher().shortest_walks_with_paths(start, min, max)
    }

    /// See [`Searcher::shortest_walk_path`].
    pub fn shortest_walk_path(
        &self,
        start: i64,
        end: i64,
        min: u32,
        max: u32,
    ) -> Option<(Vec<i64>, Vec<usize>)> {
        self.searcher().shortest_walk_path(start, end, min, max)
    }

    /// Unweighted shortest path from `a` to `b` as a vertex list (inclusive).
    /// `Some(vec![a])` if `a == b` and `a` is known; `None` if unreachable.
    pub fn shortest_path(&self, a: i64, b: i64) -> Option<Vec<i64>> {
        self.searcher().shortest_path(a, b).map(|(v, _)| v)
    }

    /// Like [`Csr::shortest_path`], also returning the ordinals (position in the
    /// input edge iterator) of the edges traversed.
    pub fn shortest_path_with_edges(&self, a: i64, b: i64) -> Option<(Vec<i64>, Vec<usize>)> {
        self.searcher().shortest_path(a, b)
    }

    /// Shortest path distance (number of edges), `None` if unreachable.
    pub fn distance(&self, a: i64, b: i64) -> Option<u32> {
        self.searcher()
            .shortest_path(a, b)
            .map(|(v, _)| (v.len() - 1) as u32)
    }
}
