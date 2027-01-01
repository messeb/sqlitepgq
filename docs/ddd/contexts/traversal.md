# Traversal

Crate: `crates/pgq-csr`. Responsibility: graph algorithms over an in-memory adjacency. Pure Rust, no dependencies. It knows nothing about SQL, labels, tables or rowids.

## Model

| Kind | Types |
|--|--|
| Entity | `Csr` (adjacency): built once from an edge list, immutable afterwards (the lazily built reverse CSR is a cache, not a state change). Optional per-edge weights. |
| Domain service | `Searcher<'a>`: reusable workspace bound to one `Csr`; BFS, shortest walks (with min/max length), shortest path, Dijkstra, all-shortest, k-shortest, path-mode enumeration |
| Value objects | `PathMode::{Walk, Trail, Acyclic, Simple}`, `PathQuery { mode, min_len, max_len, limit, end }`, `WeightedPath { cost, vertices, edges }`, `AllShortest`, `PathIter` (lazy results) |
| Identity | Vertex keys are external `i64`s, mapped to dense `u32` indexes inside; edges are reported as input ordinals (`usize`) |
| Domain errors | `CsrError::{WeightCount, InvalidWeight { edge, value }}` |

There is no repository: the host builds a `Csr` from an edge query and caches it (`CsrCache` in the host).

## Rules

- No SQLite, no other workspace crate (enforced by arch tests).
- Deterministic results (ties broken by dense index) so tests and the planner's golden output are stable.
- Vertex keys stay primitive `i64` at the API (see ADR 0006).

## Module layout

```
src/lib.rs         crate docs, re-exports, unit tests
src/csr.rs         Csr construction, id remapping, weights, transpose, whole-graph BFS
src/searcher.rs    Searcher (reusable scratch state), BFS, shortest walks
src/weighted.rs    Dijkstra, bidirectional Dijkstra, WeightedPath
src/dag.rs         AllShortest / AllShortestFrom (shortest-path DAG)
src/labels.rs      label-setting search for selectors (A* heuristic dist_to)
src/paths.rs       PathMode, PathQuery, PathIter (enumeration)
src/spec.rs        PathSpec, Selector, PathRow, PathError
src/error.rs       CsrError
src/hash.rs        FxHasher / FxMap
```
