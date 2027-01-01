# pgq-csr phase 2 plan

Owner: csr_bench_builder. Scope: `crates/pgq-csr` (pure Rust, no deps) + `bench/`.
Wiring into the extension: core_extension_builder.

## 1. Edge weights
- `Csr::with_weights(self, w: Vec<f64>) -> Result<Csr, CsrError>`: `w[i]` is the weight of input
  edge ordinal `i` (same ordinals as `edges` in every path result). Works for every constructor,
  including undirected ones (both slots get the same weight).
- Validation: `len == number of input edges`, every weight finite and `>= 0` (Dijkstra/Yen);
  otherwise `CsrError::{WeightCount, InvalidWeight{edge, value}}`.
- `has_weights()`, `edge_weight(ordinal)`. Unweighted graphs use cost 1.0 per edge.
- Stored per CSR slot (`Vec<f64>`, parallel to `targets`), carried by `reverse()`.

## 2. Cheapest path (Dijkstra, binary heap, lazy deletion)
- `Searcher::cheapest_path(a, b) -> Option<WeightedPath>` – single target, stops when b is settled.
- `Searcher::cheapest_paths_from(a, max_cost: f64) -> Vec<(i64, f64)>` – single source,
  every settled vertex with cost <= max_cost (`f64::INFINITY` = all), in non-decreasing cost.
- `Searcher::cheapest_paths_from_with_paths(a, max_cost) -> Vec<WeightedPath>`.
- `WeightedPath { cost: f64, vertices: Vec<i64>, edges: Vec<usize> }`.
- Ties broken deterministically (heap key (cost, dense id)).

## 3. ALL SHORTEST (hop count, walk semantics with min/max like shortest_walks)
- `Searcher::all_shortest_walks(a, b, min, max) -> AllShortest<'_>`.
  - `.len() -> Option<u32>` (None = unreachable), `.count() -> u64` (saturating), and
    `Iterator<Item = (Vec<i64>, Vec<usize>)>` yielding every shortest walk lazily.
  - Limit with `.take(n)`.
- Algorithm: product-state BFS (vertex, min(depth,min)) up to the target layer, then a backward
  pass that keeps only states on some shortest walk to (b, min) and counts paths per state.
  The iterator is a DFS over this pruned DAG: no dead ends, O(len) per result.
  A walk maps 1:1 to a state sequence, so the enumeration has no duplicates. With min = 0 this is
  classic "all shortest paths".

## 4. k shortest
- `Searcher::k_shortest_walks(a, b, k, weighted: bool) -> Vec<WeightedPath>` – walk semantics
  (vertices/edges may repeat); label-setting with each vertex popped at most k times.
- `Searcher::k_shortest_paths(a, b, k, weighted: bool) -> Vec<WeightedPath>` – Yen's algorithm,
  simple (loopless) paths, Dijkstra/BFS spur searches with banned vertices/edges.
- `weighted = false` → cost = hop count (SQL/PGQ `SHORTEST k`), `true` → edge weights.
- Results sorted by (cost, then deterministic order); fewer than k if fewer exist.

## 5. Path-mode enumeration (iterative DFS)
- `PathMode::{Walk, Trail, Acyclic, Simple}` (SQL/PGQ path modes):
  - Walk: anything (requires finite max_len).
  - Trail: no repeated edge (edge ordinal; an undirected edge counts once).
  - Acyclic: no repeated vertex.
  - Simple: no repeated vertex, except that the last may equal the first (closed cycle).
- `PathQuery { mode, min_len, max_len, limit: Option<usize>, end: Option<i64> }`
- `Csr::enumerate_paths(start, &PathQuery) -> PathIter<'_>`: a lazy `Iterator<Item = (Vec<i64>, Vec<usize>)>`
  in DFS order, explicit stack (no recursion), and on-path vertex counts and edge bitset for O(1) checks.
- Pruning when `end` is set: reverse-BFS distances to `end` (reverse CSR cached lazily in the
  Csr via `OnceLock`); a branch is cut when depth + dist_to_end > max_len.

## 6. Tests
- Unit tests per feature on hand-made graphs.
- Proptests on small random graphs (<= 8 vertices, <= 16 edges, random weights) versus brute force:
  - brute force = exhaustive enumeration of all walks up to length L (L small), filtered per mode.
  - Dijkstra cost = min over brute-force walks (non-negative weights ⇒ simple path optimum, L = n).
  - all_shortest count/set = brute-force shortest walks with length in [min,max].
  - k_shortest_walks costs = first k brute-force walk costs (walk length bound large enough
    since weights > 0 in tests); k_shortest_paths costs = first k simple-path costs.
  - enumerate_paths(mode) set = brute-force filtered set; limit respected; no duplicates.

## 7. Bench (after wiring)
- bench/csr-bench: Dijkstra, all-shortest count, k-shortest, trail/acyclic enumeration on social.db
  (random weights generated deterministically).
- bench/ext_bench.py: new PGQ features via the extension; plan cache (repeat same query, cold vs
  hot plan) and streaming (time-to-first-row, LIMIT 10) once core ships them; re-check JSON reach
  at 4 hops (target >= 5x).

## Status (2026-12-31, done)

- Implemented: edge weights (`with_weights`), Dijkstra (bidirectional single pair, single source with cost bound),
  ALL SHORTEST (`AllShortest::total()` count + lazy iterator; `.take(n)` limits), k shortest walks (A* label setting)
  and Yen k shortest paths (A* spur searches), TRAIL/ACYCLIC/SIMPLE iterative DFS with depth/result limits, and
  the `PathSpec`/`Selector` orchestrator used by `pgq_paths`.
- Tests: 9 unit + 8 BFS proptests + 6 path proptests vs brute force + 8 hand-made path tests; clippy clean.
- Benchmarks: bench/results.md "Phase 2".
- Follow-ups: key-space `pgq_bfs` to skip the destination join (phase2-core.md §6), a target heuristic for ALL CHEAPEST with bounded length.
